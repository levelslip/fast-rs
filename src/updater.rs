use crate::Result;
use crate::cli::Options;
use std::env;
use std::fs;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ureq::Agent;

const RELEASES_LATEST_URL: &str = "https://github.com/levelslip/fast-rs/releases/latest";
const CHECK_TIMEOUT: Duration = Duration::from_millis(1500);
const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const DISABLE_CHECK_ENV: &str = "FAST_RS_NO_UPDATE_CHECK";

#[cfg(windows)]
const UPDATER_BIN: &str = "fast-rs-update.exe";
#[cfg(not(windows))]
const UPDATER_BIN: &str = "fast-rs-update";

#[cfg(windows)]
const MANUAL_INSTALL_CMD: &str = r#"powershell -ExecutionPolicy Bypass -c "irm https://github.com/levelslip/fast-rs/releases/latest/download/fast-rs-installer.ps1 | iex""#;
#[cfg(not(windows))]
const MANUAL_INSTALL_CMD: &str = "curl --proto '=https' --tlsv1.2 -LsSf https://github.com/levelslip/fast-rs/releases/latest/download/fast-rs-installer.sh | sh";

fn parse_semver(version: &str) -> Option<(u64, u64, u64)> {
    let clean = version
        .trim()
        .strip_prefix('v')
        .or_else(|| version.trim().strip_prefix('V'))
        .unwrap_or(version.trim());
    if clean.contains('-') || clean.contains('+') {
        return None;
    }
    let mut parts = clean.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn is_newer(latest: &str, current: &str) -> bool {
    matches!(
        (parse_semver(latest), parse_semver(current)),
        (Some(new), Some(cur)) if new > cur
    )
}

fn version_from_location(location: &str) -> Option<String> {
    let base = location.split(['?', '#']).next()?;
    let (prefix, tag) = base.rsplit_once('/')?;
    if !prefix.ends_with("/releases/tag") {
        return None;
    }
    let parsed = parse_semver(tag)?;
    Some(format!("{}.{}.{}", parsed.0, parsed.1, parsed.2))
}

fn fetch_latest_version_from(agent: &Agent, url: &str) -> Result<Option<String>> {
    let response = agent
        .head(url)
        .config()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(CHECK_TIMEOUT))
        .build()
        .call()?;
    let status = response.status();
    if status.is_redirection() {
        let Some(location) = response
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
        else {
            return Ok(None);
        };
        return Ok(version_from_location(location));
    }
    if status.is_success() || status.as_u16() == 404 {
        return Ok(None);
    }
    Err(format!("update check returned HTTP {status}").into())
}

fn cache_file_path() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")));
    base.map(|dir| dir.join("fast-rs").join("update-check"))
}

fn is_cache_fresh(path: &Path, now: SystemTime, ttl: Duration) -> bool {
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    let Ok(secs) = raw.trim().parse::<u64>() else {
        return false;
    };
    let checked_at = UNIX_EPOCH + Duration::from_secs(secs);
    matches!(now.duration_since(checked_at), Ok(elapsed) if elapsed < ttl)
}

fn write_cache_timestamp(path: &Path, now: SystemTime) {
    let Ok(secs) = now.duration_since(UNIX_EPOCH).map(|d| d.as_secs()) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, format!("{secs}\n"));
}

fn env_disables_check() -> bool {
    env::var_os(DISABLE_CHECK_ENV)
        .is_some_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"))
}

fn auto_check_allowed(options: &Options, is_tty: bool, env_disabled: bool) -> bool {
    !options.json && !options.quiet && !options.no_update_check && is_tty && !env_disabled
}

