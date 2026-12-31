//! `ui/AGENTS.md`: what to build and how it is checked, for any coding agent.

use super::looks::{FONTS, LAYOUTS};
use super::settings::{Settings, COMPACT, STYLES};
use super::theme;
use proton_core::schema::{Field, FieldType};
use proton_core::screens::{
    either, forms, needs, Access, Kind, Rules, Screen, Screens, FILE, MEMBER,
};
use std::fmt::Write as _;

const BEGIN: &str = "<!-- proton: begin";
const END: &str = "<!-- proton: end -->";

/// The guide in its file: Proton's part is replaced, the rest stays.
pub fn into_file(before: &str, guide: &str) -> String {
    let part = format!(
        "{BEGIN}. This part is written again when the models or the screens change. -->\n\
         {guide}{END}\n"
    );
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

/// What the person said of the app, for someone who was not there: their
/// answers under smaller headings, without the questions they skipped.
fn asked(answers: &str) -> String {
    let mut out = String::new();
    for part in answers.split("\n## ").skip(1) {
        let (title, body) = part.split_once('\n').unwrap_or((part, ""));
        let body = body.trim();
        if !body.is_empty() && body != "(not answered)" {
            // The file's own markers must stay the only ones.
            let body = body.replace("<!--", "");
            let _ = writeln!(out, "\n### {}\n\n{body}", title.trim());
        }
    }
    out
}

pub fn text(plan: &Screens, settings: &Settings, rules: &Rules, answers: &str) -> String {
    let mut s = String::from(START);
    let asked = asked(answers);
    if !asked.is_empty() {
        s.push_str(ASKED);
        s.push_str(&asked);
    }
    s.push_str("\n## Look\n\n");
    if !settings.style.is_empty() {
        let known = STYLES.iter().find(|k| k.0 == settings.style);
        let _ = match known {
            Some((name, says)) => writeln!(s, "- Style: {name}. {says}."),
            None => writeln!(s, "- Style: {}", settings.style),
        };
    }
    if !settings.layout.is_empty() {
        let known = LAYOUTS.iter().find(|l| l.label == settings.layout);
        let _ = match known {
            Some(l) => writeln!(s, "- Layout: {}: {}.", l.label, l.says),
            None => writeln!(s, "- Layout: {}", settings.layout),
        };
    }
    for (what, color) in [
        ("Main color, for what people act on", &settings.color),
        ("Accent color, sparingly", &settings.accent),
        ("Background", &settings.background),
        ("Text", &settings.text),
    ] {
        if !color.is_empty() {
            let _ = writeln!(s, "- {what}: `{color}`");
        }
    }
    if !settings.font.is_empty() {
        let known = FONTS.iter().find(|f| f.label == settings.font);
        let _ = match known {
            Some(f) => writeln!(
                s,
                "- Fonts: {} for headings, {} for the rest, bundled with the UI and not loaded \
                 from another site; `{}` where they are missing",
                f.heading, f.body, f.stack
            ),
            None => writeln!(s, "- Font: {}", settings.font),
        };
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
        "\n## The screens\n\n`{FILE}` has each screen's fields and actions. All of these must be there, at these paths:\n"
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
            everyone(&x.roles, rules),
            x.id
        );
    }
    s.push_str("\nA person sees a screen when any of their roles is one it is for.");
    if rules.has_member() {
        s.push_str(" `member`\nis everyone in the tenant, with a role or without.");
    }
    s.push('\n');
    s.push_str(PLAN);
    s.push_str(layout(&settings.style));
    on_pages(plan, rules, &mut s);
    sharing(plan, rules, &mut s);
    let searches = |x: &Screen| x.actions.contains_key("search");
    if plan.screens.iter().any(searches) {
        s.push_str(SEARCH);
    }
    s.push_str(CONTRACT_RULES);
    reach(plan, rules, &mut s);
    s.push_str(&WORK.replace("{MAIN}", &theme::names()));
    s
}

/// The roles in words: whoever is everyone makes the others needless.
fn everyone(roles: &[String], rules: &Rules) -> String {
    if rules.has_member() && roles.iter().any(|r| r == MEMBER) {
        "everyone".into()
    } else {
        roles.join(", ")
    }
}

