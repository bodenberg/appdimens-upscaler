//! Planar YUV video frames and the YUV4MPEG2 stream format.
//!
//! Planes keep their stored values: no colour conversion happens, so black, white and
//! HDR levels stay where they are.

use std::io::{self, BufRead, Read, Write};

use crate::image::ImageRef;
use crate::resize::{resize_plane, Options};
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

/// Resizes one frame. `src` and `dst` hold the planes one after the other, without
/// space between rows. [`ColorMode::Auto`] and [`ColorMode::Stored`] are the same here;
/// [`ColorMode::Linear`] is refused, because the transfer curve of a video is not sRGB.
pub fn resize_frame(
    src: &[u8],
    from: FrameFormat,
    dst: &mut [u8],
    (width, height): (usize, usize),
    siting: Siting,
    options: &Options,
) -> Result<(), Error> {
    let to = FrameFormat { width, height, ..from };
    let (src_len, dst_len) = (from.frame_len()?, to.frame_len()?);
    for (needed, got) in [(src_len, src.len()), (dst_len, dst.len())] {
        if got != needed {
            return Err(Error::BufferTooSmall { needed, got });
        }
    }
    if options.color == ColorMode::Linear {
        return Err(Error::InvalidOption);
    }
    let options = Options { color: ColorMode::Stored, ..options.clone() };
    let max = ((1u32 << from.depth) - 1) as f32;
    let (mut src, mut dst) = (src, dst);
    for i in 0..3 {
        let (Some((sw, sh)), Some((dw, dh))) = (from.plane_size(i), to.plane_size(i)) else {
            break;
        };
        let half = |sited: bool, luma: usize, from: usize, to: usize| {
            // A sample on the first of its two luma samples sits 1/4 chroma sample before
            // their middle. Keep it there at the new scale.
            if sited && i > 0 && luma != from {
                0.25 * (1.0 - from as f64 / to as f64)
            } else {
                0.0
            }
        };
        let shift = (
            half(siting != Siting::Center, from.width, sw, dw),
            half(siting == Siting::TopLeft, from.height, sh, dh),
        );
        let bytes = if from.depth > 8 { 2 } else { 1 };
        let (plane, rest) = src.split_at(sw * sh * bytes);
        let (out, out_rest) = std::mem::take(&mut dst).split_at_mut(dw * dh * bytes);
        (src, dst) = (rest, out_rest);
        if from.depth > 8 {
            let samples: Vec<u16> =
                plane.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
            let mut result = vec![0u16; dw * dh];
            let image = ImageRef::new(&samples, sw, sh, 1)?;
            resize_plane(image, &mut result, (dw, dh, dw), shift, max, &options)?;
            for (o, v) in out.chunks_exact_mut(2).zip(&result) {
                o.copy_from_slice(&v.to_le_bytes());
            }
        } else {
            let image = ImageRef::new(plane, sw, sh, 1)?;
            resize_plane(image, out, (dw, dh, dw), shift, max, &options)?;
        }
    }
    Ok(())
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
