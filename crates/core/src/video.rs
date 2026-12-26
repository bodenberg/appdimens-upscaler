//! Planar YUV video frames and the YUV4MPEG2 stream format.
//!
//! Planes keep their stored values: no colour conversion happens, so black, white and
//! HDR levels stay where they are.

use std::io::{self, BufRead, Read, Write};

use crate::image::ImageRef;
use crate::resize::{Buffers, Options, Plan};
use crate::{ColorMode, Error};

/// How many chroma samples there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Chroma {
    /// Only luma.
    Mono,
    /// Half the width and half the height (4:2:0).
    C420,
    /// Half the width (4:2:2).
    C422,
    /// Full size (4:4:4).
    C444,
}

/// Where subsampled chroma samples sit relative to luma.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Siting {
    /// On the left luma column, the usual place in video files.
    #[default]
    Left,
    /// In the middle of the luma samples (JPEG, MPEG-1).
    Center,
    /// On the top left luma sample (UHD and HDR).
    TopLeft,
}

/// Layout of a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameFormat {
    /// Width of the luma plane.
    pub width: usize,
    /// Height of the luma plane.
    pub height: usize,
    /// Chroma subsampling.
    pub chroma: Chroma,
    /// Bits per sample, 8 to 16. More than 8 bits are stored as little-endian `u16`.
    pub depth: u8,
}

impl FrameFormat {
    /// Width and height of plane `index`, or `None` if there is no such plane.
    pub fn plane_size(&self, index: usize) -> Option<(usize, usize)> {
        let (w, h) = (self.width, self.height);
        match (index, self.chroma) {
            (0, _) => Some((w, h)),
            (1 | 2, Chroma::C420) => Some((w.div_ceil(2), h.div_ceil(2))),
            (1 | 2, Chroma::C422) => Some((w.div_ceil(2), h)),
            (1 | 2, Chroma::C444) => Some((w, h)),
            _ => None,
        }
    }

    /// Bytes in one frame.
    pub fn frame_len(&self) -> Result<usize, Error> {
        if self.width == 0 || self.height == 0 {
            return Err(Error::InvalidSize);
        }
        if !(8..=16).contains(&self.depth) {
            return Err(Error::InvalidOption);
        }
        let mut samples = 0usize;
        for (w, h) in (0..3).map_while(|i| self.plane_size(i)) {
            let plane = w.checked_mul(h).ok_or(Error::TooLarge)?;
            samples = samples.checked_add(plane).ok_or(Error::TooLarge)?;
        }
        let bytes = if self.depth > 8 { 2 } else { 1 };
        // f32 working copies of the planes must fit too.
        match samples.checked_mul(4) {
            Some(n) if n <= isize::MAX as usize => Ok(samples * bytes),
            _ => Err(Error::TooLarge),
        }
    }
}

/// Resizes one frame. For more than one frame, [`FrameResizer`] is faster.
pub fn resize_frame(
    src: &[u8],
    from: FrameFormat,
    dst: &mut [u8],
    size: (usize, usize),
    siting: Siting,
    options: &Options,
) -> Result<(), Error> {
    FrameResizer::new(from, size, siting, options)?.resize(src, dst)
}

/// Resizes the frames of a video. It prepares the filters once and keeps its memory.
pub struct FrameResizer {
    from: FrameFormat,
    to: FrameFormat,
    lengths: (usize, usize),
    luma: Plan,
    chroma: Option<Plan>,
    buffers: Buffers,
    /// Samples of more than 8 bits.
    deep: (Vec<u16>, Vec<u16>),
}

