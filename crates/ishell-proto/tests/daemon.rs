// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::Path;

use ishell_proto::daemon::{RuntimeDirError, directory, socket};

#[test]
fn the_socket_is_in_the_runtime_directory() {
    let directory = directory(Some("/run/user/1000".into())).unwrap();

    assert_eq!(directory, Path::new("/run/user/1000/ishell"));
    assert_eq!(
        socket(&directory),
        Path::new("/run/user/1000/ishell/ishelld.sock")
    );
}

#[test]
fn there_is_no_fallback_for_the_runtime_directory() {
    assert_eq!(directory(None), Err(RuntimeDirError::Missing));
    assert_eq!(directory(Some("".into())), Err(RuntimeDirError::Missing));
    assert_eq!(
        directory(Some("run".into())),
        Err(RuntimeDirError::Relative("run".into()))
    );
}
