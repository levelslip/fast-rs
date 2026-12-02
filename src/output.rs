use crate::Result;
use crate::cli::Options;
use crate::discovery::{Client, Discovery, Location};
use crate::engine::{Direction, Phase, Progress};
use serde::Serialize;
use std::io::{self, IsTerminal, Write};

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const SPARKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const SPARK_LEN: usize = 8;

pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1_000 {
        format!("{bytes} B")
    } else if bytes < 1_000_000 {
        format!("{:.1} KB", bytes as f64 / 1_000.0)
    } else if bytes < 1_000_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else {
        format!("{:.2} GB", bytes as f64 / 1_000_000_000.0)
    }
}

fn format_sparkline(history: &[f64]) -> String {
    let slice = &history[history.len().saturating_sub(SPARK_LEN)..];
    let max = slice.iter().copied().fold(0.0_f64, f64::max);
    let mut out = String::with_capacity(SPARK_LEN * 3);
    for _ in 0..SPARK_LEN.saturating_sub(slice.len()) {
        out.push(' ');
    }
    for &v in slice {
        let idx = if max <= 0.0 {
            0
        } else {
            ((v / max) * (SPARKS.len() - 1) as f64).round() as usize
        };
        out.push(SPARKS[idx.min(SPARKS.len() - 1)]);
    }
    out
}

fn format_progress(
    frame: usize,
    direction: Direction,
    value: &Progress,
    history: &[f64],
) -> String {
    let accent = match direction {
        Direction::Download => "\x1b[36m",
        Direction::Upload => "\x1b[32m",
    };
    let spin = SPINNER[frame % SPINNER.len()];
    let spark = format_sparkline(history);
    let ms = value
        .loaded_ms
        .map_or_else(|| "…".into(), |ms| format!("{ms:.1} ms"));
    let transferred = format_bytes(value.bytes);
    let secs = value.elapsed.as_secs_f64();
    format!(
        "{accent}{spin}\x1b[0m {:<8}  {accent}{spark}\x1b[0m   \x1b[1m{:>6.2}\x1b[0m Mbps  \x1b[2m{ms} · {transferred} · {secs:.1}s · {}w\x1b[0m",
        direction.label(),
        value.mbps,
        value.workers
    )
}

fn format_live_frame(text: &str, hide_cursor: bool) -> String {
    let cursor = if hide_cursor { "\x1b[?25l" } else { "" };
    format!("\x1b[?2026h{cursor}\r{text}\x1b[K\x1b[?2026l")
}

fn write_stderr(bytes: &[u8]) {
    let mut err = io::stderr().lock();
    let _ = err.write_all(bytes);
    let _ = err.flush();
}

pub struct Display {
    live: bool,
    dirty: bool,
    frame: usize,
    history: Vec<f64>,
    last_direction: Option<Direction>,
}

impl Display {
    pub fn new(options: &Options) -> Self {
        Self {
            live: !options.quiet
                && !options.json
                && io::stdout().is_terminal()
                && io::stderr().is_terminal(),
            dirty: false,
            frame: 0,
            history: Vec::with_capacity(SPARK_LEN),
            last_direction: None,
        }
    }

    pub fn is_live(&self) -> bool {
        self.live
    }

    fn draw(&mut self, text: &str) {
        // Emit one atomic write overwriting from col 0 before erasing trailing cells
        // so Windows Console/PowerShell never paints a blank line mid-frame.
        let frame = format_live_frame(text, !self.dirty);
        self.dirty = true;
        write_stderr(frame.as_bytes());
    }

    pub fn status(&mut self, message: &str) {
        if self.live {
            let spin = SPINNER[self.frame % SPINNER.len()];
            self.frame += 1;
            let text = format!("\x1b[36m{spin}\x1b[0m {message}");
            self.draw(&text);
        }
    }

    pub fn progress(&mut self, direction: Direction, value: Progress) {
        if self.live {
            if self.last_direction != Some(direction) {
                self.history.clear();
                self.last_direction = Some(direction);
            }
            if self.frame.is_multiple_of(2) || self.history.is_empty() {
                if self.history.len() == SPARK_LEN {
                    self.history.remove(0);
                }
                self.history.push(value.mbps);
            }
            let line = format_progress(self.frame, direction, &value, &self.history);
            self.frame += 1;
            self.draw(&line);
        }
    }

