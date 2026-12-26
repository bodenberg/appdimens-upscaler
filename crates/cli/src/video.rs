//! Video through the FFmpeg programs installed on the computer.
//!
//! FFmpeg decodes to a pipe, the core resizes, and a second FFmpeg encodes and copies the
//! sound. Nothing of FFmpeg is linked or shipped, so its licence and the licences of its
//! encoders stay with that installation.

use std::hash::{DefaultHasher, Hasher};
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::sync_channel;

use appdimens_upscaler::video::{FrameResizer, Siting, Y4mHeader};
use clap::{Args, ValueEnum};
use serde_json::Value;

use crate::{extension, Pending, ResampleArgs, Result, SizeArgs};

#[derive(Args)]
pub struct VideoArgs {
    /// Any video that FFmpeg reads
    input: PathBuf,
    /// Result: .mkv, .mp4, .mov or .webm
    output: PathBuf,
    #[command(flatten)]
    size: SizeArgs,
    #[command(flatten)]
    resample: ResampleArgs,
    /// Video codec [default: av1, or ffv1 with --lossless]
    #[arg(short, long, value_enum)]
    codec: Option<Codec>,
    /// Constant quality of the encoder; lower is better and larger
    #[arg(long, conflicts_with = "lossless")]
    crf: Option<u8>,
    /// Speed preset of the encoder, in its own words
    #[arg(long)]
    preset: Option<String>,
    /// Keep every pixel of the result exactly (ffv1, hevc or vp9)
    #[arg(long)]
    lossless: bool,
    /// What to do with the sound
    #[arg(long, value_enum, default_value_t = Audio::Copy)]
    audio: Audio,
    /// Turn interlaced video into progressive video first
    #[arg(long)]
    deinterlace: bool,
    /// Replace the output if it exists
    #[arg(short, long)]
    overwrite: bool,
    /// Folder with the ffmpeg and ffprobe programs, if they are not in the PATH
    #[arg(long, env = "APPDIMENS_FFMPEG_DIR")]
    ffmpeg_dir: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Codec {
    Av1,
    Hevc,
    H264,
    Vp9,
    Ffv1,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Audio {
    /// Keep the tracks as they are
    Copy,
    /// Encode to AAC
    Aac,
    /// Encode to Opus
    Opus,
    /// Remove
    None,
}

struct Tools {
    dir: Option<PathBuf>,
}

impl Tools {
    fn command(&self, name: &str) -> Command {
        Command::new(self.dir.as_ref().map_or_else(|| PathBuf::from(name), |d| d.join(name)))
    }

    fn output(&self, name: &str, args: &[&str], file: Option<&Path>) -> Result<String> {
        let mut command = self.command(name);
        command.args(args);
        if let Some(file) = file {
            command.arg(file_argument(file));
        }
        let out = command.stdin(Stdio::null()).output().map_err(|e| start_error(name, &e))?;
        if !out.status.success() {
            let text = String::from_utf8_lossy(&out.stderr);
            return Err(format!("{name}: {}", text.trim()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

fn start_error(name: &str, e: &std::io::Error) -> String {
    format!("cannot start {name} ({e}); install FFmpeg or use --ffmpeg-dir")
}

/// With `file:` a name can neither look like an option nor like a network address.
fn file_argument(path: &Path) -> std::ffi::OsString {
    let mut arg = std::ffi::OsString::from("file:");
    arg.push(path);
    arg
}

/// What `ffprobe` says about the file.
struct Source {
    width: usize,
    height: usize,
    /// Pixel format of the pipe.
    pipe_format: String,
    full_range: bool,
    rgb: bool,
    /// `None` when the file does not say.
    siting: Option<Siting>,
    rate: String,
    /// Seconds between the start of the file and the first video frame.
    delay: f64,
    interlaced: bool,
    colour: Vec<(&'static str, String)>,
    subtitles: Vec<String>,
    audio: Vec<String>,
    notes: Vec<String>,
}

impl Source {
    fn range(&self) -> &'static str {
        if self.full_range {
            "full"
        } else {
            "limited"
        }
    }
}

fn ratio(text: &str) -> Option<f64> {
    let (a, b) = text.split_once('/')?;
    let value = a.parse::<f64>().ok()? / b.parse::<f64>().ok()?;
    (value.is_finite() && value > 0.0).then_some(value)
}

fn probe(tools: &Tools, input: &Path) -> Result<Source> {
    let args = ["-v", "error", "-of", "json", "-show_format", "-show_streams"];
    let json: Value = serde_json::from_str(&tools.output("ffprobe", &args, Some(input))?)
        .map_err(|e| format!("ffprobe: {e}"))?;
    let streams = json["streams"].as_array().map(Vec::as_slice).unwrap_or_default();
    let text = |v: &Value, key: &str| v[key].as_str().unwrap_or_default().to_owned();
    let of_type = |kind: &'static str| streams.iter().filter(move |s| s["codec_type"] == kind);
    let video = of_type("video")
        .find(|s| s["disposition"]["attached_pic"] != 1)
        .ok_or("the file has no video")?;
    let mut notes = Vec::new();

    let format = text(video, "pix_fmt");
    let rgb = ["rgb", "bgr", "gbr", "argb", "abgr", "0rgb", "0bgr", "pal8", "x2"]
        .iter()
        .any(|p| format.starts_with(p));
    if format.starts_with("yuva") || format.starts_with("ya") || format.starts_with("gbrap") {
        notes.push("the transparency of the video is not kept".to_owned());
    }
    let chroma = if format.starts_with("gray") || format.starts_with("ya") {
        "gray"
    } else if rgb || format.contains("444") || format.contains("440") || format.starts_with("nv24")
    {
        "yuv444p"
    } else if ["422", "411", "yuyv", "uyvy", "p210", "p212", "y210"]
        .iter()
        .any(|p| format.contains(p))
    {
        "yuv422p"
    } else {
        "yuv420p"
    };
    let bits = |v: &Value| v["bits_per_raw_sample"].as_str().and_then(|b| b.parse::<u32>().ok());
    let depth = if format.starts_with("yuv41") {
        8 // yuv410p and yuv411p: the digits are not a depth
    } else if format.contains("12") && !format.ends_with("nv12") {
        12
    } else if ["10", "p010"].iter().any(|d| format.contains(d)) {
        10
    } else if format.contains("16") || format.contains("14") || format.contains("48") {
        notes.push("the video is processed with 12 bits".to_owned());
        12
    } else {
        bits(video).filter(|b| [10, 12].contains(b)).unwrap_or(8)
    };
    let pipe_format = if depth == 8 { chroma.to_owned() } else { format!("{chroma}{depth}le") };

    let side_data = video["side_data_list"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut turned = false;
    for data in side_data {
        if let Some(angle) = data["rotation"].as_f64() {
            turned = (angle / 90.0).round().rem_euclid(2.0) == 1.0;
        }
        if data["dv_profile"] == 5 {
            return Err("Dolby Vision profile 5 has no standard colours to work on".into());
        }
    }
    let transfer = text(video, "color_transfer");
    if transfer == "smpte2084" {
        notes.push("HDR levels are kept, but not the mastering data of HDR10".to_owned());
    }

    let (nominal, average) = (text(video, "r_frame_rate"), text(video, "avg_frame_rate"));
    let rate = match (ratio(&nominal), ratio(&average)) {
        (Some(n), Some(a)) if (n / a - 1.0).abs() > 0.01 => {
            let rate = if n <= 120.0 { nominal } else { average };
            notes.push(format!("the variable frame rate becomes a constant {rate}"));
            rate
        }
        (Some(_), _) => nominal,
        (None, Some(_)) => average,
        (None, None) => return Err("the video has no frame rate".into()),
    };
    let start = |v: &Value| v["start_time"].as_str().and_then(|t| t.parse::<f64>().ok());
    let size = |key: &str| {
        video[key].as_u64().filter(|v| *v > 0).map(|v| v as usize).ok_or("the video has no size")
    };
    let (mut width, mut height) = (size("width")?, size("height")?);
    if turned {
        (width, height) = (height, width);
    }
    let colour = [
        ("color_primaries", "color_primaries"),
        ("color_trc", "color_transfer"),
        ("colorspace", "color_space"),
    ]
    .into_iter()
    .map(|(option, key)| (option, text(video, key)))
    .filter(|(_, v)| !v.is_empty() && v != "unknown" && v != "reserved")
    .filter(|(option, _)| !(rgb && *option == "colorspace"))
    .collect();
    let codecs = |kind| of_type(kind).map(|s| text(s, "codec_name")).collect();
    Ok(Source {
        width,
        height,
        pipe_format,
        full_range: video["color_range"] == "pc" || format.starts_with("yuvj"),
        rgb,
        siting: match text(video, "chroma_location").as_str() {
            "left" => Some(Siting::Left),
            "center" => Some(Siting::Center),
            "topleft" => Some(Siting::TopLeft),
            _ => None,
        },
        rate,
        delay: match (start(video), start(&json["format"])) {
            (Some(v), Some(f)) => (v - f).max(0.0),
            _ => 0.0,
        },
        interlaced: matches!(text(video, "field_order").as_str(), "tt" | "bb" | "tb" | "bt"),
        colour,
        subtitles: codecs("subtitle"),
        audio: codecs("audio"),
        notes,
    })
}

/// Name and arguments of the first encoder for `codec` that this FFmpeg has.
fn encoder(
    tools: &Tools,
    codec: Codec,
    args: &VideoArgs,
    pipe_format: &str,
) -> Result<Vec<String>> {
    let list = tools.output("ffmpeg", &["-hide_banner", "-v", "error", "-encoders"], None)?;
    let has = |name: &str| list.lines().any(|l| l.split_whitespace().nth(1) == Some(name));
    let names: &[&str] = match codec {
        // SVT-AV1 only does 4:2:0 with 8 or 10 bits.
        Codec::Av1 if matches!(pipe_format, "yuv420p" | "yuv420p10le") => {
            &["libsvtav1", "libaom-av1"]
        }
        Codec::Av1 => &["libaom-av1"],
        Codec::Hevc => &["libx265"],
        Codec::H264 => &["libx264"],
        Codec::Vp9 => &["libvpx-vp9"],
        Codec::Ffv1 => &["ffv1"],
    };
    let name = names.iter().copied().find(|n| has(n)).ok_or_else(|| {
        format!("this FFmpeg has no encoder for it ({}); choose another --codec", names.join(", "))
    })?;
    let crf = |default: u8| args.crf.unwrap_or(default).to_string();
    let preset = |default: &str| args.preset.clone().unwrap_or_else(|| default.to_owned());
    let mut out: Vec<String> = vec!["-c:v".into(), name.into()];
    let mut add = |items: &[&str]| out.extend(items.iter().map(|s| (*s).to_owned()));
    match name {
        "libsvtav1" => add(&["-crf", &crf(28), "-preset", &preset("6")]),
        "libaom-av1" => {
            add(&["-crf", &crf(28), "-b:v", "0", "-cpu-used", &preset("5"), "-row-mt", "1"]);
        }
        "libx265" => {
            add(&["-preset", &preset("medium"), "-tag:v", "hvc1"]);
            if args.lossless {
                add(&["-x265-params", "log-level=error:lossless=1"]);
            } else {
                add(&["-crf", &crf(20), "-x265-params", "log-level=error"]);
            }
        }
        "libx264" => add(&["-preset", &preset("medium"), "-crf", &crf(18)]),
        "libvpx-vp9" => {
            add(&["-b:v", "0", "-row-mt", "1", "-cpu-used", &preset("2")]);
            if args.lossless {
                add(&["-lossless", "1"]);
            } else {
                add(&["-crf", &crf(28)]);
            }
        }
        _ => add(&["-level", "3", "-coder", "1", "-context", "1", "-g", "1", "-slicecrc", "1"]),
    }
    Ok(out)
}

/// Arguments for sound, subtitles and attachments.
fn other_streams(args: &VideoArgs, container: &str, source: &mut Source) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |items: &[&str]| out.extend(items.iter().map(|s| (*s).to_owned()));
    if args.audio != Audio::None {
        add(&["-map", "1:a?"]);
        let fits = source.audio.iter().all(|a| a == "opus" || a == "vorbis");
        match args.audio {
            Audio::Aac => add(&["-c:a", "aac", "-b:a", "192k"]),
            Audio::Copy if container != "webm" || fits => add(&["-c:a", "copy"]),
            _ => {
                if args.audio == Audio::Copy {
                    source.notes.push("WebM only takes Opus, so the sound is encoded".into());
                }
                add(&["-c:a", "libopus", "-b:a", "160k"]);
            }
        }
    }
    let text = ["subrip", "ass", "ssa", "webvtt", "mov_text", "text"];
    for (i, codec) in source.subtitles.iter().enumerate() {
        let is_text = text.contains(&codec.as_str());
        let to = match container {
            "mkv" if codec == "mov_text" => "subrip",
            "mkv" => "copy",
            "webm" if is_text => "webvtt",
            "mp4" | "mov" | "m4v" if is_text => "mov_text",
            _ => {
                source.notes.push(format!("a {codec} subtitle does not fit in .{container}"));
                continue;
            }
        };
        let index = out.iter().filter(|a| a.starts_with("-c:s:")).count();
        let map = format!("1:s:{i}");
        out.extend(["-map".into(), map, format!("-c:s:{index}"), to.into()]);
    }
    if container == "mkv" {
        out.extend(["-map", "1:t?", "-c:t", "copy"].map(String::from));
    }
    out
}

/// Stops FFmpeg when something else fails.
struct Running(Child);

impl Running {
    fn wait(mut self, what: &str) -> Result<()> {
        let status = self.0.wait().map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("FFmpeg could not {what} the video ({status})"))
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // Does nothing to a program that already ended.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts an FFmpeg that decodes one video stream, through `filters`, to a pipe.
fn start_decoder(
    tools: &Tools,
    file: &Path,
    stream: &str,
    filters: &[String],
) -> Result<(Running, BufReader<ChildStdout>)> {
    let mut decode = tools.command("ffmpeg");
    decode
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(file_argument(file))
        .args(["-map", stream, "-vf", &filters.join(","), "-fps_mode", "passthrough"])
        .args(["-strict", "-1", "-f", "yuv4mpegpipe", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    let mut decoder = Running(decode.spawn().map_err(|e| start_error("ffmpeg", &e))?);
    let pipe = decoder.0.stdout.take().ok_or("no pipe from FFmpeg")?;
    Ok((decoder, BufReader::with_capacity(1 << 20, pipe)))
}

/// Decodes a lossless result and checks that it holds exactly the frames that were sent.
/// Encoders and versions of FFmpeg differ, so the promise is checked and not assumed.
fn verify(
    tools: &Tools,
    file: &Path,
    source: &Source,
    (frames, hash): (u64, u64),
    frame_len: usize,
) -> Result<()> {
    let different = || Err("this FFmpeg changed the pixels, so the result is not lossless".into());
    let written = probe(tools, file)?;
    if (written.full_range, &written.pipe_format) != (source.full_range, &source.pipe_format) {
        return different();
    }
    let range = source.range();
    let filters = [
        format!("scale=in_range={range}:out_range={range}"),
        format!("format={}", source.pipe_format),
    ];
    let (decoder, mut input) = start_decoder(tools, file, "0:V:0", &filters)?;
    let header = Y4mHeader::read(&mut input).map_err(|e| format!("FFmpeg decoder: {e}"))?;
    if header.format.frame_len() != Ok(frame_len) {
        return different();
    }
    let (mut seen, mut seen_hash) = (0, DefaultHasher::new());
    let mut frame = Vec::new();
    while header.read_frame(&mut input, &mut frame).map_err(|e| format!("FFmpeg decoder: {e}"))? {
        seen_hash.write(&frame);
        seen += 1;
    }
    decoder.wait("verify")?;
    if (seen, seen_hash.finish()) == (frames, hash) {
        Ok(())
    } else {
        different()
    }
}

pub fn run(args: &VideoArgs) -> Result<()> {
    let options = args.resample.options()?;
    let container = extension(&args.output);
    if !["mkv", "mp4", "m4v", "mov", "webm"].contains(&container.as_str()) {
        return Err("the output must end in .mkv, .mp4, .mov or .webm".into());
    }
    let codec = args.codec.unwrap_or(if args.lossless { Codec::Ffv1 } else { Codec::Av1 });
    if args.lossless && !matches!(codec, Codec::Ffv1 | Codec::Hevc | Codec::Vp9) {
        return Err("--lossless works with ffv1, hevc and vp9".into());
    }
    if codec == Codec::Ffv1 && container != "mkv" {
        return Err("ffv1 needs an .mkv output".into());
    }
    if container == "webm" && !matches!(codec, Codec::Av1 | Codec::Vp9) {
        return Err(".webm takes av1 or vp9".into());
    }
    let tools = Tools { dir: args.ffmpeg_dir.clone() };
    let pending = Pending::new(&args.output, args.overwrite)?;
    let mut source = probe(&tools, &args.input)?;
    if source.interlaced && !args.deinterlace {
        return Err("the video is interlaced; add --deinterlace".into());
    }

    let place = args.size.place((source.width, source.height))?;
    let (halves_w, halves_h) =
        (source.pipe_format.starts_with("yuv42"), source.pipe_format.starts_with("yuv420p"));
    // Subsampled chroma needs even sizes and even positions.
    let even = |v: usize, on: bool| if on { (v.div_ceil(2) * 2).max(2) } else { v };
    let size = (even(place.size.0, halves_w), even(place.size.1, halves_h));

    let range = source.range();
    let mut filters = Vec::new();
    if args.deinterlace {
        filters.push("bwdif=mode=send_frame".to_owned());
    }
    filters.push(format!("fps={}", source.rate));
    if source.rgb {
        source.notes.push("RGB video becomes YUV 4:4:4 with the BT.709 matrix".into());
        filters.push(format!("scale=out_color_matrix=bt709:out_range={range}"));
        source.colour.push(("colorspace", "bt709".into()));
    } else {
        filters.push(format!("scale=in_range={range}:out_range={range}"));
    }
    filters.push(format!("format={}", source.pipe_format));
    if place.crop != (0, 0, source.width, source.height) {
        let (x, y, w, h) = place.crop;
        let down = |v: usize, on: bool| if on { v / 2 * 2 } else { v };
        let (w, h) = (down(w, halves_w).max(1), down(h, halves_h).max(1));
        filters.push(format!("crop={w}:{h}:{}:{}", down(x, halves_w), down(y, halves_h)));
    }
    let codec_args = encoder(&tools, codec, args, &source.pipe_format)?;
    // Newer versions of FFmpeg think that FFV1 has no full range and would convert the
    // pixels. So it gets no hint here, and the finished file gets the right tag.
    let tag_later = codec == Codec::Ffv1 && source.full_range;
    let mut tags = vec![format!("range={}", if tag_later { "limited" } else { range })];
    tags.extend(source.colour.iter().map(|(option, v)| format!("{option}={v}")));
    let siting = source.siting.unwrap_or_default();
    let siting_tag = source.siting.map(|s| match s {
        Siting::Left => "left",
        Siting::Center => "center",
        Siting::TopLeft => "topleft",
    });
    if let Some(name) = siting_tag {
        // FFmpeg 7.1 and later take it from the filter, earlier ones from the option.
        let help = tools.output("ffmpeg", &["-v", "error", "-h", "filter=setparams"], None)?;
        if help.contains("chroma_location") {
            tags.push(format!("chroma_location={name}"));
        }
    }
    let siting_option = siting_tag.map(|name| ["-chroma_sample_location", name]);
    let others = other_streams(args, &container, &mut source);
    let mut encode = tools.command("ffmpeg");
    encode
        .args(["-v", "error", "-n", "-itsoffset", &format!("{:.6}", source.delay)])
        .args(["-f", "yuv4mpegpipe", "-i", "pipe:0", "-i"])
        .arg(file_argument(&args.input))
        .args(["-map", "0:v:0"])
        .args(&others)
        .args(["-map_metadata", "1", "-map_chapters", "1"])
        .args(["-vf", &format!("setparams={}", tags.join(":"))])
        .args(&codec_args)
        .args(["-pix_fmt", &source.pipe_format])
        .args(siting_option.iter().flatten())
        .args(if matches!(container.as_str(), "mp4" | "mov" | "m4v") {
            &["-movflags", "+faststart"][..]
        } else {
            &[]
        })
        .arg(file_argument(&pending.path))
        .env("SVT_LOG", "1") // only errors
        .stdin(Stdio::piped())
        .stdout(Stdio::null());
    for note in &source.notes {
        eprintln!("note: {note}");
    }

    let (decoder, mut input) = start_decoder(&tools, &args.input, "0:V:0", &filters)?;
    let from = Y4mHeader::read(&mut input).map_err(|e| format!("FFmpeg decoder: {e}"))?;
    let mut to = from.clone();
    let mut resizer =
        FrameResizer::new(from.format, size, siting, &options).map_err(|e| e.to_string())?;
    to.format = resizer.output_format();
    to.siting = Some(siting);
    to.full_range = source.full_range;
    let frame_len = to.format.frame_len().map_err(|e| e.to_string())?;
    let mut encoder = Running(encode.spawn().map_err(|e| start_error("ffmpeg", &e))?);
    let mut output =
        BufWriter::with_capacity(1 << 20, encoder.0.stdin.take().ok_or("no pipe to FFmpeg")?);

    // Reading, resizing and writing overlap. The short queues bound the memory.
    let mut frames = 0u64;
    let mut hash = DefaultHasher::new();
    let piped = std::thread::scope(|scope| -> Result<()> {
        let (read_tx, read_rx) = sync_channel::<Vec<u8>>(2);
        let (used_tx, used_rx) = sync_channel::<Vec<u8>>(4);
        let (write_tx, write_rx) = sync_channel::<Vec<u8>>(2);
        let (free_tx, free_rx) = sync_channel::<Vec<u8>>(4);
        let from = &from;
        let to = &to;
        let reader = scope.spawn(move || -> Result<()> {
            loop {
                let mut frame = used_rx.try_recv().unwrap_or_default();
                match from.read_frame(&mut input, &mut frame) {
                    Ok(true) if read_tx.send(frame).is_ok() => {}
                    Ok(_) => return Ok(()),
                    Err(e) => return Err(format!("FFmpeg decoder: {e}")),
                }
            }
        });
        let writer = scope.spawn(move || -> std::io::Result<()> {
            to.write(&mut output)?;
            for frame in write_rx {
                to.write_frame(&mut output, &frame)?;
                let _ = free_tx.try_send(frame);
            }
            output.flush()
        });
        let mut result = Ok(());
        for frame in read_rx {
            let mut out = free_rx.try_recv().unwrap_or_else(|_| vec![0; frame_len]);
            if let Err(e) = resizer.resize(&frame, &mut out) {
                result = Err(e.to_string());
                break;
            }
            let _ = used_tx.try_send(frame);
            if args.lossless {
                hash.write(&out);
            }
            if write_tx.send(out).is_err() {
                break; // the encoder stopped; its own error follows
            }
            frames += 1;
        }
        drop(write_tx);
        let read = reader.join().map_err(|_| "the reader stopped")?;
        let written = writer.join().map_err(|_| "the writer stopped")?;
        result?;
        // When the encoder fails, the reader sees a closed queue, which is not an error.
        written.map_err(|e| format!("the FFmpeg encoder stopped: {e}"))?;
        read
    });
    piped?;
    decoder.wait("decode")?;
    encoder.wait("encode")?;
    if frames == 0 {
        return Err("the video has no frames".into());
    }
    let pending = if tag_later {
        let tagged = Pending::new(&args.output, args.overwrite)?;
        let mut copy = tools.command("ffmpeg");
        copy.args(["-v", "error", "-nostdin", "-i"])
            .arg(file_argument(&pending.path))
            .args(["-map", "0", "-c", "copy", "-color_range:v", "pc"])
            .arg(file_argument(&tagged.path))
            .stdin(Stdio::null());
        Running(copy.spawn().map_err(|e| start_error("ffmpeg", &e))?).wait("tag")?;
        tagged
    } else {
        pending
    };
    if args.lossless {
        verify(&tools, &pending.path, &source, (frames, hash.finish()), frame_len)?;
    }
    let bytes = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let sizes = (bytes(&args.input), bytes(&pending.path));
    pending.finish()?;
    println!(
        "{}x{} -> {}x{}, {frames} frames, {} -> {} bytes",
        source.width, source.height, size.0, size.1, sizes.0, sizes.1
    );
    Ok(())
}
