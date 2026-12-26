//! Behaviour of the public API.

use appdimens_upscaler::metrics::{psnr, ssim};
use appdimens_upscaler::video::{resize_frame, Chroma, FrameFormat, Siting};
use appdimens_upscaler::{
    resize, resize_into, ColorMode, Error, Filter, Image, ImageRef, Options, Sample,
};

/// Repeatable pseudo-random numbers.
fn noise(len: usize) -> impl Iterator<Item = u32> {
    let mut s = 0x9E37_79B9u32;
    (0..len).map(move |_| {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        s
    })
}

/// Smooth shapes and an edge, a stand-in for a photo.
fn picture(w: usize, h: usize, channels: usize) -> Image<u8> {
    let mut data = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f64 / w as f64, y as f64 / h as f64);
            for c in 0..channels {
                let f = 5.0 + 4.0 * c as f64;
                let wave = ((u * f).sin() * (v * f * 1.3).cos() + 1.0) * 100.0;
                let edge = if u + v > 1.1 { 50.0 } else { 0.0 };
                let alpha = c == 3 || (channels == 2 && c == 1);
                data.push(if alpha { 255 } else { (wave + edge) as u8 });
            }
        }
    }
    Image::from_vec(data, w, h, channels).unwrap()
}

fn options(change: impl FnOnce(&mut Options)) -> Options {
    let mut o = Options::default();
    change(&mut o);
    o
}

