use lexopt::prelude::*;
use std::time::Duration;

pub const HELP: &str = "\
fast-rs — Fast.com speed test

Usage: fast-rs [OPTIONS]

  -u, --upload           Also measure upload and its loaded latency
  -d, --duration SECS    Maximum time per transfer phase, 5–30 [15]
  -c, --connections N    Maximum parallel transfer workers, 1–32 [8]
  -r, --runs N           Complete measurements to aggregate, 1–5 [1]
      --url-count N      Number of target URLs to request, 1–32 [5]
      --no-https         Request plain HTTP transfer targets
  -j, --json             Write one JSON object to stdout
  -q, --quiet            Print a single final summary
      --redact-ip        Omit the public IP from JSON output
      --update           Check for updates and install if available
      --no-update-check  Skip checking for updates after a test
  -h, --help             Show help
  -V, --version          Show version";

#[derive(Debug)]
pub struct Options {
    pub upload: bool,
    pub duration: Duration,
    pub connections: usize,
    pub runs: usize,
    pub url_count: usize,
    pub https: bool,
    pub json: bool,
    pub quiet: bool,
    pub redact_ip: bool,
    pub no_update_check: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            upload: false,
            duration: Duration::from_secs(15),
            connections: 8,
            runs: 1,
            url_count: 5,
            https: true,
            json: false,
            quiet: false,
            redact_ip: false,
            no_update_check: false,
        }
    }
}

#[derive(Debug)]
pub enum Command {
    Run(Options),
    Update,
    Help,
    Version,
}

fn number(
    parser: &mut lexopt::Parser,
    flag: &str,
    min: usize,
    max: usize,
) -> Result<usize, lexopt::Error> {
    let n = parser.value()?.parse::<usize>()?;
    if (min..=max).contains(&n) {
        Ok(n)
    } else {
        Err(format!("{flag} must be in {min}..={max}").into())
    }
}

pub fn parse(mut parser: lexopt::Parser) -> Result<Command, lexopt::Error> {
    let mut options = Options::default();
    while let Some(arg) = parser.next()? {
        match arg {
            Short('u') | Long("upload") => options.upload = true,
            Short('d') | Long("duration") => {
                options.duration =
                    Duration::from_secs(number(&mut parser, "--duration", 5, 30)? as u64)
            }
            Short('c') | Long("connections") => {
                options.connections = number(&mut parser, "--connections", 1, 32)?
            }
            Short('r') | Long("runs") => options.runs = number(&mut parser, "--runs", 1, 5)?,
            Long("url-count") => options.url_count = number(&mut parser, "--url-count", 1, 32)?,
            Long("no-https") => options.https = false,
            Short('j') | Long("json") => options.json = true,
            Short('q') | Long("quiet") => options.quiet = true,
            Long("redact-ip") => options.redact_ip = true,
            Long("update") => return Ok(Command::Update),
            Long("no-update-check") => options.no_update_check = true,
            Short('h') | Long("help") => return Ok(Command::Help),
            Short('V') | Long("version") => return Ok(Command::Version),
            _ => return Err(arg.unexpected()),
        }
    }
    Ok(Command::Run(options))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_and_limits() {
        let Command::Run(opts) = parse(lexopt::Parser::from_args([
            "-juq",
            "-d5",
            "-c1",
            "--url-count=2",
            "--runs=3",
            "--no-https",
            "--redact-ip",
            "--no-update-check",
        ]))
        .unwrap() else {
            panic!()
        };
        assert!(opts.json && opts.quiet && opts.upload && !opts.https && opts.no_update_check);
        assert!(opts.redact_ip && opts.runs == 3);
        assert!(matches!(
            parse(lexopt::Parser::from_args(["--update"])).unwrap(),
            Command::Update
        ));
        assert_eq!(
            (opts.duration.as_secs(), opts.connections, opts.url_count),
            (5, 1, 2)
        );
        for args in [
            ["-d", "4"],
            ["-d", "31"],
            ["-c", "0"],
            ["--url-count", "999"],
            ["--runs", "0"],
            ["--runs", "6"],
            ["--duration", "no"],
            ["bad", "arg"],
        ] {
            assert!(parse(lexopt::Parser::from_args(args)).is_err());
        }
    }
}
