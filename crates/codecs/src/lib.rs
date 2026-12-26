//! PNG, WebP and JPEG for [`appdimens_upscaler`].
//!
//! Lossless files are searched for the smallest encoding. Lossy files can be asked for a
//! quality number or, better, for a measured similarity: the encoder then finds the
//! smallest file that reaches it.

use std::fmt;
use std::io::Cursor;

use appdimens_upscaler::metrics::ssim;
use appdimens_upscaler::{resize, Image, Options};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};

/// File formats that can be read and written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// Always lossless, 8 or 16 bits.
    Png,
    /// Lossless or lossy, 8 bits.
    WebP,
    /// Always lossy, 8 bits, no transparency.
    Jpeg,
}

impl Format {
    /// The format of a file extension, without the dot.
    pub fn from_extension(extension: &str) -> Option<Format> {
        match extension.to_ascii_lowercase().as_str() {
            "png" => Some(Format::Png),
            "webp" => Some(Format::WebP),
            "jpg" | "jpeg" => Some(Format::Jpeg),
            _ => None,
        }
    }
}

/// How much an encoder may change the image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Quality {
    /// Every sample is kept exactly.
    Lossless,
    /// The encoder's own scale, 1 to 100.
    Fixed(u8),
    /// The smallest file whose [`ssim`] against the image is at least this (0 to 1).
    MinSsim(f64),
}

/// Pixels of 8 or 16 bits.
#[derive(Clone, Debug, PartialEq)]
pub enum Pixels {
    /// 8 bits per sample.
    U8(Image<u8>),
    /// 16 bits per sample.
    U16(Image<u16>),
}

impl Pixels {
    /// Width and height.
    pub fn size(&self) -> (usize, usize) {
        match self {
            Pixels::U8(i) => (i.width(), i.height()),
            Pixels::U16(i) => (i.width(), i.height()),
        }
    }

    /// Samples per pixel.
    pub fn channels(&self) -> usize {
        match self {
            Pixels::U8(i) => i.channels(),
            Pixels::U16(i) => i.channels(),
        }
    }

    /// See [`resize`].
    pub fn resize(&self, width: usize, height: usize, options: &Options) -> Result<Self, Error> {
        Ok(match self {
            Pixels::U8(i) => Pixels::U8(resize(i.as_ref(), width, height, options)?),
            Pixels::U16(i) => Pixels::U16(resize(i.as_ref(), width, height, options)?),
        })
    }

    /// The same pixels with 8 bits, rounded.
    pub fn to_u8(&self) -> Image<u8> {
        match self {
            Pixels::U8(i) => i.clone(),
            Pixels::U16(i) => {
                let data = i.data().iter().map(|v| ((u32::from(*v) + 128) / 257) as u8).collect();
                Image::from_vec(data, i.width(), i.height(), i.channels()).expect("same size")
            }
        }
    }
}

/// A decoded file.
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded {
    /// The image, already turned upright.
    pub pixels: Pixels,
    /// The embedded colour profile. Pass it on to [`encode`] so that colours stay right.
    pub icc: Option<Vec<u8>>,
    /// The format of the file.
    pub format: Format,
}

