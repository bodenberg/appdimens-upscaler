//! Round trips through real files.

use appdimens_upscaler::metrics::ssim;
use appdimens_upscaler::Image;
use appdimens_upscaler_codecs::{decode, encode, Error, Format, Pixels, Quality};

const LIMIT: u64 = 1 << 30;

fn picture(w: usize, h: usize, channels: usize) -> Image<u8> {
    let mut data = Vec::new();
    for y in 0..h {
        for x in 0..w {
            for c in 0..channels {
                let wave = ((x * (c + 2)) as f64 / 17.0).sin() * (y as f64 / 23.0).cos();
                let grain = ((x * 7919 + y * 104_729 + c) % 13) as f64;
                data.push((120.0 + wave * 90.0 + grain) as u8);
            }
        }
    }
    Image::from_vec(data, w, h, channels).unwrap()
}

#[test]
fn lossless_files_keep_every_sample() {
    for channels in 1..=4 {
        let mut image = picture(67, 45, channels);
        if channels == 4 {
            image.data_mut()[3] = 0; // a transparent pixel keeps its colour too
        }
        let png = encode(&Pixels::U8(image.clone()), None, Format::Png, Quality::Lossless).unwrap();
        let back = decode(&png, LIMIT).unwrap();
        assert_eq!(back.pixels, Pixels::U8(image.clone()), "PNG, {channels} channels");
        assert_eq!(back.format, Format::Png);

        let webp =
            encode(&Pixels::U8(image.clone()), None, Format::WebP, Quality::Lossless).unwrap();
        let back = decode(&webp, LIMIT).unwrap().pixels.to_u8();
        let n = back.channels();
        for (p, q) in image.data().chunks_exact(channels).zip(back.data().chunks_exact(n)) {
            match channels {
                1 => assert_eq!([p[0]; 3], q[..3]),
                2 => assert_eq!([p[0], p[0], p[0], p[1]], q[..4]),
                _ => assert_eq!(p, q),
            }
        }
    }
    let data: Vec<u16> = (0..60 * 40 * 3).map(|i| (i * 7919 % 65536) as u16).collect();
    let deep = Pixels::U16(Image::from_vec(data, 60, 40, 3).unwrap());
    let png = encode(&deep, None, Format::Png, Quality::Lossless).unwrap();
    assert_eq!(decode(&png, LIMIT).unwrap().pixels, deep);
}

#[test]
fn lossy_files_reach_the_similarity_asked_for() {
    for channels in 1..=4 {
        let mut image = picture(160, 120, channels);
        if channels % 2 == 0 {
            image.data_mut().chunks_exact_mut(channels).for_each(|p| p[channels - 1] = 255);
        }
        let pixels = Pixels::U8(image.clone());
        for format in [Format::WebP, Format::Jpeg] {
            let mut last = 0;
            for target in [0.90, 0.95] {
                let file = encode(&pixels, None, format, Quality::MinSsim(target)).unwrap();
                assert!(file.len() > last, "{format:?} {channels} {target}");
                last = file.len();
                if channels == 3 {
                    let back = decode(&file, LIMIT).unwrap().pixels.to_u8();
                    let score = ssim(image.as_ref(), back.as_ref()).unwrap();
                    assert!((target..target + 0.05).contains(&score), "{format:?} {score}");
                }
            }
        }
    }
    let pixels = Pixels::U8(picture(64, 64, 3));
    let result = encode(&pixels, None, Format::Jpeg, Quality::MinSsim(1.0));
    assert!(matches!(result, Err(Error::QualityNotReached(s)) if s > 0.9));
}

#[test]
fn colour_profiles_survive() {
    // The decoders check that a profile looks like one, so build a plausible header.
    let mut icc = vec![0u8; 131];
    icc[..4].copy_from_slice(&131u32.to_be_bytes());
    icc[8] = 4;
    icc[12..24].copy_from_slice(b"mntrRGB XYZ ");
    icc[36..40].copy_from_slice(b"acsp");
    for channels in [3, 4] {
        let pixels = Pixels::U8(picture(33, 21, channels));
        for (format, quality) in [
            (Format::Png, Quality::Lossless),
            (Format::WebP, Quality::Lossless),
            (Format::WebP, Quality::Fixed(80)),
            (Format::Jpeg, Quality::Fixed(80)),
        ] {
            let file = encode(&pixels, Some(&icc), format, quality).unwrap();
            let back = decode(&file, LIMIT).unwrap();
            assert_eq!(back.icc.as_deref(), Some(icc.as_slice()), "{format:?} {quality:?}");
            assert_eq!(back.pixels.size(), (33, 21));
            if quality == Quality::Lossless {
                assert_eq!(back.pixels, pixels);
            }
        }
    }
}

#[test]
fn transparent_becomes_white_in_jpeg() {
    let clear = Pixels::U8(Image::from_vec(vec![0; 16 * 16 * 4], 16, 16, 4).unwrap());
    let file = encode(&clear, None, Format::Jpeg, Quality::Fixed(90)).unwrap();
    let back = decode(&file, LIMIT).unwrap().pixels.to_u8();
    assert_eq!(back.channels(), 3);
    assert!(back.data().iter().all(|v| *v >= 254));
}

#[test]
fn photos_are_turned_upright() {
    let image = picture(24, 16, 3);
    let mut file = encode(&Pixels::U8(image), None, Format::Jpeg, Quality::Fixed(95)).unwrap();
    // An EXIF segment with orientation 6 (turn 90 degrees clockwise) after the first marker.
    let mut exif =
        b"\xff\xe1\x00\x22Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
    exif.extend_from_slice(&[0, 6, 0, 0, 0, 0, 0, 0]);
    file.splice(2..2, exif);
    assert_eq!(decode(&file, LIMIT).unwrap().pixels.size(), (16, 24));
}

#[test]
fn impossible_requests_are_refused() {
    let pixels = Pixels::U8(picture(8, 8, 3));
    let deep = Pixels::U16(Image::from_vec(vec![0; 64], 8, 8, 1).unwrap());
    for (pixels, format, quality) in [
        (&pixels, Format::Jpeg, Quality::Lossless),
        (&pixels, Format::Png, Quality::Fixed(80)),
        (&pixels, Format::WebP, Quality::Fixed(0)),
        (&pixels, Format::WebP, Quality::MinSsim(1.5)),
        (&deep, Format::WebP, Quality::Lossless),
    ] {
        assert!(matches!(encode(pixels, None, format, quality), Err(Error::Unsupported(_))));
    }
    let long = Pixels::U8(Image::from_vec(vec![0; 16384], 16384, 1, 1).unwrap());
    assert!(encode(&long, None, Format::WebP, Quality::Fixed(80)).is_err());
}

#[test]
fn damaged_files_are_errors_not_crashes() {
    let pixels = Pixels::U8(picture(40, 30, 3));
    for (format, quality) in [
        (Format::Png, Quality::Lossless),
        (Format::WebP, Quality::Fixed(80)),
        (Format::Jpeg, Quality::Fixed(80)),
    ] {
        let file = encode(&pixels, None, format, quality).unwrap();
        for i in 0..file.len() {
            let _ = decode(&file[..i], LIMIT);
            let mut bad = file.clone();
            bad[i] ^= 0x55;
            let _ = decode(&bad, LIMIT);
        }
        assert!(decode(&file, 100).is_err(), "the memory limit works");
    }
    assert!(decode(b"", LIMIT).is_err());
    assert!(decode(b"GIF89a", LIMIT).is_err());
}
