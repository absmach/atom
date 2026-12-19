//! The sign-in page: there when nobody is signed in, and it signs in.

use super::api::{path, Visitor};
use super::visits::{Check, DESKTOP, WAIT};
use super::{Visit, SIGN_IN};
use crate::run::database::PASSWORD;
use crate::ui::tab::Tab;
use anyhow::Result;
use proton_core::screens::{Kind, Screen};
use serde_json::{json, Value};

impl Check<'_> {
    /// Nobody signed in gets the sign-in page, and it signs in.
    pub fn sign_in(&mut self) -> Result<Option<Visit>> {
        let all = self.visitors();
        let opens = |v: &Visitor, s: &Screen| s.roles.iter().any(|r| v.roles.contains(r));
        let Some((v, s)) = self
            .plan
            .screens
            .iter()
            .filter(|s| matches!(s.kind, Kind::List | Kind::Create))
            .find_map(|s| Some((all.iter().find(|v| opens(v, s))?, s)))
        else {
            return Ok(None);
        };
        let mut visit = Visit {
            screen: SIGN_IN.into(),
            role: "nobody".into(),
            person: v.name.clone(),
            path: path(s, None, v),
            ..Visit::default()
        };
        (self.say)("signing in with the form".into());
        let mut tab = self.browser.tab()?;
        self.browser.size(&tab, DESKTOP, false)?;
        let url = format!("{}{}", self.url, visit.path);
        self.browser.open(&mut tab, &url)?;
        let page = self.look(&mut tab)?;
        self.keep(&tab, &mut visit)?;
        // Asking who is signed in may be refused: that is how it knows.
        tab.wrong.retain(|w| !w.ends_with(" answered 401"));
        match page {
            Some(p) if p.screen == SIGN_IN => {
                for e in &p.unnamed {
                    visit
                        .problems
                        .push(format!("{e} has no label a screen reader could say"));
                }
                self.fill_in(&mut tab, v, &s.id, &mut visit)?;
            }
            _ => visit.problems.push(format!(
                "{} without signing in does not show the sign-in page (data-screen=\"{SIGN_IN}\")",
                visit.path
            )),
        }
        visit.problems.append(&mut tab.wrong);
        self.browser.close(tab);
        Ok(Some(visit))
    }

    pub fn fill_in(
        &mut self,
        tab: &mut Tab,
        v: &Visitor,
        to: &str,
        visit: &mut Visit,
    ) -> Result<()> {
        let field = |which: &str| {
            format!(
                "(() => {{ const e = [...document.querySelectorAll('[data-screen=\"{SIGN_IN}\"] input')]\
                 .find(e => {which}); if (!e) return false; e.focus(); e.select(); return true }})()"
            )
        };
        let who = field("['text', 'email', 'search'].includes(e.type)");
        let secret = field("e.type === 'password'");
        for (script, text, what) in [
            (who, v.identifier.as_str(), "a name"),
            (secret, PASSWORD, "a password"),
        ] {
            if self.browser.eval(tab, &script)? != json!(true) {
                visit
                    .problems
                    .push(format!("the sign-in page has no field for {what}"));
                return Ok(());
            }
            self.browser.write(tab, text)?;
        }
        let send = "(() => { const f = document.activeElement.form; \
                    if (f) f.requestSubmit(); return !!f })()";
        if self.browser.eval(tab, send)? != json!(true) {
            visit
                .problems
                .push("the sign-in fields are not in a form: Enter does not send it".into());
            return Ok(());
        }
        let there = format!(
            "(() => {{ const e = document.querySelector('[data-screen]:not([data-screen=\"{SIGN_IN}\"])'); \
             return e && e.dataset.screen }})()"
        );
        match self.browser.until(tab, &there, WAIT)? {
            Value::String(s) if s == to => {}
            Value::String(s) => visit.problems.push(format!(
                "signing in leads to `{s}` instead of the page asked for, `{to}`"
            )),
            _ => visit
                .problems
                .push("signing in with the right password does not lead on".into()),
        }
        Ok(())
    }
}