/// What a record's page holds besides its own fields: the records kept on it,
/// the lists that lead on, and the sets people are added to.
fn on_pages(plan: &Screens, rules: &Rules, s: &mut String) {
    let mut lines = Vec::new();
    for x in &plan.screens {
        for p in &x.parts {
            let Some(m) = rules.schema.model(p) else {
                continue;
            };
            // A set's own records: the set is changed, not they.
            let set = |f: &&Field| matches!(&f.ty, FieldType::Many { through, .. } if through == p);
            let holder = rules.schema.model(&x.model);
            if let Some(f) = holder.and_then(|h| h.fields.values().find(set)) {
                lines.push(format!(
                    "- `{}` shows who or what is in its `{}`: list the {p} records, joined for the names.",
                    x.id, f.name
                ));
                continue;
            }
            let may = |a: &str| !rules.who(p, a, &x.roles).is_empty();
            let forms = forms(rules, p);
            let form = |kind: Kind| forms.screens.iter().find(|f| f.kind == kind);
            let fields = |f: &Screen| {
                let preset = f.preset.iter().map(|(f, v)| format!("`{f}` set to {v}"));
                f.fields
                    .iter()
                    .map(|f| format!("`{f}`"))
                    .chain(preset)
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            if !rules.in_place(m) {
                let leads = plan
                    .screens
                    .iter()
                    .find(|o| o.model == *p && o.kind == Kind::Detail);
                let leads = leads.map_or(String::new(), |o| {
                    format!(", each leading to `{}`", path(o))
                });
                lines.push(format!("- `{}` lists its {p} records{leads}.", x.id));
                continue;
            }
            let mut line = format!(
                "- `{}` shows its {p} records, which have no screen of their own.",
                x.id
            );
            if let Some(f) = form(Kind::Create).filter(|_| may("create")) {
                let _ = write!(line, " Add one right there: {}.", fields(f));
            }
            if let Some(f) = form(Kind::Edit).filter(|_| may("update")) {
                let _ = write!(line, " Change one in place: {}.", fields(f));
            }
            if may("delete") {
                line.push_str(" Take one away.");
            }
            lines.push(line);
        }
        if let Some(m) = rules.schema.model(&x.model) {
            for (field, target) in rules.sets(m) {
                if x.actions.contains_key(field) {
                    lines.push(format!(
                        "- `{}` offers `{field}`: add a {target} to the {}'s `{field}` by name, and take one out, \
                         with `add` and `remove`. `members` has who is in it.",
                        x.id, x.model
                    ));
                }
            }
        }
    }
    if !lines.is_empty() {
        s.push_str("\n### On a record's page\n\n");
        s.push_str(&lines.join("\n"));
        s.push_str(
            "\n\nAdding, changing and taking away carry `data-action` too, inside the\n\
             `data-part` they are for. Ask for `actions` with their list, and offer on each\n\
             what `allowed` has for its id.\n",
        );
    }
}

fn sharing(plan: &Screens, rules: &Rules, s: &mut String) {
    let mut text = String::new();
    for x in plan
        .screens
        .iter()
        .filter(|x| x.actions.contains_key("share"))
    {
        let _ = writeln!(text, "\nA {} (`{}`) is shared as:\n", x.model, x.id);
        for (share, what) in rules.shares(&x.model) {
            let _ = writeln!(text, "- `{share}`: may {}", what.join("; "));
        }
    }
    if !text.is_empty() {
        s.push_str(SHARING);
        s.push_str(&text);
    }
}

/// Which records each role reaches, where not all of them.
fn reach(plan: &Screens, rules: &Rules, s: &mut String) {
    let mut lines: Vec<String> = Vec::new();
    for x in &plan.screens {
        let mut actions = vec![needs(x.kind)];
        actions.extend(x.actions.keys().map(String::as_str));
        for a in actions {
            // What everyone may, each role may too, in the same ways.
            let all = rules.access(&x.model, a, MEMBER);
            let same = |r: &&String| {
                !rules.has_member() || *r == MEMBER || rules.access(&x.model, a, r) != all
            };
            for r in x.roles.iter().filter(same) {
                let who = if rules.has_member() && r == MEMBER {
                    "everyone"
                } else {
                    r
                };
                if let Access::When(ways) = rules.access(&x.model, a, r) {
                    let line = format!("- {who} may {a} {} where {}", x.model, either(ways));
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

const ASKED: &str = "
## What the person asked for

Their own words. The UI is done when they can do all of this in it. Where it
says less than the plan below, follow the plan; where it asks for more, see
\"The plan is the least\".
";

const PLAN: &str = "
### The plan is the least

It comes from the models and the rules: it says what must be there and for
whom, not how it looks or what matters most. That is yours to design.

- Build the product, not a window on its tables. Start from what people come
  to do, and give that the first screen, the most room and the fewest steps.
- The menu holds the two to five places people go. Nothing that only makes
  sense on another record's page belongs there.
- A form may be a page, a dialog, a side panel or editing in place, as long
  as its path opens it.
- If they asked for something the plan has no place for, do not leave it out:
  add it to `screens.toml` (the `ui_check` tool says whether the rules allow
  it), or say before you build what the rules or the API do not offer.
";

const SEARCH: &str = "
### Search

A list that offers `search` has a search box, marked `data-action=\"search\"`. It
is `search` in `list`, which looks on the server through the text
the models mark for it, where the person may read it: by parts of words, in
any case. Ask for it once typing pauses, not at each key. Where a list will always be short, leave the box out and
take `search` out of `screens.toml`.
";

/// How lists and fields may look: dense work wants tables, other apps may not.
fn layout(style: &str) -> &'static str {
    if style == COMPACT {
        "- Lists are tables, unless the content plainly asks for something else: many
  rows on a screen, sorted and compared by column, with the open record beside
  them where that saves a step. A state is a badge. The marks go on whatever
  shows a field.
"
    } else {
        "- A list need not be a table: use cards, a feed, a board or a list beside the
  open record where they suit the content, and a table where people compare
  rows. A field need not be a labelled row either: a name is the heading, a
  state is a badge, a \"no\" may be nothing at all. The marks go on whatever
  shows it.
"
    }
}

const SHARING: &str = "
### Sharing

`share` opens a dialog on the record: who it is shared with, and as what; add
a person or a group by name, change what they may, stop sharing. It is
`shares`, `share` and `unshare`. Offer it where `access` allows `manage_access`. Show
people the difference in plain words, not the name of the share. In lists,
show which records are shared with the reader, and by whom: those where the
owner is someone else.
";

const CONTRACT_RULES: &str = "
A person with no screen open to them at a path gets a page that says so, with
`data-screen=\"none\"`. `/` leads to the main
screen, or to another the person may open.

## Marks

Proton checks the pages in a browser by these attributes on the elements a
person sees. The starter's screens have them; yours need them too:

| Attribute | On |
|---|---|
| `data-screen=\"<id>\"` | the screen's outermost element, once its data is there (not while loading) |
| `data-field=\"<name>\"` | each field: a list's column heading, a page's value, a form's input |
| `data-action=\"create\"`, `\"update\"`, `\"delete\"`, `\"share\"`, a set such as `\"members\"`, or the app's own | the button or link that does it or opens its form |
| `data-part=\"<Model>\"` | a list of a model's records on another record's page |

Show a field or an action only to the roles the screen names for it (`only`,
`actions`); on a record's page, also ask `me.atom.access` before showing `update`,
`delete`, `share` (as `manage_access`), a set (as `update.members`) or the
app's own. For the buttons in the rows of a list, ask with the list:
`list(\"Model\", { actions: [\"update\"] })` answers with `allowed[id]`, in one request.

## The API

`useMe().atom` has every call with this app's models as types: `list`, `get`,
`summary`, `create`, `update`, `write`, `execute`, `access`, `share`. A wrong
field does not compile. It is `src/atom.ts`, which `ui_prepare` writes again with
`src/plan.json` when the models or screens change: edit neither, and put no
`fetch` beside it. `useAsk` asks when a screen opens, `useDoing` and `Form` when
a person does something; `said` puts what Atom refused in plain words.

- Ask for what a page shows: `fields` in a list keeps the rest out of the
  answer. The numbers of a dashboard come from `summary`, which counts in groups
  and adds up, in one request: never walk the pages for them.
- An operation of the app (`execute`) does all of it at once. Do not do its
  steps from the page instead.
- A field the person may not read is `null`. So is what a reference names, for
  whoever may not read the other record: show something sensible.
- References are ids: ask for `customer.name` among the `fields`, and offer a
  choice of records, never a box for an id.
- Who is in a set of each record comes with the list, by id: `sets: [\"members\"]`.
  Never ask `access`, `members` or anything else once for each row.
- `preset` fields are set without asking, on a form to change a record too:
  `caller` is the signed-in person's id, `now` the current time in seconds.
  Where \"Who reaches which records\" lets a record be created in another way,
  with the field taken from another record, set it as that says.
- Never filter only the page that is loaded: `where` works on the server. To
  find records by what is kept on them, list that model with a filter and ask
  for the record's fields.
- What others must see, or the person on another device, is kept through this
  API, never in the browser's storage.
";

const WORK: &str = "
## Design

The look is `src/theme.css`: the colours, corners and fonts of the whole app as
CSS variables, with Tailwind's names for them. Every colour, size and font is
taken from there; no screen has a colour of its own. The person changes the
main values by hand in Studio, so they keep their names, are declared once and
have a plain value: {MAIN}. Shades that go with one are worked out from it with
`color-mix()`.

- One main action per screen stands out. Others are quieter, and dangerous ones
  ask first. An action sits next to what it changes.
- The content is the largest thing on the page: not its labels, dates or
  settings. Leave out what tells the reader nothing.
- Say things as people do: the person's name, \"2 hours ago\". No ids,
  no names of models or fields, no raw errors.
- Nothing unfinished: no filler text, no button that does nothing, no page that
  is only a title. No other company's name, logo or pictures.

## How to work

The app runs already: every screen of the plan is there, shown by the general
one in `src/general/`. Sign-in, staying signed in, tenants, roles, the menu and
addresses work too, in `src/app.tsx`. Do not write them again.

1. Set the look for this app and its people: the theme, then `src/kit.tsx`,
   which all screens are made of. That alone changes every screen.
2. Decide which screens people come for: often one to three. Write each in
   `src/screens/` from the parts of `kit.tsx` and `values.tsx`, and name it in
   `src/own.ts`: it takes the general one's place. Begin with the main one. The
   others stay general, unless the person asked for something they cannot do.
3. Shape the menu in `src/app.tsx` to where people go.
4. Run `npm run check`, then Proton's `ui_test` tool once for all screens. It
   opens each as a person of each role and gives what is wrong, with a picture.
   Look at the pictures of your own screens as the person would: is it clear, is
   it pleasant? Fix what is wrong, and test those screens again.
5. Say in plain words what they can do now, what you assumed, and anything asked
   for that is not there and why.

If a finding looks wrong, say why instead of working around it. A role that
nobody has, or that has no record to open, needs a seed. Your screens too handle
loading, empty lists and errors, tie labels to their inputs and work from the
keyboard. Add no packages they do not need.
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_work_keeps_its_tables() {
        assert!(STYLES.iter().any(|s| s.0 == COMPACT));
        assert!(layout(COMPACT).contains("Lists are tables"));
        for style in ["Calm", "", "like a newspaper"] {
            assert!(layout(style).contains("need not be a table"));
        }
    }

    #[test]
    fn the_persons_words_go_along_without_the_skipped() {
        let s = asked("# New app: the answers\n\n## The app\n\nA shop.\n\n## Lists\n\n(not answered)\n\n## Parts\n\n- Teams\n");
        assert_eq!(s, "\n### The app\n\nA shop.\n\n### Parts\n\n- Teams\n");
        assert_eq!(asked(""), "");
    }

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
    }
}
