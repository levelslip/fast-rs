mod stats;

pub use stats::{Direction, INITIAL, MIN_TIME, Phase, Progress, StopReason};

use crate::cli::Options;
use crate::discovery::Target;
use crate::http_client::{BUFFER_SIZE, Transfer, probe};
use crate::{Error, Result};
use stats::{
    PROBE_TIMEOUT, RAMP, RAMP_STEP, Samples, TICK, mbps, next_size, percentile, should_scale,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};
use ureq::Agent;

// Keep the same latency target for idle, download and upload probes.
pub fn unloaded(agent: &Agent, targets: &[Target]) -> Result<(usize, f64)> {
    let mut last_error = None;
    for (index, target) in targets.iter().enumerate() {
        let url = target.transfer_url(1);
        match probe(agent, &url, PROBE_TIMEOUT) {
            Ok(first) => {
                let mut samples = vec![first];
                for _ in 1..5 {
                    if let Ok(ms) = probe(agent, &url, PROBE_TIMEOUT) {
                        samples.push(ms);
                    }
                }
                if samples.len() >= 3 {
                    return Ok((index, percentile(&samples, 0.1).unwrap()));
                }
            }
            Err(e) => last_error = Some(e),
        }
    }
    Err(Error::Measurement(format!(
        "unloaded latency: {}",
        last_error.map_or_else(|| "insufficient samples".into(), |e| e.to_string())
    )))
}

struct MeasureState {
    agent: Agent,
    targets: Vec<Target>,
    bytes: AtomicU64,
    running: AtomicBool,
    deadline: Instant,
}

impl MeasureState {
    fn transfer(&self) -> Transfer<'_> {
        Transfer {
            agent: &self.agent,
            bytes: &self.bytes,
            running: &self.running,
            deadline: self.deadline,
        }
    }
}

#[derive(Default)]
struct WorkerSummary {
    finished: usize,
    working: bool,
    last_error: Option<Error>,
}

impl WorkerSummary {
    fn record(&mut self, result: Result<()>) {
        self.finished += 1;
        match result {
            Ok(()) => self.working = true,
            Err(e) => self.last_error = Some(e),
        }
    }

    fn drain_ready(&mut self, rx: &mpsc::Receiver<Result<()>>) {
        while let Ok(res) = rx.try_recv() {
            self.record(res);
        }
    }

    fn wait_remaining(&mut self, rx: &mpsc::Receiver<Result<()>>, spawned: usize, until: Instant) {
        while self.finished < spawned {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match rx.recv_timeout(left) {
                Ok(res) => self.record(res),
                Err(_) => break,
            }
        }
    }
}

fn worker(state: &MeasureState, direction: Direction, id: usize) -> Result<()> {
    let tx = state.transfer();
    let targets = &state.targets;
    let mut target = id % targets.len();
    let mut size = INITIAL;
    let mut failures = 0;
    let mut buf = matches!(direction, Direction::Download).then(|| vec![0; BUFFER_SIZE]);
    while tx.active() {
        let start = Instant::now();
        let url = targets[target].transfer_url(size);
        let result = match direction {
            Direction::Download => tx.download(&url, size, buf.as_deref_mut().unwrap()),
            Direction::Upload => tx.upload(&url, size),
        };
        match result {
            Ok(()) => {
                size = next_size(direction, size, start.elapsed());
                failures = 0;
            }
            Err(_) if !tx.active() => break,
            Err(e) => {
                failures += 1;
                if failures >= targets.len().max(2) {
                    return Err(e);
                }
                target = (target + 1) % targets.len();
                size = INITIAL;
                thread::sleep(TICK.min(tx.time_left()));
            }
        }
    }
    Ok(())
}

fn loaded_probes(state: &MeasureState, url: &str, sender: mpsc::Sender<f64>) -> Result<()> {
    let tx = state.transfer();
    let mut any = false;
    let mut last_error = None;
    let mut next = Instant::now() + TICK;
    while tx.active() {
        let now = Instant::now();
        if now < next {
            thread::park_timeout((next - now).min(tx.time_left()));
            continue;
        }
        next = now + Duration::from_secs(1);
        match probe(tx.agent, url, PROBE_TIMEOUT.min(tx.time_left())) {
            Ok(ms) if tx.active() => {
                any = true;
                let _ = sender.send(ms);
            }
            Ok(_) => (),
            Err(e) if tx.active() => last_error = Some(e),
            Err(_) => (),
        }
    }
    if !any && let Some(error) = last_error {
        return Err(error);
    }
    Ok(())
}

