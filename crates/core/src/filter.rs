use crate::math::sin_pi;

/// Interpolation kernel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Filter {
    /// Lanczos3 in both directions, the best measured general choice.
    #[default]
    Auto,
    /// Copies the nearest pixel. Whole-number upscales are reversible; made for pixel art.
    Nearest,
    /// Area average. The classic choice for large whole-number reductions.
    Box,
    /// Linear interpolation (tent).
    Bilinear,
    /// Catmull-Rom cubic: sharp, little ringing.
    CatmullRom,
    /// Mitchell-Netravali cubic: soft, almost no ringing.
    Mitchell,
    /// Windowed sinc with 2 lobes.
    Lanczos2,
    /// Windowed sinc with 3 lobes.
    Lanczos3,
}

fn cubic(x: f64, b: f64, c: f64) -> f64 {
    let x2 = x * x;
    let x3 = x2 * x;
    if x < 1.0 {
        ((12.0 - 9.0 * b - 6.0 * c) * x3 + (-18.0 + 12.0 * b + 6.0 * c) * x2 + (6.0 - 2.0 * b))
            / 6.0
    } else if x < 2.0 {
        ((-b - 6.0 * c) * x3
            + (6.0 * b + 30.0 * c) * x2
            + (-12.0 * b - 48.0 * c) * x
            + (8.0 * b + 24.0 * c))
            / 6.0
    } else {
        0.0
    }
}

fn lanczos(x: f64, lobes: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else if x < lobes {
        let pi = std::f64::consts::PI;
        lobes * sin_pi(x) * sin_pi(x / lobes) / (pi * pi * x * x)
    } else {
        0.0
    }
}

impl Filter {
    /// Every concrete filter, without [`Filter::Auto`].
    pub const ALL: [Filter; 7] = [
        Filter::Nearest,
        Filter::Box,
        Filter::Bilinear,
        Filter::CatmullRom,
        Filter::Mitchell,
        Filter::Lanczos2,
        Filter::Lanczos3,
    ];

    pub(crate) fn resolve(self) -> Filter {
        match self {
            Filter::Auto => Filter::Lanczos3,
            other => other,
        }
    }

    pub(crate) fn radius(self) -> f64 {
        match self {
            Filter::Nearest | Filter::Box => 0.5,
            Filter::Bilinear => 1.0,
            Filter::CatmullRom | Filter::Mitchell | Filter::Lanczos2 => 2.0,
            Filter::Auto | Filter::Lanczos3 => 3.0,
        }
    }

    /// Kernel value for a distance `x >= 0` in source samples.
    pub(crate) fn eval(self, x: f64) -> f64 {
        match self {
            Filter::Nearest | Filter::Box => 1.0,
            Filter::Bilinear => (1.0 - x).max(0.0),
            Filter::CatmullRom => cubic(x, 0.0, 0.5),
            Filter::Mitchell => cubic(x, 1.0 / 3.0, 1.0 / 3.0),
            Filter::Lanczos2 => lanczos(x, 2.0),
            Filter::Auto | Filter::Lanczos3 => lanczos(x, 3.0),
        }
    }
}

/// Weights of one axis: output sample `i` is the sum of
/// `source[first[i] + k] * weights[i * taps + k]`.
pub(crate) struct Axis {
    pub first: Vec<usize>,
    pub weights: Vec<f32>,
    /// Weights per output sample. Unused ones at the end are zero.
    pub taps: usize,
    pub identity: bool,
}

