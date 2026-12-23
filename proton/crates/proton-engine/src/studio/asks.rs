//! What the agent is asked for, from the buttons of Studio. The brief on the
//! project goes before each but the notes on screens (see [`crate::studio::brief`]).

use crate::agent::Held;
use crate::db;
use crate::drift::Finding as Drift;
use crate::review::ACCEPTED;
use crate::studio::database::Plan;
use crate::ui::looks::FONTS;
use crate::ui::test::Visit;
use crate::ui::theme;
use crate::ui::GUIDE;
use proton_core::sql::Dialect;
use proton_core::verify::{Finding, Status};

/// What the agent is asked when the project needs sample data.
pub const SEED: &str = "Write sample data for this project in seeds/0001_demo.toml, or the next numbered \
     file when there are seeds already: [fixtures] and [[grant]], as access.tests.toml has them. It is for any \
     database, so write no SQL, and no script that fills a database. It is for testing the app by hand, so one of everything is not enough. Make dozens of people, \
     hundreds of records of each model the app has many of, and only as many of the others as such an app would \
     have. Cover at least three tenants of different sizes, one of them nearly empty. In each, several people hold \
     every role, some hold two, some members hold none, and someone belongs to two tenants. Cover every way the \
     policies tell records apart, both ways: each status, owned by the caller and by others, shared and not, by \
     each grant, to a person and to a group, in a parent the caller reaches and in one they do not, optional \
     fields set and unset. Write in [fixtures] the people to sign in as, named after what they are for, and the \
     records that show one rule each; make the rest with [[generate]] blocks. Use names and texts a person would \
     recognise. Then call the seeds tool (or run `proton seeds`), and fix what it reports: `problems` are wrong, \
     and `untried` is what the data leaves out, so add it unless the rules make it impossible, and say which. Do not change the schema, \
     policies, properties or migrations. When it passes, say what the data holds and that Reset and reseed \
     loads it.";

/// To write more records for `model`, once told what they should be like.
pub fn more_rows(model: &str) -> String {
    format!("Add seed data for {model}: a new numbered file in seeds/, with [fixtures] for records that matter one by one and [[generate]] for many. Ask me first what the records should be like. Check it with the seeds tool, and change nothing else.")
}

