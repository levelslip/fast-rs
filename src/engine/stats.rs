use crate::discovery::FULL_SIZE;
use std::collections::VecDeque;
use std::time::Duration;

pub(super) const TICK: Duration = Duration::from_millis(200);
pub(super) const RAMP: Duration = Duration::from_secs(3);
pub(super) const RAMP_STEP: Duration = Duration::from_millis(600);
pub const MIN_TIME: Duration = Duration::from_secs(5);
pub(super) const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
pub(super) const WINDOW: usize = 10;
pub const INITIAL: usize = 2048;
// Keep upload ACKs frequent enough for rolling-rate early stop without counting buffered writes.
pub(super) const UPLOAD_MAX_SIZE: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Download,
    Upload,
}

impl Direction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Download => "Download",
            Self::Upload => "Upload",
        }
    }

    pub(super) fn max_chunk(self) -> usize {
        match self {
            Self::Download => FULL_SIZE,
            Self::Upload => UPLOAD_MAX_SIZE,
        }
    }

    pub(super) fn stable_cv(self) -> f64 {
        match self {
            Self::Download => 0.04,
            Self::Upload => 0.08,
        }
    }
}

pub struct Phase {
    pub mbps: f64,
    pub bytes: u64,
    pub loaded_ms: f64,
    pub elapsed: Duration,
    pub workers_spawned: usize,
    pub stop_reason: StopReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    Stable,
    DurationLimit,
    WorkersExited,
}

impl StopReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::DurationLimit => "duration_limit",
            Self::WorkersExited => "workers_exited",
        }
    }
}

pub struct Progress {
    pub mbps: f64,
    pub loaded_ms: Option<f64>,
    pub workers: usize,
    pub bytes: u64,
    pub elapsed: Duration,
}

pub(super) fn percentile(samples: &[f64], fraction: f64) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable_by(f64::total_cmp);
    let index = fraction * (sorted.len() - 1) as f64;
    let low = sorted[index.floor() as usize];
    Some(low + (sorted[index.ceil() as usize] - low) * index.fract())
}

pub(super) fn next_size(direction: Direction, size: usize, elapsed: Duration) -> usize {
    if size == INITIAL && elapsed < Duration::from_millis(300) {
        return 65536;
    }
    if (Duration::from_millis(300)..=Duration::from_secs(1)).contains(&elapsed) {
        return size;
    }
    let factor = (0.6 / elapsed.as_secs_f64()).clamp(0.125, 8.);
    ((size as f64 * factor) as usize).clamp(INITIAL, direction.max_chunk())
}

pub(super) fn should_scale(
    rate: f64,
    previous_peak: f64,
    workers: usize,
    max_workers: usize,
) -> bool {
    workers < max_workers && (rate == 0.0 || rate > previous_peak * 1.04)
}

pub(super) fn mbps(bytes: u64, duration: Duration) -> f64 {
    if duration.is_zero() {
        return 0.;
    }
    bytes as f64 * 8. / duration.as_secs_f64() / 1_000_000.
}

#[derive(Default)]
pub(super) struct Samples {
    deltas: VecDeque<(u64, Duration)>,
    averages: VecDeque<f64>,
}

impl Samples {
    pub(super) fn push(&mut self, bytes: u64, elapsed: Duration) -> f64 {
        self.deltas.push_back((bytes, elapsed));
        if self.deltas.len() > WINDOW {
            self.deltas.pop_front();
        }
        let (bytes, duration) = self
            .deltas
            .iter()
            .copied()
            .fold((0, Duration::ZERO), |(b, t), (n, dt)| (b + n, t + dt));
        let rate = mbps(bytes, duration);
        if self.deltas.len() == WINDOW {
            self.averages.push_back(rate);
            if self.averages.len() > WINDOW {
                self.averages.pop_front();
            }
        }
        rate
    }

    pub(super) fn stable(&self, direction: Direction, elapsed: Duration) -> bool {
        if elapsed < MIN_TIME || self.averages.len() < WINDOW {
            return false;
        }
        let mean = self.averages.iter().sum::<f64>() / WINDOW as f64;
        let variance = self
            .averages
            .iter()
            .map(|v| (v - mean).powi(2))
            .sum::<f64>()
            / WINDOW as f64;
        mean > 0. && variance.sqrt() / mean < direction.stable_cv()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_latency_percentiles() {
        assert_eq!(percentile(&[], 0.1), None);
        assert_eq!(percentile(&[41.], 0.1), Some(41.));
        assert_eq!(percentile(&[40., 10., 30., 20., 50.], 0.1), Some(14.));
        assert_eq!(percentile(&[20., 90., 70., 10.], 0.75), Some(75.));
    }

    #[test]
    fn rolling_rate_is_time_weighted_and_forgets_old_samples() {
        let mut window = Samples::default();
        window.push(1_000_000, Duration::from_millis(500));
        assert_eq!(window.push(0, Duration::from_millis(500)), 8.);
        for _ in 0..WINDOW {
            window.push(25000, TICK);
        }
        assert_eq!(window.averages.back(), Some(&1.));
    }

    #[test]
    fn early_stop_requires_history_time_and_stability() {
        let mut window = Samples::default();
        for _ in 0..10 {
            window.push(0, TICK);
        }
        assert!(!window.stable(Direction::Download, MIN_TIME));
        for _ in 0..20 {
            window.push(0, TICK);
        }
        assert!(!window.stable(Direction::Download, MIN_TIME));
        for _ in 0..20 {
            window.push(20000, TICK);
        }
        assert!(!window.stable(Direction::Download, MIN_TIME - TICK));
        assert!(window.stable(Direction::Download, MIN_TIME));
        window.push(200000, TICK);
        assert!(!window.stable(Direction::Download, MIN_TIME));

        // Upload tolerates slightly higher ACK-quantized variance than Download.
        let mut upload_window = Samples::default();
        for i in 0..20 {
            let bytes = if i % 2 == 0 { 19_000 } else { 21_000 };
            upload_window.push(bytes, TICK);
        }
        assert!(upload_window.stable(Direction::Upload, MIN_TIME));
    }

    #[test]
    fn chunk_adaptation_respects_bounds() {
        assert_eq!(next_size(Direction::Download, INITIAL, TICK), 65536);
        assert_eq!(next_size(Direction::Download, 65536, TICK * 3), 65536);
        assert_eq!(
            next_size(Direction::Download, INITIAL, Duration::from_secs(5)),
            INITIAL
        );
        assert_eq!(next_size(Direction::Download, FULL_SIZE, TICK), FULL_SIZE);
        assert_eq!(
            next_size(Direction::Upload, FULL_SIZE, TICK),
            UPLOAD_MAX_SIZE
        );
    }

    #[test]
    fn worker_ramp_scales_from_zero_and_respects_peak() {
        assert!(should_scale(0.0, 0.0, 2, 8));
        assert!(should_scale(10.5, 10.0, 4, 8));
        assert!(!should_scale(10.3, 10.0, 4, 8));
        assert!(!should_scale(20.0, 10.0, 8, 8));
    }
}