impl Axis {
    /// `shift` moves the sampling position, in source samples.
    pub fn new(src: usize, dst: usize, filter: Filter, shift: f64) -> Axis {
        if src == dst && shift == 0.0 {
            return Axis {
                first: (0..dst).collect(),
                weights: vec![1.0; dst],
                taps: 1,
                identity: true,
            };
        }
        let filter = filter.resolve();
        let scale = src as f64 / dst as f64;
        // A wider kernel when reducing: that is the anti-aliasing filter.
        let stretch = scale.max(1.0);
        let radius = filter.radius() * stretch;
        let mut first = Vec::with_capacity(dst);
        let mut rows: Vec<Vec<f64>> = Vec::with_capacity(dst);
        for i in 0..dst {
            let center = (i as f64 + 0.5) * scale + shift;
            let nearest = (center.floor().max(0.0) as usize).min(src - 1);
            let (mut lo, mut w) = (nearest, Vec::new());
            if filter == Filter::Box {
                // Exact overlap of [center - radius, center + radius] with each sample.
                let (a, b) = (center - radius, center + radius);
                lo = (a.floor().max(0.0) as usize).min(src - 1);
                let hi = (b.ceil().max(1.0) as usize).min(src);
                for j in lo..hi {
                    w.push(((j as f64 + 1.0).min(b) - (j as f64).max(a)).max(0.0));
                }
            } else if filter != Filter::Nearest {
                lo = ((center - radius - 0.5).ceil().max(0.0) as usize).min(src - 1);
                let hi = ((center + radius - 0.5).floor().max(0.0) as usize).min(src - 1);
                for j in lo..=hi {
                    w.push(filter.eval(((j as f64 + 0.5 - center) / stretch).abs()));
                }
            }
            // Drop zero weights at both ends, then normalize so flat areas stay flat.
            while w.last() == Some(&0.0) {
                w.pop();
            }
            let zeros = w.iter().take_while(|v| **v == 0.0).count();
            w.drain(..zeros);
            lo += zeros;
            let sum: f64 = w.iter().sum();
            if w.is_empty() || sum <= 0.0 {
                lo = nearest;
                w = vec![1.0];
            } else {
                for v in &mut w {
                    *v /= sum;
                }
            }
            first.push(lo);
            rows.push(w);
        }
        let taps = rows.iter().map(Vec::len).max().unwrap_or(1);
        let mut weights = vec![0.0; taps * dst];
        for (row, out) in rows.iter().zip(weights.chunks_exact_mut(taps)) {
            for (w, o) in row.iter().zip(out) {
                *o = *w as f32;
            }
        }
        Axis { first, weights, taps, identity: false }
    }

    /// One axis that does the work of `self` followed by `next`.
    pub fn then(&self, next: &Axis) -> Axis {
        let row = |axis: &Axis, i: usize| {
            let w = &axis.weights[i * axis.taps..][..axis.taps];
            let used = w.iter().rposition(|v| *v != 0.0).map_or(1, |p| p + 1);
            (axis.first[i], w[..used].to_vec())
        };
        let mut first = Vec::with_capacity(next.first.len());
        let mut rows = Vec::with_capacity(next.first.len());
        for i in 0..next.first.len() {
            let (start, outer) = row(next, i);
            let inner: Vec<_> = (start..start + outer.len()).map(|j| row(self, j)).collect();
            let lo = inner.iter().map(|(f, _)| *f).min().unwrap_or(0);
            let hi = inner.iter().map(|(f, w)| f + w.len()).max().unwrap_or(lo + 1);
            let mut sum = vec![0.0f64; hi - lo];
            for ((f, w), k) in inner.iter().zip(&outer) {
                for (s, w) in sum[f - lo..].iter_mut().zip(w) {
                    *s += f64::from(*w) * f64::from(*k);
                }
            }
            first.push(lo);
            rows.push(sum);
        }
        let taps = rows.iter().map(Vec::len).max().unwrap_or(1);
        let mut weights = vec![0.0; taps * rows.len()];
        for (row, out) in rows.iter().zip(weights.chunks_exact_mut(taps)) {
            for (w, o) in row.iter().zip(out) {
                *o = *w as f32;
            }
        }
        Axis { first, weights, taps, identity: false }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_sum_to_one_and_stay_in_bounds() {
        for filter in Filter::ALL {
            for (src, dst) in [(1, 9), (9, 1), (7, 13), (13, 7), (100, 200), (640, 33), (2, 3)] {
                for shift in [0.0, 0.25, -0.25] {
                    let axis = Axis::new(src, dst, filter, shift);
                    for i in 0..dst {
                        let w = &axis.weights[i * axis.taps..][..axis.taps];
                        let sum: f32 = w.iter().sum();
                        assert!((sum - 1.0).abs() < 1e-5, "{filter:?} {src}->{dst} {sum}");
                        let used = w.iter().rposition(|v| *v != 0.0).unwrap();
                        assert!(axis.first[i] + used < src, "{filter:?} {src}->{dst}");
                    }
                }
            }
        }
    }
}