/// Questions about a table, with what each asks.
pub fn about_table(t: &str) -> [(&'static str, String); 4] {
    [
                ("Who can see these rows?", format!("Who may read, create, change and delete records of the table {t}, by role and by relation to the record? Read the policies and answer in a few lines. Change nothing.")),
                ("Which indexes would help?", format!("Which indexes would help the queries on the table {t}? Use the advise and list tools, say what each would serve and cost, and change nothing until I choose.")),
                ("Add rows that test the rules", format!("Add seed data around the table {t} that exercises its access rules: records that some callers may see and others may not, in more than one tenant. Write a new numbered file in seeds/, check it with the seeds tool, then tell me who should see what.")),
                ("Describe this table", format!("What is the table {t} for, how does it relate to the others, and which rules hold for its fields? Answer in a few lines. Change nothing.")),
            ]
}

/// To squash when the files `edited` hold changes made by hand.
pub fn squash(d: Dialect, edited: &[&str]) -> String {
    let folder = db::dialect_dir(d);
    format!(
            "Squash the migrations in migrations/{folder}/ into one file, now that the model has settled: call the \
             proton migrate tool with squash: true and force: true (dialect {folder}), which writes \
             migrations/{folder}/0001_init.sql from the model. These files were changed by hand: {}. Before \
             squashing, read them (git has them too) and afterwards add what their edits did that the new file \
             lacks (indexes, extra statements, data fixes) to the end of 0001_init.sql. Then check with the proton \
             check tool (migrations: true) that the migrations match the schema. Do not change the Cedar schema or \
             policies.",
            edited.join(", ")
        )
}

/// To bring the migrations back to what Cedar describes.
pub fn drift(d: Dialect, found: &[Drift]) -> String {
    let folder = db::dialect_dir(d);
    let listed: Vec<String> = found
        .iter()
        .map(|f| {
            let file = f.file.as_ref().map(|x| format!(" (from {x})"));
            format!("{} {}{}", f.code, f.message, file.unwrap_or_default())
        })
        .collect();
    format!(
            "The {folder} migrations no longer give the tables the Cedar schema describes: {}. Fix it with a new \
             migration in migrations/{folder}/ (do not edit migrations that may have run): match the columns, types, \
             NULL, defaults, foreign keys, unique and check constraints Cedar gives; indexes and extra nullable \
             columns may stay. Check with the proton check tool (migrations: true). Do not change the Cedar schema to \
             match the SQL unless I ask.",
            listed.join("; ")
        )
}

/// To look through a migration, or changes that are to be one.
pub fn review(what: &str) -> String {
    format!("Review {what}. Say in a few lines what it does to the tables and to the rows already in them, whether anything in it can lose data, lock a large table or fail on existing rows, and whether each new index earns its cost. Change nothing.")
}

/// To add the indexes that `plans` lack on the database `on`.
pub fn indexes(on: &str, plans: &[Plan]) -> String {
    let scans: Vec<String> = plans
        .iter()
        .filter(|p| !p.scans.is_empty())
        .map(|p| format!("{}: {}", p.model, p.scans.join(" | ")))
        .collect();
    format!(
            "The list queries scan whole tables on {} ({}). Find why with the proton list and advise tools, add \
             @indexes to the entities in the .cedarschema files where an index serves the access rules or the lists \
             (field names, the tenant field first for tenant models), then write the migration with the migrate \
             tool. Do not change the policies. Small tables are scanned anyway: say so if that is all it is.",
            on,
            scans.join("; ")
        )
}

/// To fix the policies where a check found a counterexample.
pub fn fix_check(f: &Finding) -> String {
    format!(
        "Proton {} \"{}\" ({}): {}. Call the proton `prove` tool to see the full counterexample, then fix the \
         Cedar policies in schema/ and prove again until it holds. Keep the properties in access.props.cedar as \
         they are; if the property itself is wrong, explain why instead of changing it.",
        if f.status == Status::Unknown { "could not decide" } else { "refuted" },
        f.title,
        f.id,
        f.message
    )
}

/// To take back access that nobody agreed to.
pub fn put_back(held: &[Held]) -> String {
    let all: Vec<String> = held.iter().map(|h| format!("- {}", h.text)).collect();
    format!(
        "These changes to who may do what, or to what checks it, were not agreed to:\n\n{}\n\n\
         Put each back as it was: the project as it was last accepted is in {ACCEPTED}/, to read \
         and not to change. Call the proton `diff` tool with that folder as `old` until it shows \
         no access gained. Keep what else changed; if something needs the wider access, tell me \
         what and why instead of leaving it.",
        all.join("\n")
    )
}

/// To build the app's own UI, or bring one that is there up to date.
pub fn build_ui(built: bool) -> String {
    let what = if built {
        "Bring the app's own UI up to date: the models, the planned screens or the look may have \
         changed. Compare ui/ with them, and change what differs."
    } else {
        "Build the app's own UI."
    };
    format!(
        "{what} Read {GUIDE} first and work as it says: one screen at a time, each checked with \
         the ui_test tool before the next. Ask me only when something is missing that you cannot \
         decide."
    )
}

/// To have the UI in the fonts of `label`, one of those on offer or a name.
pub fn set_fonts(label: &str) -> String {
    let wanted = match FONTS.iter().find(|f| f.label == label) {
        Some(f) => format!(
            "{} for headings and {} for the rest, with `{}` where they are missing",
            f.heading, f.body, f.stack
        ),
        None if label.is_empty() => "the fonts of the person's own system".into(),
        None => label.to_string(),
    };
    format!(
        "Change the fonts of the app's UI in ui/: {wanted}. Bundle them with the UI, load nothing \
         from another site, and take out those that nothing uses any more. Set them in the \
         theme's stylesheet, where every screen takes them from, as --look-heading and \
         --look-body when it has these. Change nothing else of the look, and run the UI's own \
         check."
    )
}

/// To have a UI's theme in the terms that Studio changes one by.
pub fn name_theme() -> String {
    format!(
        "Give the main values of the UI's theme the names they have in every app, so that they can \
         be changed by hand in Studio: {}. Find the theme's stylesheet in ui/, rename what is \
         there under other names, and change every use. If there is none, make one of the \
         values that the UI uses. Declare each once, in the block for the \
         whole page, with a plain value. Where a library needs a name of its own, give it the \
         value of one of these with var(). Work out the shades that go with a main colour, such \
         as hover, from it with color-mix(). The UI must look as it did. Then have color, accent, \
         background and text in ui/ui.toml say the same values, name the variables in \
         ui/DESIGN.md, and run the UI's own check.",
        theme::names()
    )
}

/// To mend what a browser found wrong with the app's own UI.
pub fn fix_ui(wrong: &[&Visit]) -> String {
    let mut s = format!(
        "Proton opened the app's UI in a browser and found these problems. Fix them in ui/ as \
         {GUIDE} says, and check the screens again with the ui_test tool:\n"
    );
    for v in wrong {
        for p in &v.problems {
            s.push_str(&format!("- {} as {} ({}): {p}\n", v.screen, v.role, v.path));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::{build_ui, fix_ui, set_fonts, Visit};

    #[test]
    fn the_agent_is_told_what_is_wrong_and_where() {
        let v = Visit {
            screen: "orders".into(),
            role: "support".into(),
            path: "/orders".into(),
            problems: vec!["offers `delete`".into()],
            ..Visit::default()
        };
        let text = fix_ui(&[&v]);
        assert!(text.contains("- orders as support (/orders): offers `delete`\n"));
        assert!(text.contains("ui/AGENTS.md") && build_ui(false).contains("ui/AGENTS.md"));
        let fonts = set_fonts("Geometric");
        assert!(fonts.contains("Space Grotesk for headings and Inter for the rest"));
        assert!(set_fonts("Comic Neue").contains("ui/: Comic Neue."));
    }
}
