use super::cache_file_path;
use crate::{Error, Result};
use ring::digest::{self, SHA256};
use serde::Deserialize;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ureq::Agent;

const RELEASES_DOWNLOAD_BASE: &str = "https://github.com/levelslip/fast-rs/releases/download";
const RELEASES_API_BASE: &str = "https://api.github.com/repos/levelslip/fast-rs/releases/tags";
const INSTALLER_TIMEOUT: Duration = Duration::from_secs(30);
const RELEASE_METADATA_TIMEOUT: Duration = Duration::from_secs(10);
const INSTALLER_MAX_BYTES: u64 = 1024 * 1024;
const RELEASE_METADATA_MAX_BYTES: u64 = 2 * 1024 * 1024;

#[cfg(windows)]
pub const LEGACY_UPDATER_BIN: &str = "fast-rs-update.exe";
#[cfg(not(windows))]
pub const LEGACY_UPDATER_BIN: &str = "fast-rs-update";

#[cfg(windows)]
const INSTALLER_ASSET: &str = "fast-rs-installer.ps1";
#[cfg(not(windows))]
const INSTALLER_ASSET: &str = "fast-rs-installer.sh";

pub struct TempFileGuard(PathBuf);

#[derive(Deserialize)]
struct ReleaseMetadata {
    tag_name: String,
    assets: Vec<ReleaseAsset>,
}

#[derive(Deserialize)]
struct ReleaseAsset {
    name: String,
    digest: Option<String>,
}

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
    let bytes = fetch_script_bytes(agent, url)?;
    write_script_to_temp(&bytes)
}

fn fetch_script_bytes(agent: &Agent, url: &str) -> Result<Vec<u8>> {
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
    Ok(bytes)
}

fn parse_sha256_digest(value: &str) -> Result<[u8; 32]> {
    let hex = value
        .strip_prefix("sha256:")
        .ok_or_else(|| Error::Update("release installer is missing a SHA-256 digest".into()))?;
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Update(
            "release installer has an invalid SHA-256 digest".into(),
        ));
    }
    let mut digest = [0; 32];
    for (i, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)
            .map_err(|_| Error::Update("release installer has an invalid SHA-256 digest".into()))?;
    }
    Ok(digest)
}

fn parse_release_asset_digest(
    metadata: &str,
    expected_tag: &str,
    asset_name: &str,
) -> Result<[u8; 32]> {
    let release: ReleaseMetadata = serde_json::from_str(metadata).map_err(|error| {
        Error::Update(format!("could not parse GitHub release metadata: {error}"))
    })?;
    if release.tag_name != expected_tag {
        return Err(Error::Update(format!(
            "GitHub release metadata returned tag {}, expected {expected_tag}",
            release.tag_name
        )));
    }
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == asset_name)
        .ok_or_else(|| Error::Update(format!("release does not contain {asset_name}")))?;
    let value = asset
        .digest
        .as_deref()
        .ok_or_else(|| Error::Update(format!("GitHub provided no digest for {asset_name}")))?;
    parse_sha256_digest(value)
}

fn fetch_release_asset_digest(agent: &Agent, version: &str, asset_name: &str) -> Result<[u8; 32]> {
    let url = format!("{RELEASES_API_BASE}/v{version}");
    let mut response = agent
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", concat!("fast-rs/", env!("CARGO_PKG_VERSION")))
        .config()
        .timeout_global(Some(RELEASE_METADATA_TIMEOUT))
        .build()
        .call()?;
    let metadata = response
        .body_mut()
        .with_config()
        .limit(RELEASE_METADATA_MAX_BYTES)
        .read_to_string()?;
    parse_release_asset_digest(&metadata, &format!("v{version}"), asset_name)
}

pub fn fetch_verified_script_to_temp(
    agent: &Agent,
    url: &str,
    expected_digest: &str,
) -> Result<TempFileGuard> {
    let expected = parse_sha256_digest(expected_digest)?;
    let bytes = fetch_script_bytes(agent, url)?;
    let actual = digest::digest(&SHA256, &bytes);
    if actual.as_ref() != &expected[..] {
        return Err(Error::Update(
            "downloaded installer does not match the GitHub release SHA-256 digest".into(),
        ));
    }
    write_script_to_temp(&bytes)
}

