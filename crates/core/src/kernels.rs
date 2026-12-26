//! The hot loops, written once in portable Rust and compiled several times.
//!
//! Rust never reorders or fuses floating-point operations, so every version
//! (AVX2, SSE2, NEON, WebAssembly, scalar) returns exactly the same bits. For the
//! same reason these loops use a multiplication and an addition, not FMA.

/// Rows that [`horizontal_rows`] resamples at the same time.
pub(crate) const ROWS: usize = 8;

macro_rules! dispatch {
    ($(#[$doc:meta])* $name:ident => $body:ident ( $($arg:ident : $ty:ty),* $(,)? )) => {
        $(#[$doc])*
        #[inline]
        pub(crate) fn $name($($arg: $ty),*) {
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2")]
                fn avx2($($arg: $ty),*) {
                    $body($($arg),*)
                }
                if std::arch::is_x86_feature_detected!("avx2") {
                    // SAFETY: the CPU was just checked for AVX2.
                    return unsafe { avx2($($arg),*) };
                }
            }
            $body($($arg),*)
        }
    };
}

dispatch! {
    /// Weighted sum of `rows` (offsets into `ring`) into `out`.
    vertical => vertical_body(ring: &[f32], rows: &[usize], weights: &[f32], out: &mut [f32])
}

dispatch! {
    /// Resamples one row of 4 interleaved channels. `taps` must be even, and `src` must
    /// have `taps` zero pixels after its last one.
    horizontal_rgba => horizontal_rgba_body(
        src: &[f32], first: &[usize], weights: &[f32], taps: usize, out: &mut [f32],
    )
}

dispatch! {
    /// Resamples [`ROWS`] rows of one channel, stored as columns of vectors: sample `x` of
    /// row `r` is at `x * ROWS + r`. `src` must have `taps` zero vectors after its last one.
    horizontal_rows => horizontal_rows_body(
        src: &[f32], first: &[usize], weights: &[f32], taps: usize, out: &mut [f32],
    )
}

dispatch! {
    /// Turns [`ROWS`] rows of `row` samples into columns of vectors.
    interleave => interleave_body(src: &[f32], row: usize, out: &mut [f32])
}

dispatch! {
    /// The inverse of [`interleave`], into the rows that start at `rows` in `ring`.
    deinterleave => deinterleave_body(src: &[f32], row: usize, rows: &[usize], ring: &mut [f32])
}

dispatch! {
    /// Smallest and largest of 4 neighbours: samples `x` and `x + 1` of two rows. Position 0
    /// of `low` and `high` is the pair before the first sample.
    range_of_pairs => range_of_pairs_body(
        above: &[f32], below: &[f32], channels: usize, low: &mut [f32], high: &mut [f32],
    )
}

dispatch! {
    /// Moves each value by `strength` towards the range from `low` to `high`.
    limit => limit_body(line: &mut [f32], low: &[f32], high: &[f32], strength: f32)
}

dispatch! {
    /// `u8` samples to `[0, 1]`.
    load_u8 => load_u8_body(src: &[u8], out: &mut [f32])
}
dispatch! {
    /// `u16` samples to `[0, 1]`, where `scale` is 1 / maximum.
    load_u16 => load_u16_body(src: &[u16], scale: f32, out: &mut [f32])
}
dispatch! {
    /// `[0, 1]` to `u8`, rounded and saturated.
    store_u8 => store_u8_body(src: &[f32], out: &mut [u8])
}
dispatch! {
    /// `[0, 1]` to `u16`, rounded and saturated to `max`.
    store_u16 => store_u16_body(src: &[f32], max: f32, out: &mut [u16])
}

#[inline(always)]
fn vertical_body(ring: &[f32], rows: &[usize], weights: &[f32], out: &mut [f32]) {
    const N: usize = 32;
    let len = out.len();
    let split = len - len % N;
    let (blocks, tail) = out.split_at_mut(split);
    for (b, block) in blocks.as_chunks_mut::<N>().0.iter_mut().enumerate() {
        let mut acc = [0.0f32; N];
        for (row, w) in rows.iter().zip(weights) {
            let s: &[f32; N] = ring[row + b * N..][..N].try_into().expect("N samples");
            for i in 0..N {
                acc[i] += s[i] * w;
            }
        }
        block.copy_from_slice(&acc);
    }
    for (i, o) in tail.iter_mut().enumerate() {
        let mut acc = 0.0;
        for (row, w) in rows.iter().zip(weights) {
            acc += ring[row + split + i] * w;
        }
        *o = acc;
    }
}

#[inline(always)]
fn horizontal_rgba_body(
    src: &[f32],
    first: &[usize],
    weights: &[f32],
    taps: usize,
    out: &mut [f32],
) {
    for ((o, x), w) in
        out.as_chunks_mut::<4>().0.iter_mut().zip(first).zip(weights.chunks_exact(taps))
    {
        let s = &src[*x * 4..][..taps * 4];
        let mut a = [0.0f32; 8];
        for (s, w) in s.as_chunks::<8>().0.iter().zip(w.as_chunks::<2>().0) {
            let w = [w[0], w[0], w[0], w[0], w[1], w[1], w[1], w[1]];
            for i in 0..8 {
                a[i] += s[i] * w[i];
            }
        }
        for i in 0..4 {
            o[i] = a[i] + a[i + 4];
        }
    }
}

#[inline(always)]
fn horizontal_rows_body(
    src: &[f32],
    first: &[usize],
    weights: &[f32],
    taps: usize,
    out: &mut [f32],
) {
    for ((o, x), w) in
        out.as_chunks_mut::<ROWS>().0.iter_mut().zip(first).zip(weights.chunks_exact(taps))
    {
        let mut a = [0.0f32; ROWS];
        for (s, w) in src[*x * ROWS..][..taps * ROWS].as_chunks::<ROWS>().0.iter().zip(w) {
            for i in 0..ROWS {
                a[i] += s[i] * w;
            }
        }
        o.copy_from_slice(&a);
    }
}

/// Swaps rows and columns of 8 vectors, in the three steps that SIMD units do well.
#[inline(always)]
fn transpose(m: [[f32; 8]; 8]) -> [[f32; 8]; 8] {
    let low = |a: [f32; 8], b: [f32; 8]| [a[0], b[0], a[1], b[1], a[4], b[4], a[5], b[5]];
    let high = |a: [f32; 8], b: [f32; 8]| [a[2], b[2], a[3], b[3], a[6], b[6], a[7], b[7]];
    let low2 = |a: [f32; 8], b: [f32; 8]| [a[0], a[1], b[0], b[1], a[4], a[5], b[4], b[5]];
    let high2 = |a: [f32; 8], b: [f32; 8]| [a[2], a[3], b[2], b[3], a[6], a[7], b[6], b[7]];
    let low4 = |a: [f32; 8], b: [f32; 8]| [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]];
    let high4 = |a: [f32; 8], b: [f32; 8]| [a[4], a[5], a[6], a[7], b[4], b[5], b[6], b[7]];
    let (a, b) = (low(m[0], m[1]), high(m[0], m[1]));
    let (c, d) = (low(m[2], m[3]), high(m[2], m[3]));
    let (e, f) = (low(m[4], m[5]), high(m[4], m[5]));
    let (g, h) = (low(m[6], m[7]), high(m[6], m[7]));
    let (p, q, r, s) = (low2(a, c), high2(a, c), low2(b, d), high2(b, d));
    let (t, u, v, w) = (low2(e, g), high2(e, g), low2(f, h), high2(f, h));
    [
        low4(p, t),
        low4(q, u),
        low4(r, v),
        low4(s, w),
        high4(p, t),
        high4(q, u),
        high4(r, v),
        high4(s, w),
    ]
}

