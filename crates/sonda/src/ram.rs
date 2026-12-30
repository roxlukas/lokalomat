//! System RAM bandwidth: a STREAM-like triad on all cores (ADR 0056 §2).

use std::time::{Duration, Instant};

/// Bytes per array at full size; three arrays are used (two read, one written).
const ARRAY_BYTES: usize = 128 << 20;
/// Measurement passes; the best one counts.
const PASSES: usize = 4;

/// Measured triad bandwidth in GB/s (10^9 bytes), counting two reads, the
/// read of the written line (write-allocate) and the write per element. `ram_mb` keeps the buffers small on low-memory PCs.
pub fn measure(threads: usize, ram_mb: u64, budget: Duration) -> Option<f32> {
    // Never take more than 1/16 of RAM for the three arrays.
    let cap = (ram_mb as usize * (1 << 20) / 16 / 3).max(8 << 20);
    let bytes = ARRAY_BYTES.min(cap);
    triad(bytes / 4, threads.max(1), PASSES, budget)
}

/// `len` f32 elements per array.
pub(crate) fn triad(len: usize, threads: usize, passes: usize, budget: Duration) -> Option<f32> {
    let mut a = vec![0.0f32; len];
    let b = vec![1.0f32; len];
    let c = vec![2.0f32; len];
    let chunk = len.div_ceil(threads);
    let started = Instant::now();
    let mut best: Option<f32> = None;
    // One warm-up pass touches every page.
    for pass in 0..=passes {
        let t = Instant::now();
        std::thread::scope(|s| {
            for ((a, b), c) in a
                .chunks_mut(chunk)
                .zip(b.chunks(chunk))
                .zip(c.chunks(chunk))
            {
                s.spawn(move || {
                    for ((x, y), z) in a.iter_mut().zip(b).zip(c) {
                        *x = *y + 3.0 * *z;
                    }
                });
            }
        });
        let secs = t.elapsed().as_secs_f32();
        std::hint::black_box(&a);
        if pass > 0 && secs > 0.0 {
            let gbs = (4 * len * 4) as f32 / secs / 1e9;
            best = Some(best.map_or(gbs, |b: f32| b.max(gbs)));
        }
        if started.elapsed() > budget {
            break;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triad_gives_a_positive_number() {
        let gbs = triad(1 << 20, 2, 2, Duration::from_secs(5)).unwrap();
        assert!(gbs > 0.0);
    }

    #[test]
    fn small_ram_keeps_buffers_small() {
        // 512 MB of RAM → 10 MB arrays; still measures.
        assert!(measure(1, 512, Duration::from_secs(5)).unwrap() > 0.0);
    }
}
