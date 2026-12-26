//! Resizes and compresses images and videos.

mod image;
mod video;

use std::fs;
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU32, Ordering};

use appdimens_upscaler::video::{FrameResizer, Y4mHeader};
use appdimens_upscaler::{fit, ColorMode, Filter, Fit, Options, Placement};
use clap::{Args, Parser, Subcommand, ValueEnum};

type Result<T> = std::result::Result<T, String>;

/// Resizes and compresses images and videos with the least possible loss.
#[derive(Parser)]
#[command(name = "appdimens-upscaler", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Resize or compress a PNG, WebP or JPEG image
    Image(image::ImageArgs),
    /// Resize or compress a video, with the FFmpeg installed on this computer
    Video(video::VideoArgs),
    /// Resize a YUV4MPEG2 stream from standard input to standard output
    Y4m {
        #[command(flatten)]
        size: SizeArgs,
        #[command(flatten)]
        resample: ResampleArgs,
    },
    /// Measure how close two images of the same size are
    Compare {
        /// The reference
        a: PathBuf,
        /// The image to judge
        b: PathBuf,
    },
}

/// Without any of these, the size stays the same.
#[derive(Args)]
struct SizeArgs {
    /// Multiply both sides, such as 2 or 0.5
    #[arg(short, long, conflicts_with_all = ["width", "height"])]
    scale: Option<f64>,
    /// Width of the result; alone, the height follows
    #[arg(short = 'W', long)]
    width: Option<usize>,
    /// Height of the result; alone, the width follows
    #[arg(short = 'H', long)]
    height: Option<usize>,
    /// What to do when both sides are given and the shape differs
    #[arg(long, value_enum, default_value_t = FitArg::Contain)]
    fit: FitArg,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum FitArg {
    /// Keep the shape, inside the box
    Contain,
    /// Fill the box and cut the rest
    Cover,
    /// Fill the box and change the shape
    Stretch,
}

impl SizeArgs {
    fn place(&self, source: (usize, usize)) -> Result<Placement> {
        let (w, h) = source;
        let target = match (self.scale, self.width, self.height) {
            (Some(s), ..) => {
                if !(s > 0.0 && s <= 1000.0) {
                    return Err("--scale must be above 0 and up to 1000".into());
                }
                let side = |v: usize| ((v as f64 * s).round() as usize).max(1);
                return Ok(Placement { crop: (0, 0, w, h), size: (side(w), side(h)) });
            }
            (None, Some(w), Some(h)) => (w, h),
            // The box is open on the other side.
            (None, Some(w), None) => (w, usize::MAX),
            (None, None, Some(h)) => (usize::MAX, h),
            (None, None, None) => source,
        };
        let mode = match self.fit {
            _ if self.width.is_none() || self.height.is_none() => Fit::Contain,
            FitArg::Contain => Fit::Contain,
            FitArg::Cover => Fit::Cover,
            FitArg::Stretch => Fit::Stretch,
        };
        fit(source, target, mode).map_err(|e| e.to_string())
    }
}

#[derive(Args)]
struct ResampleArgs {
    /// Interpolation kernel
    #[arg(long, value_enum, default_value_t = FilterArg::Auto)]
    filter: FilterArg,
    /// Rounds of back-projection when enlarging, 0 to 16
    #[arg(long, default_value_t = Options::default().refine, value_parser = clap::value_parser!(u8).range(0..=16))]
    refine: u8,
    /// Halo control when enlarging, 0 to 1
    #[arg(long, default_value_t = Options::default().antiring)]
    antiring: f32,
    /// Threads, 0 for all
    #[arg(long, default_value_t = 0)]
    threads: usize,
}

#[derive(Clone, Copy, ValueEnum)]
enum FilterArg {
    Auto,
    Nearest,
    Box,
    Bilinear,
    CatmullRom,
    Mitchell,
    Lanczos2,
    Lanczos3,
}

impl ResampleArgs {
    fn options(&self) -> Result<Options> {
        if !(0.0..=1.0).contains(&self.antiring) {
            return Err("--antiring goes from 0 to 1".into());
        }
        let mut o = Options::default();
        o.filter = match self.filter {
            FilterArg::Auto => Filter::Auto,
            FilterArg::Nearest => Filter::Nearest,
            FilterArg::Box => Filter::Box,
            FilterArg::Bilinear => Filter::Bilinear,
            FilterArg::CatmullRom => Filter::CatmullRom,
            FilterArg::Mitchell => Filter::Mitchell,
            FilterArg::Lanczos2 => Filter::Lanczos2,
            FilterArg::Lanczos3 => Filter::Lanczos3,
        };
        o.color = ColorMode::Auto;
        o.refine = self.refine;
        o.antiring = self.antiring;
        o.threads = self.threads;
        Ok(o)
    }
}

/// A file next to the final one. It takes the final name only when it is complete, so an
/// error never leaves half a file or destroys an earlier one.
struct Pending {
    path: PathBuf,
    target: PathBuf,
}

impl Pending {
    fn new(target: &Path, overwrite: bool) -> Result<Pending> {
        if target.exists() && !overwrite {
            return Err(format!("{} exists; add --overwrite to replace it", target.display()));
        }
        let name = target.file_name().ok_or("the output needs a file name")?.to_string_lossy();
        // The extension stays last because FFmpeg reads the container from it.
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let (id, count) = (std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let path = target.with_file_name(format!(".{id}-{count}.partial-{name}"));
        Ok(Pending { path, target: target.to_owned() })
    }

    fn finish(self) -> Result<()> {
        fs::rename(&self.path, &self.target)
            .map_err(|e| format!("cannot write {}: {e}", self.target.display()))
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        // After `finish` there is nothing left to remove.
        let _ = fs::remove_file(&self.path);
    }
}

fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn y4m(size: &SizeArgs, resample: &ResampleArgs) -> Result<()> {
    let text = |e: io::Error| e.to_string();
    if size.fit == FitArg::Cover {
        return Err("--fit cover does not work on streams".into());
    }
    let options = resample.options()?;
    let mut input = BufReader::with_capacity(1 << 20, io::stdin().lock());
    let mut output = BufWriter::with_capacity(1 << 20, io::stdout().lock());
    let source = Y4mHeader::read(&mut input).map_err(text)?;
    let size = size.place((source.format.width, source.format.height))?.size;
    let show = |e: appdimens_upscaler::Error| e.to_string();
    let siting = source.siting.unwrap_or_default();
    let mut resizer = FrameResizer::new(source.format, size, siting, &options).map_err(show)?;
    let target = Y4mHeader { format: resizer.output_format(), ..source.clone() };
    let mut to = vec![0; target.format.frame_len().map_err(show)?];
    let mut from = Vec::new();
    target.write(&mut output).map_err(text)?;
    while source.read_frame(&mut input, &mut from).map_err(text)? {
        resizer.resize(&from, &mut to).map_err(show)?;
        target.write_frame(&mut output, &to).map_err(text)?;
    }
    output.flush().map_err(text)
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Image(args) => image::run(&args),
        Command::Video(args) => video::run(&args),
        Command::Y4m { size, resample } => y4m(&size, &resample),
        Command::Compare { a, b } => image::compare(&a, &b),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
