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
    let needed = check(width, height, src.channels, stride)?;
    if dst.len() < needed {
        return Err(Error::BufferTooSmall { needed, got: dst.len() });
    }
    let sizes = ((src.width, src.height), (width, height));
    let plan = Plan::new(sizes, src.channels, (0.0, 0.0), T::MAX, options)?;
    plan.run(src, &mut dst[..needed], stride, &mut Buffers::default());
    Ok(())
}

/// Everything that depends only on the sizes and options, ready for any number of images.
pub(crate) struct Plan {
    source: (usize, usize),
    size: (usize, usize),
    format: Format,
    threads: usize,
    antiring: f32,
    method: Method,
}

enum Method {
    Copy,
    Nearest(Axis, Axis),
    /// Reads and writes row by row.
    Direct(Axis, Axis),
    /// Works on a copy of the source in memory.
    Refined {
        x: Axis,
        y: Axis,
        rounds: u8,
        /// Enlarging and reducing again, as one filter on the source.
        there_and_back: Option<(Axis, Axis)>,
        near_x: Vec<usize>,
        near_y: Vec<usize>,
    },
}

/// Copies of the source, kept between images to spare allocations.
#[derive(Default)]
pub(crate) struct Buffers {
    original: Vec<f32>,
    refined: Vec<f32>,
    next: Vec<f32>,
}

impl Plan {
    /// `shift` moves the sampling position (video chroma), `max` is the largest stored
    /// value (10-bit video).
    pub fn new(
        (source, size): ((usize, usize), (usize, usize)),
        channels: usize,
        shift: (f64, f64),
        max: f32,
        options: &Options,
    ) -> Result<Plan, Error> {
        if !(0.0..=1.0).contains(&options.antiring) || options.refine > 16 {
            return Err(Error::InvalidOption);
        }
        let ((sw, sh), (width, height)) = (source, size);
        let enlarging = width >= sw && height >= sh;
        let linear = match options.color {
            ColorMode::Auto => !enlarging,
            ColorMode::Linear => true,
            ColorMode::Stored => false,
        };
        let axes = || {
            let x = Axis::new(sw, width, options.filter, shift.0);
            (x, Axis::new(sh, height, options.filter, shift.1))
        };
        let method = if source == size && shift == (0.0, 0.0) {
            Method::Copy
        } else if options.filter == Filter::Nearest {
            let (x, y) = axes();
            Method::Nearest(x, y)
        } else if !enlarging || (options.refine == 0 && options.antiring == 0.0) {
            let (x, y) = axes();
            Method::Direct(x, y)
        } else {
            let (x, y) = axes();
            let there_and_back = (options.refine > 0).then(|| {
                let back = |from: usize, to: usize, shift: f64| -shift * to as f64 / from as f64;
                let bx = Axis::new(width, sw, REDUCE, back(sw, width, shift.0));
                let by = Axis::new(height, sh, REDUCE, back(sh, height, shift.1));
                (x.then(&bx), y.then(&by))
            });
            Method::Refined {
                x,
                y,
                rounds: options.refine,
                there_and_back,
                near_x: (0..width).map(|i| after(i, sw, width, shift.0)).collect(),
                near_y: (0..height).map(|i| after(i, sh, height, shift.1)).collect(),
            }
        };
        Ok(Plan {
            source,
            size,
            format: Format { channels, linear, max },
            threads: thread_count(options.threads, width.max(sw) * height.max(sh)),
            antiring: options.antiring,
            method,
        })
    }

