mod cli;
mod discovery;
mod engine;
mod http_client;
mod output;
mod updater;

use cli::{Command, Options};
use engine::Direction;
use std::{io, process::ExitCode};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn run(options: &Options) -> Result<()> {
    updater::cleanup_old_binary();
    let pending_update = updater::start_background_check(options);
    let mut display = output::Display::new(options);
    let agent = http_client::agent(1);
    display.status("Contacting Fast.com…");
    let data = discovery::discover(&agent, options.https, options.url_count)?;
    if display.is_live() {
        display.clear();
        output::write_discovery(&data, io::stdout().lock())?;
    }
    display.status("Measuring idle latency…");
    let (target, idle) = engine::unloaded(&agent, &data.targets)?;
    if display.is_live() {
        display.clear();
        output::write_idle(idle, io::stdout().lock())?;
    }
    let mut phase = |direction: Direction| -> Result<engine::Phase> {
        let result = engine::measure(
            http_client::agent(options.connections),
            &data.targets,
            target,
            options,
            direction,
            |sample| display.progress(direction, sample),
        );
        display.clear();
        let phase_result = result.map_err(|e| format!("{}: {e}", direction.label()))?;
        if display.is_live() {
            output::write_phase(direction, &phase_result, io::stdout().lock())?;
        }
        Ok(phase_result)
    };
    let download = phase(Direction::Download)?;
    let upload = options
        .upload
        .then(|| phase(Direction::Upload))
        .transpose()?;
    if !display.is_live() {
        output::Report::new(&data, idle, download, upload).write(options, io::stdout().lock())?;
    }
    if let Some(check) = pending_update {
        check.finish(&agent);
    }
    Ok(())
}

fn main() -> ExitCode {
    match cli::parse(lexopt::Parser::from_env()) {
        Ok(Command::Help) => println!("{}", cli::HELP),
        Ok(Command::Version) => println!("fast-rs {}", env!("CARGO_PKG_VERSION")),
        Ok(Command::Update) => {
            if let Err(e) = updater::update_command() {
                eprintln!("fast-rs: {e}");
                return ExitCode::FAILURE;
            }
        }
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
