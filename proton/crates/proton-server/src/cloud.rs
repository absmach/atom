//! The project's code in git and in Atom Cloud, as a person works on it.

use crate::api::{work, Answer, Shared};
use crate::App;
use anyhow::Result;
use axum::extract::State;
use axum::Json;
use proton_engine::cloud::login::Login;
use proton_engine::cloud::{self, code};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, MutexGuard};

/// The last sign-in that was begun here.
#[derive(Default)]
pub struct Signing {
    /// The page the person signs in on, while that is waited for.
    address: Option<String>,
    failed: Option<String>,
    stop: Arc<AtomicBool>,
}

impl App {
    fn signing(&self) -> MutexGuard<'_, Signing> {
        self.signing.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub async fn state(State(app): Shared) -> Answer {
    work(app, |app| {
        let code = code::state(&app.dir)?;
        let signing = app.signing();
        Ok(json!({
            "code": code,
            "address": cloud::address(),
            "signing": signing.address,
            "failed": signing.failed,
        }))
    })
    .await
}

#[derive(Deserialize)]
pub struct Where {
    url: String,
}

/// Begin a sign-in. The page opens the address, and hears by news how it went.
pub async fn login(State(app): Shared, Json(of): Json<Where>) -> Answer {
    work(app, move |app| {
        let login = Login::begin(&of.url)?;
        let address = login.address.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let before = std::mem::replace(
            &mut *app.signing(),
            Signing {
                address: Some(address.clone()),
                failed: None,
                stop: stop.clone(),
            },
        );
        before.stop.store(true, Ordering::Relaxed);
        // The window may close meanwhile.
        let told = Arc::downgrade(app);
        std::thread::spawn(move || {
            let done = login.wait(&stop);
            let Some(app) = told.upgrade() else { return };
            // Another took its place, or the person gave up.
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let mut signing = app.signing();
            signing.address = None;
            signing.failed = done.err().map(|e| format!("{e:#}"));
            drop(signing);
            app.tell("cloud", Value::Null);
        });
        app.tell("cloud", Value::Null);
        Ok(json!({ "address": address }))
    })
    .await
}

/// Give up a sign-in that waits, or else sign out.
pub async fn logout(State(app): Shared) -> Answer {
    work(app, |app| {
        let before = std::mem::take(&mut *app.signing());
        before.stop.store(true, Ordering::Relaxed);
        let told = match before.address {
            Some(_) => true,
            None => cloud::login::logout()?.is_none_or(|(_, told)| told),
        };
        app.tell("cloud", Value::Null);
        Ok(json!({ "told": told }))
    })
    .await
}

pub async fn apps(State(app): Shared) -> Answer {
    work(app, |_| cloud::workspaces()).await
}

#[derive(Deserialize)]
pub struct Place {
    workspace: String,
    app: String,
    /// Add the app first, with this name.
    name: Option<String>,
}

pub async fn connect(State(app): Shared, Json(to): Json<Place>) -> Answer {
    changed(app, move |app| {
        code::connect(&app.dir, &to.workspace, &to.app, to.name.as_deref()).map(drop)
    })
    .await
}

#[derive(Deserialize)]
pub struct Commit {
    message: String,
    /// Every change without one.
    files: Vec<String>,
}

pub async fn commit(State(app): Shared, Json(of): Json<Commit>) -> Answer {
    changed(app, move |app| {
        code::commit(&app.dir, &of.message, &of.files).map(drop)
    })
    .await
}

pub async fn push(State(app): Shared) -> Answer {
    changed(app, |app| code::push(&app.dir).map(drop)).await
}

async fn changed(app: Arc<App>, of: impl FnOnce(&App) -> Result<()> + Send + 'static) -> Answer {
    work(app, move |app| {
        let done = of(app);
        // Also when it failed: a part of it may be done.
        app.tell("cloud", Value::Null);
        done
    })
    .await
}