    /// Resizes one image. The caller has checked that `src` has the planned size and that
    /// `dst` holds the result.
    pub fn run<T: Sample>(
        &self,
        src: ImageRef<'_, T>,
        dst: &mut [T],
        stride: usize,
        buffers: &mut Buffers,
    ) {
        debug_assert_eq!((src.width, src.height, src.channels), {
            (self.source.0, self.source.1, self.format.channels)
        });
        let (format, threads) = (&self.format, self.threads);
        let row = self.size.0 * format.channels;
        let channels = format.working_channels();
        let (x, y, rounds, there_and_back, near_x, near_y) = match &self.method {
            Method::Copy => {
                for (y, out) in dst.chunks_mut(stride).enumerate() {
                    out[..row].copy_from_slice(src.row(y));
                }
                return;
            }
            Method::Nearest(x, y) => return nearest(src, dst, stride, (x, y)),
            Method::Direct(x, y) => {
                return resample(
                    (x, y),
                    channels,
                    src.width,
                    |sy, out| format.load(src.row(sy), out),
                    dst,
                    (row, stride),
                    threads,
                    |_, line, out, scratch| format.store(line, out, &mut scratch.samples),
                );
            }
            Method::Refined { x, y, rounds, there_and_back, near_x, near_y } => {
                (x, y, *rounds, there_and_back, near_x, near_y)
            }
        };

        let line = src.width * channels;
        let Buffers { original, refined, next } = buffers;
        original.resize(line * src.height, 0.0);
        for_each_row(original, line, threads, |sy, out| format.load(src.row(sy), out));
        let original = &*original;

        // Back-projection. Enlarging is linear, so instead of correcting the large image we
        // correct the small one that it is made from. "Enlarge, then reduce" becomes a
        // single filter on the small image, so a round costs a fraction of the enlargement.
        let mut best = original;
        if let Some((back_x, back_y)) = there_and_back {
            refined.resize(original.len(), 0.0);
            next.resize(original.len(), 0.0);
            for round in 0..rounds {
                let now = if round == 0 { original } else { &*refined };
                resample(
                    (back_x, back_y),
                    channels,
                    src.width,
                    |sy, out| out[..line].copy_from_slice(&now[sy * line..][..line]),
                    next,
                    (line, line),
                    threads,
                    |sy, seen, out, _| {
                        let (now, goal) = (&now[sy * line..], &original[sy * line..]);
                        for (((o, seen), now), goal) in out.iter_mut().zip(seen).zip(now).zip(goal)
                        {
                            *o = *now + (*goal - *seen);
                        }
                    },
                );
                std::mem::swap(refined, next);
            }
            best = refined;
        }
        resample(
            (x, y),
            channels,
            src.width,
            |sy, out| out[..line].copy_from_slice(&best[sy * line..][..line]),
            dst,
            (row, stride),
            threads,
            |i, enlarged, out, scratch| {
                if self.antiring > 0.0 {
                    scratch.limits(original, line, channels, near_y[i], near_x);
                    kernels::limit(enlarged, &scratch.low, &scratch.high, self.antiring);
                }
                format.store(enlarged, out, &mut scratch.samples);
            },
        );
    }
}

/// The model of "how the small image was made" used by back-projection.
const REDUCE: Filter = Filter::CatmullRom;

/// The first source sample after output sample `i`: from 0 (before all) to `from`.
fn after(i: usize, from: usize, to: usize, shift: f64) -> usize {
    let before = ((i as f64 + 0.5) * from as f64 / to as f64 + shift - 0.5).floor();
    (before + 1.0).clamp(0.0, from as f64) as usize
}

/// Working memory of one thread.
#[derive(Default)]
struct Scratch {
    samples: Vec<f32>,
    /// The range of the 4 source pixels around each output pixel, for the source rows
    /// before and at `next`.
    low: Vec<f32>,
    high: Vec<f32>,
    next: Option<usize>,
    pairs: (Vec<f32>, Vec<f32>),
}

impl Scratch {
    fn limits(
        &mut self,
        source: &[f32],
        line: usize,
        channels: usize,
        next: usize,
        near_x: &[usize],
    ) {
        if self.next == Some(next) {
            return;
        }
        self.next = Some(next);
        let rows = source.len() / line;
        let above = &source[next.saturating_sub(1) * line..][..line];
        let below = &source[next.min(rows - 1) * line..][..line];
        let pairs = &mut self.pairs;
        pairs.0.resize(line + channels, 0.0);
        pairs.1.resize(line + channels, 0.0);
        kernels::range_of_pairs(above, below, channels, &mut pairs.0, &mut pairs.1);
        let size = near_x.len() * channels;
        self.low.resize(size, 0.0);
        self.high.resize(size, 0.0);
        let (from_low, from_high) = (&pairs.0[..], &pairs.1[..pairs.0.len()]);
        if channels == 1 {
            for ((l, h), x) in self.low.iter_mut().zip(&mut self.high).zip(near_x) {
                *l = from_low[*x];
                *h = from_high[*x];
            }
        } else {
            let to =
                self.low.as_chunks_mut::<4>().0.iter_mut().zip(self.high.as_chunks_mut::<4>().0);
            for ((l, h), x) in to.zip(near_x) {
                l.copy_from_slice(&from_low[x * 4..][..4]);
                h.copy_from_slice(&from_high[x * 4..][..4]);
            }
        }
    }
}