fn fnv(data: impl IntoIterator<Item = u8>) -> u64 {
    data.into_iter()
        .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

fn flat<T: Sample + std::fmt::Debug>(value: T) {
    for filter in Filter::ALL {
        for color in [ColorMode::Linear, ColorMode::Stored] {
            for channels in 1..=4 {
                let data = vec![value; 23 * 17 * channels];
                let src = ImageRef::new(&data, 23, 17, channels).unwrap();
                for (w, h) in [(1, 1), (7, 5), (46, 34), (23, 40), (64, 3)] {
                    let o = options(|o| (o.filter, o.color) = (filter, color));
                    let out = resize(src, w, h, &o).unwrap();
                    assert!(out.data().iter().all(|v| *v == value), "{filter:?} {color:?} {w}x{h}");
                }
            }
        }
    }
}

#[test]
fn flat_areas_do_not_change() {
    for v in [0u8, 1, 127, 254, 255] {
        flat(v);
    }
    for v in [1u16, 257, 40_000, 65_535] {
        flat(v);
    }
}

#[test]
fn equal_size_is_an_exact_copy() {
    for channels in 1..=4 {
        let data: Vec<u16> = noise(31 * 9 * channels).map(|v| v as u16).collect();
        let src = ImageRef::new(&data, 31, 9, channels).unwrap();
        assert_eq!(resize(src, 31, 9, &Options::default()).unwrap().data(), data);
    }
}

#[test]
fn nearest_whole_number_upscale_is_reversible() {
    let data: Vec<u8> = noise(20 * 11 * 4).map(|v| v as u8).collect();
    let src = ImageRef::new(&data, 20, 11, 4).unwrap();
    let o = options(|o| o.filter = Filter::Nearest);
    for k in [2, 3, 4, 7] {
        let big = resize(src, 20 * k, 11 * k, &o).unwrap();
        assert_eq!(big.as_ref().row(k - 1), big.as_ref().row(0));
        assert_eq!(resize(big.as_ref(), 20, 11, &o).unwrap().data(), data);
    }
}

#[test]
fn box_reduction_is_the_exact_mean() {
    let data: Vec<u8> = noise(16 * 16).map(|v| v as u8).collect();
    let src = ImageRef::new(&data, 16, 16, 1).unwrap();
    let o = options(|o| (o.filter, o.color) = (Filter::Box, ColorMode::Stored));
    let out = resize(src, 4, 4, &o).unwrap();
    for (i, v) in out.data().iter().enumerate() {
        let (bx, by) = (i % 4 * 4, i / 4 * 4);
        let sum: u32 = (0..16).map(|k| u32::from(data[(by + k / 4) * 16 + bx + k % 4])).sum();
        assert!((f64::from(*v) - f64::from(sum) / 16.0).abs() <= 0.5001);
    }
}

#[test]
fn linear_light_keeps_brightness() {
    // A black and white checkerboard emits half the light: sRGB 188, not 128.
    let data: Vec<u8> = (0..64 * 64).map(|i| ((i % 64 + i / 64) % 2 * 255) as u8).collect();
    let src = ImageRef::new(&data, 64, 64, 1).unwrap();
    let o = options(|o| o.filter = Filter::Box);
    assert!(resize(src, 32, 32, &o).unwrap().data().iter().all(|v| *v == 188));
    let o = options(|o| (o.filter, o.color) = (Filter::Box, ColorMode::Stored));
    assert!(resize(src, 32, 32, &o).unwrap().data().iter().all(|v| *v == 128));
}

#[test]
fn transparent_pixels_do_not_leak() {
    // Opaque red next to fully transparent green.
    let data: Vec<u8> = (0..32 * 32)
        .flat_map(|i| if i % 32 < 16 { [255, 0, 0, 255] } else { [0, 255, 0, 0] })
        .collect();
    let src = ImageRef::new(&data, 32, 32, 4).unwrap();
    for (w, h) in [(9, 9), (75, 75)] {
        for color in [ColorMode::Linear, ColorMode::Stored] {
            let out = resize(src, w, h, &options(|o| o.color = color)).unwrap();
            for p in out.data().as_chunks::<4>().0 {
                assert!(p[1] <= 1, "green leaked: {p:?}");
                assert!(p[3] == 0 || p[0] >= 253, "red darkened: {p:?}");
            }
        }
    }
}

#[test]
fn threads_and_strides_do_not_change_the_result() {
    let img = picture(401, 307, 3);
    let mut padded = vec![9u8; 1300 * 307];
    for y in 0..307 {
        padded[y * 1300..][..1203].copy_from_slice(img.as_ref().row(y));
    }
    let strided = ImageRef::with_stride(&padded, 401, 307, 3, 1300).unwrap();
    for (w, h) in [(777, 613), (133, 99), (900, 100)] {
        let one = resize(img.as_ref(), w, h, &options(|o| o.threads = 1)).unwrap();
        for threads in [2, 3, 7, 64] {
            let many = resize(img.as_ref(), w, h, &options(|o| o.threads = threads)).unwrap();
            assert!(one == many, "{threads} threads, {w}x{h}");
        }
        let stride = w * 3 + 5;
        let mut out = vec![7u8; stride * h];
        resize_into(strided, &mut out, w, h, stride, &Options::default()).unwrap();
        for y in 0..h {
            assert!(out[y * stride..][..w * 3] == *one.as_ref().row(y));
            assert!(out[y * stride + w * 3..][..5] == [7; 5], "wrote between rows");
        }
    }
}

#[test]
fn refinement_restores_the_source_and_improves_the_result() {
    let original = picture(256, 192, 3);
    let small =
        resize(original.as_ref(), 128, 96, &options(|o| o.color = ColorMode::Stored)).unwrap();
    let back = options(|o| (o.filter, o.color) = (Filter::CatmullRom, ColorMode::Stored));
    let score = |refine, antiring| {
        let o = options(|o| (o.refine, o.antiring) = (refine, antiring));
        let big = resize(small.as_ref(), 256, 192, &o).unwrap();
        let again = resize(big.as_ref(), 128, 96, &back).unwrap();
        (
            psnr(big.as_ref(), original.as_ref()).unwrap(),
            psnr(again.as_ref(), small.as_ref()).unwrap(),
        )
    };
    let (plain, refined) = (score(0, 0.0), score(2, 0.0));
    assert!(refined.0 > plain.0, "against the original: {plain:?} {refined:?}");
    assert!(refined.1 > plain.1 + 6.0, "against the source: {plain:?} {refined:?}");
    assert!(score(2, 0.5).0 > plain.0);
}

#[test]
fn full_antiring_stays_inside_the_source_range() {
    let data: Vec<u8> = (0..40 * 40).map(|i| if i % 40 < 20 { 60 } else { 200 }).collect();
    let src = ImageRef::new(&data, 40, 40, 1).unwrap();
    let range = |antiring| {
        let out = resize(src, 130, 130, &options(|o| o.antiring = antiring)).unwrap();
        (*out.data().iter().min().unwrap(), *out.data().iter().max().unwrap())
    };
    assert_eq!(range(1.0), (60, 200));
    assert!(range(0.0).0 < 60);
}

#[test]
fn float_images_keep_values_above_white() {
    let data = vec![4.5f32; 10 * 10 * 3];
    let src = ImageRef::new(&data, 10, 10, 3).unwrap();
    for color in [ColorMode::Linear, ColorMode::Stored] {
        for size in [5, 20] {
            let out = resize(src, size, size, &options(|o| o.color = color)).unwrap();
            assert!(out.data().iter().all(|v| (v - 4.5).abs() < 1e-4));
        }
    }
}

#[test]
fn chroma_position_is_kept() {
    // Luma and chroma hold the same ramp. Wherever the chroma sits, both must still agree
    // after resizing.
    let from = FrameFormat { width: 64, height: 64, chroma: Chroma::C420, depth: 10 };
    for siting in [Siting::Left, Siting::Center, Siting::TopLeft] {
        let left = if siting == Siting::Center { 0.5 } else { 0.0 };
        let top = if siting == Siting::TopLeft { 0.0 } else { 0.5 };
        let value = |x: f64, y: f64, scale: f64| (100.0 + (4.0 * x + 3.0 * y) * scale) as u16;
        let frame = |size: usize, scale: f64| -> Vec<u16> {
            let mut out = Vec::new();
            let at = |v: f64| (v + 0.5) * scale - 0.5; // position in the 64-pixel frame
            for i in 0..size * size {
                out.push(value(at((i % size) as f64), at((i / size) as f64), 1.0));
            }
            for _ in 0..2 {
                for i in 0..size * size / 4 {
                    let (x, y) = ((i % (size / 2)) as f64, (i / (size / 2)) as f64);
                    out.push(value(at(2.0 * x + left), at(2.0 * y + top), 1.0));
                }
            }
            out
        };
        let bytes = |v: Vec<u16>| -> Vec<u8> { v.iter().flat_map(|v| v.to_le_bytes()).collect() };
        for size in [32usize, 96, 128] {
            let to = FrameFormat { width: size, height: size, ..from };
            let mut out = vec![0; to.frame_len().unwrap()];
            let o = Options::default();
            resize_frame(&bytes(frame(64, 1.0)), from, &mut out, (size, size), siting, &o).unwrap();
            let want = frame(size, 64.0 / size as f64);
            let chroma = &want[size * size..][..size * size / 4];
            for (i, w) in chroma.iter().enumerate() {
                let half = size / 2;
                let (x, y) = (i % half, i / half);
                if x < 8 || y < 8 || x >= half - 8 || y >= half - 8 {
                    continue; // the ramp ends at the border
                }
                let k = (size * size + i) * 2;
                let got = i32::from(u16::from_le_bytes([out[k], out[k + 1]]));
                assert!((got - i32::from(*w)).abs() <= 1, "{siting:?} {size} {x},{y}: {got} {w}");
            }
        }
    }
}

#[test]
fn deep_video_saturates_at_its_own_white() {
    let from = FrameFormat { width: 16, height: 16, chroma: Chroma::Mono, depth: 10 };
    let src: Vec<u8> =
        (0..256).flat_map(|i: u16| (if i % 16 < 8 { 0u16 } else { 1023 }).to_le_bytes()).collect();
    let mut out = vec![0; 40 * 40 * 2];
    let o = options(|o| o.antiring = 0.0);
    resize_frame(&src, from, &mut out, (40, 40), Siting::Left, &o).unwrap();
    let max = out.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes([b[0], b[1]])).max();
    assert_eq!(max, Some(1023));
}

