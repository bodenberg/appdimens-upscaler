//! Objective quality measures between two images of the same size.

use crate::image::{ImageRef, Sample};
use crate::Error;

fn same_shape<T: Sample>(a: &ImageRef<'_, T>, b: &ImageRef<'_, T>) -> Result<(), Error> {
    if (a.width, a.height, a.channels) == (b.width, b.height, b.channels) {
        Ok(())
    } else {
        Err(Error::SizeMismatch)
    }
}

/// Peak signal-to-noise ratio in dB over all channels. Infinite for identical images;
/// above about 40 dB the difference is hard to see.
pub fn psnr<T: Sample>(a: ImageRef<'_, T>, b: ImageRef<'_, T>) -> Result<f64, Error> {
    same_shape(&a, &b)?;
    let mut sum = 0.0f64;
    for y in 0..a.height {
        for (p, q) in a.row(y).iter().zip(b.row(y)) {
            let d = f64::from(p.to_unit()) - f64::from(q.to_unit());
            sum += d * d;
        }
    }
    let mse = sum / (a.width * a.height * a.channels) as f64;
    Ok(if mse == 0.0 { f64::INFINITY } else { -10.0 * mse.log10() })
}

/// Structural similarity of the luma, from 0 to 1 (identical).
///
/// Uses 8x8 windows every 4 pixels, like the `ssim` filter of FFmpeg. Images with colour
/// are converted to BT.709 luma first. Alpha is applied over black.
pub fn ssim<T: Sample>(a: ImageRef<'_, T>, b: ImageRef<'_, T>) -> Result<f64, Error> {
    same_shape(&a, &b)?;
    // Small images: repeat the edge pixels up to one window.
    let (w, h) = (a.width.max(8), a.height.max(8));
    let (cols, rows) = (w / 4, h / 4);
    // Sums over 4x4 blocks: a, b, a*a + b*b, a*b.
    let blocks = |by: usize| -> Vec<[f64; 4]> {
        let mut out = vec![[0.0f64; 4]; cols];
        for y in by * 4..by * 4 + 4 {
            let (ra, rb) = (a.row(y.min(a.height - 1)), b.row(y.min(a.height - 1)));
            for (bx, s) in out.iter_mut().enumerate() {
                for x in bx * 4..bx * 4 + 4 {
                    let x = x.min(a.width - 1) * a.channels;
                    let p = luma(&ra[x..x + a.channels]);
                    let q = luma(&rb[x..x + a.channels]);
                    s[0] += p;
                    s[1] += q;
                    s[2] += p * p + q * q;
                    s[3] += p * q;
                }
            }
        }
        out
    };
    const C1: f64 = 0.01 * 0.01;
    const C2: f64 = 0.03 * 0.03;
    let mut total = 0.0;
    let mut previous = blocks(0);
    for by in 1..rows {
        let current = blocks(by);
        for (p, c) in previous.windows(2).zip(current.windows(2)) {
            let mut s = [0.0; 4];
            for (i, s) in s.iter_mut().enumerate() {
                *s = (p[0][i] + p[1][i] + c[0][i] + c[1][i]) / 64.0;
            }
            let [ma, mb, squares, cross] = s;
            let variances = squares - ma * ma - mb * mb;
            let covariance = cross - ma * mb;
            total += ((2.0 * ma * mb + C1) * (2.0 * covariance + C2))
                / ((ma * ma + mb * mb + C1) * (variances + C2));
        }
        previous = current;
    }
    Ok(total / ((rows - 1) * (cols - 1)) as f64)
}

fn luma<T: Sample>(p: &[T]) -> f64 {
    let v = |i: usize| f64::from(p[i].to_unit());
    match p.len() {
        1 => v(0),
        2 => v(0) * v(1),
        n => {
            let y = 0.2126 * v(0) + 0.7152 * v(1) + 0.0722 * v(2);
            if n == 4 {
                y * v(3)
            } else {
                y
            }
        }
    }
}