#[inline(always)]
fn interleave_body(src: &[f32], row: usize, out: &mut [f32]) {
    let whole = row - row % ROWS;
    for (x, o) in (0..whole).step_by(ROWS).zip(out.as_chunks_mut::<{ ROWS * ROWS }>().0) {
        let mut m = [[0.0f32; ROWS]; ROWS];
        for (r, m) in m.iter_mut().enumerate() {
            m.copy_from_slice(&src[r * row + x..][..ROWS]);
        }
        for (o, m) in o.as_chunks_mut::<ROWS>().0.iter_mut().zip(&transpose(m)) {
            o.copy_from_slice(m);
        }
    }
    for x in whole..row {
        for r in 0..ROWS {
            out[x * ROWS + r] = src[r * row + x];
        }
    }
}

#[inline(always)]
fn deinterleave_body(src: &[f32], row: usize, rows: &[usize], ring: &mut [f32]) {
    let whole = row - row % ROWS;
    for (x, s) in (0..whole).step_by(ROWS).zip(src.as_chunks::<{ ROWS * ROWS }>().0) {
        let mut m = [[0.0f32; ROWS]; ROWS];
        for (m, s) in m.iter_mut().zip(s.as_chunks::<ROWS>().0) {
            m.copy_from_slice(s);
        }
        for (start, m) in rows.iter().zip(&transpose(m)) {
            ring[start + x..][..ROWS].copy_from_slice(m);
        }
    }
    for x in whole..row {
        for (r, start) in rows.iter().enumerate() {
            ring[start + x] = src[x * ROWS + r];
        }
    }
}

