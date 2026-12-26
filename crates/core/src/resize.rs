use std::num::NonZeroUsize;

use crate::color::Format;
use crate::filter::{Axis, Filter};
use crate::image::{check, Image, ImageRef, Sample};
use crate::kernels;
use crate::Error;

/// Where the arithmetic happens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColorMode {
    /// Linear light when the image gets smaller, stored values when it gets larger.
    #[default]
    Auto,
    /// Decode sRGB (or Display P3) to linear light first. Physically right for reductions:
    /// fine bright detail keeps its brightness.
    Linear,
    /// Use the stored values as they are. Right for video planes, data and masks.
    Stored,
}

/// Settings of [`resize`]. `Options::default()` is a good choice for photos and interfaces.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Options {
    /// Interpolation kernel.
    pub filter: Filter,
    /// Where the arithmetic happens.
    pub color: ColorMode,
    /// Rounds of iterative back-projection when enlarging (0 to 16). Each round reduces the
    /// result again, compares it with the source and adds what was lost.
    pub refine: u8,
    /// From 0 (off) to 1: how much to limit halos around edges when enlarging.
    pub antiring: f32,
    /// Threads to use, 0 for all. The result does not depend on it.
    pub threads: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            filter: Filter::Auto,
            color: ColorMode::Auto,
            refine: 2,
            antiring: 0.5,
            threads: 0,
        }
    }
}

/// Resizes an image.
///
/// Alpha is taken from the last of 2 or 4 channels, and colour is weighted by it, so
/// transparent pixels never leak their colour. An equal size returns an exact copy.
pub fn resize<T: Sample>(
    src: ImageRef<'_, T>,
    width: usize,
    height: usize,
    options: &Options,
) -> Result<Image<T>, Error> {
    let mut out = Image::zeroed(width, height, src.channels)?;
    let stride = width * src.channels;
    resize_into(src, out.data_mut(), width, height, stride, options)?;
    Ok(out)
}

/// Like [`resize`], into a buffer with `stride` samples from one row to the next.
pub fn resize_into<T: Sample>(
    src: ImageRef<'_, T>,
    dst: &mut [T],
    width: usize,
    height: usize,
    stride: usize,
    options: &Options,
) -> Result<(), Error> {
    resize_plane(src, dst, (width, height, stride), (0.0, 0.0), T::MAX, options)
}