impl FrameResizer {
    /// Prepares for frames of the layout `from`, to be resized to `width` and `height`.
    ///
    /// [`ColorMode::Auto`] and [`ColorMode::Stored`] are the same here. [`ColorMode::Linear`]
    /// is refused, because the transfer curve of a video is not the one of sRGB.
    pub fn new(
        from: FrameFormat,
        (width, height): (usize, usize),
        siting: Siting,
        options: &Options,
    ) -> Result<FrameResizer, Error> {
        let to = FrameFormat { width, height, ..from };
        let lengths = (from.frame_len()?, to.frame_len()?);
        if options.color == ColorMode::Linear {
            return Err(Error::InvalidOption);
        }
        let options = Options { color: ColorMode::Stored, ..options.clone() };
        let max = ((1u32 << from.depth) - 1) as f32;
        let plan = |index: usize| -> Result<Option<Plan>, Error> {
            let (Some(source), Some(size)) = (from.plane_size(index), to.plane_size(index)) else {
                return Ok(None);
            };
            // A chroma sample on the first of its two luma samples sits 1/4 chroma sample
            // before their middle. Keep it there at the new scale.
            let shift = |sited: bool, luma: usize, from: usize, to: usize| {
                if sited && index > 0 && luma != from {
                    0.25 * (1.0 - from as f64 / to as f64)
                } else {
                    0.0
                }
            };
            let shift = (
                shift(siting != Siting::Center, from.width, source.0, size.0),
                shift(siting == Siting::TopLeft, from.height, source.1, size.1),
            );
            Plan::new((source, size), 1, shift, max, &options).map(Some)
        };
        Ok(FrameResizer {
            from,
            to,
            lengths,
            luma: plan(0)?.ok_or(Error::InvalidSize)?,
            chroma: plan(1)?,
            buffers: Buffers::default(),
            deep: Default::default(),
        })
    }

    /// The layout of the results.
    pub fn output_format(&self) -> FrameFormat {
        self.to
    }

    /// Resizes one frame. `src` and `dst` hold the planes one after the other, without space
    /// between rows, and must have exactly [`FrameFormat::frame_len`] bytes.
    pub fn resize(&mut self, mut src: &[u8], mut dst: &mut [u8]) -> Result<(), Error> {
        for (needed, got) in [(self.lengths.0, src.len()), (self.lengths.1, dst.len())] {
            if got != needed {
                return Err(Error::BufferTooSmall { needed, got });
            }
        }
        let bytes = if self.from.depth > 8 { 2 } else { 1 };
        for index in 0..3 {
            let sizes = (self.from.plane_size(index), self.to.plane_size(index));
            let (Some((sw, sh)), Some((dw, dh))) = sizes else { break };
            let plan = if index == 0 { Some(&self.luma) } else { self.chroma.as_ref() };
            let Some(plan) = plan else { break };
            let (plane, out);
            (plane, src) = src.split_at(sw * sh * bytes);
            (out, dst) = dst.split_at_mut(dw * dh * bytes);
            if bytes == 2 {
                let (samples, result) = &mut self.deep;
                samples.clear();
                samples.extend(
                    plane.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes([b[0], b[1]])),
                );
                result.resize(dw * dh, 0);
                let image = ImageRef::new(samples.as_slice(), sw, sh, 1)?;
                plan.run(image, &mut result[..dw * dh], dw, &mut self.buffers);
                for (o, v) in out.as_chunks_mut::<2>().0.iter_mut().zip(&*result) {
                    o.copy_from_slice(&v.to_le_bytes());
                }
            } else {
                plan.run(ImageRef::new(plane, sw, sh, 1)?, out, dw, &mut self.buffers);
            }
        }
        Ok(())
    }
}

/// Header of a YUV4MPEG2 stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Y4mHeader {
    /// Frame layout.
    pub format: FrameFormat,
    /// Chroma position named by the stream, if it names one.
    pub siting: Option<Siting>,
    /// Frames per second as a fraction.
    pub frame_rate: (u32, u32),
    /// Pixel aspect ratio; `0:0` when unknown.
    pub pixel_aspect: (u32, u32),
    /// Whether the samples use the full range (`XCOLORRANGE=FULL`).
    pub full_range: bool,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Reads one line of at most 1024 bytes, without the line end. `None` at the end of the stream.
