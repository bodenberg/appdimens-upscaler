//! Runs the program on real files. The video tests need `ffmpeg` and `ffprobe`; without
//! them they are skipped, unless `REQUIRE_FFMPEG` is set (as in CI).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("adu-{}-{name}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_owned()
    }
    fn files(&self) -> usize {
        fs::read_dir(&self.0).unwrap().count()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn program(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_appdimens-upscaler")).args(args).output().unwrap()
}

fn works(args: &[&str]) -> String {
    let out = program(args);
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?}: {errors}");
    String::from_utf8_lossy(&out.stdout).into_owned() + &errors
}

fn fails(args: &[&str], message: &str) {
    let out = program(args);
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{args:?} must fail");
    assert!(errors.contains(message), "{args:?}: {errors}");
}

fn run(name: &str, args: &[&str]) -> String {
    let out = Command::new(name).args(args).output().unwrap();
    assert!(out.status.success(), "{name} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn no_ffmpeg() -> bool {
    let missing = Command::new("ffmpeg").arg("-version").output().is_err();
    assert!(!missing || std::env::var_os("REQUIRE_FFMPEG").is_none(), "FFmpeg is required");
    missing
}

/// One value per line for every matching stream.
fn ask(file: &str, stream: &str, entry: &str) -> String {
    run(
        "ffprobe",
        &["-v", "error", "-select_streams", stream, "-show_entries", entry, "-of", "csv=p=0", file],
    )
}

fn make(args: &str, file: &str) {
    let mut all = vec!["-v", "error", "-y"];
    all.extend(args.split_whitespace());
    all.push(file);
    run("ffmpeg", &all);
}

fn frame_hashes(file: &str, format: &str) -> String {
    let args =
        ["-v", "error", "-i", file, "-map", "0:v:0", "-pix_fmt", format, "-f", "framemd5", "-"];
    let text = run("ffmpeg", &args);
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.rsplit(',').next().unwrap().trim().to_owned() + "\n")
        .collect()
}

fn write_png(path: &str, w: usize, h: usize) {
    use appdimens_upscaler_codecs::{encode, Format, Pixels, Quality};
    let data = (0..w * h * 3)
        .map(|i| {
            let (x, y) = ((i / 3 % w) as f64, (i / 3 / w) as f64);
            (128.0 + 100.0 * (x / (9.0 + (i % 3) as f64)).sin() * (y / 11.0).cos()) as u8
        })
        .collect();
    let image = appdimens_upscaler::Image::from_vec(data, w, h, 3).unwrap();
    fs::write(path, encode(&Pixels::U8(image), None, Format::Png, Quality::Lossless).unwrap())
        .unwrap();
}

#[test]
fn images() {
    let dir = Folder::new("images");
    let a = dir.path("a.png");
    write_png(&a, 120, 80);
    let size = |args: &[&str]| {
        let out = dir.path("out.png");
        let mut all = vec!["image", &a, &out, "--overwrite"];
        all.extend(args);
        let text = works(&all);
        text.split(" -> ").nth(1).unwrap().split(',').next().unwrap().to_owned()
    };
    assert_eq!(size(&["--scale", "2"]), "240x160");
    assert_eq!(size(&["-W", "60"]), "60x40");
    assert_eq!(size(&["-H", "160"]), "240x160");
    assert_eq!(size(&["-W", "50", "-H", "50"]), "50x33");
    assert_eq!(size(&["-W", "50", "-H", "50", "--fit", "cover"]), "50x50");
    assert_eq!(size(&["-W", "50", "-H", "50", "--fit", "stretch"]), "50x50");

    let (webp, jpg) = (dir.path("b.webp"), dir.path("c.jpg"));
    works(&["image", &a, &webp]);
    assert!(works(&["compare", &a, &webp]).contains("PSNR inf"));
    works(&["image", &a, &jpg]);
    let score = works(&["compare", &a, &jpg]);
    let ssim: f64 = score.rsplit("SSIM ").next().unwrap().trim().parse().unwrap();
    assert!(ssim >= 0.98, "{score}");
    // Encoding a file again at the same size never makes it larger.
    let again = dir.path("d.jpg");
    works(&["image", &jpg, &again, "--quality", "100"]);
    assert_eq!(fs::read(&jpg).unwrap(), fs::read(&again).unwrap());

    let before = dir.files();
    fails(&["image", &a, &jpg], "exists");
    fails(&["image", &a, &dir.path("x.gif")], "must end in");
    fails(&["image", &a, &dir.path("x.jpg"), "--lossless"], "JPEG always loses");
    fails(&["image", &a, &dir.path("x.png"), "--scale", "0"], "--scale");
    fails(&["image", &a, &dir.path("x.png"), "--antiring", "NaN"], "--antiring");
    fails(&["image", &dir.path("none.png"), &dir.path("x.png")], "none.png");
    fails(&["image", &a, &dir.path("no/such/folder.png")], "cannot write");
    assert_eq!(dir.files(), before, "a failure leaves no files");
    // An existing result survives a failed attempt.
    let kept = fs::read(&webp).unwrap();
    fails(&["image", &a, &webp, "--overwrite", "--min-ssim", "2"], "0 to 1");
    assert_eq!(fs::read(&webp).unwrap(), kept);
}

