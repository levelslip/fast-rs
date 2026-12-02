use crate::Result;
use crate::cli::Options;
use crate::discovery::{FULL_SIZE, Target};
use crate::http_client::{BUFFER_SIZE, Transfer, probe};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};
use ureq::Agent;

const TICK: Duration = Duration::from_millis(200);
const RAMP: Duration = Duration::from_secs(3);
const RAMP_STEP: Duration = Duration::from_millis(600);
const MIN_TIME: Duration = Duration::from_secs(5);
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const WINDOW: usize = 10;
const INITIAL: usize = 2048;
// Keep upload ACKs frequent enough for rolling-rate early stop without counting buffered writes.
const UPLOAD_MAX_SIZE: usize = 4 * 1024 * 1024;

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

    fn max_chunk(self) -> usize {
        match self {
            Self::Download => FULL_SIZE,
            Self::Upload => UPLOAD_MAX_SIZE,
        }
    }

    fn stable_cv(self) -> f64 {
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
}

pub struct Progress {
    pub mbps: f64,
    pub loaded_ms: Option<f64>,
    pub workers: usize,
    pub bytes: u64,
    pub elapsed: Duration,
}

fn percentile(samples: &[f64], fraction: f64) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable_by(f64::total_cmp);
    let index = fraction * (sorted.len() - 1) as f64;
    let low = sorted[index.floor() as usize];
    Some(low + (sorted[index.ceil() as usize] - low) * index.fract())
}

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
    Err(format!(
        "unloaded latency: {}",
        last_error.map_or_else(|| "insufficient samples".into(), |e| e.to_string())
    )
    .into())
}

fn next_size(direction: Direction, size: usize, elapsed: Duration) -> usize {
    if size == INITIAL && elapsed < Duration::from_millis(300) {
        return 65536;
    }
    if (Duration::from_millis(300)..=Duration::from_secs(1)).contains(&elapsed) {
        return size;
    }
    let factor = (0.6 / elapsed.as_secs_f64()).clamp(0.125, 8.);
    ((size as f64 * factor) as usize).clamp(INITIAL, direction.max_chunk())
}

fn should_scale(rate: f64, previous_peak: f64, workers: usize, max_workers: usize) -> bool {
    workers < max_workers && (rate == 0.0 || rate > previous_peak * 1.04)
}