/// The general form: `shift` moves the sampling position (video chroma), `max` is the
/// largest stored value (10-bit video).
pub(crate) fn resize_plane<T: Sample>(
    src: ImageRef<'_, T>,
    dst: &mut [T],
    (width, height, stride): (usize, usize, usize),
    shift: (f64, f64),
    max: f32,
    options: &Options,
) -> Result<(), Error> {
    let needed = check(width, height, src.channels, stride)?;
    if dst.len() < needed {
        return Err(Error::BufferTooSmall { needed, got: dst.len() });
    }
    if !(0.0..=1.0).contains(&options.antiring) || options.refine > 16 {
        return Err(Error::InvalidOption);
    }
    let dst = &mut dst[..needed];
    let row = width * src.channels;

    if (src.width, src.height) == (width, height) && shift == (0.0, 0.0) {
        for (y, out) in dst.chunks_mut(stride).enumerate() {
            out[..row].copy_from_slice(src.row(y));
        }
        return Ok(());
    }
    if options.filter == Filter::Nearest {
        return nearest(src, dst, (width, height, stride), shift);
    }

    let enlarging = width >= src.width && height >= src.height;
    let format = Format {
        channels: src.channels,
        linear: match options.color {
            ColorMode::Auto => !enlarging,
            ColorMode::Linear => true,
            ColorMode::Stored => false,
        },
        max,
    };
    let filter = options.filter;
    let x = Axis::new(src.width, width, filter, shift.0);
    let y = Axis::new(src.height, height, filter, shift.1);
    let channels = format.working_channels();
    let threads = thread_count(options.threads, width.max(src.width) * height.max(src.height));

    if !enlarging || (options.refine == 0 && options.antiring == 0.0) {
        resample(
            (&x, &y),
            channels,
            src.width,
            |sy, out| format.load(src.row(sy), out),
            dst,
            (row, stride),
            threads,
            |_, line, out, scratch| format.store(line, out, scratch),
        );
        return Ok(());
    }

    let line = src.width * channels;
    let mut original = vec![0.0f32; line * src.height];
    for_each_row(&mut original, line, threads, |sy, out| format.load(src.row(sy), out));

    // Back-projection. Enlarging is linear, so instead of correcting the large image we
    // correct the small one that it is made from. "Enlarge, then reduce" becomes a single
    // filter on the small image, which makes a round cost a fraction of the enlargement.
    let mut refined = Vec::new();
    if options.refine > 0 {
        let back = |from: usize, to: usize, shift: f64| -shift * to as f64 / from as f64;
        let bx = Axis::new(width, src.width, REDUCE, back(src.width, width, shift.0));
        let by = Axis::new(height, src.height, REDUCE, back(src.height, height, shift.1));
        let there_and_back = (&x.then(&bx), &y.then(&by));
        refined.clone_from(&original);
        for _ in 0..options.refine {
            let mut next = vec![0.0f32; original.len()];
            resample(
                there_and_back,
                channels,
                src.width,
                |sy, out| out[..line].copy_from_slice(&refined[sy * line..][..line]),
                &mut next,
                (line, line),
                threads,
                |sy, seen, out, _| {
                    let (now, goal) = (&refined[sy * line..], &original[sy * line..]);
                    for (((o, seen), now), goal) in out.iter_mut().zip(seen).zip(now).zip(goal) {
                        *o = *now + (*goal - *seen);
                    }
                },
            );
            refined = next;
        }
    }
    let from = if options.refine > 0 { &refined } else { &original };
    let near_x: Vec<_> = (0..width).map(|i| neighbours(i, src.width, width, shift.0)).collect();
    resample(
        (&x, &y),
        channels,
        src.width,
        |sy, out| out[..line].copy_from_slice(&from[sy * line..][..line]),
        dst,
        (row, stride),
        threads,
        |i, enlarged, out, scratch| {
            if options.antiring > 0.0 {
                let (y0, y1) = neighbours(i, src.height, height, shift.1);
                let rows = (&original[y0 * line..][..line], &original[y1 * line..][..line]);
                limit_ringing(rows, &near_x, channels, enlarged, options.antiring);
            }
            format.store(enlarged, out, scratch);
        },
    );
    Ok(())
}

/// The model of "how the small image was made" used by back-projection.
const REDUCE: Filter = Filter::CatmullRom;

/// The two source samples on either side of output sample `i`.
fn neighbours(i: usize, from: usize, to: usize, shift: f64) -> (usize, usize) {
    let before = ((i as f64 + 0.5) * from as f64 / to as f64 + shift - 0.5).floor();
    let clamp = |v: f64| v.clamp(0.0, (from - 1) as f64) as usize;
    (clamp(before), clamp(before + 1.0))
}

/// Pulls each value towards the range of the 4 source pixels around it.
fn limit_ringing(
    (above, below): (&[f32], &[f32]),
    near_x: &[(usize, usize)],
    channels: usize,
    line: &mut [f32],
    strength: f32,
) {
    // Constant sizes let the compiler use SIMD for all channels at once.
    fn run<const N: usize>(
        (above, below): (&[f32], &[f32]),
        near_x: &[(usize, usize)],
        line: &mut [f32],
        strength: f32,
    ) {
        for (out, (x0, x1)) in line.chunks_exact_mut(N).zip(near_x) {
            let at = |row: &[f32], x: usize| -> [f32; N] {
                row[x * N..][..N].try_into().expect("N samples")
            };
            let (a, b, c, d) = (at(above, *x0), at(above, *x1), at(below, *x0), at(below, *x1));
            for i in 0..N {
                let min = |p: f32, q: f32| if p < q { p } else { q };
                let max = |p: f32, q: f32| if p > q { p } else { q };
                let low = min(min(a[i], b[i]), min(c[i], d[i]));
                let high = max(max(a[i], b[i]), max(c[i], d[i]));
                let limited = min(max(out[i], low), high);
                out[i] += (limited - out[i]) * strength;
            }
        }
    }
    match channels {
        1 => run::<1>((above, below), near_x, line, strength),
        _ => run::<4>((above, below), near_x, line, strength),
    }
}

