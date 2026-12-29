//! From one project to another, in a program with windows.
#![cfg(target_os = "linux")]

mod common;

use common::{serving, until};
use proton_server::Windows;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// What the window was told: what to show, and whether beside this one.
#[derive(Default)]
struct Told(Mutex<Vec<(Asked, bool)>>);

#[derive(Debug, PartialEq)]
enum Asked {
    Open(PathBuf),
    Choose,
    Create,
}

impl Told {
    fn take(&self) -> Vec<(Asked, bool)> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

impl Windows for Told {
    fn open(&self, dir: PathBuf, beside: bool) {
        self.0.lock().unwrap().push((Asked::Open(dir), beside));
    }

    fn choose(&self, beside: bool) {
        self.0.lock().unwrap().push((Asked::Choose, beside));
    }

    fn create(&self, beside: bool) {
        self.0.lock().unwrap().push((Asked::Create, beside));
    }
}

/// One test, since the settings and the stand-in for an agent are the whole
/// process's.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_is_left_for_another_only_when_nothing_works_there() {
    let told = Arc::new(Told::default());
    let s = serving("windows", false, Some(told.clone())).await;
    let own = s.dir.with_extension("own");
    let (other, bin) = (own.join("other"), own.join("bin"));
    for dir in [&other, &bin, &own.join("proton")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::env::set_var("XDG_CONFIG_HOME", &own);
    std::fs::write(own.join("proton/studio-recent"), other.to_str().unwrap()).unwrap();
    std::fs::write(bin.join("pi"), "#!/bin/sh\nsleep 30\n").unwrap();
    std::fs::set_permissions(bin.join("pi"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap();
    std::env::set_var("PATH", format!("{}:{path}", bin.display()));

    let to = |how: Value| {
        let mut body = json!({ "dir": other });
        body.as_object_mut()
            .unwrap()
            .extend(how.as_object().unwrap().clone());
        body
    };
    let open = |body: Value| s.good("POST /api/projects", body);
    let nothing = json!({ "stops": [] });
    assert_eq!(open(to(json!({}))).await, nothing);
    assert_eq!(told.take(), [(Asked::Open(other.clone()), false)]);
    assert_eq!(
        s.ask("POST /api/projects", json!({ "dir": "/" })).await.0,
        400
    );
    assert_eq!(told.take(), []);
    let new = json!({ "new": true });
    assert_eq!(open(new.clone()).await, nothing);
    assert_eq!(told.take(), [(Asked::Create, false)]);
    let named = to(new.clone());
    assert_eq!(s.ask("POST /api/projects", named).await.0, 400);
    assert_eq!(told.take(), []);

    let turn = json!({ "task": "said", "text": "wait", "kind": "pi" });
    s.good("POST /api/turns", turn).await;
    until(&s, "GET /api/turns", |a| a["working"] == true).await;
    let agent = json!({ "stops": ["agent"] });
    assert_eq!(open(to(json!({}))).await, agent);
    assert_eq!(open(json!({})).await, agent);
    assert_eq!(open(new).await, agent);
    assert_eq!(told.take(), [], "the person decides first");
    assert_eq!(open(to(json!({ "beside": true }))).await, nothing);
    assert_eq!(open(json!({ "sure": true })).await, nothing);
    assert_eq!(open(json!({ "new": true, "beside": true })).await, nothing);
    let told = told.take();
    let all = [
        (Asked::Open(other), true),
        (Asked::Choose, false),
        (Asked::Create, true),
    ];
    assert_eq!(told, all);

    s.good("DELETE /api/turns", Value::Null).await;
    std::fs::remove_dir_all(&own).unwrap();
    std::fs::remove_dir_all(&s.dir).unwrap();
}