/// Why a file could not be read or written.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The resampler refused the operation.
    Resize(appdimens_upscaler::Error),
    /// The file is damaged or too large.
    Decode(String),
    /// The encoder failed.
    Encode(String),
    /// The combination does not exist, such as a lossless JPEG.
    Unsupported(&'static str),
    /// No quality setting reaches the similarity asked for. Holds the best one found.
    QualityNotReached(f64),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Resize(e) => e.fmt(f),
            Error::Decode(e) => write!(f, "cannot read the image: {e}"),
            Error::Encode(e) => write!(f, "cannot write the image: {e}"),
            Error::Unsupported(e) => f.write_str(e),
            Error::QualityNotReached(best) => {
                write!(f, "this format only reaches an SSIM of {best:.4} for this image")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<appdimens_upscaler::Error> for Error {
    fn from(e: appdimens_upscaler::Error) -> Self {
        Error::Resize(e)
    }
}

/// Reads a PNG, WebP or JPEG file. Animations are refused instead of losing frames.
/// `max_bytes` limits the memory for the pixels, so that a small malicious file cannot
/// ask for an enormous image.
pub fn decode(bytes: &[u8], max_bytes: u64) -> Result<Decoded, Error> {
    let read = |e: image::ImageError| Error::Decode(e.to_string());
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| Error::Decode(e.to_string()))?;
    let format = match reader.format() {
        Some(image::ImageFormat::Png) => Format::Png,
        Some(image::ImageFormat::WebP) => Format::WebP,
        Some(image::ImageFormat::Jpeg) => Format::Jpeg,
        _ => return Err(Error::Unsupported("only PNG, WebP and JPEG files can be read")),
    };
    if is_animated(bytes, format).map_err(read)? {
        return Err(Error::Unsupported("animated images are not supported"));
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(max_bytes);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(read)?;
    if decoder.total_bytes() > max_bytes {
        return Err(Error::Decode("the image is larger than the memory limit".into()));
    }
    let icc = decoder.icc_profile().map_err(read)?.filter(|p| !p.is_empty());
    let orientation = decoder.orientation().map_err(read)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(read)?;
    image.apply_orientation(orientation);
    let (w, h) = (image.width() as usize, image.height() as usize);
    let channels = usize::from(image.color().channel_count());
    let pixels = match image {
        DynamicImage::ImageLuma16(_)
        | DynamicImage::ImageLumaA16(_)
        | DynamicImage::ImageRgb16(_)
        | DynamicImage::ImageRgba16(_) => {
            let data = match image {
                DynamicImage::ImageLuma16(i) => i.into_raw(),
                DynamicImage::ImageLumaA16(i) => i.into_raw(),
                DynamicImage::ImageRgb16(i) => i.into_raw(),
                DynamicImage::ImageRgba16(i) => i.into_raw(),
                _ => unreachable!("matched above"),
            };
            Pixels::U16(Image::from_vec(data, w, h, channels)?)
        }
        DynamicImage::ImageLuma8(_)
        | DynamicImage::ImageLumaA8(_)
        | DynamicImage::ImageRgb8(_)
        | DynamicImage::ImageRgba8(_) => {
            Pixels::U8(Image::from_vec(image.into_bytes(), w, h, channels)?)
        }
        _ => return Err(Error::Unsupported("this pixel type is not supported")),
    };
    Ok(Decoded { pixels, icc, format })
}

fn is_animated(bytes: &[u8], format: Format) -> image::ImageResult<bool> {
    Ok(match format {
        Format::Png => image::codecs::png::PngDecoder::new(Cursor::new(bytes))?.is_apng()?,
        Format::WebP => image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))?.has_animation(),
        Format::Jpeg => false,
    })
}

/// Writes an image. JPEG has no transparency, so transparent areas become white.
pub fn encode(
    pixels: &Pixels,
    icc: Option<&[u8]>,
    format: Format,
    quality: Quality,
) -> Result<Vec<u8>, Error> {
    match quality {
        Quality::Fixed(q) if !(1..=100).contains(&q) => {
            return Err(Error::Unsupported("the quality goes from 1 to 100"));
        }
        Quality::MinSsim(s) if !(0.0..=1.0).contains(&s) => {
            return Err(Error::Unsupported("the SSIM goes from 0 to 1"));
        }
        _ => {}
    }
    match (format, quality) {
        (Format::Png, Quality::Lossless) => encode_png(pixels, icc),
        (Format::Png, _) => Err(Error::Unsupported("PNG is always lossless")),
        (Format::Jpeg, Quality::Lossless) => Err(Error::Unsupported(
            "JPEG always loses quality; use PNG or WebP for a lossless file",
        )),
        (Format::WebP, Quality::Lossless) => match pixels {
            Pixels::U8(image) => encode_webp(image, icc, None),
            Pixels::U16(_) => Err(Error::Unsupported(
                "WebP has 8 bits, so a 16-bit image is only lossless as PNG",
            )),
        },
        (_, quality) => {
            let mut image = pixels.to_u8();
            if format == Format::Jpeg {
                image = flatten(image)?;
            }
            let write = |q: u8| match format {
                Format::Jpeg => encode_jpeg(&image, icc, q),
                _ => encode_webp(&image, icc, Some(q)),
            };
            match quality {
                Quality::Fixed(q) => write(q),
                Quality::MinSsim(target) => smallest_above(&image, target, write),
                Quality::Lossless => unreachable!("handled above"),
            }
        }
    }
}

