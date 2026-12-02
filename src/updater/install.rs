use super::cache_file_path;
use crate::{Error, Result};
use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ureq::Agent;

const RELEASES_DOWNLOAD_BASE: &str = "https://github.com/levelslip/fast-rs/releases/download";
const INSTALLER_TIMEOUT: Duration = Duration::from_secs(30);
const INSTALLER_MAX_BYTES: u64 = 1024 * 1024;

#[cfg(windows)]
pub const LEGACY_UPDATER_BIN: &str = "fast-rs-update.exe";
#[cfg(not(windows))]
pub const LEGACY_UPDATER_BIN: &str = "fast-rs-update";

#[cfg(windows)]
const INSTALLER_ASSET: &str = "fast-rs-installer.ps1";
#[cfg(not(windows))]
const INSTALLER_ASSET: &str = "fast-rs-installer.sh";

pub struct TempFileGuard(PathBuf);

impl TempFileGuard {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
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

fn remove_file_and_empty_parent(path: &Path) {
    let _ = fs::remove_file(path);
    if let Some(parent) = path.parent() {
        let _ = fs::remove_dir(parent);
    }
}

pub fn fetch_script_to_temp(agent: &Agent, url: &str) -> Result<TempFileGuard> {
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

pub fn backup_path_for(exe_path: &Path) -> PathBuf {
    let mut name = exe_path.as_os_str().to_os_string();
    name.push(".old");
    PathBuf::from(name)
}

pub fn cleanup_legacy_files_in(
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

pub fn run_windows_replace_flow(
    exe_path: &Path,
    installer: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let backup = backup_path_for(exe_path);
    let _ = fs::remove_file(&backup);
    fs::rename(exe_path, &backup)?;
    let result = installer();
    match result {
        Ok(()) if exe_path.is_file() => Ok(()),
        Ok(()) => {
            let _ = fs::rename(&backup, exe_path);
            Err(Error::Update(
                "installer completed without writing updated binary".into(),
            ))
        }
        Err(e) => {
            if !exe_path.is_file() {
                let _ = fs::rename(&backup, exe_path);
            }
            Err(e)
        }
    }
}

#[cfg(windows)]
fn run_powershell(script: &Path, install_dir: &Path) -> Result<()> {
    let status = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .env("FAST_RS_UNMANAGED_INSTALL", install_dir)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Update(format!(
            "installer exited with status {status}"
        )))
    }
}

#[cfg(windows)]
pub fn execute_installer_in_dir(script: &Path, exe_path: &Path, install_dir: &Path) -> Result<()> {
    run_windows_replace_flow(exe_path, || run_powershell(script, install_dir))
}

#[cfg(not(windows))]
pub fn execute_installer_in_dir(script: &Path, _exe_path: &Path, install_dir: &Path) -> Result<()> {
    let status = Command::new("sh")
        .arg(script)
        .env("FAST_RS_UNMANAGED_INSTALL", install_dir)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Update(format!(
            "installer exited with status {status}"
        )))
    }
}

pub(super) fn run_installer(agent: &Agent, version: &str) -> Result<()> {
    let exe_path = env::current_exe()?;
    let install_dir = exe_path
        .parent()
        .ok_or_else(|| Error::Update("cannot determine executable directory".into()))?;
    let installer_url = format!("{RELEASES_DOWNLOAD_BASE}/v{version}/{INSTALLER_ASSET}");
    let script = fetch_script_to_temp(agent, &installer_url)?;
    execute_installer_in_dir(script.path(), &exe_path, install_dir)?;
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
