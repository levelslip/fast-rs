use crate::Result;
use crate::cli::Options;
use std::env;
use std::fs;
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ureq::Agent;

const RELEASES_LATEST_URL: &str = "https://github.com/levelslip/fast-rs/releases/latest";
const RELEASES_DOWNLOAD_BASE: &str = "https://github.com/levelslip/fast-rs/releases/download";
const CHECK_TIMEOUT: Duration = Duration::from_secs(3);
const INSTALLER_TIMEOUT: Duration = Duration::from_secs(30);
const INSTALLER_MAX_BYTES: u64 = 1024 * 1024;
const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const DISABLE_CHECK_ENV: &str = "FAST_RS_NO_UPDATE_CHECK";

#[cfg(windows)]
const LEGACY_UPDATER_BIN: &str = "fast-rs-update.exe";
#[cfg(not(windows))]
const LEGACY_UPDATER_BIN: &str = "fast-rs-update";

#[cfg(windows)]
const INSTALLER_ASSET: &str = "fast-rs-installer.ps1";
#[cfg(not(windows))]
const INSTALLER_ASSET: &str = "fast-rs-installer.sh";

pub struct PendingCheck {
    rx: mpsc::Receiver<Option<String>>,
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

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
    let base = env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    #[cfg(not(windows))]
    let base = env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")));
    base.map(|dir| dir.join("fast-rs").join("update-check"))
}

fn legacy_receipt_path() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("LOCALAPPDATA")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        });
    #[cfg(not(windows))]
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.map(|dir| dir.join("fast-rs").join("fast-rs-receipt.json"))
}

fn is_cache_fresh(path: &Path, current_version: &str, now: SystemTime, ttl: Duration) -> bool {
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    let mut lines = raw.lines();
    let (Some(version), Some(ts)) = (lines.next(), lines.next()) else {
        return false;
    };
    if version.trim() != current_version {
        return false;
    }
    let Ok(secs) = ts.trim().parse::<u64>() else {
        return false;
    };
    let checked_at = UNIX_EPOCH + Duration::from_secs(secs);
    matches!(now.duration_since(checked_at), Ok(elapsed) if elapsed < ttl)
}

fn write_cache_entry(path: &Path, current_version: &str, now: SystemTime) {
    let Ok(secs) = now.duration_since(UNIX_EPOCH).map(|d| d.as_secs()) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, format!("{current_version}\n{secs}\n"));
}

fn remove_file_and_empty_parent(path: &Path) {
    let _ = fs::remove_file(path);
    if let Some(parent) = path.parent() {
        let _ = fs::remove_dir(parent);
    }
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

fn fetch_script_to_temp(agent: &Agent, url: &str) -> Result<TempFileGuard> {
    let mut response = agent
        .get(url)
        .config()
        .timeout_global(Some(INSTALLER_TIMEOUT))
        .build()
        .call()?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .with_config()
        .limit(INSTALLER_MAX_BYTES)
        .reader()
        .read_to_end(&mut bytes)?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let script_path = env::temp_dir().join(format!(
        "fast-rs-update-{}-{nanos}-{}",
        std::process::id(),
        INSTALLER_ASSET
    ));
    fs::write(&script_path, &bytes)?;
    Ok(TempFileGuard(script_path))
}

fn backup_path_for(exe_path: &Path) -> PathBuf {
    let mut name = exe_path.as_os_str().to_os_string();
    name.push(".old");
    PathBuf::from(name)
}

fn cleanup_legacy_files_in(
    install_dir: &Path,
    receipt_path: Option<&Path>,
    cache_path: Option<&Path>,
) {
    let _ = fs::remove_file(install_dir.join(LEGACY_UPDATER_BIN));
    if let Some(receipt) = receipt_path {
        remove_file_and_empty_parent(receipt);
    }
    if let Some(cache) = cache_path {
        let _ = fs::remove_file(cache);
    }
}

#[cfg(windows)]
fn execute_installer(script: &Path, exe_path: &Path, install_dir: &Path) -> Result<()> {
    let backup = backup_path_for(exe_path);
    let _ = fs::remove_file(&backup);
    fs::rename(exe_path, &backup)?;
    let status = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .env("FAST_RS_UNMANAGED_INSTALL", install_dir)
        .status();
    match status {
        Ok(exit) if exit.success() && exe_path.is_file() => Ok(()),
        Ok(exit) => {
            if !exe_path.is_file() {
                let _ = fs::rename(&backup, exe_path);
            }
            Err(format!("installer exited with status {exit}").into())
        }
        Err(e) => {
            if !exe_path.is_file() {
                let _ = fs::rename(&backup, exe_path);
            }
            Err(e.into())
        }
    }
}

#[cfg(not(windows))]
fn execute_installer(script: &Path, _exe_path: &Path, install_dir: &Path) -> Result<()> {
    let status = Command::new("sh")
        .arg(script)
        .env("FAST_RS_UNMANAGED_INSTALL", install_dir)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("installer exited with status {status}").into())
    }
}

fn run_installer(agent: &Agent, version: &str) -> Result<()> {
    let exe_path = env::current_exe()?;
    let install_dir = exe_path
        .parent()
        .ok_or("cannot determine executable directory")?;
    let installer_url = format!("{RELEASES_DOWNLOAD_BASE}/v{version}/{INSTALLER_ASSET}");
    let script = fetch_script_to_temp(agent, &installer_url)?;
    execute_installer(&script.0, &exe_path, install_dir)?;
    cleanup_legacy_files_in(
        install_dir,
        legacy_receipt_path().as_deref(),
        cache_file_path().as_deref(),
    );
    Ok(())
}

