//! One question, to a stand-in for Pi.
#![cfg(target_os = "linux")]

use proton_harness::question::ask;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

/// Answers with its prompt, and with how many files are around it.
const PI: &str = r#"#!/bin/sh
for prompt; do :; done
case "$prompt" in
  slow) sleep 30;;
  wrong) echo 'no such model' >&2; exit 1;;
esac
said="$prompt, $(ls -A | wc -l) files"
echo '{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"'"$said"'"}],"stopReason":"stop"}}'
echo '{"type":"agent_end"}'
"#;

#[test]
fn a_question_is_answered_away_from_any_project() {
    let bin = std::env::temp_dir().join(format!("harness-question-{}", std::process::id()));
    fs::create_dir_all(&bin).unwrap();
    let pi = bin.join("pi");
    fs::write(&pi, PI).unwrap();
    fs::set_permissions(&pi, PermissionsExt::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap();
    std::env::set_var("PATH", format!("{}:{path}", bin.display()));

    let minute = Duration::from_secs(60);
    assert_eq!(ask("pi", "hello", true, minute).unwrap(), "hello, 0 files");
    let why = ask("pi", "wrong", false, minute).unwrap_err().to_string();
    assert!(why.contains("no such model"), "{why}");
    let began = Instant::now();
    let why = ask("pi", "slow", false, Duration::from_millis(300)).unwrap_err();
    assert!(why.to_string().contains("no answer"), "{why}");
    assert!(began.elapsed() < Duration::from_secs(10));
    assert!(ask("pi", &"x".repeat(200_000), false, minute).is_err());
    fs::remove_dir_all(&bin).unwrap();
}
