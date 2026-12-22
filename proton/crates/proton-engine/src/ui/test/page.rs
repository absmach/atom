//! What a page shows by its marks, against the plan and what Atom allows.

use super::api::{Api, Visitor};
use super::Visit;
use anyhow::Result;
use proton_core::screens::{Access, Kind, Rules, Screen, MANAGE_ACCESS};
use serde::Deserialize;
use serde_json::Value;

/// What a page shows, by its marks.
#[derive(Debug, Default, Deserialize)]
pub struct Page {
    pub screen: String,
    pub fields: Vec<String>,
    pub actions: Vec<String>,
    pub parts: Vec<String>,
    /// Of the parts, those a record can be added to.
    pub adds: Vec<String>,
    pub unnamed: Vec<String>,
    pub token: bool,
    pub wide: bool,
}

pub const LOOK: &str = r#"(() => {
  const seen = e => e.checkVisibility({ opacityProperty: true, visibilityProperty: true })
    && e.getBoundingClientRect().width > 0;
  const root = [...document.querySelectorAll('[data-screen]')]
    .find(e => seen(e) || e.innerText.trim());
  if (!root) return null;
  const marks = name => [...new Set([...root.querySelectorAll(`[${name}]`)]
    .filter(e => seen(e) && (name === 'data-part' || !e.closest('[data-part]')))
    .map(e => e.getAttribute(name)))];
  const name = e => (e.getAttribute('aria-label') || e.getAttribute('aria-labelledby')
    || e.title || [...(e.labels || [])].map(l => l.innerText).join('') || '').trim();
  const unnamed = [...document.querySelectorAll('input, select, textarea, button, a[href]')]
    .filter(e => seen(e) && e.type !== 'hidden' && e.type !== 'submit' && !name(e)
      && !(e.matches('button, a') && (e.innerText.trim() || e.querySelector('img[alt]:not([alt=""]), svg title'))))
    .map(e => e.tagName.toLowerCase() + (e.name ? ` "${e.name}"` : ''));
  const kept = [localStorage, sessionStorage].some(s => Object.keys(s)
    .some(k => /eyJ[\w-]+\.eyJ/.test(s.getItem(k))));
  const page = document.documentElement;
  return { screen: root.dataset.screen, fields: marks('data-field'), actions: marks('data-action'),
    parts: marks('data-part'), adds: [...root.querySelectorAll('[data-part]')]
      .filter(p => [...p.querySelectorAll('[data-action="create"]')].some(seen)).map(p => p.dataset.part),
    unnamed: [...new Set(unnamed)], token: kept,
    wide: page.scrollWidth > page.clientWidth + 1 };
})()"#;

/// One opening of a screen, to compare with the plan.
pub struct Seen<'a> {
    pub rules: &'a Rules<'a>,
    pub screen: &'a Screen,
    pub by: &'a Visitor,
    pub api: &'a Api,
    /// The record the page is about.
    pub record: Option<&'a Value>,
    /// The records of its model the person sees.
    pub records: &'a [Value],
}

/// Nothing, or a no: it may go without saying.
fn says_nothing(v: &Value) -> bool {
    v.is_null() || *v == Value::Bool(false)
}