    pub fn clear(&mut self) {
        if self.live && self.dirty {
            write_stderr(b"\x1b[?2026h\r\x1b[2K\x1b[0m\x1b[?25h\x1b[?2026l");
            self.dirty = false;
        }
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        self.clear();
    }
}

pub fn servers(data: &Discovery) -> Vec<String> {
    let mut locations = Vec::new();
    for label in data
        .targets
        .iter()
        .filter_map(|t| t.location.as_ref())
        .map(Location::label)
    {
        if !label.is_empty() && !locations.contains(&label) {
            locations.push(label);
        }
    }
    locations
}

fn write_discovery_rows(
    client: &Client,
    servers: &[String],
    out: &mut impl Write,
) -> io::Result<()> {
    writeln!(
        out,
        "ISP       {}",
        client.isp.as_deref().unwrap_or("unknown")
    )?;
    if !servers.is_empty() {
        writeln!(out, "Servers   {}", servers.join(" · "))?;
    }
    out.flush()
}

fn write_idle_row(idle_ms: f64, out: &mut impl Write) -> io::Result<()> {
    writeln!(out, "Idle      {idle_ms:.1} ms")?;
    out.flush()
}

fn write_phase_row(
    direction: Direction,
    mbps: f64,
    loaded_ms: f64,
    bytes: u64,
    out: &mut impl Write,
) -> io::Result<()> {
    writeln!(
        out,
        "{:<10}{mbps:.2} Mbps   loaded {loaded_ms:.1} ms   {}",
        direction.label(),
        format_bytes(bytes)
    )?;
    out.flush()
}

pub fn write_discovery(data: &Discovery, mut out: impl Write) -> Result<()> {
    write_discovery_rows(&data.client, &servers(data), &mut out)?;
    Ok(())
}

pub fn write_idle(idle_ms: f64, mut out: impl Write) -> Result<()> {
    write_idle_row(idle_ms, &mut out)?;
    Ok(())
}

pub fn write_phase(direction: Direction, phase: &Phase, mut out: impl Write) -> Result<()> {
    write_phase_row(
        direction,
        phase.mbps,
        phase.loaded_ms,
        phase.bytes,
        &mut out,
    )?;
    Ok(())
}

#[derive(Serialize)]
pub struct Report<'a> {
    pub client: &'a Client,
    pub servers: Vec<String>,
    pub download_mbps: f64,
    pub upload_mbps: Option<f64>,
    pub unloaded_latency_ms: f64,
    pub loaded_latency_ms: f64,
    pub upload_loaded_latency_ms: Option<f64>,
    pub download_bytes: u64,
    pub upload_bytes: Option<u64>,
}

impl<'a> Report<'a> {
    pub fn new(data: &'a Discovery, unloaded_ms: f64, down: Phase, up: Option<Phase>) -> Self {
        Self {
            client: &data.client,
            servers: servers(data),
            download_mbps: down.mbps,
            download_bytes: down.bytes,
            unloaded_latency_ms: unloaded_ms,
            loaded_latency_ms: down.loaded_ms,
            upload_mbps: up.as_ref().map(|p| p.mbps),
            upload_bytes: up.as_ref().map(|p| p.bytes),
            upload_loaded_latency_ms: up.map(|p| p.loaded_ms),
        }
    }

