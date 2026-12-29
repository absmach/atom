//! What the installer writes for each shell, from the commands themselves.

use std::process::Command;

fn atom(args: &[&str]) -> std::process::Output {
    let mut atom = Command::new(env!("CARGO_BIN_EXE_atom"));
    atom.args(args).output().expect("atom")
}

#[test]
fn each_shell_completes_the_commands_and_their_values() {
    for shell in ["bash", "fish", "zsh"] {
        let out = atom(&["completions", shell]);
        assert!(out.status.success(), "{shell}");
        let script = String::from_utf8(out.stdout).unwrap();
        for word in ["migrate", "concurrent-indexes", "postgres", "opencode"] {
            assert!(script.contains(word), "{shell}: {word}");
        }
    }
    assert!(!atom(&["completions", "tcsh"]).status.success());
}

#[test]
fn a_database_goes_by_its_names_only() {
    let app = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../examples/shop");
    let sql = |d: &str| atom(&["sql", app, "--dialect", d]);
    assert_eq!(sql("pg").stdout, sql("postgres").stdout);
    assert_ne!(sql("sqlite").stdout, sql("postgres").stdout);
    let refused = String::from_utf8(sql("mysql").stderr).unwrap();
    assert!(refused.contains("postgres, sqlite"), "{refused}");
}