impl Seen<'_> {
    /// Add to `visit` what differs.
    pub fn compare(&self, page: &Page, visit: &mut Visit) -> Result<()> {
        let Seen {
            rules,
            screen: s,
            by: v,
            api,
            record,
            records,
        } = *self;
        let has = |roles: &Vec<String>| roles.iter().any(|r| v.roles.contains(r));
        let mine = |f: &String| s.only.get(f).is_none_or(has);
        for f in &s.fields {
            let shown = page.fields.contains(f);
            if !mine(f) {
                if shown {
                    visit.problems.push(format!(
                        "shows `{f}`, which is for {}",
                        s.only[f].join(", ")
                    ));
                }
                continue;
            }
            if shown {
                continue;
            }
            match s.kind {
                // A list without records may have no headings, and what no
                // record has to say need not be shown.
                Kind::List if records.iter().all(|r| says_nothing(&r[f])) => continue,
                // Nothing to show, or not for this person on this record.
                Kind::Detail if record.is_some_and(|r| says_nothing(&r[f])) => continue,
                Kind::Edit => {
                    let sure = v
                        .roles
                        .iter()
                        .any(|r| *rules.field_access(&s.model, "update", f, r) == Access::Yes);
                    let target = format!("update.{f}");
                    if !sure && !record.map_or(Ok(false), |r| api.may(&s.model, r, &target))? {
                        continue;
                    }
                }
                _ => {}
            }
            visit.problems.push(format!(
                "does not show `{f}`: nothing with data-field=\"{f}\" is seen"
            ));
        }
        if s.kind == Kind::List && records.is_empty() {
            visit
                .notes
                .push(format!("{} sees no {} in the seeds", v.name, s.model));
        }
        for f in &page.fields {
            let known = f.split('.').next().unwrap_or(f);
            if s.preset.contains_key(known) {
                visit
                    .problems
                    .push(format!("asks for `{f}`, which is set without asking"));
            } else if !s.fields.iter().any(|x| x == known) {
                visit
                    .problems
                    .push(format!("shows `{f}`, which the plan does not have"));
            }
        }
        // The button that sends a form is the action it needs.
        let sends = match s.kind {
            Kind::Create => Some("create"),
            Kind::Edit => Some("update"),
            _ => None,
        };
        for (a, roles) in &s.actions {
            if Some(a.as_str()) == sends {
                continue;
            }
            let shown = page.actions.contains(a);
            let row = s.kind == Kind::List && a != "create" && a != "search";
            let set = |m| rules.sets(m).iter().any(|(f, _)| f == a);
            let ask = match a.as_str() {
                "share" => MANAGE_ACCESS.to_string(),
                a if rules.schema.model(&s.model).is_some_and(set) => format!("update.{a}"),
                a => a.to_string(),
            };
            let allowed = match record {
                Some(r) if has(roles) && a != "create" => api.may(&s.model, r, &ask)?,
                _ => has(roles),
            };
            if shown && !allowed {
                visit.problems.push(format!(
                    "offers `{a}`, which {} may not do{}",
                    v.name,
                    if has(roles) { " to this record" } else { "" }
                ));
            } else if !shown && allowed {
                if row && records.is_empty() {
                    // Said above.
                } else if row {
                    visit
                        .notes
                        .push(format!("no row offers `{a}`; none may allow it"));
                } else if a == "search" {
                    // A short list does well without.
                    visit.notes.push(
                        "has no search box (data-action=\"search\"): fine only for a list that stays short"
                            .into(),
                    );
                } else {
                    visit.problems.push(format!(
                        "does not offer `{a}`: nothing with data-action=\"{a}\" is seen"
                    ));
                }
            }
        }
        for a in &page.actions {
            if Some(a.as_str()) != sends && !s.actions.contains_key(a) {
                visit
                    .problems
                    .push(format!("offers `{a}`, which the plan does not have"));
            }
        }
        for m in &s.parts {
            let reads = v.roles.iter().any(|r| rules.can(m, "read", r));
            if reads && !page.parts.contains(m) {
                visit.problems.push(format!(
                    "does not list the {m} records: nothing with data-part=\"{m}\" is seen"
                ));
            }
            let kept = rules.schema.model(m).is_some_and(|p| rules.in_place(p));
            let may = v.roles.iter().any(|r| rules.can(m, "create", r));
            if kept && may && page.parts.contains(m) && !page.adds.contains(m) {
                visit.notes.push(format!(
                    "no way to add a {m} is seen: nothing in its data-part has data-action=\"create\"; \
                     fine only if {} may not add one here",
                    v.name
                ));
            }
        }
        for e in &page.unnamed {
            visit
                .problems
                .push(format!("{e} has no label a screen reader could say"));
        }
        if page.token {
            visit.problems.push(
                "keeps the sign-in token in the browser's storage, where any script reads it: the cookie is enough".into(),
            );
        }
        Ok(())
    }
}
