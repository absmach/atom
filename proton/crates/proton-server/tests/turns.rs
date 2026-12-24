//! Turns of an agent, with a stand-in for Pi: a script that does what it is
//! asked, and prints what Pi prints.
#![cfg(target_os = "linux")]

mod common;

use common::{studio, until};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt as _;

const PI: &str = r#"#!/bin/sh
echo '{"type":"session","id":"s1"}'
for prompt; do :; done
case "$prompt" in
*WIDEN*) echo '@id("read") permit (principal, action == Action::"read", resource is Tag);' > schema/app.cedar;;
*SLEEP*) sleep 30;;
esac
echo '{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"ok"}],"stopReason":"stop"}}'
"#;

/// One test, since the stand-in is found on the PATH of the whole process.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_is_followed_agreed_to_stopped_and_undone() {
    let s = studio("turns").await;
    let bin = s.dir.with_extension("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("pi"), PI).unwrap();
    std::fs::set_permissions(bin.join("pi"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap();
    std::env::set_var("PATH", format!("{}:{path}", bin.display()));
    let turn = |text: &str| json!({ "task": "said", "text": text, "kind": "pi" });
    let rules = || std::fs::read_to_string(s.dir.join("schema/app.cedar")).unwrap();
    s.good("GET /api/review", Value::Null).await;
    let first = rules();

    // What it widened waits for a person, and nothing else begins.
    let id = s.good("POST /api/turns", turn("WIDEN it")).await["id"].clone();
    let done = until(&s, "GET /api/turns", |a| a["working"] == false).await;
    assert_eq!(done["waiting"], id, "{done}");
    let one = &done["turns"][0];
    assert_eq!(one["turn"]["prompt"], "WIDEN it");
    let said = |event: &str| {
        let events = one["events"].as_array().unwrap();
        events.iter().any(|e| e["event"] == event)
    };
    assert!(said("text") && said("file") && said("checked"), "{one}");
    assert_eq!(s.ask("POST /api/turns", turn("more")).await.0, 400);

    // Agreed to here, it is agreed to under Access too.
    let line = format!("POST /api/turns/{id}/accept");
    let accepted = s.good(&line, Value::Null).await;
    assert_eq!(accepted["more"], json!([]));
    let review = s.good("GET /api/review", Value::Null).await;
    assert_eq!(review["review"]["held"], json!([]), "{review}");

    let line = format!("POST /api/turns/{id}/undo");
    s.good(&line, json!({})).await;
    assert_eq!(rules(), first);

    // One at a time, until it is stopped.
    s.good("POST /api/turns", turn("SLEEP")).await;
    let (status, why) = s.ask("POST /api/turns", turn("another")).await;
    assert!(status == 400 && why["error"].as_str().unwrap().contains("at work"));
    assert_eq!(
        s.good("GET /api/review", Value::Null).await["working"],
        true
    );
    s.good("DELETE /api/turns", Value::Null).await;
    let done = until(&s, "GET /api/turns", |a| a["working"] == false).await;
    let last = done["turns"].as_array().unwrap().last().unwrap();
    assert_eq!(last["turn"]["status"]["ended"], "stopped", "{last}");

    // One that cannot begin says why.
    let none = json!({ "task": "said", "text": "x", "kind": "nobody" });
    assert_eq!(s.ask("POST /api/turns", none).await.0, 400);
    let after = s.good("GET /api/turns", Value::Null).await;
    assert_eq!(after["working"], false);
    std::fs::remove_dir_all(&s.dir).unwrap();
    std::fs::remove_dir_all(&bin).unwrap();
}