fn write_script_to_temp(bytes: &[u8]) -> Result<TempFileGuard> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let script_path = env::temp_dir().join(format!(
        "fast-rs-update-{}-{nanos}-{}",
        std::process::id(),
        INSTALLER_ASSET
    ));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&script_path)?;
    let guard = TempFileGuard(script_path);
    file.write_all(bytes)?;
    file.flush()?;
    Ok(guard)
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
            let error = Error::Update("installer completed without writing updated binary".into());
            match restore_backup(exe_path, &backup) {
                Ok(()) => Err(error),
                Err(rollback) => Err(Error::Update(format!(
                    "{error}; could not restore the previous executable: {rollback}"
                ))),
            }
        }
        Err(error) => match restore_backup(exe_path, &backup) {
            Ok(()) => Err(error),
            Err(rollback) => Err(Error::Update(format!(
                "{error}; could not restore the previous executable: {rollback}"
            ))),
        },
    }
}

fn restore_backup(exe_path: &Path, backup: &Path) -> std::io::Result<()> {
    if exe_path.exists() {
        fs::remove_file(exe_path)?;
    }
    fs::rename(backup, exe_path)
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
    let expected_digest = fetch_release_asset_digest(agent, version, INSTALLER_ASSET)?;
    let script =
        fetch_verified_script_to_temp(agent, &installer_url, &format_digest(expected_digest))?;
    execute_installer_in_dir(script.path(), &exe_path, install_dir)?;
    cleanup_legacy_files_in(
        install_dir,
        legacy_receipt_path().as_deref(),
        cache_file_path().as_deref(),
    );
    Ok(())
}

fn format_digest(digest: [u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(71);
    output.push_str("sha256:");
    for byte in digest {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

/// Removes a stale `.old` binary left behind after a Windows self-update.
pub fn cleanup_old_binary() {
    if cfg!(windows)
        && let Ok(exe_path) = env::current_exe()
    {
        let _ = fs::remove_file(backup_path_for(&exe_path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn extracts_the_digest_for_the_exact_release_asset() {
        let metadata = r#"{"tag_name":"v0.1.6","assets":[{"name":"other.sh","digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},{"name":"fast-rs-installer.sh","digest":"sha256:0ce506b01a0748db94b7cdc6948c4654830f172634dec8ea8db6aa6c6a46b489"}]}"#;
        let digest =
            parse_release_asset_digest(metadata, "v0.1.6", "fast-rs-installer.sh").unwrap();
        assert_eq!(
            format_digest(digest),
            "sha256:0ce506b01a0748db94b7cdc6948c4654830f172634dec8ea8db6aa6c6a46b489"
        );
        assert!(parse_release_asset_digest(metadata, "v0.1.6", "missing.sh").is_err());
        assert!(
            parse_release_asset_digest(
                r#"{"tag_name":"v0.1.6","assets":[{"name":"fast-rs-installer.sh"}]}"#,
                "v0.1.6",
                "fast-rs-installer.sh"
            )
            .is_err()
        );
        assert!(parse_release_asset_digest(metadata, "v0.1.5", "fast-rs-installer.sh").is_err());
    }

    #[test]
    fn verified_download_writes_only_bytes_matching_the_expected_digest() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/installer", listener.local_addr().unwrap());
        let body = b"#!/bin/sh\nprintf 'verified\\n'\n".to_vec();
        let server_body = body.clone();
        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                drop(reader);
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    server_body.len()
                )
                .unwrap();
                stream.write_all(&server_body).unwrap();
            }
        });

        let agent: Agent = Agent::config_builder().proxy(None).build().into();
        let actual = digest::digest(&SHA256, &body);
        let mut expected = [0; 32];
        expected.copy_from_slice(actual.as_ref());
        let guard = fetch_verified_script_to_temp(&agent, &url, &format_digest(expected)).unwrap();
        assert_eq!(fs::read(guard.path()).unwrap(), body);
        drop(guard);

        assert!(fetch_verified_script_to_temp(&agent, &url, &format_digest([0; 32])).is_err());
        server.join().unwrap();
    }
}
