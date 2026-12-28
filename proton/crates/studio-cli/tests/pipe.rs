//! `sql app | head -1`: whoever reads may stop, and that is no error.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};

#[test]
fn a_closed_pipe_ends_quietly() {
    let app = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../examples/proton-app");
    let mut studio = Command::new(env!("CARGO_BIN_EXE_studio"))
        .args(["sql", app])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("studio");
    let mut line = String::new();
    BufReader::with_capacity(16, studio.stdout.take().unwrap())
        .read_line(&mut line)
        .expect("a line");
    assert!(!line.is_empty());
    let mut errors = String::new();
    studio
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut errors)
        .unwrap();
    studio.wait().unwrap();
    assert_eq!(errors, "");
}