fn worker(tx: &Transfer<'_>, direction: Direction, targets: &[Target], id: usize) -> Result<()> {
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

fn mbps(bytes: u64, duration: Duration) -> f64 {
    if duration.is_zero() {
        return 0.;
    }
    bytes as f64 * 8. / duration.as_secs_f64() / 1_000_000.
}

#[derive(Default)]
struct Samples {
    deltas: VecDeque<(u64, Duration)>,
    averages: VecDeque<f64>,
}

impl Samples {
    fn push(&mut self, bytes: u64, elapsed: Duration) -> f64 {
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

    fn stable(&self, direction: Direction, elapsed: Duration) -> bool {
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

fn loaded_probes(tx: &Transfer<'_>, url: &str, sender: mpsc::Sender<f64>) -> Result<()> {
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
    let bytes = AtomicU64::new(0);
    let running = AtomicBool::new(true);
    let tx = &Transfer {
        agent: &agent,
        bytes: &bytes,
        running: &running,
        deadline: start + options.duration,
    };
    let probe_url = targets[probe_target].transfer_url(1);
    let (send, recv) = mpsc::channel();
    thread::scope(|scope| {
        let spawn = |i| scope.spawn(move || worker(tx, direction, targets, i));
        let mut workers: Vec<_> = (0..options.connections.min(2)).map(spawn).collect();
        let probes = scope.spawn(|| loaded_probes(tx, &probe_url, send));
        const FRAME: Duration = Duration::from_millis(100);
        let mut samples = Samples::default();
        let mut latencies = Vec::new();
        let mut previous = (0, start);
        let mut steady = None;
        let mut previous_ramp_rate = 0.;
        let mut next_sample = start + TICK;
        let mut next_ramp = RAMP_STEP;
        let mut rate = 0.;
        let (total, end) = loop {
            thread::sleep(FRAME.min(tx.time_left()));
            let now = Instant::now().min(tx.deadline);
            let elapsed = now - start;
            let total = bytes.load(Relaxed);
            if now >= next_sample || now >= tx.deadline {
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
            latencies.extend(recv.try_iter());
            report(Progress {
                mbps: live_rate,
                loaded_ms: latencies.last().copied(),
                workers: workers.iter().filter(|w| !w.is_finished()).count(),
                bytes: total,
                elapsed,
            });
            if elapsed >= RAMP {
                steady.get_or_insert((total, now));
            }
            if now >= tx.deadline
                || samples.stable(direction, elapsed)
                || workers.iter().all(|w| w.is_finished())
            {
                break (total, now);
            }
            if elapsed < RAMP && elapsed >= next_ramp {
                next_ramp += RAMP_STEP;
                if should_scale(
                    live_rate,
                    previous_ramp_rate,
                    workers.len(),
                    options.connections,
                ) {
                    for i in workers.len()..(workers.len() * 2).min(options.connections) {
                        workers.push(spawn(i));
                    }
                }
                previous_ramp_rate = previous_ramp_rate.max(live_rate);
            }
        };

        running.store(false, Relaxed);
        probes.thread().unpark();
        // Close active/idle phase sockets so blocked uploads abort immediately
        // instead of waiting for TCP buffers and server ACKs to drain.
        agent.clone().shutdown();
        let mut working = false;
        let mut last_error = None;
        for handle in workers {
            match handle.join().map_err(|_| "transfer worker panicked")? {
                Ok(()) => working = true,
                Err(e) => last_error = Some(e),
            }
        }
        if !working && let Some(e) = last_error {
            return Err(e);
        }
        probes
            .join()
            .map_err(|_| "latency worker panicked")?
            .map_err(|e| format!("loaded latency: {e}"))?;
        latencies.extend(recv.try_iter());
        let loaded_ms = percentile(&latencies, 0.75).ok_or("no loaded latency samples")?;
        let (base, since) = steady.unwrap_or((0, start));
        let speed = mbps(total - base, end - since);
        if speed <= 0. {
            return Err("no payload transferred during steady measurement".into());
        }
        Ok(Phase {
            mbps: speed,
            bytes: total,
            loaded_ms,
        })
    })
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
    fn measures_one_worker_through_ramp_and_steady_on_loopback() {
        use std::io::{self, BufRead, BufReader, Read, Write};
        use std::net::{TcpListener, TcpStream};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let target = Target {
            url: format!("http://{addr}/speedtest"),
            location: None,
        };
        let agent = Agent::config_builder().proxy(None).build().into();
        let done = AtomicBool::new(false);
        let result = thread::scope(|scope| {
            let done = &done;
            scope.spawn(move || {
                for conn in listener.incoming() {
                    let mut conn = conn.unwrap();
                    if done.load(Relaxed) {
                        break;
                    }
                    conn.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                    let mut req = BufReader::new(&conn);
                    let mut line = String::new();
                    req.read_line(&mut line).unwrap();
                    let length = if line.starts_with("GET ") {
                        let path = line.split_whitespace().nth(1).unwrap();
                        let bytes = path
                            .split_once("0-")
                            .map_or(FULL_SIZE, |(_, end)| end.parse::<usize>().unwrap() + 1);
                        // Shape the fixture to about 2 Mbit/s.
                        thread::sleep(Duration::from_secs_f64(bytes as f64 / 250_000.0));
                        bytes
                    } else {
                        0
                    };
                    loop {
                        line.clear();
                        if req.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                            break;
                        }
                    }
                    let _ = write!(
                        conn,
                        "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = io::copy(&mut io::repeat(1).take(length as u64), &mut conn);
                }
            });
            let targets = [target];
            let options = Options {
                duration: MIN_TIME,
                connections: 1,
                ..Options::default()
            };
            let mut max_workers = 0;
            let phase_agent: Agent = Agent::config_builder().proxy(None).build().into();
            let result = unloaded(&agent, &targets).and_then(|(target, _)| {
                measure(
                    phase_agent,
                    &targets,
                    target,
                    &options,
                    Direction::Download,
                    |p| max_workers = max_workers.max(p.workers),
                )
            });
            done.store(true, Relaxed);
            let _ = TcpStream::connect(addr);
            (result, max_workers)
        });
        let phase = result.0.unwrap();
        assert_eq!(result.1, 1);
        assert!(phase.mbps > 0. && phase.loaded_ms > 0. && phase.bytes > INITIAL as u64);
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
