//! Upload speed and time left, worked out from progress over the last few
//! seconds (so it follows a change of speed, and the pause while the
//! printer answers each chunk evens out).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How far back the speed looks.
const WINDOW: Duration = Duration::from_secs(10);
/// The shortest stretch a speed is given for.
const SHORTEST: Duration = Duration::from_secs(1);

/// Bytes sent over time.
#[derive(Debug, Clone, Default)]
pub struct SendRate {
    samples: VecDeque<(Instant, u64)>,
}

impl SendRate {
    pub fn new() -> Self {
        Self::default()
    }

    /// `done` bytes had gone at `at`. A count lower than the last (a new
    /// upload, or one started again) starts afresh.
    pub fn push(&mut self, at: Instant, done: u64) {
        if self.samples.back().is_some_and(|&(_, d)| done < d) {
            self.samples.clear();
        }
        self.samples.push_back((at, done));
        // Keep one sample from before the window, so the window is full.
        while self.samples.len() > 2 && at.duration_since(self.samples[1].0) >= WINDOW {
            self.samples.pop_front();
        }
    }

    /// Bytes a second, once there is a second's worth to go on.
    pub fn bytes_per_s(&self) -> Option<f64> {
        let (&(t0, d0), &(t1, d1)) = (self.samples.front()?, self.samples.back()?);
        let span = t1.duration_since(t0);
        (span >= SHORTEST).then(|| (d1 - d0) as f64 / span.as_secs_f64())
    }

    /// Time to send the rest of `total` at the current speed.
    pub fn time_left(&self, total: u64) -> Option<Duration> {
        let rate = self.bytes_per_s().filter(|&r| r > 0.0)?;
        let done = self.samples.back()?.1;
        Some(Duration::from_secs_f64(
            total.saturating_sub(done) as f64 / rate,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_and_time_left() {
        let t = Instant::now();
        let s = |n: u64| t + Duration::from_millis(n);
        let mut r = SendRate::new();
        r.push(s(0), 0);
        assert_eq!(r.bytes_per_s(), None, "nothing to go on yet");
        r.push(s(500), 125_000);
        assert_eq!(r.bytes_per_s(), None, "under a second");
        r.push(s(4000), 1_000_000);
        assert!((r.bytes_per_s().unwrap() - 250_000.0).abs() < 1.0);
        let left = r.time_left(3_000_000).unwrap().as_secs_f64();
        assert!((left - 8.0).abs() < 0.01, "{left}");
    }

    #[test]
    fn follows_a_change_of_speed() {
        let t = Instant::now();
        let mut r = SendRate::new();
        // 30 s at 100 kB/s, then 20 s at 1 MB/s.
        let mut done = 0;
        for i in 0..=50u64 {
            r.push(t + Duration::from_secs(i), done);
            done += if i < 30 { 100_000 } else { 1_000_000 };
        }
        let rate = r.bytes_per_s().unwrap();
        assert!((rate - 1_000_000.0).abs() < 1.0, "{rate}");
    }

    #[test]
    fn a_new_upload_starts_afresh() {
        let t = Instant::now();
        let mut r = SendRate::new();
        r.push(t, 0);
        r.push(t + Duration::from_secs(5), 5_000_000);
        r.push(t + Duration::from_secs(6), 0);
        assert_eq!(r.bytes_per_s(), None);
    }
}
