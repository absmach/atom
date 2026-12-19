//! `ui/AGENTS.md`: what to build, with what, and how it is checked. Written
//! for any coding agent and any web technology.

use super::settings::{Settings, STYLES};
use proton_core::screens::{needs, Access, Kind, Rules, Screen, Screens, FILE};
use std::fmt::Write as _;

const BEGIN: &str = "<!-- proton: begin. `proton ui prepare` writes this part again. -->";
const END: &str = "<!-- proton: end -->";

/// The guide in its file: Proton's part is replaced, the rest stays.
pub fn into_file(before: &str, guide: &str) -> String {
    let part = format!("{BEGIN}\n{guide}{END}\n");
    match (before.find(BEGIN), before.find(END)) {
        (Some(a), Some(b)) if a < b => {
            let rest = before[b + END.len()..].trim_start_matches('\n');
            format!("{}{part}{rest}", &before[..a])
        }
        _ if before.trim().is_empty() => part,
        _ => format!("{part}\n{before}"),
    }
}

/// Where a screen is: one about a record has its id at the end.
pub fn path(s: &Screen) -> String {
    match s.kind {
        Kind::List | Kind::Create => format!("/{}", s.id),
        Kind::Detail | Kind::Edit => format!("/{}/<id>", s.id),
    }
}

pub fn text(plan: &Screens, settings: &Settings, rules: &Rules) -> String {
    let mut s = String::from(START);
    let _ = writeln!(s, "\n## Look and technology\n");
    let _ = writeln!(s, "- Built with: {}", settings.technology);
    if !settings.style.is_empty() {
        let known = STYLES.iter().find(|k| k.0 == settings.style);
        let _ = match known {
            Some((name, says)) => writeln!(s, "- Style: {name}. {says}."),
            None => writeln!(s, "- Style: {}", settings.style),
        };
    }
    if !settings.color.is_empty() {
        let _ = writeln!(s, "- Accent colour: {}", settings.color);
    }
    let first = match settings.device.as_str() {
        "phone" => "a phone; it must also work on a desktop",
        _ => "a desktop; it must also work on a phone",
    };
    let _ = writeln!(s, "- Designed first for {first}.");
    if !settings.notes.trim().is_empty() {
        let _ = writeln!(s, "\nFrom the person: {}", settings.notes.trim());
    }
    let _ = writeln!(
        s,
        "\n## The screens\n\n`{FILE}` has each screen's fields and actions. Build exactly these, at these paths:\n"
    );
    let _ = writeln!(
        s,
        "| Screen | Path | For | `data-screen` |\n|---|---|---|---|"
    );
    for x in &plan.screens {
        let _ = writeln!(
            s,
            "| {} | `{}` | {} | `{}` |",
            x.title,
            path(x),
            x.roles.join(", "),
            x.id
        );
    }
    s.push_str(if rules.people() == ["member"] {
        "\n`member` is anyone who is signed in: this app has no roles.\n"
    } else {
        "\nA person sees a screen when any of their roles is one it is for.\n"
    });
    s.push_str(CONTRACT_RULES);
    reach(plan, rules, &mut s);
    s.push_str(WORK);
    s
}

/// Which records each role reaches, where not all of them.
fn reach(plan: &Screens, rules: &Rules, s: &mut String) {
    let mut lines: Vec<String> = Vec::new();
    for x in &plan.screens {
        let mut actions = vec![needs(x.kind)];
        actions.extend(x.actions.keys().map(String::as_str));
        for a in actions {
            for r in &x.roles {
                if let Access::When(ways) = rules.access(&x.model, a, r) {
                    let ways: Vec<String> = ways.iter().map(|w| w.join(" and ")).collect();
                    let line = format!("- {r} may {a} {} where {}", x.model, ways.join(", or "));
                    if !lines.contains(&line) {
                        lines.push(line);
                    }
                }
            }
        }
    }
    if lines.is_empty() {
        return;
    }
    s.push_str(
        "\n## Who reaches which records\n\nAtom decides this on every request. It is here so that\n\
         texts, empty lists and forms fit: do not decide it again in the UI.\n\n",
    );
    s.push_str(&lines.join("\n"));
    s.push('\n');
}

const START: &str = "# The app's UI

