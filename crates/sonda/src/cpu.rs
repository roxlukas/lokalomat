//! CPU matrix throughput: one single-threaded f32 GEMM per core at the same
//! time (ADR 0056 §2). `matrixmultiply` picks AVX2+FMA, SSE2 or NEON kernels
//! at run time, so the number shows what this CPU really does with its clocks,
//! cooling and power limits.

use std::time::{Duration, Instant};

/// Matrix side: 3 × 512² f32 = 3 MB per thread, mostly in cache like the
/// blocked kernels of llama.cpp and whisper.cpp.
const N: usize = 512;

/// Aggregate GFLOPS of `threads` cores, best of the rounds that fit in `budget`.
pub fn measure(threads: usize, budget: Duration) -> Option<f32> {
    let threads = threads.max(1);
    let started = Instant::now();
    let mut best: Option<f32> = None;
    let mut round = 0;
    while round < 2 || (started.elapsed() < budget && round < 6) {
        let t = Instant::now();
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(gemm_once);
            }
        });
        let secs = t.elapsed().as_secs_f32();
        // The first round warms caches and clocks up.
        if round > 0 && secs > 0.0 {
            let gflops = threads as f32 * REPEATS as f32 * 2.0 * (N * N * N) as f32 / secs / 1e9;
            best = Some(best.map_or(gflops, |b: f32| b.max(gflops)));
        }
        round += 1;
    }
    best
}

const REPEATS: usize = 4;

fn gemm_once() {
    let a = vec![1.0f32; N * N];
    let b = vec![0.5f32; N * N];
    let mut c = vec![0.0f32; N * N];
    for _ in 0..REPEATS {
        // SAFETY: the slices hold N×N elements and the strides describe
        // row-major N×N matrices inside them.
        unsafe {
            matrixmultiply::sgemm(
                N,
                N,
                N,
                1.0,
                a.as_ptr(),
                N as isize,
                1,
                b.as_ptr(),
                N as isize,
                1,
                0.0,
                c.as_mut_ptr(),
                N as isize,
                1,
            );
        }
    }
    std::hint::black_box(&c);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemm_gives_a_positive_number() {
        assert!(measure(1, Duration::from_millis(10)).unwrap() > 0.0);
    }
}