fn nearest<T: Sample>(
    src: ImageRef<'_, T>,
    dst: &mut [T],
    (width, height, stride): (usize, usize, usize),
    shift: (f64, f64),
) -> Result<(), Error> {
    let x = Axis::new(src.width, width, Filter::Nearest, shift.0);
    let y = Axis::new(src.height, height, Filter::Nearest, shift.1);
    let n = src.channels;
    for (out, sy) in dst.chunks_mut(stride).zip(&y.first) {
        let line = src.row(*sy);
        for (o, sx) in out.chunks_exact_mut(n).zip(&x.first) {
            o.copy_from_slice(&line[sx * n..][..n]);
        }
    }
    Ok(())
}

fn thread_count(requested: usize, pixels: usize) -> usize {
    let available = match requested {
        0 => std::thread::available_parallelism().map_or(1, NonZeroUsize::get),
        n => n.min(256),
    };
    // Below this much work, starting a thread costs more than it saves.
    available.min(pixels / 32_768 + 1)
}

/// Runs `work(y, row)` on every row, split between threads.
fn for_each_row<T: Send>(
    data: &mut [T],
    row: usize,
    threads: usize,
    work: impl Fn(usize, &mut [T]) + Sync,
) {
    let rows = data.len() / row;
    let band = rows.div_ceil(threads.max(1));
    let run = |start: usize, part: &mut [T]| {
        for (i, line) in part.chunks_mut(row).enumerate() {
            work(start + i, line);
        }
    };
    if band >= rows {
        return run(0, data);
    }
    std::thread::scope(|scope| {
        let run = &run;
        for (i, part) in data.chunks_mut(band * row).enumerate() {
            scope.spawn(move || run(i * band, part));
        }
    });
}

/// Separable resampling. Each thread produces a band of output rows and keeps only the
/// few source rows it needs, already resampled horizontally, in a ring.
#[allow(clippy::too_many_arguments)]
fn resample<T: Send>(
    (x, y): (&Axis, &Axis),
    channels: usize,
    src_width: usize,
    load: impl Fn(usize, &mut [f32]) + Sync,
    dst: &mut [T],
    (row, stride): (usize, usize),
    threads: usize,
    store: impl Fn(usize, &mut [f32], &mut [T], &mut Vec<f32>) + Sync,
) {
    let width = x.first.len();
    let line = width * channels;
    let taps = kernels::padded_taps(x.taps, channels);
    let mut weights = vec![0.0f32; taps * width];
    for (from, to) in x.weights.chunks_exact(x.taps).zip(weights.chunks_exact_mut(taps)) {
        to[..x.taps].copy_from_slice(from);
    }

    let run = |start: usize, part: &mut [T]| {
        let padded = src_width * channels + x.taps * channels + kernels::ROW_PADDING;
        let mut source = vec![0.0f32; padded];
        let mut ring = vec![0.0f32; line * y.taps];
        let mut held = vec![usize::MAX; y.taps];
        let mut offsets = Vec::with_capacity(y.taps);
        let mut out = vec![0.0f32; line];
        let mut scratch = Vec::new();
        for (i, dst) in part.chunks_mut(stride).enumerate() {
            let i = start + i;
            let w = &y.weights[i * y.taps..][..y.taps];
            let used = w.iter().rposition(|v| *v != 0.0).map_or(1, |p| p + 1);
            offsets.clear();
            for sy in y.first[i]..y.first[i] + used {
                let slot = sy % y.taps;
                if held[slot] != sy {
                    held[slot] = sy;
                    let to = &mut ring[slot * line..][..line];
                    if x.identity {
                        load(sy, to);
                    } else {
                        load(sy, &mut source);
                        kernels::horizontal(&source, channels, &x.first, &weights, taps, to);
                    }
                }
                offsets.push(slot * line);
            }
            if y.identity {
                store(i, &mut ring[offsets[0]..][..line], &mut dst[..row], &mut scratch);
            } else {
                kernels::vertical(&ring, &offsets, &w[..used], &mut out);
                store(i, &mut out, &mut dst[..row], &mut scratch);
            }
        }
    };

    let rows = y.first.len();
    let band = rows.div_ceil(threads.max(1));
    if band >= rows {
        return run(0, dst);
    }
    std::thread::scope(|scope| {
        let run = &run;
        for (i, part) in dst.chunks_mut(band * stride).enumerate() {
            scope.spawn(move || run(i * band, part));
        }
    });
}