#[test]
fn video_with_sound_subtitles_and_tags() {
    if no_ffmpeg() {
        return;
    }
    let dir = Folder::new("video");
    let (srt, a) = (dir.path("s.srt"), dir.path("a.mkv"));
    fs::write(&srt, "1\n00:00:00,100 --> 00:00:00,900\nHello\n").unwrap();
    make(
        &format!(
            "-f lavfi -i testsrc2=s=128x72:r=30000/1001:d=1 -f lavfi -i sine=d=1 -i {srt} \
             -metadata title=Test -vf format=yuv420p,setparams=range=tv:colorspace=bt709:\
             color_trc=bt709:color_primaries=bt709 -c:v ffv1 -c:a flac -c:s srt"
        ),
        &a,
    );

    // Lossless at the same size: every decoded frame and sound sample is identical.
    let same = dir.path("same.mkv");
    works(&["video", &a, &same, "--lossless"]);
    assert_eq!(frame_hashes(&a, "yuv420p"), frame_hashes(&same, "yuv420p"));
    let sound = |f: &str| {
        run("ffmpeg", &["-v", "error", "-i", f, "-map", "0:a", "-c", "copy", "-f", "md5", "-"])
    };
    assert_eq!(sound(&a), sound(&same));
    let tags = "stream=codec_name,color_range,color_space,color_transfer,color_primaries";
    assert_eq!(ask(&same, "v:0", tags), "ffv1,tv,bt709,bt709,bt709");
    assert_eq!(ask(&same, "s:0", "stream=codec_name"), "subrip");
    assert!(run("ffprobe", &["-v", "error", "-show_format", &same]).contains("title=Test"));

    // The program and the library agree through a whole file.
    let big = dir.path("big.mkv");
    works(&["video", &a, &big, "--scale", "2", "--lossless"]);
    assert_eq!(ask(&big, "v:0", "stream=width,height,r_frame_rate"), "256,144,30000/1001");
    assert_eq!(frame_hashes(&big, "yuv420p").lines().count(), 30);

    let mp4 = dir.path("small.mp4");
    works(&["video", &a, &mp4, "-W", "65", "--codec", "h264", "--audio", "aac"]);
    assert_eq!(ask(&mp4, "v:0", "stream=codec_name,width,height,pix_fmt"), "h264,66,38,yuv420p");
    assert_eq!(ask(&mp4, "a:0", "stream=codec_name"), "aac");
    assert_eq!(ask(&mp4, "s:0", "stream=codec_name"), "mov_text");

    let before = dir.files();
    fails(&["video", &a, &mp4], "exists");
    fails(&["video", &a, &dir.path("x.avi")], "must end in");
    fails(&["video", &a, &dir.path("x.mp4"), "--lossless"], "needs an .mkv");
    fails(&["video", &a, &dir.path("x.mkv"), "--codec", "h264", "--lossless"], "works with");
    fails(&["video", &srt, &dir.path("x.mkv")], "no video");
    fails(&["video", &a, &dir.path("x.mp4"), "--codec", "h264", "--preset", "nope"], "encode");
    fails(&["video", &a, &dir.path("x.mkv"), "--ffmpeg-dir", "/none"], "install FFmpeg");
    assert_eq!(dir.files(), before, "a failure leaves no files");
}

