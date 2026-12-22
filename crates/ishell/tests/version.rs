// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

use std::process::Command;

#[test]
fn prints_its_name_and_version() {
    let output = Command::new(env!("CARGO_BIN_EXE_ishell"))
        .arg("--version")
        .output()
        .unwrap();

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        concat!("ishell ", env!("CARGO_PKG_VERSION"), "\n"),
    );
}

/// In a pipe there is nowhere to draw, and no daemon is started for that.
#[test]
fn the_interface_needs_a_terminal() {
    let output = Command::new(env!("CARGO_BIN_EXE_ishell"))
        .env_clear()
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout, b"");
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(message.contains("ishell ctl"), "{message}");
}