/// Binary search for the lowest quality that reaches `target`.
fn smallest_above(
    image: &Image<u8>,
    target: f64,
    write: impl Fn(u8) -> Result<Vec<u8>, Error>,
) -> Result<Vec<u8>, Error> {
    let measure = |q: u8| -> Result<(Vec<u8>, f64), Error> {
        let file = write(q)?;
        let back = as_channels(&decode(&file, u64::MAX)?.pixels.to_u8(), image.channels())?;
        let score = ssim(image.as_ref(), back.as_ref())?;
        Ok((file, score))
    };
    let (mut low, mut high) = (1, 100);
    let mut best = None;
    let mut highest = 0.0f64;
    while low <= high {
        let q = (low + high) / 2;
        let (file, score) = measure(q)?;
        highest = highest.max(score);
        if score >= target {
            best = Some(file);
            high = q - 1;
        } else {
            low = q + 1;
        }
    }
    best.ok_or(Error::QualityNotReached(highest))
}

/// WebP has no gray and drops an alpha channel that is fully opaque, so what comes back
/// may have another number of channels.
fn as_channels(image: &Image<u8>, channels: usize) -> Result<Image<u8>, Error> {
    let data = image
        .data()
        .chunks_exact(image.channels())
        .flat_map(|p| {
            let (rgb, a) = rgba(p);
            // Gray: green is the closest to luma.
            let out = match channels {
                1 => [rgb[1], 0, 0, 0],
                2 => [rgb[1], a, 0, 0],
                _ => [rgb[0], rgb[1], rgb[2], a],
            };
            out.into_iter().take(channels)
        })
        .collect();
    Ok(Image::from_vec(data, image.width(), image.height(), channels)?)
}

fn rgba(p: &[u8]) -> ([u8; 3], u8) {
    match *p {
        [l] => ([l; 3], 255),
        [l, a] => ([l; 3], a),
        [r, g, b] => ([r, g, b], 255),
        [r, g, b, a] => ([r, g, b], a),
        _ => unreachable!("images have 1 to 4 channels"),
    }
}

/// Puts the image over white and removes the alpha channel.
fn flatten(image: Image<u8>) -> Result<Image<u8>, Error> {
    let n = image.channels();
    if n % 2 == 1 {
        return Ok(image);
    }
    let over_white = |v: u8, a: u8| {
        let (v, a) = (u32::from(v), u32::from(a));
        ((v * a + 255 * (255 - a) + 127) / 255) as u8
    };
    let data = image
        .data()
        .chunks_exact(n)
        .flat_map(|p| p[..n - 1].iter().map(move |v| over_white(*v, p[n - 1])))
        .collect();
    Ok(Image::from_vec(data, image.width(), image.height(), n - 1)?)
}

fn encode_png(pixels: &Pixels, icc: Option<&[u8]>) -> Result<Vec<u8>, Error> {
    use oxipng::{BitDepth, ColorType};
    let (w, h) = pixels.size();
    let size = |v: usize| u32::try_from(v).map_err(|_| Error::Unsupported("too large for PNG"));
    let color = match pixels.channels() {
        1 => ColorType::Grayscale { transparent_shade: None },
        2 => ColorType::GrayscaleAlpha,
        3 => ColorType::RGB { transparent_color: None },
        _ => ColorType::RGBA,
    };
    let (depth, data) = match pixels {
        Pixels::U8(i) => (BitDepth::Eight, i.data().to_vec()),
        Pixels::U16(i) => {
            (BitDepth::Sixteen, i.data().iter().flat_map(|v| v.to_be_bytes()).collect())
        }
    };
    let write = |e: oxipng::PngError| Error::Encode(e.to_string());
    let mut raw = oxipng::RawImage::new(size(w)?, size(h)?, color, depth, data).map_err(write)?;
    if let Some(icc) = icc {
        raw.add_icc_profile(icc);
    }
    raw.create_optimized_png(&oxipng::Options::from_preset(2)).map_err(write)
}