#[test]
fn every_pixel_format_is_kept() {
    if no_ffmpeg() {
        return;
    }
    let dir = Folder::new("formats");
    for (format, range) in [
        ("yuv420p", "tv"),
        ("yuv420p", "pc"),
        ("yuv422p", "tv"),
        ("yuv444p", "pc"),
        ("yuv420p10le", "tv"),
        ("yuv422p10le", "tv"),
        ("yuv444p12le", "tv"),
        ("gray", "pc"),
        ("gray10le", "tv"),
    ] {
        let (a, b) = (dir.path("a.mkv"), dir.path("b.mkv"));
        // The tag comes in a second step, because some versions convert the pixels.
        let untagged = dir.path("untagged.mkv");
        make(
            &format!("-f lavfi -i testsrc2=s=64x48:r=10:d=0.5,format={format} -c:v ffv1"),
            &untagged,
        );
        make(&format!("-i {untagged} -c copy -color_range {range}"), &a);
        works(&["video", &a, &b, "--lossless", "--overwrite"]);
        assert_eq!(ask(&b, "v:0", "stream=pix_fmt,color_range"), format!("{format},{range}"));
        assert_eq!(frame_hashes(&a, format), frame_hashes(&b, format), "{format} {range}");
    }
}

#[test]
fn every_lossless_codec_is_lossless() {
    if no_ffmpeg() {
        return;
    }
    let dir = Folder::new("lossless");
    for range in ["tv", "pc"] {
        let (untagged, a) = (dir.path("untagged.mkv"), dir.path("a.mkv"));
        make("-f lavfi -i testsrc2=s=128x72:r=10:d=0.5,format=yuv420p -c:v ffv1", &untagged);
        make(&format!("-i {untagged} -c copy -color_range {range}"), &a);
        for codec in ["ffv1", "hevc", "vp9"] {
            // The program itself decodes the result and compares it.
            works(&["video", &a, &dir.path("b.mkv"), "--lossless", "--codec", codec, "-o"]);
            assert_eq!(ask(&dir.path("b.mkv"), "v:0", "stream=color_range"), range, "{codec}");
        }
    }
}

#[test]
fn the_chroma_position_is_kept() {
    if no_ffmpeg() {
        return;
    }
    let dir = Folder::new("siting");
    // Before version 7.1 the position is an option, after it is part of the frames.
    let filter = run("ffmpeg", &["-v", "error", "-h", "filter=setparams"]);
    let by_filter = filter.contains("chroma_location");
    for format in ["yuv420p", "yuv420p10le"] {
        for siting in ["left", "center", "topleft"] {
            let (a, b) = (dir.path("a.mkv"), dir.path("b.mkv"));
            let tag = if by_filter {
                format!(",setparams=chroma_location={siting} -c:v ffv1")
            } else {
                format!(" -c:v ffv1 -chroma_sample_location {siting}")
            };
            make(&format!("-f lavfi -i testsrc2=s=64x48:r=10:d=0.3,format={format}{tag}"), &a);
            assert_eq!(ask(&a, "v:0", "stream=chroma_location"), siting);
            works(&["video", &a, &b, "--lossless", "--overwrite", "-s", "2"]);
            assert_eq!(ask(&b, "v:0", "stream=chroma_location"), siting, "{format}");
        }
    }
}