#[inline(always)]
fn min(a: f32, b: f32) -> f32 {
    if a < b {
        a
    } else {
        b
    }
}

#[inline(always)]
fn max(a: f32, b: f32) -> f32 {
    if a > b {
        a
    } else {
        b
    }
}

#[inline(always)]
fn range_of_pairs_body(
    above: &[f32],
    below: &[f32],
    channels: usize,
    low: &mut [f32],
    high: &mut [f32],
) {
    let n = above.len();
    // First the range of the two rows, one pair to the right, then the neighbours.
    for (((a, b), l), h) in
        above.iter().zip(below).zip(&mut low[channels..]).zip(&mut high[channels..])
    {
        *l = min(*a, *b);
        *h = max(*a, *b);
    }
    low.copy_within(channels..2 * channels, 0);
    high.copy_within(channels..2 * channels, 0);
    // Position `n` keeps its value: the last sample has no right neighbour. Going up, each
    // step reads a right neighbour that has not changed yet.
    for x in channels..n {
        low[x] = min(low[x], low[x + channels]);
        high[x] = max(high[x], high[x + channels]);
    }
}

#[inline(always)]
fn limit_body(line: &mut [f32], low: &[f32], high: &[f32], strength: f32) {
    for ((v, l), h) in line.iter_mut().zip(low).zip(high) {
        *v += (min(max(*v, *l), *h) - *v) * strength;
    }
}

#[inline(always)]
fn load_u8_body(src: &[u8], out: &mut [f32]) {
    for (s, o) in src.iter().zip(out) {
        *o = f32::from(*s) * (1.0 / 255.0);
    }
}

#[inline(always)]
fn load_u16_body(src: &[u16], scale: f32, out: &mut [f32]) {
    for (s, o) in src.iter().zip(out) {
        *o = f32::from(*s) * scale;
    }
}

/// Limits `v` to 0..=`max` and rounds it. Adding 2^23 leaves no room for a fraction, so the
/// processor rounds to the nearest whole number (ties to even), which then sits in the low
/// bits. This is much faster than a checked conversion. NaN becomes 0.
#[inline(always)]
fn round(v: f32, max_value: f32) -> u32 {
    (min(max(v, 0.0), max_value) + 8_388_608.0).to_bits()
}

#[inline(always)]
fn store_u8_body(src: &[f32], out: &mut [u8]) {
    for (s, o) in src.iter().zip(out) {
        *o = round(s * 255.0, 255.0) as u8;
    }
}