fn encode_jpeg(image: &Image<u8>, icc: Option<&[u8]>, quality: u8) -> Result<Vec<u8>, Error> {
    use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
    let size = |v: usize| {
        u16::try_from(v).map_err(|_| Error::Unsupported("JPEG goes up to 65535 pixels a side"))
    };
    let (w, h) = (size(image.width())?, size(image.height())?);
    let color = if image.channels() == 1 { ColorType::Luma } else { ColorType::Rgb };
    let write = |e: jpeg_encoder::EncodingError| Error::Encode(e.to_string());
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, quality);
    encoder.set_progressive(true);
    encoder.set_optimized_huffman_tables(true);
    encoder.set_sampling_factor(if quality >= 90 {
        SamplingFactor::F_1_1
    } else {
        SamplingFactor::F_2_2
    });
    if let Some(icc) = icc {
        encoder.add_icc_profile(icc).map_err(write)?;
    }
    encoder.encode(image.data(), w, h, color).map_err(write)?;
    Ok(out)
}

/// Lossless when `quality` is `None`.
fn encode_webp(
    image: &Image<u8>,
    icc: Option<&[u8]>,
    quality: Option<u8>,
) -> Result<Vec<u8>, Error> {
    let (w, h) = (image.width(), image.height());
    if w.max(h) > 16383 {
        return Err(Error::Unsupported("WebP goes up to 16383 pixels a side"));
    }
    let mut config =
        webp::WebPConfig::new().map_err(|()| Error::Encode("libwebp did not start".into()))?;
    config.method = 4;
    config.thread_level = 1;
    match quality {
        None => {
            config.lossless = 1;
            config.exact = 1; // also keep the colour of transparent pixels
            config.quality = 75.0; // for lossless files: effort
        }
        Some(q) => {
            config.quality = f32::from(q);
            config.use_sharp_yuv = 1;
        }
    }
    let expanded: Vec<u8>;
    let (data, has_alpha) = match image.channels() {
        3 => (image.data(), false),
        4 => (image.data(), true),
        n => {
            expanded = image
                .data()
                .chunks_exact(n)
                .flat_map(|p| {
                    let (rgb, a) = rgba(p);
                    [rgb[0], rgb[1], rgb[2], a].into_iter().take(n + 2)
                })
                .collect();
            (expanded.as_slice(), n == 2)
        }
    };
    let (w, h) = (w as u32, h as u32);
    let encoder = if has_alpha {
        webp::Encoder::from_rgba(data, w, h)
    } else {
        webp::Encoder::from_rgb(data, w, h)
    };
    let file = encoder.encode_advanced(&config).map_err(|e| Error::Encode(format!("{e:?}")))?;
    match icc {
        None => Ok(file.to_vec()),
        Some(icc) => webp_with_profile(&file, icc, (w, h), has_alpha),
    }
}

/// Rebuilds the RIFF container with a `VP8X` header and an `ICCP` chunk.
fn webp_with_profile(
    file: &[u8],
    icc: &[u8],
    (w, h): (u32, u32),
    has_alpha: bool,
) -> Result<Vec<u8>, Error> {
    let broken = || Error::Encode("unexpected data from libwebp".into());
    let mut out = b"RIFF\0\0\0\0WEBP".to_vec();
    let mut chunk = |name: &[u8], data: &[u8]| {
        out.extend_from_slice(name);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
    };
    let mut header = [0u8; 10];
    header[0] = 0x20 | if has_alpha { 0x10 } else { 0 };
    header[4..7].copy_from_slice(&(w - 1).to_le_bytes()[..3]);
    header[7..].copy_from_slice(&(h - 1).to_le_bytes()[..3]);
    chunk(b"VP8X", &header);
    chunk(b"ICCP", icc);
    let mut rest = file.get(12..).ok_or_else(broken)?;
    while rest.len() >= 8 {
        let len = u32::from_le_bytes(rest[4..8].try_into().expect("4 bytes")) as usize;
        let data = rest.get(8..8 + len).ok_or_else(broken)?;
        if &rest[..4] != b"VP8X" {
            chunk(&rest[..4], data);
        }
        rest = rest.get(8 + len + len % 2..).unwrap_or_default();
    }
    let size = u32::try_from(out.len() - 8).map_err(|_| broken())?;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(out)
}
