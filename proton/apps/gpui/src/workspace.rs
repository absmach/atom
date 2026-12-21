//! The open project, for the views to watch: it says when it was read again.

use futures::StreamExt as _;
use gpui_kit::*;
pub use proton_studio::project::InputFile;
use proton_studio::project::{watch, News, Open};
use std::ops::Deref;
use std::path::PathBuf;

pub struct Workspace {
    open: Open,
    /// It tells of changes until it is dropped.
    _watcher: Option<Box<dyn std::any::Any>>,
}

impl Deref for Workspace {
    type Target = Open;

    fn deref(&self) -> &Open {
        &self.open
    }
}

pub enum WorkspaceEvent {
    Reloaded,
    /// Only the app's own UI changed: its plan, its look or its last check.
    Screens,
}

impl EventEmitter<WorkspaceEvent> for Workspace {}

impl Workspace {
    pub fn new(dir: PathBuf, cx: &mut Context<Self>) -> Self {
        let open = Open::new(dir);
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let watcher = watch(&open.dir, move |news| {
            let _ = tx.unbounded_send(news);
        });
        cx.spawn(async move |this, cx| {
            while let Some(news) = rx.next().await {
                let told = this.update(cx, |w, cx| match news {
                    News::Screens => cx.emit(WorkspaceEvent::Screens),
                    News::Project(loaded) => {
                        w.open.set(*loaded);
                        cx.emit(WorkspaceEvent::Reloaded);
                        cx.notify();
                    }
                });
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            open,
            _watcher: watcher.map(|w| Box::new(w) as _),
        }
    }
}