#[test]
fn metrics() {
    let a = picture(64, 48, 3);
    assert_eq!(psnr(a.as_ref(), a.as_ref()).unwrap(), f64::INFINITY);
    assert!((ssim(a.as_ref(), a.as_ref()).unwrap() - 1.0).abs() < 1e-12);
    let mut b = a.clone();
    b.data_mut().iter_mut().for_each(|v| *v = v.saturating_sub(1).max(*v / 2));
    assert!((psnr(a.as_ref(), b.as_ref()).unwrap() - 48.13).abs() < 0.2);
    let mut c = a.clone();
    c.data_mut().iter_mut().zip(noise(64 * 48 * 3)).for_each(|(v, n)| *v ^= (n & 31) as u8);
    assert!(ssim(a.as_ref(), c.as_ref()).unwrap() < ssim(a.as_ref(), b.as_ref()).unwrap());
    let tiny = picture(3, 2, 4);
    assert!((ssim(tiny.as_ref(), tiny.as_ref()).unwrap() - 1.0).abs() < 1e-12);
    let other = picture(48, 64, 3);
    assert_eq!(psnr(a.as_ref(), other.as_ref()), Err(Error::SizeMismatch));
}

#[test]
fn bad_input_is_refused() {
    let data = [0u8; 100];
    assert_eq!(ImageRef::new(&data, 0, 5, 1).unwrap_err(), Error::InvalidSize);
    assert_eq!(ImageRef::new(&data, 5, 5, 5).unwrap_err(), Error::InvalidChannels(5));
    assert_eq!(ImageRef::with_stride(&data, 5, 5, 3, 14).unwrap_err(), Error::InvalidStride);
    assert!(matches!(
        ImageRef::new(&data, 6, 6, 3),
        Err(Error::BufferTooSmall { needed: 108, .. })
    ));
    assert_eq!(ImageRef::new(&data, usize::MAX, 2, 4).unwrap_err(), Error::TooLarge);
    let img = ImageRef::new(&data, 5, 5, 4).unwrap();
    assert_eq!(resize(img, 0, 5, &Options::default()), Err(Error::InvalidSize));
    assert_eq!(resize(img, usize::MAX / 8, 9, &Options::default()), Err(Error::TooLarge));
    for (refine, antiring) in [(17, 0.0), (0, -0.1), (0, 1.1), (0, f32::NAN)] {
        let o = options(|o| (o.refine, o.antiring) = (refine, antiring));
        assert_eq!(resize(img, 9, 9, &o), Err(Error::InvalidOption));
    }
    assert_eq!(img.crop(3, 0, 3, 1).unwrap_err(), Error::InvalidSize);
    assert_eq!(img.crop(1, 2, 4, 3).unwrap().row(2).len(), 16);
}