#[inline(always)]
fn store_u16_body(src: &[f32], max: f32, out: &mut [u16]) {
    for (s, o) in src.iter().zip(out) {
        *o = round(s * max, max) as u16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dispatched version (AVX2 where there is one) against the portable one.
    #[test]
    fn every_version_returns_the_same_bits() {
        let value = |i: usize| ((i * 7919 + i / 3) % 1009) as f32 / 700.0 - 0.2;
        let ring: Vec<f32> = (0..9 * 1003).map(value).collect();
        let rows: Vec<usize> = (0..9).map(|k| (k * 5 % 9) * 1003).collect();
        let weights: Vec<f32> = (0..9).map(|k| value(k + 50)).collect();
        let (mut a, mut b) = (vec![0.0; 1003], vec![0.0; 1003]);
        vertical(&ring, &rows, &weights, &mut a);
        vertical_body(&ring, &rows, &weights, &mut b);
        assert_eq!(a, b);

        let first: Vec<usize> = (0..250).map(|x| x * 3 / 2).collect();
        let weights: Vec<f32> = (0..250 * 16).map(value).collect();
        let (mut a, mut b) = (vec![0.0; 1000], vec![0.0; 1000]);
        horizontal_rgba(&ring, &first, &weights, 16, &mut a);
        horizontal_rgba_body(&ring, &first, &weights, 16, &mut b);
        assert_eq!(a, b);
        let (mut a, mut b) = (vec![0.0; 2000], vec![0.0; 2000]);
        horizontal_rows(&ring, &first, &weights, 16, &mut a);
        horizontal_rows_body(&ring, &first, &weights, 16, &mut b);
        assert_eq!(a, b);

        // 8 rows of 1003 samples, to columns and back.
        let mut columns = vec![0.0; 8 * 1003];
        interleave(&ring[..8 * 1003], 1003, &mut columns);
        assert!((0..8 * 1003).all(|i| columns[i] == ring[i % 8 * 1003 + i / 8]));
        let mut back = vec![0.0; 8 * 1003];
        let rows: Vec<usize> = (0..8).map(|r| r * 1003).collect();
        deinterleave(&columns, 1003, &rows, &mut back);
        assert_eq!(back, ring[..8 * 1003]);

        for channels in [1, 4] {
            let (up, down) = (&ring[..1000], &ring[1003..][..1000]);
            let size = 1000 + channels;
            let (mut low, mut high) = (vec![0.0; size], vec![0.0; size]);
            range_of_pairs(up, down, channels, &mut low, &mut high);
            for i in 0..size {
                let left = if i < channels { i } else { i - channels };
                let right = if i < 1000 { i } else { i - channels };
                let four = [up[left], up[right], down[left], down[right]];
                assert_eq!(low[i], four.into_iter().fold(f32::MAX, f32::min));
                assert_eq!(high[i], four.into_iter().fold(f32::MIN, f32::max));
            }
            let (mut a, mut b) = (ring[2006..][..size].to_vec(), ring[2006..][..size].to_vec());
            limit(&mut a, &low, &high, 0.5);
            limit_body(&mut b, &low, &high, 0.5);
            assert_eq!(a, b);
        }

        let (mut a, mut b) = (vec![0u8; ring.len()], vec![0u8; ring.len()]);
        store_u8(&ring, &mut a);
        store_u8_body(&ring, &mut b);
        assert_eq!(a, b);
        let mut c = [9u8; 7];
        store_u8(&[f32::NAN, -1.0, 0.0, 0.1, 1.0, 2.0, f32::INFINITY], &mut c);
        assert_eq!(c, [0, 0, 0, 26, 255, 255, 255]);
        let (mut a, mut b) = (vec![0u16; ring.len()], vec![0u16; ring.len()]);
        store_u16(&ring, 4095.0, &mut a);
        store_u16_body(&ring, 4095.0, &mut b);
        assert_eq!(a, b);
    }
}