    pub fn write(&self, options: &Options, mut out: impl Write) -> Result<()> {
        if options.json {
            serde_json::to_writer(&mut out, self)?;
            writeln!(out)?;
        } else if options.quiet {
            write!(
                out,
                "Download {:.2} Mbps | Idle {:.1} ms | Loaded {:.1} ms",
                self.download_mbps, self.unloaded_latency_ms, self.loaded_latency_ms
            )?;
            if let (Some(up), Some(ms)) = (self.upload_mbps, self.upload_loaded_latency_ms) {
                write!(out, " | Upload {up:.2} Mbps | Upload loaded {ms:.1} ms")?;
            }
            writeln!(out)?;
        } else {
            write_discovery_rows(self.client, &self.servers, &mut out)?;
            write_idle_row(self.unloaded_latency_ms, &mut out)?;
            write_phase_row(
                Direction::Download,
                self.download_mbps,
                self.loaded_latency_ms,
                self.download_bytes,
                &mut out,
            )?;
            if let (Some(up), Some(ms), Some(bytes)) = (
                self.upload_mbps,
                self.upload_loaded_latency_ms,
                self.upload_bytes,
            ) {
                write_phase_row(Direction::Upload, up, ms, bytes, &mut out)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_human_quiet_and_structured_results() {
        let data: Discovery = serde_json::from_str(r#"{"client":{"isp":"Test ISP"},"targets":[{"url":"","location":{"city":"Lab","country":"ID"}},{"url":"","location":{"city":"Lab","country":"ID"}}]}"#).unwrap();
        let phase = || Phase {
            mbps: 10.0,
            bytes: 100,
            loaded_ms: 4.0,
        };
        let mut opts = Options::default();
        let render = |report: &Report, opts: &Options| {
            let mut bytes = Vec::new();
            report.write(opts, &mut bytes).unwrap();
            String::from_utf8(bytes).unwrap()
        };
        let report = Report::new(&data, 2.0, phase(), Some(phase()));
        assert_eq!(report.servers, ["Lab, ID"]);
        let text = render(&report, &opts);
        assert!(text.contains("Test ISP") && text.contains("Upload"));
        let mut streamed = Vec::new();
        write_discovery(&data, &mut streamed).unwrap();
        write_idle(2.0, &mut streamed).unwrap();
        write_phase(Direction::Download, &phase(), &mut streamed).unwrap();
        write_phase(Direction::Upload, &phase(), &mut streamed).unwrap();
        assert_eq!(String::from_utf8(streamed).unwrap(), text);
        opts.quiet = true;
        let text = render(&report, &opts);
        assert_eq!(text.lines().count(), 1);
        assert!(!text.contains('\x1b'));
        opts.json = true;
        let json: serde_json::Value = serde_json::from_str(&render(&report, &opts)).unwrap();
        assert_eq!(json["upload_bytes"], 100);
        assert_eq!(json["loaded_latency_ms"], 4.);
        let download_only = Report::new(&data, 2.0, phase(), None);
        let json: serde_json::Value = serde_json::from_str(&render(&download_only, &opts)).unwrap();
        for key in ["upload_mbps", "upload_loaded_latency_ms", "upload_bytes"] {
            assert!(json[key].is_null());
        }
    }

    #[test]
    fn formats_human_bytes_and_compact_progress_line() {
        assert_eq!(format_bytes(100), "100 B");
        assert_eq!(format_bytes(15_400), "15.4 KB");
        assert_eq!(format_bytes(57_250_225), "57.3 MB");
        assert_eq!(format_bytes(1_500_000_000), "1.50 GB");

        let line = format_progress(
            3,
            Direction::Download,
            &Progress {
                mbps: 75.23,
                loaded_ms: Some(21.2),
                workers: 8,
                bytes: 57_250_225,
                elapsed: std::time::Duration::from_secs(7),
            },
            &[12.0, 35.0, 58.0, 75.23],
        );
        let plain: String = {
            let mut out = String::new();
            let mut chars = line.chars();
            while let Some(c) = chars.next() {
                if c == '\x1b' {
                    for esc in chars.by_ref() {
                        if esc == 'm' {
                            break;
                        }
                    }
                } else {
                    out.push(c);
                }
            }
            out
        };
        assert!(plain.contains("Download") && plain.contains("75.23 Mbps"));
        assert!(plain.contains("21.2 ms") && plain.contains("57.3 MB"));
        assert!(plain.contains("7.0s") && plain.contains('█'));
        assert!(plain.chars().count() < 80, "line too wide: {plain}");

        let first = format_live_frame("hello", true);
        assert_eq!(first, "\x1b[?2026h\x1b[?25l\rhello\x1b[K\x1b[?2026l");
        let next = format_live_frame("hi", false);
        assert_eq!(next, "\x1b[?2026h\rhi\x1b[K\x1b[?2026l");
    }
}
