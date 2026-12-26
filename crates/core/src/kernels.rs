//! The hot loops, written once in portable Rust and compiled several times.
//!
//! Rust never reorders or fuses floating-point operations, so every version
//! (AVX2, SSE2, NEON, WebAssembly, scalar) returns exactly the same bits. For the
//! same reason these loops use a multiplication and an addition, not FMA.

/// Lanes that the one-channel horizontal loop adds in parallel.
pub(crate) const LANES: usize = 8;

/// Zero samples needed after the end of a row that [`horizontal`] reads.
pub(crate) const ROW_PADDING: usize = 4 * LANES;

/// Number of weights stored for each output sample, for `taps` useful ones.
pub(crate) fn padded_taps(taps: usize, channels: usize) -> usize {
    taps.next_multiple_of(if channels == 1 { LANES } else { 2 })
}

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
    /// Resamples one row of 1 or 4 interleaved channels. `src` must have
    /// [`ROW_PADDING`] zeros after its last sample.
    horizontal => horizontal_body(
        src: &[f32], channels: usize, first: &[usize], weights: &[f32], taps: usize, out: &mut [f32],
    )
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
    for (b, block) in blocks.chunks_exact_mut(N).enumerate() {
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
fn horizontal_body(
    src: &[f32],
    channels: usize,
    first: &[usize],
    weights: &[f32],
    taps: usize,
    out: &mut [f32],
) {
    if channels == 1 {
        for ((o, x), w) in out.iter_mut().zip(first).zip(weights.chunks_exact(taps)) {
            let s = &src[*x..][..taps];
            let mut a = [0.0f32; LANES];
            for (s, w) in s.chunks_exact(LANES).zip(w.chunks_exact(LANES)) {
                for i in 0..LANES {
                    a[i] += s[i] * w[i];
                }
            }
            *o = ((a[0] + a[4]) + (a[2] + a[6])) + ((a[1] + a[5]) + (a[3] + a[7]));
        }
    } else {
        for ((o, x), w) in out.chunks_exact_mut(4).zip(first).zip(weights.chunks_exact(taps)) {
            let s = &src[*x * 4..][..taps * 4];
            let mut a = [0.0f32; 8];
            for (s, w) in s.chunks_exact(8).zip(w.chunks_exact(2)) {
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

#[inline(always)]
fn store_u8_body(src: &[f32], out: &mut [u8]) {
    for (s, o) in src.iter().zip(out) {
        *o = (s * 255.0 + 0.5).clamp(0.0, 255.0) as i32 as u8;
    }
}

#[inline(always)]
fn store_u16_body(src: &[f32], max: f32, out: &mut [u16]) {
    for (s, o) in src.iter().zip(out) {
        *o = (s * max + 0.5).clamp(0.0, max) as i32 as u16;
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

        for channels in [1, 4] {
            let first: Vec<usize> = (0..250).map(|x| x * 3 / 2).collect();
            let weights: Vec<f32> = (0..250 * 16).map(value).collect();
            let (mut a, mut b) = (vec![0.0; 250 * channels], vec![0.0; 250 * channels]);
            horizontal(&ring, channels, &first, &weights, 16, &mut a);
            horizontal_body(&ring, channels, &first, &weights, 16, &mut b);
            assert_eq!(a, b);
        }

        let (mut a, mut b) = (vec![0u8; ring.len()], vec![0u8; ring.len()]);
        store_u8(&ring, &mut a);
        store_u8_body(&ring, &mut b);
        assert_eq!(a, b);
        let (mut a, mut b) = (vec![0u16; ring.len()], vec![0u16; ring.len()]);
        store_u16(&ring, 4095.0, &mut a);
        store_u16_body(&ring, 4095.0, &mut b);
        assert_eq!(a, b);
    }
}