#[test]
fn extreme_sizes() {
    for channels in 1..=4 {
        for (sw, sh, w, h) in
            [(1, 1, 50, 50), (1, 40, 3, 3), (2000, 1, 1, 1), (3, 3, 1, 900), (500, 400, 1, 1)]
        {
            for filter in Filter::ALL {
                let img = picture(sw, sh, channels);
                resize(img.as_ref(), w, h, &options(|o| o.filter = filter)).unwrap();
            }
        }
    }
}

/// The same bits on every platform: these numbers must never depend on the machine.
/// They change only when the algorithm changes on purpose.
#[test]
fn results_are_identical_on_every_platform() {
    let mut hashes = Vec::new();
    for channels in 1..=4 {
        let img = picture(97, 61, channels);
        let wide: Vec<u16> = noise(97 * 61 * channels).map(|v| v as u16).collect();
        let wide = ImageRef::new(&wide, 97, 61, channels).unwrap();
        let float: Vec<f32> = noise(97 * 61 * channels).map(|v| v as f32 / 4e9).collect();
        let float = ImageRef::new(&float, 97, 61, channels).unwrap();
        let mut bytes = Vec::new();
        for filter in Filter::ALL {
            for color in [ColorMode::Linear, ColorMode::Stored] {
                for (w, h) in [(200, 131), (41, 23), (150, 30)] {
                    let o = options(|o| (o.filter, o.color) = (filter, color));
                    bytes.extend_from_slice(resize(img.as_ref(), w, h, &o).unwrap().data());
                    let r = resize(wide, w, h, &o).unwrap();
                    bytes.extend(r.data().iter().flat_map(|v| v.to_le_bytes()));
                    let r = resize(float, w, h, &o).unwrap();
                    bytes.extend(r.data().iter().flat_map(|v| v.to_bits().to_le_bytes()));
                }
            }
        }
        hashes.push(fnv(bytes));
    }
    assert_eq!(
        hashes,
        [6855087891776276454, 2475897165165430586, 15747830878338858455, 16561064479363264683]
    );
}