fn nearest<T: Sample>(src: ImageRef<'_, T>, dst: &mut [T], stride: usize, (x, y): (&Axis, &Axis)) {
    let n = src.channels;
    for (out, sy) in dst.chunks_mut(stride).zip(&y.first) {
        let line = src.row(*sy);
        for (o, sx) in out.chunks_exact_mut(n).zip(&x.first) {
            o.copy_from_slice(&line[sx * n..][..n]);
        }
    }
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
    store: impl Fn(usize, &mut [f32], &mut [T], &mut Scratch) + Sync,
) {
    let width = x.first.len();
    let line = width * channels;
    // One channel is resampled in groups of rows, which suits SIMD better.
    let group = if channels == 1 && !x.identity { kernels::ROWS } else { 1 };
    let taps = if channels == 1 { x.taps } else { x.taps.next_multiple_of(2) };
    let mut weights = vec![0.0f32; taps * width];
    for (from, to) in x.weights.chunks_exact(x.taps).zip(weights.chunks_exact_mut(taps)) {
        to[..x.taps].copy_from_slice(from);
    }
    // Rows that output row `i` needs.
    let window = |i: usize| {
        let w = &y.weights[i * y.taps..][..y.taps];
        let used = w.iter().rposition(|v| *v != 0.0).map_or(1, |p| p + 1);
        (y.first[i]..y.first[i] + used, &w[..used])
    };

    let run = |start: usize, part: &mut [T]| {
        let last = start + part.len().div_ceil(stride) - 1;
        let end = window(last).0.end;
        let slots = y.taps + group - 1;
        let source_row = src_width * channels;
        let mut source = vec![0.0f32; source_row * group + taps * channels];
        let mut columns = vec![0.0f32; if group > 1 { (src_width + taps) * group } else { 0 }];
        let mut resampled = vec![0.0f32; if group > 1 { line * group } else { 0 }];
        let mut ring = vec![0.0f32; line * slots];
        let mut held = vec![usize::MAX; slots];
        let mut offsets = Vec::with_capacity(slots);
        let mut out = vec![0.0f32; line];
        let mut scratch = Scratch::default();
        for (i, dst) in part.chunks_mut(stride).enumerate() {
            let i = start + i;
            let (rows, w) = window(i);
            for sy in rows.clone() {
                let slot = sy % slots;
                if held[slot] == sy {
                    continue;
                }
                if group > 1 {
                    // The rows after this one are needed next, so make them now.
                    let ready = sy..(sy + group).min(end);
                    offsets.clear();
                    for (row, from) in ready.zip(source.chunks_exact_mut(source_row)) {
                        load(row, from);
                        held[row % slots] = row;
                        offsets.push(row % slots * line);
                    }
                    kernels::interleave(&source, source_row, &mut columns);
                    kernels::horizontal_rows(&columns, &x.first, &weights, taps, &mut resampled);
                    kernels::deinterleave(&resampled, line, &offsets, &mut ring);
                    continue;
                }
                held[slot] = sy;
                let to = &mut ring[slot * line..][..line];
                if x.identity {
                    load(sy, to);
                } else {
                    load(sy, &mut source);
                    kernels::horizontal_rgba(&source, &x.first, &weights, taps, to);
                }
            }
            offsets.clear();
            offsets.extend(rows.map(|sy| sy % slots * line));
            if y.identity {
                store(i, &mut ring[offsets[0]..][..line], &mut dst[..row], &mut scratch);
            } else {
                kernels::vertical(&ring, &offsets, w, &mut out);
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
