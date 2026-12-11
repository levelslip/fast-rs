use fast_rs::{
    Error, Result,
    cli::{self, Command, Options},
    discovery,
    engine::{self, Direction},
    http_client, output, updater,
};
use std::{
    io,
    process::ExitCode,
    time::{SystemTime, UNIX_EPOCH},
};

fn unix_time_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn run_once(
    options: &Options,
    display: &mut output::Display,
    number: usize,
) -> Result<output::RunReport> {
    let measured_at_unix_ms = unix_time_ms();
    let agent = http_client::agent(1);
    display.status(&format!(
        "Run {number}/{} · Contacting Fast.com…",
        options.runs
    ));
    let data = discovery::discover(&agent, options.https, options.url_count)?;
    if display.is_live() {
        display.clear();
        output::write_discovery(&data, io::stdout().lock())?;
    }
    display.status(&format!(
        "Run {number}/{} · Measuring idle latency…",
        options.runs
    ));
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
        let phase_result =
            result.map_err(|e| Error::Measurement(format!("{}: {e}", direction.label())))?;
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
    Ok(output::RunReport::new(
        &data,
        measured_at_unix_ms,
        target,
        idle,
        download,
        upload,
    ))
}

fn run(options: &Options) -> Result<()> {
    updater::cleanup_old_binary();
    let pending_update = updater::start_background_check(options);
    let measured_at_unix_ms = unix_time_ms();
    let mut runs = Vec::new();
    let mut failures = Vec::new();
    let mut live = false;
    for number in 1..=options.runs {
        let mut display = output::Display::new(options);
        live = display.is_live();
        match run_once(options, &mut display, number) {
            Ok(run) => runs.push(run),
            Err(error) => {
                let message = error.to_string();
                if options.runs > 1 {
                    eprintln!("fast-rs: run {number}/{} failed: {message}", options.runs);
                }
                failures.push((number, message));
            }
        }
        display.clear();
    }
    let report = match output::Report::try_new(measured_at_unix_ms, options.runs, runs, failures) {
        Ok(report) => report,
        Err(error) => {
            if let Some(check) = pending_update {
                check.finish(&http_client::agent(1));
            }
            return Err(error);
        }
    };
    if live {
        if options.runs > 1 {
            report.write_repeat_summary(io::stdout().lock())?;
        }
    } else {
        report.write(options, io::stdout().lock())?;
    }
    if let Some(check) = pending_update {
        check.finish(&http_client::agent(1));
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