pub fn measure(
    agent: Agent,
    targets: &[Target],
    probe_target: usize,
    options: &Options,
    direction: Direction,
    mut report: impl FnMut(Progress),
) -> Result<Phase> {
    let start = Instant::now();
    let state = Arc::new(MeasureState {
        agent,
        targets: targets.to_vec(),
        bytes: AtomicU64::new(0),
        running: AtomicBool::new(true),
        deadline: start + options.duration,
    });
    let probe_url = state.targets[probe_target].transfer_url(1);
    let (send, recv) = mpsc::channel();
    let (worker_tx, worker_rx) = mpsc::channel();
    let (probe_tx, probe_rx) = mpsc::channel();
    let spawn_worker = |i: usize| {
        let worker_state = Arc::clone(&state);
        let done = worker_tx.clone();
        thread::spawn(move || {
            let _ = done.send(worker(&worker_state, direction, i));
        });
    };
    let mut spawned = options.connections.min(2);
    for i in 0..spawned {
        spawn_worker(i);
    }
    let probe_state = Arc::clone(&state);
    let probes = thread::spawn(move || {
        let _ = probe_tx.send(loaded_probes(&probe_state, &probe_url, send));
    });

    const FRAME: Duration = Duration::from_millis(100);
    let mut samples = Samples::default();
    let mut summary = WorkerSummary::default();
    let mut latencies = Vec::new();
    let mut previous = (0, start);
    let mut steady = None;
    let mut previous_ramp_rate = 0.;
    let mut next_sample = start + TICK;
    let mut next_ramp = RAMP_STEP;
    let mut rate = 0.;
    let (total, end, stop_reason) = loop {
        thread::sleep(FRAME.min(state.deadline.saturating_duration_since(Instant::now())));
        let now = Instant::now().min(state.deadline);
        let elapsed = now - start;
        let total = state.bytes.load(Relaxed);
        if now >= next_sample || now >= state.deadline {
            rate = samples.push(total - previous.0, now - previous.1);
            previous = (total, now);
            while next_sample <= now {
                next_sample += TICK;
            }
        }
        let live_rate = if previous.1 == start {
            mbps(total, elapsed)
        } else {
            rate
        };
        summary.drain_ready(&worker_rx);
        latencies.extend(recv.try_iter());
        report(Progress {
            mbps: live_rate,
            loaded_ms: latencies.last().copied(),
            workers: spawned.saturating_sub(summary.finished),
            bytes: total,
            elapsed,
        });
        if elapsed >= RAMP {
            steady.get_or_insert((total, now));
        }
        let stop_reason = if now >= state.deadline {
            Some(StopReason::DurationLimit)
        } else if samples.stable(direction, elapsed) {
            Some(StopReason::Stable)
        } else if summary.finished == spawned {
            Some(StopReason::WorkersExited)
        } else {
            None
        };
        if let Some(stop_reason) = stop_reason {
            break (total, now, stop_reason);
        }
        if elapsed < RAMP && elapsed >= next_ramp {
            next_ramp += RAMP_STEP;
            if should_scale(live_rate, previous_ramp_rate, spawned, options.connections) {
                let target_count = (spawned * 2).min(options.connections);
                for i in spawned..target_count {
                    spawn_worker(i);
                }
                spawned = target_count;
            }
            previous_ramp_rate = previous_ramp_rate.max(live_rate);
        }
    };

    state.running.store(false, Relaxed);
    probes.thread().unpark();
    // Close sockets so blocked transfers abort on POSIX; Windows Winsock recv()
    // may ignore shutdown(SD_BOTH), so bound the post-phase join when data exists.
    state.agent.clone().shutdown();
    let has_valid_data = total > 0 && !latencies.is_empty();
    let grace = if has_valid_data {
        Duration::from_millis(50)
    } else {
        Duration::from_secs(5)
    };
    let wait_until = Instant::now() + grace;
    summary.wait_remaining(&worker_rx, spawned, wait_until);
    if summary.finished == spawned
        && !summary.working
        && let Some(e) = summary.last_error
    {
        return Err(e);
    }
    let probe_left = wait_until.saturating_duration_since(Instant::now());
    if let Ok(Err(e)) = probe_rx.recv_timeout(probe_left)
        && !has_valid_data
    {
        return Err(Error::Measurement(format!("loaded latency: {e}")));
    }
    latencies.extend(recv.try_iter());
    let loaded_ms = percentile(&latencies, 0.75)
        .ok_or_else(|| Error::Measurement("no loaded latency samples".into()))?;
    let (base, since) = steady.unwrap_or((0, start));
    let speed = mbps(total - base, end - since);
    if speed <= 0. {
        return Err(Error::Measurement(
            "no payload transferred during steady measurement".into(),
        ));
    }
    Ok(Phase {
        mbps: speed,
        bytes: total,
        loaded_ms,
        elapsed: end.duration_since(start),
        workers_spawned: spawned,
        stop_reason,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_wait_honors_grace_bound_and_collects_errors() {
        let (tx, rx) = mpsc::channel::<Result<()>>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let blocked = thread::spawn(move || {
            let _ = release_rx.recv();
            let _ = tx.send(Ok(()));
        });
        let mut summary = WorkerSummary::default();
        let started = Instant::now();
        summary.wait_remaining(&rx, 1, started + Duration::from_millis(40));
        assert_eq!(summary.finished, 0);
        assert!(started.elapsed() < Duration::from_millis(400));
        let _ = release_tx.send(());
        blocked.join().unwrap();

        let (err_tx, err_rx) = mpsc::channel();
        err_tx.send(Err(Error::Transfer("boom".into()))).unwrap();
        let mut failing = WorkerSummary::default();
        failing.wait_remaining(&err_rx, 1, Instant::now() + Duration::from_secs(1));
        assert_eq!(failing.finished, 1);
        assert!(!failing.working);
        assert_eq!(failing.last_error.unwrap().to_string(), "boom");
    }
}
