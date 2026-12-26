use std::fs;
use std::path::{Path, PathBuf};

use appdimens_upscaler::metrics::{psnr, ssim};
use appdimens_upscaler::{Image, ImageRef, Sample};
use appdimens_upscaler_codecs::{decode, encode, Decoded, Format, Pixels, Quality};
use clap::Args;

use crate::{extension, Pending, ResampleArgs, Result, SizeArgs};

/// Similarity that a JPEG aims for when no quality is given.
const DEFAULT_SSIM: f64 = 0.98;

#[derive(Args)]
pub struct ImageArgs {
    /// PNG, WebP or JPEG file
    input: PathBuf,
    /// Result; the extension picks the format
    output: PathBuf,
    #[command(flatten)]
    size: SizeArgs,
    #[command(flatten)]
    resample: ResampleArgs,
    /// Keep every pixel of the result exactly (default for PNG and WebP)
    #[arg(long, conflicts_with_all = ["quality", "min_ssim"])]
    lossless: bool,
    /// Encoder quality, 1 to 100
    #[arg(short, long, conflicts_with = "min_ssim", value_parser = clap::value_parser!(u8).range(1..=100))]
    quality: Option<u8>,
    /// Smallest file with at least this similarity, 0 to 1 (default for JPEG: 0.98)
    #[arg(long)]
    min_ssim: Option<f64>,
    /// Replace the output if it exists
    #[arg(short, long)]
    overwrite: bool,
    /// Memory limit for the decoded image, in MiB
    #[arg(long, default_value_t = 2048)]
    max_memory: u64,
}

fn load(path: &Path, max_memory: u64) -> Result<(Vec<u8>, Decoded)> {
    let show = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let bytes = fs::read(path).map_err(|e| show(&e))?;
    let decoded = decode(&bytes, max_memory.saturating_mul(1 << 20)).map_err(|e| show(&e))?;
    Ok((bytes, decoded))
}

fn crop(pixels: &Pixels, rect: (usize, usize, usize, usize)) -> Result<Pixels> {
    fn cut<T: Sample>(
        image: &Image<T>,
        (x, y, w, h): (usize, usize, usize, usize),
    ) -> Result<Image<T>> {
        let part = image.as_ref().crop(x, y, w, h).map_err(|e| e.to_string())?;
        let data = (0..h).flat_map(|y| part.row(y)).copied().collect();
        Image::from_vec(data, w, h, image.channels()).map_err(|e| e.to_string())
    }
    Ok(match pixels {
        Pixels::U8(i) => Pixels::U8(cut(i, rect)?),
        Pixels::U16(i) => Pixels::U16(cut(i, rect)?),
    })
}

pub fn run(args: &ImageArgs) -> Result<()> {
    let options = args.resample.options()?;
    let format = Format::from_extension(&extension(&args.output))
        .ok_or("the output must end in .png, .webp, .jpg or .jpeg")?;
    let quality = match (args.quality, args.min_ssim) {
        (Some(q), _) => Quality::Fixed(q),
        (_, Some(s)) => Quality::MinSsim(s),
        _ if format == Format::Jpeg && !args.lossless => Quality::MinSsim(DEFAULT_SSIM),
        _ => Quality::Lossless,
    };
    let pending = Pending::new(&args.output, args.overwrite)?;
    let (bytes, decoded) = load(&args.input, args.max_memory)?;
    let source = decoded.pixels.size();
    let place = args.size.place(source)?;
    let mut pixels = decoded.pixels;
    if place.crop != (0, 0, source.0, source.1) {
        pixels = crop(&pixels, place.crop)?;
    }
    if pixels.size() != place.size {
        pixels = pixels.resize(place.size.0, place.size.1, &options).map_err(|e| e.to_string())?;
    }
    let mut file =
        encode(&pixels, decoded.icc.as_deref(), format, quality).map_err(|e| e.to_string())?;
    let mut note = "";
    if place.size == source && decoded.format == format && file.len() >= bytes.len() {
        // Encoding again would only lose quality or space.
        file = bytes.clone();
        note = " (the original was already the smallest)";
    }
    fs::write(&pending.path, &file)
        .map_err(|e| format!("cannot write {}: {e}", args.output.display()))?;
    pending.finish()?;
    println!(
        "{}x{} -> {}x{}, {} -> {} bytes{note}",
        source.0,
        source.1,
        place.size.0,
        place.size.1,
        bytes.len(),
        file.len(),
    );
    Ok(())
}

pub fn compare(a: &Path, b: &Path) -> Result<()> {
    fn print<T: Sample>(a: ImageRef<'_, T>, b: ImageRef<'_, T>) -> Result<()> {
        let text = |e: appdimens_upscaler::Error| e.to_string();
        println!("PSNR {:.3} dB", psnr(a, b).map_err(text)?);
        println!("SSIM {:.6}", ssim(a, b).map_err(text)?);
        Ok(())
    }
    let (_, a) = load(a, 2048)?;
    let (_, b) = load(b, 2048)?;
    match (&a.pixels, &b.pixels) {
        (Pixels::U16(a), Pixels::U16(b)) => print(a.as_ref(), b.as_ref()),
        (a, b) => print(a.to_u8().as_ref(), b.to_u8().as_ref()),
    }
}
