//! Where the migrations no longer give the tables Cedar describes, looked for
//! again whenever one of the two changes.

use crate::workspace::Workspace;
use gpui_kit::*;
use proton_cli::db;
use proton_cli::drift::Finding;
use proton_core::sql::{self, Dialect};
use proton_studio::drift::differences;

type Inputs = (Dialect, String, Vec<(String, String)>);

pub struct DriftView {
    workspace: Entity<Workspace>,
    /// What `found` was worked out from, to do it again only on change.
    built: Option<Inputs>,
    found: Option<Vec<Finding>>,
    _task: Option<Task<()>>,
    _sub: Subscription,
}

impl DriftView {
    pub fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&workspace, |this, _, cx| this.look(cx));
        let mut v = Self {
            workspace,
            built: None,
            found: None,
            _task: None,
            _sub: sub,
        };
        v.look(cx);
        v
    }

    /// The differences, each with the migration that brought it in; none
    /// until they are known, or when there are no migrations or one of them
    /// fails to run.
    pub fn found(&self) -> Option<&[Finding]> {
        self.found.as_deref()
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let Some(schema) = ws.project.as_ref().and_then(|p| p.schema.as_ref()) else {
            return;
        };
        let d = ws.database();
        let ddl = sql::ddl(schema, d);
        let files = db::sql_files(&ws.dir.join("migrations").join(db::dialect_dir(d)));
        let inputs = (d, ddl, files);
        if self.built.as_ref() == Some(&inputs) {
            return;
        }
        self.built = Some(inputs.clone());
        let job = cx.background_spawn(async move {
            let (d, ddl, files) = inputs;
            differences(d, &ddl, &files)
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let found = job.await;
            let _ = this.update(cx, |v, cx| {
                v.found = found;
                cx.notify();
            });
        }));
    }
}
