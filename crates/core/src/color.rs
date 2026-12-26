//! Conversion between stored rows and the working format: `f32`, 1 or 4 channels,
//! linear light when asked, colour multiplied by alpha.

use std::sync::LazyLock;

use crate::image::Sample;
use crate::kernels;
use crate::math::{linear_to_srgb, srgb_to_linear};

static DECODE_U8: LazyLock<Vec<f32>> =
    LazyLock::new(|| (0..256).map(|i| srgb_to_linear(f64::from(i) / 255.0) as f32).collect());
static DECODE_U16: LazyLock<Vec<f32>> =
    LazyLock::new(|| (0..=65535).map(|i| srgb_to_linear(f64::from(i) / 65535.0) as f32).collect());
static ENCODE_U8: LazyLock<Vec<u8>> = LazyLock::new(|| {
    (0..=65535).map(|i| (linear_to_srgb(f64::from(i) / 65535.0) * 255.0 + 0.5) as u8).collect()
});

/// Segments per power of two in the table for 16-bit output.
const SEGMENT_BITS: u32 = 8;
/// First power of two in the table; below it sRGB is a straight line.
const FIRST_EXPONENT: u32 = 127 - 9;
static ENCODE_CURVE: LazyLock<Vec<f32>> = LazyLock::new(|| {
    (0..=(9u32 << SEGMENT_BITS))
        .map(|i| {
            let bits = (FIRST_EXPONENT << 23) + (i << (23 - SEGMENT_BITS));
            linear_to_srgb(f64::from(f32::from_bits(bits))) as f32
        })
        .collect()
});

fn encode_curve(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        return v.max(0.0) * 12.92;
    }
    if v >= 1.0 {
        return 1.0;
    }
    let bits = v.to_bits() - (FIRST_EXPONENT << 23);
    let shift = 23 - SEGMENT_BITS;
    let i = (bits >> shift) as usize;
    let t = (bits & ((1 << shift) - 1)) as f32 / (1u32 << shift) as f32;
    let table = &ENCODE_CURVE[i..i + 2];
    table[0] + (table[1] - table[0]) * t
}

impl Sample for u8 {
    const MAX: f32 = 255.0;
    fn load(src: &[u8], out: &mut [f32], _max: f32) {
        kernels::load_u8(src, out);
    }
    fn store(src: &[f32], out: &mut [u8], _max: f32) {
        kernels::store_u8(src, out);
    }
    fn to_unit(self) -> f32 {
        f32::from(self) * (1.0 / 255.0)
    }
    fn to_linear(self) -> f32 {
        DECODE_U8[usize::from(self)]
    }
    fn from_linear(v: f32) -> u8 {
        ENCODE_U8[(v * 65535.0 + 0.5).clamp(0.0, 65535.0) as usize]
    }
}

impl Sample for u16 {
    const MAX: f32 = 65535.0;
    fn load(src: &[u16], out: &mut [f32], max: f32) {
        kernels::load_u16(src, 1.0 / max, out);
    }
    fn store(src: &[f32], out: &mut [u16], max: f32) {
        kernels::store_u16(src, max, out);
    }
    fn to_unit(self) -> f32 {
        f32::from(self) * (1.0 / 65535.0)
    }
    fn to_linear(self) -> f32 {
        DECODE_U16[usize::from(self)]
    }
    fn from_linear(v: f32) -> u16 {
        (encode_curve(v) * 65535.0 + 0.5) as u16
    }
}

impl Sample for f32 {
    const MAX: f32 = 1.0;
    fn load(src: &[f32], out: &mut [f32], _max: f32) {
        out[..src.len()].copy_from_slice(src);
    }
    fn store(src: &[f32], out: &mut [f32], _max: f32) {
        out.copy_from_slice(src);
    }
    fn to_unit(self) -> f32 {
        self
    }
    fn to_linear(self) -> f32 {
        // Odd extension, so that values outside [0, 1] survive the round trip.
        srgb_to_linear(f64::from(self.abs())).copysign(f64::from(self)) as f32
    }
    fn from_linear(v: f32) -> f32 {
        linear_to_srgb(f64::from(v.abs())).copysign(f64::from(v)) as f32
    }
}

/// How stored samples map to working samples.
#[derive(Clone, Copy)]
pub(crate) struct Format {
    pub channels: usize,
    pub linear: bool,
    /// The largest stored value (1023 for 10-bit video).
    pub max: f32,
}