fn read_line(input: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut line = Vec::new();
    input.take(1024).read_until(b'\n', &mut line)?;
    if line.is_empty() {
        return Ok(None);
    }
    if line.pop() != Some(b'\n') {
        return Err(invalid("a Y4M header line is cut or too long"));
    }
    String::from_utf8(line).map(Some).map_err(|_| invalid("a Y4M header line is not text"))
}

impl Y4mHeader {
    /// Reads and checks the stream header.
    pub fn read(input: &mut impl BufRead) -> io::Result<Y4mHeader> {
        let line = read_line(input)?.ok_or_else(|| invalid("the video stream is empty"))?;
        let mut fields = line.split(' ');
        if fields.next() != Some("YUV4MPEG2") {
            return Err(invalid("this is not a YUV4MPEG2 stream"));
        }
        let mut header = Y4mHeader {
            format: FrameFormat { width: 0, height: 0, chroma: Chroma::C420, depth: 8 },
            siting: None,
            frame_rate: (0, 0),
            pixel_aspect: (0, 0),
            full_range: false,
        };
        let number = |v: &str| v.parse::<usize>().map_err(|_| invalid("bad number in Y4M header"));
        let ratio = |v: &str| -> io::Result<(u32, u32)> {
            v.split_once(':')
                .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
                .ok_or_else(|| invalid("bad ratio in Y4M header"))
        };
        for field in fields.filter(|f| !f.is_empty()) {
            let (key, value) = field.split_at(field.chars().next().map_or(0, char::len_utf8));
            match key {
                "W" => header.format.width = number(value)?,
                "H" => header.format.height = number(value)?,
                "F" => header.frame_rate = ratio(value)?,
                "A" => header.pixel_aspect = ratio(value)?,
                "I" if !matches!(value, "p" | "?") => {
                    return Err(invalid("interlaced video must be deinterlaced first"));
                }
                "C" => header.read_colour(value)?,
                "X" if value == "COLORRANGE=FULL" => header.full_range = true,
                _ => {}
            }
        }
        header.format.frame_len().map_err(|e| invalid(e.to_string()))?;
        Ok(header)
    }

    fn read_colour(&mut self, tag: &str) -> io::Result<()> {
        let unknown = || invalid(format!("unsupported Y4M colour format C{tag}"));
        let (chroma, rest) = if let Some(rest) = tag.strip_prefix("420") {
            (Chroma::C420, rest)
        } else if let Some(rest) = tag.strip_prefix("422") {
            (Chroma::C422, rest)
        } else if let Some(rest) = tag.strip_prefix("444") {
            (Chroma::C444, rest)
        } else if let Some(rest) = tag.strip_prefix("mono") {
            (Chroma::Mono, rest)
        } else {
            return Err(unknown());
        };
        self.format.chroma = chroma;
        match rest {
            "" => {}
            "jpeg" => self.siting = Some(Siting::Center),
            "mpeg2" => self.siting = Some(Siting::Left),
            // The name FFmpeg uses for chroma on the top left sample.
            "paldv" => self.siting = Some(Siting::TopLeft),
            depth => {
                let depth: u8 = depth.trim_start_matches('p').parse().map_err(|_| unknown())?;
                if !(8..=16).contains(&depth) {
                    return Err(unknown());
                }
                self.format.depth = depth;
            }
        }
        Ok(())
    }

    /// Writes the stream header.
    pub fn write(&self, output: &mut impl Write) -> io::Result<()> {
        let f = &self.format;
        let chroma = match f.chroma {
            Chroma::Mono => "mono",
            Chroma::C420 => "420",
            Chroma::C422 => "422",
            Chroma::C444 => "444",
        };
        let suffix = match (f.depth, f.chroma, self.siting) {
            (8, Chroma::C420, Some(Siting::Center)) => "jpeg".to_owned(),
            (8, Chroma::C420, Some(Siting::Left)) => "mpeg2".to_owned(),
            (8, Chroma::C420, Some(Siting::TopLeft)) => "paldv".to_owned(),
            (8, ..) => String::new(),
            (n, Chroma::Mono, _) => n.to_string(),
            (n, ..) => format!("p{n}"),
        };
        let range = if self.full_range { "FULL" } else { "LIMITED" };
        writeln!(
            output,
            "YUV4MPEG2 W{} H{} F{}:{} Ip A{}:{} C{chroma}{suffix} XCOLORRANGE={range}",
            f.width,
            f.height,
            self.frame_rate.0,
            self.frame_rate.1,
            self.pixel_aspect.0,
            self.pixel_aspect.1,
        )
    }

