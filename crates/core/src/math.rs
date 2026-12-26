//! Transcendental functions built only from IEEE basic operations and `sqrt`.
//!
//! The platform's `sin` and `pow` differ in the last bits between operating
//! systems. Everything here gives the same bits everywhere, which is what makes
//! the output of the resampler identical on every platform.

use std::f64::consts::PI;

/// Taylor coefficients of `sin(t) / t` in powers of `t * t`. The first one left out is
/// below 1e-19 at the largest `t`, pi / 2.
const SINE: [f64; 11] = {
    let mut c = [1.0; 11];
    let mut k = 1;
    while k < c.len() {
        c[k] = -c[k - 1] / ((2 * k) * (2 * k + 1)) as f64;
        k += 1;
    }
    c
};

/// `sin(pi * x)`, exactly zero at every integer.
pub(crate) fn sin_pi(x: f64) -> f64 {
    let n = (x + 0.5).floor();
    let r = x - n; // [-0.5, 0.5]
    let sign = if n.rem_euclid(2.0) == 0.0 { 1.0 } else { -1.0 };
    let t = r * PI;
    let t2 = t * t;
    let sum = t * SINE.iter().rev().fold(0.0, |acc, c| acc * t2 + c);
    sign * sum
}

/// Positive `n`-th root by Newton's method, for `x` in `(0, 1]`-like ranges.
fn root(x: f64, n: i32) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let nf = f64::from(n);
    // First guess: divide the exponent by n.
    let exponent = ((x.to_bits() >> 52) as i64 - 1023) as f64;
    let mut y = f64::from_bits((((exponent / nf).floor() as i64 + 1024) as u64) << 52);
    for _ in 0..64 {
        let mut p = 1.0;
        for _ in 0..n - 1 {
            p *= y;
        }
        let next = ((nf - 1.0) * y + x / p) / nf;
        // Newton descends monotonically from above until it converges.
        if next >= y {
            break;
        }
        y = next;
    }
    y
}

/// sRGB electro-optical transfer: encoded `[0, 1]` to linear light.
pub(crate) fn srgb_to_linear(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        let t = (v + 0.055) / 1.055;
        let t2 = t * t;
        t2 * root(t2, 5) // t^2.4
    }
}

/// Inverse of [`srgb_to_linear`].
pub(crate) fn linear_to_srgb(v: f64) -> f64 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        let s = v.sqrt();
        1.055 * (s.sqrt() * root(s, 3)) - 0.055 // v^(1/4 + 1/6) = v^(1/2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_platform_functions() {
        for i in -4000..4000 {
            let x = f64::from(i) / 1000.0;
            assert!((sin_pi(x) - (x * PI).sin()).abs() < 2e-14, "sin_pi({x})");
        }
        for i in -5..5 {
            assert_eq!(sin_pi(f64::from(i)), 0.0);
        }
        for i in 1..=20_000 {
            let x = f64::from(i) / 10_000.0;
            assert!((root(x, 5) - x.powf(0.2)).abs() < 1e-14, "fifth root of {x}");
            assert!((root(x, 3) - x.cbrt()).abs() < 1e-14, "cube root of {x}");
            let y = linear_to_srgb(x);
            assert!((srgb_to_linear(y) - x).abs() < 1e-7, "round trip {x}");
        }
    }
}