impl Format {
    pub fn working_channels(&self) -> usize {
        if self.channels == 1 {
            1
        } else {
            4
        }
    }

    pub fn load<T: Sample>(&self, src: &[T], out: &mut [f32]) {
        let color = |v: T| if self.linear { v.to_linear() } else { v.to_unit() };
        let n = src.len() / self.channels * self.working_channels();
        let out = &mut out[..n];
        match self.channels {
            1 if self.linear => {
                for (s, o) in src.iter().zip(out) {
                    *o = s.to_linear();
                }
            }
            1 => T::load(src, out, self.max),
            2 => {
                for (s, o) in src.chunks_exact(2).zip(out.chunks_exact_mut(4)) {
                    let a = s[1].to_unit();
                    *TryInto::<&mut [f32; 4]>::try_into(o).expect("4") =
                        [color(s[0]) * a, 0.0, 0.0, a];
                }
            }
            3 => {
                for (s, o) in src.chunks_exact(3).zip(out.chunks_exact_mut(4)) {
                    *TryInto::<&mut [f32; 4]>::try_into(o).expect("4") =
                        [color(s[0]), color(s[1]), color(s[2]), 0.0];
                }
            }
            _ => {
                for (s, o) in src.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
                    let a = s[3].to_unit();
                    *TryInto::<&mut [f32; 4]>::try_into(o).expect("4") =
                        [color(s[0]) * a, color(s[1]) * a, color(s[2]) * a, a];
                }
            }
        }
    }

    /// `scratch` is a reusable buffer.
    pub fn store<T: Sample>(&self, src: &[f32], out: &mut [T], scratch: &mut Vec<f32>) {
        if self.linear {
            match self.channels {
                1 => {
                    for (s, o) in src.iter().zip(out) {
                        *o = T::from_linear(*s);
                    }
                }
                3 => {
                    for (s, o) in src.chunks_exact(4).zip(out.chunks_exact_mut(3)) {
                        for i in 0..3 {
                            o[i] = T::from_linear(s[i]);
                        }
                    }
                }
                n => {
                    for (s, o) in src.chunks_exact(4).zip(out.chunks_exact_mut(n)) {
                        let mut alpha = [T::default()];
                        T::store(&s[3..], &mut alpha, self.max);
                        let transparent = alpha[0] == T::default() || s[3] <= 0.0;
                        for i in 0..n - 1 {
                            o[i] = if transparent {
                                T::default()
                            } else {
                                T::from_linear(s[i] / s[3])
                            };
                        }
                        o[n - 1] = alpha[0];
                    }
                }
            }
            return;
        }
        match self.channels {
            1 => T::store(src, out, self.max),
            3 => {
                scratch.clear();
                scratch.extend(src.chunks_exact(4).flat_map(|s| [s[0], s[1], s[2]]));
                T::store(scratch, out, self.max);
            }
            n => {
                scratch.clear();
                for s in src.chunks_exact(4) {
                    let a = s[3];
                    let k = if a > 0.0 { 1.0 / a } else { 0.0 };
                    scratch.extend(s[..n - 1].iter().map(|v| v * k));
                    scratch.push(a);
                }
                T::store(scratch, out, self.max);
                for o in out.chunks_exact_mut(n) {
                    if o[n - 1] == T::default() {
                        o.fill(T::default());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_survives_the_round_trip() {
        for v in 0..=255u8 {
            assert_eq!(u8::from_linear(v.to_linear()), v);
        }
        for v in 0..=65535u16 {
            assert_eq!(u16::from_linear(v.to_linear()), v);
        }
        for channels in 1..=4 {
            for linear in [false, true] {
                let format = Format { channels, linear, max: 65535.0 };
                let mut row: Vec<u16> = (0..=65535).step_by(7).collect();
                row.truncate(row.len() / 12 * 12);
                if channels == 2 || channels == 4 {
                    row.chunks_exact_mut(channels).for_each(|p| p[channels - 1] = 65535);
                }
                let mut work = vec![0.0; row.len() * 4];
                format.load(&row, &mut work);
                let n = row.len() / channels * format.working_channels();
                let mut back = vec![0u16; row.len()];
                format.store(&work[..n], &mut back, &mut Vec::new());
                assert!(row == back, "{channels} channels, linear {linear}");
            }
        }
    }
}
