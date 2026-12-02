use std::process::Command;

#[test]
fn help_and_version_exit_cleanly() {
    let bin = env!("CARGO_BIN_EXE_fast-rs");

    let help = Command::new(bin).arg("--help").output().unwrap();
    assert_eq!(help.status.code(), Some(0));
    let help_out = String::from_utf8(help.stdout).unwrap();
    assert!(help_out.contains("Usage: fast-rs"));
    assert!(help.stderr.is_empty());

    let version = Command::new(bin).arg("-V").output().unwrap();
    assert_eq!(version.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(version.stdout).unwrap(),
        format!("fast-rs {}\n", env!("CARGO_PKG_VERSION"))
    );
    assert!(version.stderr.is_empty());
}

#[test]
fn invalid_arguments_exit_with_usage_code_two() {
    let bin = env!("CARGO_BIN_EXE_fast-rs");

    for args in [
        vec!["--duration", "99"],
        vec!["--connections", "0"],
        vec!["unknown"],
    ] {
        let out = Command::new(bin).args(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "args={args:?}");
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(err.contains("Try --help for usage."), "stderr={err:?}");
    }
}
