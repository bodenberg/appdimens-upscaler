//! Times the two hot loops of the core in Rust, C and assembly, and checks that all of
//! them return the same bits.

#[path = "../../../crates/core/src/kernels.rs"]
#[allow(dead_code)]
mod kernels;

use std::hint::black_box;
use std::time::Instant;

extern "C" {
    fn c_vertical(r: *const f32, o: *const usize, w: *const f32, t: usize, out: *mut f32, n: usize);
    fn asm_vertical(
        r: *const f32,
        o: *const usize,
        w: *const f32,
        t: usize,
        out: *mut f32,
        n: usize,
    );
    fn c_horizontal4(
        s: *const f32,
        f: *const usize,
        w: *const f32,
        t: usize,
        out: *mut f32,
        n: usize,
    );
}

/// Best time of many runs, in microseconds.
fn time(mut work: impl FnMut()) -> f64 {
    (0..3000)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed().as_secs_f64() * 1e6
        })
        .fold(f64::INFINITY, f64::min)
}

fn main() {
    assert!(std::arch::is_x86_feature_detected!("avx2"), "this comparison needs AVX2");
    let (width, taps) = (3840, 6);
    let line = width * 4;
    let ring: Vec<f32> = (0..line * taps).map(|i| (i * 7919 % 1000) as f32 / 1000.0).collect();
    let rows: Vec<usize> = (0..taps).map(|k| k * line).collect();
    let w = [0.02f32, -0.12, 0.6, 0.6, -0.12, 0.02];
    let first: Vec<usize> = (0..width).map(|x| x / 2).collect();
    let weights: Vec<f32> = (0..width).flat_map(|_| w).collect();
    let (mut a, mut b, mut c) = (vec![0.0f32; line], vec![0.0f32; line], vec![0.0f32; line]);

    // SAFETY: AVX2 was checked, and every buffer holds what the loops read and write.
    unsafe {
        println!("vertical, one 3840-pixel RGBA row, 6 taps (best time, microseconds)");
        println!("  Rust {:7.2}", time(|| kernels::vertical(black_box(&ring), &rows, &w, &mut a)));
        println!(
            "  C    {:7.2}",
            time(|| c_vertical(
                black_box(ring.as_ptr()),
                rows.as_ptr(),
                w.as_ptr(),
                taps,
                b.as_mut_ptr(),
                line
            ))
        );
        println!(
            "  asm  {:7.2}",
            time(|| asm_vertical(
                black_box(ring.as_ptr()),
                rows.as_ptr(),
                w.as_ptr(),
                taps,
                c.as_mut_ptr(),
                line
            ))
        );
        assert!(a == b, "C differs from Rust");
        assert!(a == c, "assembly differs from Rust");
        println!("horizontal, one 3840-pixel RGBA row, 6 taps");
        println!(
            "  Rust {:7.2}",
            time(|| kernels::horizontal_rgba(black_box(&ring), &first, &weights, taps, &mut a))
        );
        println!(
            "  C    {:7.2}",
            time(|| c_horizontal4(
                black_box(ring.as_ptr()),
                first.as_ptr(),
                weights.as_ptr(),
                taps,
                b.as_mut_ptr(),
                width
            ))
        );
        assert!(a == b, "C differs from Rust");
    }
    println!("all results are bit-identical");
}