Everything for the UI lives in this folder, `ui/`. The models and access rules
are beside it in `../schema/` and belong to the app, not to the UI: if the UI
seems to need a change there, say so and stop.
";

const CONTRACT_RULES: &str = "
A person with no screen open to them at a path gets a page that says so, with
`data-screen=\"none\"`. `/` leads to the first screen the person may open.

## Marks

Proton checks the pages in a browser, whatever they are built with, by these
attributes on the elements a person sees:

| Attribute | On |
|---|---|
| `data-screen=\"<id>\"` | the screen's outermost element, once its data is there (not while loading) |
| `data-field=\"<name>\"` | each field: a list's column heading, a page's value, a form's input |
| `data-action=\"create\"`, `\"update\"`, `\"delete\"`, or the app's own | the button or link that does it or opens its form |
| `data-part=\"<Model>\"` | a list of a model's records on another record's page |
| `data-screen=\"sign-in\"` | the sign-in page, shown at any path when nobody is signed in |

Show a field or an action only to the roles the screen names for it (`only`,
`actions`); on a record, also ask `/app/check` before showing `update`,
`delete` or the app's own.

## The API

`app.openapi.json` describes it, with this app's models. Generate the client's
types from it where the language has a generator, and put all calls in one
module. Do not edit the file, and do not reach the database or Atom any other
way.

- The UI and Atom have one address: Atom is under `/atom`, so a list is
  `POST /atom/app/list`. `proton run` sets this up; in production the web
  server forwards `/atom/` to Atom and drops the prefix.
- Code on a server of the UI's own reaches Atom at `$ATOM_URL`, without the
  prefix, and sends the `atom_token` cookie's value as `Authorization: Bearer`.
- **Sign-in** is `POST /atom/auth/login` with `identifier` and `secret`. Atom
  sets an HttpOnly cookie, which the browser sends by itself: never store, log
  or pass on the token in the answer. `GET /atom/auth/session` says who is
  signed in, `POST /atom/auth/logout` ends it. On a 401, show the sign-in page.
- **The tenant**: `GET /atom/tenants` lists those the person sees, and
  `GET /atom/tenants/<id>/my-roles` their roles there. With several, let them
  switch; `?tenant=<id>` in the address picks one. Send `tenant_id` with every
  `/app` request.
- A field the person may not read is `null`. A 403 means the rules refuse:
  say so in plain words. Show the API's `error` for a 400 next to the form.
- References are ids: ask for `joins` to show names, and offer a choice of
  records, never a box for an id. A person who may not read the other record
  gets `null`: show something sensible.
- `preset` fields are set without asking: `caller` is the signed-in person's
  `entityId`, `now` the current time in seconds.
- Lists are paged: pass the last record as `after`.
";

const WORK: &str = "
## How to work

1. Set the project up here, with the sign-in page and an empty shell. Fill in
   the commands in `ui.toml`: `install`, `dev` (serves on `$PORT`), `check`
   (types, lint, tests) and `build`. Keep the look and technology there as
   they are.
2. Build one screen, then run `check` and Proton's `ui_test` tool for that
   screen (`proton ui test .. --screen <id>` in a shell). It opens the screen
   as a person of each role and gives what is wrong, with a picture. Look at
   the picture too: it should be good to use, not only correct.
3. Fix what it finds before the next screen. If a finding looks wrong, say why
   instead of working around it.
4. When all are done, run `ui_test` for all of them, and sum up what is there
   and what you assumed.

Handle loading, empty lists and errors on every screen. Labels are tied to
their inputs, everything works from the keyboard, and text has enough
contrast. Add no packages the screens do not need.
";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::CONTRACT;

    #[test]
    fn the_rest_of_the_file_stays() {
        let first = into_file("", "one\n");
        assert_eq!(into_file(&first, "one\n"), first);
        let own = format!("{first}\nMine.\n");
        let next = into_file(&own, "two\n");
        assert!(next.contains("two") && !next.contains("one"), "{next}");
        assert!(next.ends_with("Mine.\n"), "{next}");
        let theirs = into_file("# From a generator\n", "one\n");
        assert!(theirs.starts_with(BEGIN) && theirs.ends_with("# From a generator\n"));
        assert!(
            CONTRACT.ends_with("app.openapi.json") && CONTRACT_RULES.contains("app.openapi.json")
        );
    }
}
