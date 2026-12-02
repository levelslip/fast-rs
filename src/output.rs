use crate::Result;
use crate::cli::Options;
use crate::discovery::{Client, Discovery, Location};
use crate::engine::{Direction, Phase, Progress};
use serde::Serialize;
use std::io::{self, IsTerminal, Write};

pub struct Display {
    live: bool,
    frame: usize,
}

impl Display {
    pub fn new(options: &Options) -> Self {
        Self {
            live: !options.quiet
                && !options.json
                && io::stdout().is_terminal()
                && io::stderr().is_terminal(),
            frame: 0,
        }
    }

    pub fn is_live(&self) -> bool {
        self.live
    }

    pub fn status(&self, message: &str) {
        if self.live {
            eprintln!("{message}");
        }
    }

    pub fn progress(&mut self, direction: Direction, value: Progress) {
        if self.live {
            let spinner = ["|", "/", "-", "\\"];
            let ms = value
                .loaded_ms
                .map_or_else(|| "…".into(), |ms| format!("{ms:.1} ms"));
            eprint!(
                "\r\x1b[2K{} {}  {:.2} Mbps   loaded {}   {} workers",
                spinner[self.frame % 4],
                direction.label(),
                value.mbps,
                ms,
                value.workers
            );
            let _ = io::stderr().flush();
            self.frame += 1;
        }
    }

    pub fn clear(&self) {
        if self.live {
            eprint!("\r\x1b[2K");
        }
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
            writeln!(
                out,
                "ISP       {}",
                self.client.isp.as_deref().unwrap_or("unknown")
            )?;
            if !self.servers.is_empty() {
                writeln!(out, "Servers   {}", self.servers.join(" · "))?;
            }
            writeln!(out, "Idle      {:.1} ms", self.unloaded_latency_ms)?;
            writeln!(
                out,
                "Download  {:.2} Mbps   loaded {:.1} ms   {} bytes",
                self.download_mbps, self.loaded_latency_ms, self.download_bytes
            )?;
            if let (Some(up), Some(ms), Some(bytes)) = (
                self.upload_mbps,
                self.upload_loaded_latency_ms,
                self.upload_bytes,
            ) {
                writeln!(
                    out,
                    "Upload    {up:.2} Mbps   loaded {ms:.1} ms   {bytes} bytes"
                )?;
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
}