/// Removes a stale `.old` binary left behind after a Windows self-update.
pub fn cleanup_old_binary() {
    if cfg!(windows)
        && let Ok(exe_path) = env::current_exe()
    {
        let _ = fs::remove_file(backup_path_for(&exe_path));
    }
}

/// Starts a background release check if interactive auto-check is active and cache expired.
pub fn start_background_check(options: &Options) -> Option<PendingCheck> {
    let is_tty =
        io::stdin().is_terminal() && io::stdout().is_terminal() && io::stderr().is_terminal();
    if !auto_check_allowed(options, is_tty, env_disables_check()) {
        return None;
    }
    let cache = cache_file_path();
    let now = SystemTime::now();
    let current = env!("CARGO_PKG_VERSION");
    if let Some(ref path) = cache
        && is_cache_fresh(path, current, now, CACHE_TTL)
    {
        return None;
    }
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let agent = crate::http_client::agent(1);
        if let Ok(latest) = fetch_latest_version_from(&agent, RELEASES_LATEST_URL) {
            if let Some(ref path) = cache {
                write_cache_entry(path, current, now);
            }
            let _ = tx.send(latest);
        }
    });
    Some(PendingCheck { rx })
}

impl PendingCheck {
    /// Checks the background result without blocking and prompts to update if newer.
    pub fn finish(self, agent: &Agent) {
        let Ok(Some(latest)) = self.rx.try_recv() else {
            return;
        };
        let current = env!("CARGO_PKG_VERSION");
        if !is_newer(&latest, current) {
            return;
        }
        let mut stdin = io::stdin().lock();
        let mut stderr = io::stderr().lock();
        if matches!(
            prompt_confirm_with(current, &latest, &mut stdin, &mut stderr),
            Ok(true)
        ) {
            drop((stdin, stderr));
            if let Err(e) = run_installer(agent, &latest) {
                eprintln!("fast-rs: update failed: {e}");
            }
        }
    }
}

/// Checks GitHub Releases immediately and installs the latest version if newer.
pub fn update_command() -> Result<()> {
    cleanup_old_binary();
    let agent = crate::http_client::agent(1);
    let current = env!("CARGO_PKG_VERSION");
    let latest = fetch_latest_version_from(&agent, RELEASES_LATEST_URL)?;
    if let Some(ref path) = cache_file_path() {
        write_cache_entry(path, current, SystemTime::now());
    }
    match latest.filter(|v| is_newer(v, current)) {
        Some(next) => {
            eprintln!("Updating fast-rs: v{current} -> v{next}…");
            run_installer(&agent, &next)
        }
        None => {
            eprintln!("fast-rs v{current} is already up to date.");
            Ok(())
        }
    }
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
    fn cache_freshness_respects_ttl_and_version() {
        let dir = env::temp_dir().join(format!("fast-rs-test-{}", std::process::id()));
        let path = dir.join("update-check");
        let _ = fs::remove_dir_all(&dir);
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert!(!is_cache_fresh(&path, "0.1.4", now, CACHE_TTL));
        write_cache_entry(&path, "0.1.4", now);
        assert!(is_cache_fresh(
            &path,
            "0.1.4",
            now + Duration::from_secs(60),
            CACHE_TTL
        ));
        assert!(!is_cache_fresh(&path, "0.1.5", now, CACHE_TTL));
        assert!(!is_cache_fresh(&path, "0.1.4", now + CACHE_TTL, CACHE_TTL));
        fs::write(&path, "1000000\n").unwrap();
        assert!(!is_cache_fresh(&path, "0.1.4", now, CACHE_TTL));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fetches_script_and_cleans_legacy_updater_artifacts() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/installer", listener.local_addr().unwrap());
        let script = "#!/bin/sh\nok\n";
        let server = thread::spawn(move || {
            let ok = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{script}",
                script.len()
            );
            let not_found =
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            for response in [ok.as_str(), not_found] {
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
        let guard = fetch_script_to_temp(&agent, &url).unwrap();
        assert_eq!(fs::read_to_string(&guard.0).unwrap(), script);
        let script_path = guard.0.clone();
        drop(guard);
        assert!(!script_path.exists());
        assert!(fetch_script_to_temp(&agent, &url).is_err());
        server.join().unwrap();

        let dir = env::temp_dir().join(format!("fast-rs-clean-{}", std::process::id()));
        let bin_dir = dir.join("bin");
        let cfg_dir = dir.join("cfg");
        let cache_dir = dir.join("cache");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&bin_dir).unwrap();
        fs::create_dir_all(&cfg_dir).unwrap();
        fs::create_dir_all(&cache_dir).unwrap();

        let main_exe = bin_dir.join("fast-rs");
        let legacy_updater = bin_dir.join(LEGACY_UPDATER_BIN);
        let old_backup = backup_path_for(&main_exe);
        let receipt = cfg_dir.join("fast-rs-receipt.json");
        let cache = cache_dir.join("update-check");
        fs::write(&main_exe, b"bin").unwrap();
        fs::write(&legacy_updater, b"upd").unwrap();
        fs::write(&old_backup, b"old").unwrap();
        fs::write(&receipt, b"{}").unwrap();
        fs::write(&cache, b"0.1.4\n1\n").unwrap();

        cleanup_legacy_files_in(&bin_dir, Some(&receipt), Some(&cache));
        assert!(main_exe.exists());
        assert!(!legacy_updater.exists());
        assert!(!receipt.exists());
        assert!(!cfg_dir.exists());
        assert!(!cache.exists());
        let _ = fs::remove_file(&old_backup);
        assert!(!old_backup.exists());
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
