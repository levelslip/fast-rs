mod cli;
mod discovery;
mod engine;
mod http_client;
mod output;

use cli::{Command, Options};
use engine::Direction;
use std::{io, process::ExitCode};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn run(options: &Options) -> Result<()> {
    let mut display = output::Display::new(options);
    let agent = http_client::agent(options.connections);
    display.status("Contacting Fast.com…");
    let data = discovery::discover(&agent, options.https, options.url_count)?;
    if display.is_live() {
        display.status(&format!(
            "ISP {} · Servers {}",
            data.client.isp.as_deref().unwrap_or("unknown"),
            output::servers(&data).join(" · ")
        ));
    }
    let (target, idle) = engine::unloaded(&agent, &data.targets)?;
    if display.is_live() {
        display.status(&format!("Unloaded latency {idle:.1} ms"));
    }
    let mut phase = |direction: Direction| {
        let result = engine::measure(
            &agent,
            &data.targets,
            target,
            options,
            direction,
            |sample| display.progress(direction, sample),
        );
        display.clear();
        result.map_err(|e| format!("{}: {e}", direction.label()))
    };
    let download = phase(Direction::Download)?;
    let upload = options
        .upload
        .then(|| phase(Direction::Upload))
        .transpose()?;
    output::Report::new(&data, idle, download, upload).write(options, io::stdout().lock())
}

fn main() -> ExitCode {
    match cli::parse(lexopt::Parser::from_env()) {
        Ok(Command::Help) => println!("{}", cli::HELP),
        Ok(Command::Version) => println!("fast-rs {}", env!("CARGO_PKG_VERSION")),
        Ok(Command::Run(options)) => {
            if let Err(e) = run(&options) {
                eprintln!("fast-rs: {e}");
                return ExitCode::FAILURE;
            }
        }
        Err(e) => {
            eprintln!("fast-rs: {e}\nTry --help for usage.");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