fn prompt_confirm_with(
    current: &str,
    latest: &str,
    reader: &mut impl BufRead,
    writer: &mut impl Write,
) -> io::Result<bool> {
    write!(
        writer,
        "\nUpdate available: v{current} -> v{latest}. Update now? [y/N]: "
    )?;
    writer.flush()?;
    let mut line = String::new();
    let read = reader.read_line(&mut line)?;
    if read == 0 {
        writeln!(writer)?;
        return Ok(false);
    }
    Ok(matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

fn find_updater() -> PathBuf {
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(UPDATER_BIN);
        if sibling.is_file() {
            return sibling;
        }
    }
    PathBuf::from(UPDATER_BIN)
}

fn run_updater() -> Result<()> {
    let updater = find_updater();
    match Command::new(&updater).status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("{UPDATER_BIN} exited with status {status}").into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            eprintln!("Updater binary ({UPDATER_BIN}) was not found.");
            eprintln!("Run the installer to update:\n  {MANUAL_INSTALL_CMD}");
            eprintln!("Or download a release from:\n  {RELEASES_LATEST_URL}");
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

fn check_and_prompt(agent: &Agent, force: bool) -> Result<()> {
    let cache = cache_file_path();
    let now = SystemTime::now();
    if !force
        && let Some(ref path) = cache
        && is_cache_fresh(path, now, CACHE_TTL)
    {
        return Ok(());
    }
    let latest = fetch_latest_version_from(agent, RELEASES_LATEST_URL)?;
    if let Some(ref path) = cache {
        write_cache_timestamp(path, now);
    }
    let current = env!("CARGO_PKG_VERSION");
    match latest.filter(|v| is_newer(v, current)) {
        Some(next) => {
            let mut stdin = io::stdin().lock();
            let mut stderr = io::stderr().lock();
            if prompt_confirm_with(current, &next, &mut stdin, &mut stderr)? {
                drop((stdin, stderr));
                run_updater()?;
            }
        }
        None if force => {
            eprintln!("fast-rs v{current} is already up to date.");
        }
        None => (),
    }
    Ok(())
}

/// Checks GitHub Releases once per 24h after an interactive test and offers to update.
pub fn maybe_prompt_update(agent: &Agent, options: &Options) {
    let is_tty =
        io::stdin().is_terminal() && io::stdout().is_terminal() && io::stderr().is_terminal();
    if !auto_check_allowed(options, is_tty, env_disables_check()) {
        return;
    }
    let _ = check_and_prompt(agent, false);
}

/// Runs an explicit update check triggered by `--update`.
pub fn update_command() -> Result<()> {
    let agent = crate::http_client::agent(1);
    check_and_prompt(&agent, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn parses_and_compares_semver() {
        assert_eq!(parse_semver("0.1.2"), Some((0, 1, 2)));
        assert_eq!(parse_semver("v0.10.3"), Some((0, 10, 3)));
        assert_eq!(parse_semver("V1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_semver("0.2.0-rc.1"), None);
        assert_eq!(parse_semver("0.2"), None);
        assert_eq!(parse_semver("0.1.2.3"), None);
        assert!(is_newer("0.1.2", "0.1.1"));
        assert!(is_newer("0.10.0", "0.2.0"));
        assert!(!is_newer("0.1.1", "0.1.1"));
        assert!(!is_newer("0.1.0", "0.1.1"));
    }

    #[test]
    fn extracts_version_from_redirect_location() {
        assert_eq!(
            version_from_location("https://github.com/levelslip/fast-rs/releases/tag/v0.1.2")
                .as_deref(),
            Some("0.1.2")
        );
        assert_eq!(
            version_from_location(
                "https://github.com/levelslip/fast-rs/releases/tag/v0.2.0?ref=cli"
            )
            .as_deref(),
            Some("0.2.0")
        );
        assert_eq!(
            version_from_location("https://github.com/levelslip/fast-rs/releases"),
            None
        );
        assert_eq!(
            version_from_location(
                "https://github.com/levelslip/fast-rs/releases/tag/v0.2.0-beta.1"
            ),
            None
        );
    }

    #[test]
    fn fetches_latest_version_over_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/releases/latest", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            for response in [
                "HTTP/1.1 302 Found\r\nLocation: https://github.com/levelslip/fast-rs/releases/tag/v0.2.0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                "HTTP/1.1 302 Found\r\nLocation: https://github.com/levelslip/fast-rs/releases\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                "HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = io::BufReader::new(&stream);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                    line.clear();
                }
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        let agent = Agent::config_builder().proxy(None).build().into();
        assert_eq!(
            fetch_latest_version_from(&agent, &url).unwrap().as_deref(),
            Some("0.2.0")
        );
        assert_eq!(fetch_latest_version_from(&agent, &url).unwrap(), None);
        assert!(fetch_latest_version_from(&agent, &url).is_err());
        server.join().unwrap();
    }

    #[test]
    fn cache_freshness_respects_ttl() {
        let dir = env::temp_dir().join(format!("fast-rs-test-{}", std::process::id()));
        let path = dir.join("update-check");
        let _ = fs::remove_dir_all(&dir);
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert!(!is_cache_fresh(&path, now, CACHE_TTL));
        write_cache_timestamp(&path, now);
        assert!(is_cache_fresh(
            &path,
            now + Duration::from_secs(60),
            CACHE_TTL
        ));
        assert!(!is_cache_fresh(&path, now + CACHE_TTL, CACHE_TTL));
        fs::write(&path, "invalid\n").unwrap();
        assert!(!is_cache_fresh(&path, now, CACHE_TTL));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_check_guard_and_prompt_confirmation() {
        let base = Options::default();
        assert!(auto_check_allowed(&base, true, false));
        assert!(!auto_check_allowed(&base, false, false));
        assert!(!auto_check_allowed(&base, true, true));
        assert!(!auto_check_allowed(
            &Options {
                json: true,
                ..Options::default()
            },
            true,
            false
        ));
        assert!(!auto_check_allowed(
            &Options {
                quiet: true,
                ..Options::default()
            },
            true,
            false
        ));
        assert!(!auto_check_allowed(
            &Options {
                no_update_check: true,
                ..Options::default()
            },
            true,
            false
        ));

        for (input, expected) in [
            ("y\n", true),
            ("YES\r\n", true),
            ("n\n", false),
            ("\n", false),
            ("", false),
        ] {
            let mut out = Vec::new();
            let confirmed = prompt_confirm_with(
                "0.1.1",
                "0.1.2",
                &mut Cursor::new(input.as_bytes()),
                &mut out,
            )
            .unwrap();
            assert_eq!(confirmed, expected);
            let prompt = String::from_utf8(out).unwrap();
            assert!(prompt.contains("v0.1.1 -> v0.1.2"));
        }
    }
}