#[test]
fn difficult_videos() {
    if no_ffmpeg() {
        return;
    }
    let dir = Folder::new("difficult");
    // Filmed with the phone upright: stored sideways with a rotation tag.
    let (a, turned) = (dir.path("a.mp4"), dir.path("turned.mp4"));
    make("-f lavfi -i testsrc2=s=128x72:r=10:d=0.5 -c:v libx264 -pix_fmt yuv420p", &a);
    run("ffmpeg", &["-v", "error", "-display_rotation", "90", "-i", &a, "-c", "copy", &turned]);
    let out = dir.path("up.mkv");
    works(&["video", &turned, &out, "-W", "36", "--lossless"]);
    assert_eq!(ask(&out, "v:0", "stream=width,height"), "36,64");

    // The video starts half a second after the sound.
    let late = dir.path("late.mkv");
    make(
        "-itsoffset 0.5 -f lavfi -i testsrc2=s=64x48:r=10:d=1 -f lavfi -i sine=d=2 \
         -c:v ffv1 -c:a flac",
        &late,
    );
    let out = dir.path("late-out.mkv");
    works(&["video", &late, &out, "--lossless"]);
    let starts = |f: &str| -> f64 { ask(f, "v:0", "stream=start_time").parse().unwrap() };
    assert!((starts(&late) - starts(&out)).abs() < 0.02, "{} {}", starts(&late), starts(&out));
    assert_eq!(frame_hashes(&out, "yuv420p").lines().count(), 10);

    // Variable frame rate: the length must stay.
    let vfr = dir.path("vfr.mp4");
    make(
        "-f lavfi -i testsrc2=s=64x48:r=30:d=2 -vf select='lt(n,30)+not(mod(n,3))' \
         -fps_mode vfr -c:v libx264",
        &vfr,
    );
    let out = dir.path("vfr-out.mkv");
    assert!(works(&["video", &vfr, &out, "--lossless"]).contains("variable frame rate"));
    let length = |f: &str| -> f64 {
        let times = ask(f, "v:0", "packet=pts_time");
        times.lines().map(|t| t.trim_end_matches(',').parse().unwrap()).fold(0.0, f64::max)
    };
    assert!((length(&vfr) - length(&out)).abs() < 0.11, "{} {}", length(&vfr), length(&out));

    // Interlaced.
    let tff = dir.path("tff.mkv");
    make(
        "-f lavfi -i testsrc2=s=64x48:r=25:d=0.4 -c:v ffv1 -vf setfield=tff -field_order tt",
        &tff,
    );
    fails(&["video", &tff, &dir.path("x.mkv"), "--lossless"], "--deinterlace");
    works(&["video", &tff, &dir.path("p.mkv"), "--lossless", "--deinterlace"]);

    // Names that look like options or addresses.
    let odd = dir.path(if cfg!(windows) { "-i x.mkv" } else { "-i http:x.mkv" });
    fs::copy(&late, &odd).unwrap();
    works(&[
        "video",
        &odd,
        &dir.path("odd out.mkv"),
        "--lossless",
        "--fit",
        "cover",
        "-W",
        "30",
        "-H",
        "30",
    ]);
    assert_eq!(ask(&dir.path("odd out.mkv"), "v:0", "stream=width,height"), "30,30");
}

#[test]
fn streams() {
    if no_ffmpeg() {
        return;
    }
    let dir = Folder::new("streams");
    let a = dir.path("a.y4m");
    make("-f lavfi -i testsrc2=s=64x48:r=10:d=0.5 -pix_fmt yuv420p", &a);
    let out = Command::new(env!("CARGO_BIN_EXE_appdimens-upscaler"))
        .args(["y4m", "--scale", "1.5"])
        .stdin(fs::File::open(Path::new(&a)).unwrap())
        .output()
        .unwrap();
    assert!(out.status.success());
    let b = dir.path("b.y4m");
    fs::write(&b, out.stdout).unwrap();
    assert_eq!(ask(&b, "v:0", "stream=width,height"), "96,72");
    assert_eq!(frame_hashes(&b, "yuv420p").lines().count(), 5);
}