    /// Reads the next frame into `frame`. Returns `false` at the end of the stream.
    pub fn read_frame(&self, input: &mut impl BufRead, frame: &mut Vec<u8>) -> io::Result<bool> {
        let Some(line) = read_line(input)? else { return Ok(false) };
        if line != "FRAME" && !line.starts_with("FRAME ") {
            return Err(invalid("a Y4M frame header is missing"));
        }
        let len = self.format.frame_len().map_err(|e| invalid(e.to_string()))?;
        frame.clear();
        // `take` grows the buffer with the data, so a false size cannot exhaust memory.
        if input.take(len as u64).read_to_end(frame)? != len {
            return Err(invalid("the last Y4M frame is cut"));
        }
        Ok(true)
    }

    /// Writes one frame.
    pub fn write_frame(&self, output: &mut impl Write, frame: &[u8]) -> io::Result<()> {
        output.write_all(b"FRAME\n")?;
        output.write_all(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_round_trip() {
        for (chroma, depth, siting) in [
            (Chroma::C420, 8, Some(Siting::Left)),
            (Chroma::C420, 8, Some(Siting::Center)),
            (Chroma::C420, 8, Some(Siting::TopLeft)),
            (Chroma::C420, 10, None),
            (Chroma::C422, 12, None),
            (Chroma::C444, 8, None),
            (Chroma::Mono, 8, None),
            (Chroma::Mono, 16, None),
        ] {
            let header = Y4mHeader {
                format: FrameFormat { width: 7, height: 5, chroma, depth },
                siting,
                frame_rate: (30000, 1001),
                pixel_aspect: (1, 1),
                full_range: true,
            };
            let frame: Vec<u8> = (0..header.format.frame_len().unwrap()).map(|i| i as u8).collect();
            let mut bytes = Vec::new();
            header.write(&mut bytes).unwrap();
            header.write_frame(&mut bytes, &frame).unwrap();
            header.write_frame(&mut bytes, &frame).unwrap();
            let mut input = bytes.as_slice();
            assert_eq!(Y4mHeader::read(&mut input).unwrap(), header);
            let mut back = Vec::new();
            for _ in 0..2 {
                assert!(header.read_frame(&mut input, &mut back).unwrap());
                assert_eq!(back, frame);
            }
            assert!(!header.read_frame(&mut input, &mut back).unwrap());
        }
    }

    #[test]
    fn refuses_bad_streams() {
        for text in [
            "",
            "YUV4MPEG2 W4 H4",
            "RIFF W4 H4\n",
            "YUV4MPEG2 W0 H4\n",
            "YUV4MPEG2 H4\n",
            "YUV4MPEG2 W4 H4 It\n",
            "YUV4MPEG2 W4 H4 C411\n",
            "YUV4MPEG2 W4 H4 C420p99\n",
            "YUV4MPEG2 W4 H4 F30\n",
            "YUV4MPEG2 W99999999999 H99999999999\n",
            "YUV4MPEG2 W-1 H4\n",
            "YUV4MPEG2 W4 H4 é\u{7f}\n",
        ] {
            let result = Y4mHeader::read(&mut text.as_bytes());
            if text.contains('é') {
                assert!(result.is_ok()); // unknown fields are skipped
            } else {
                assert!(result.is_err(), "{text:?}");
            }
        }
        let header = Y4mHeader::read(&mut "YUV4MPEG2 W4 H4\n".as_bytes()).unwrap();
        for text in ["FRAME\nshort", "NOPE\n", "FRAMES\n"] {
            assert!(header.read_frame(&mut text.as_bytes(), &mut Vec::new()).is_err());
        }
    }
}
