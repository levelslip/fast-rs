use fast_rs::Error;
use fast_rs::updater::{
    LEGACY_UPDATER_BIN, backup_path_for, cleanup_legacy_files_in, fetch_latest_version_from,
    fetch_script_to_temp, run_windows_replace_flow,
};
use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::net::TcpListener;
use std::thread;
use ureq::Agent;

fn drain_headers(reader: &mut impl BufRead) {
    let mut line = String::new();
    while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
        line.clear();
    }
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
            drain_headers(&mut reader);
            stream.write_all(response.as_bytes()).unwrap();
        }
    });
    let agent: Agent = Agent::config_builder().proxy(None).build().into();
    assert_eq!(
        fetch_latest_version_from(&agent, &url).unwrap().as_deref(),
        Some("0.2.0")
    );
    assert_eq!(fetch_latest_version_from(&agent, &url).unwrap(), None);
    let err = fetch_latest_version_from(&agent, &url).unwrap_err();
    assert!(matches!(err, Error::Update(_)));
    server.join().unwrap();
}

#[test]
fn fetches_script_and_cleans_legacy_updater_artifacts() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/installer", listener.local_addr().unwrap());
    let script = "#!/bin/sh\nok\n";
    let expected = script.to_string();
    let server = thread::spawn(move || {
        let ok = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{script}",
            script.len()
        );
        let not_found = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        for response in [ok.as_str(), not_found] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = io::BufReader::new(&stream);
            drain_headers(&mut reader);
            stream.write_all(response.as_bytes()).unwrap();
        }
    });
    let agent: Agent = Agent::config_builder().proxy(None).build().into();
    let guard = fetch_script_to_temp(&agent, &url).unwrap();
    assert_eq!(fs::read_to_string(guard.path()).unwrap(), expected);
    let script_path = guard.path().to_path_buf();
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
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn windows_replace_flow_installs_and_rolls_back_on_failure() {
    let dir = env::temp_dir().join(format!("fast-rs-win-flow-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("fast-rs.exe");
    let backup = backup_path_for(&exe);

    fs::write(&exe, b"old-v1").unwrap();
    run_windows_replace_flow(&exe, || {
        assert!(!exe.exists() && backup.is_file());
        fs::write(&exe, b"new-v2")?;
        Ok(())
    })
    .unwrap();
    assert_eq!(fs::read(&exe).unwrap(), b"new-v2");
    assert!(backup.is_file());

    let err = run_windows_replace_flow(&exe, || Err(Error::Update("failed".into()))).unwrap_err();
    assert!(matches!(err, Error::Update(_)));
    assert_eq!(fs::read(&exe).unwrap(), b"new-v2");

    let partial_err = run_windows_replace_flow(&exe, || {
        fs::write(&exe, b"partial-v3")?;
        Err(Error::Update("installer failed after writing".into()))
    })
    .unwrap_err();
    assert!(matches!(partial_err, Error::Update(_)));
    assert_eq!(fs::read(&exe).unwrap(), b"new-v2");

    let missing_err = run_windows_replace_flow(&exe, || Ok(())).unwrap_err();
    assert!(matches!(missing_err, Error::Update(_)));
    assert_eq!(fs::read(&exe).unwrap(), b"new-v2");

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(not(windows))]
#[test]
fn unix_installer_receives_unmanaged_install_dir() {
    use fast_rs::updater::execute_installer_in_dir;

    let dir = env::temp_dir().join(format!("fast-rs-unix-exec-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let exe = dir.join("fast-rs");
    let script = dir.join("mock.sh");
    let marker = dir.join("recorded-dir");
    fs::write(
        &script,
        format!(
            "printf '%s' \"$FAST_RS_UNMANAGED_INSTALL\" > '{}'\n",
            marker.display()
        ),
    )
    .unwrap();

    execute_installer_in_dir(&script, &exe, &dir).unwrap();
    assert_eq!(fs::read_to_string(&marker).unwrap(), dir.to_string_lossy());

    fs::write(&script, "exit 3\n").unwrap();
    let err = execute_installer_in_dir(&script, &exe, &dir).unwrap_err();
    assert!(matches!(err, Error::Update(_)));
    let _ = fs::remove_dir_all(&dir);
}
