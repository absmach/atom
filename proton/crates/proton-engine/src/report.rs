//! Terminal output.

use crate::CLI;
use proton_core::cases::{CaseResult, ListResult};
use proton_core::eval::{Val, World};
use proton_core::schema::Scope;
use proton_core::sql::Dialect;
use proton_core::verify::{CellKind, Finding, Matrix, Status};
use proton_core::Schema;

pub fn summary(s: &Schema) {
    println!("ok: {} models, {} roles", s.models.len(), s.roles.len());
    if let Some(t) = &s.tenant {
        println!("tenant: {t}");
    }
    for m in s.models.values() {
        let scope = match &m.scope {
            Scope::Global => "global".to_string(),
            Scope::TenantRoot => "tenant".to_string(),
            Scope::Tenant { field } => format!("in tenant via .{field}"),
        };
        let rules =
            m.access.actions.len() + m.access.fields.values().map(|f| f.len()).sum::<usize>();
        println!(
            "  {:<16} {:<10} {:<24} {} fields, {} rules",
            m.name,
            format!("{:?}", m.origin).to_lowercase(),
            scope,
            m.fields.len(),
            rules
        );
    }
}

fn mark(s: Status) -> &'static str {
    match s {
        Status::Proved => "\x1b[32m✓ proved \x1b[0m",
        Status::Refuted => "\x1b[31m✗ refuted\x1b[0m",
        Status::Unknown => "\x1b[33m? unknown\x1b[0m",
        Status::Skipped => "\x1b[90m- skipped\x1b[0m",
    }
}

pub fn world(w: &World) -> String {
    let mut out = String::new();
    for (model, recs) in &w.records {
        for (id, rec) in recs {
            let fields: Vec<String> = rec
                .iter()
                .map(|(k, v)| format!("{k}: {}", val(v)))
                .collect();
            out.push_str(&format!("      {model}#{id} {{ {} }}\n", fields.join(", ")));
        }
    }
    for g in &w.grants {
        let given = match (&g.grant, g.role) {
            (Some(t), _) => t.clone(),
            (None, role) => format!("role {}", role.unwrap_or_default()),
        };
        out.push_str(&format!(
            "      grant {given} to {}#{} on {}#{}\n",
            g.principal.model, g.principal.id, g.resource.model, g.resource.id
        ));
    }
    out
}

fn val(v: &Val) -> String {
    match v {
        Val::Null => "null".into(),
        Val::Bool(b) => b.to_string(),
        Val::Int(i) => i.to_string(),
        Val::Str(s) => format!("'{s}'"),
        Val::Ent(e) => format!("{}#{}", e.model, e.id),
        Val::List(l) => format!(
            "[{}]",
            l.iter()
                .map(|e| format!("{}#{}", e.model, e.id))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Val::Roles(r) => format!("{r:?}"),
    }
}

pub fn finding(f: &Finding, smt: bool, verbose: bool) {
    println!(
        "{} {}  \x1b[90m[{} · {} ms]\x1b[0m",
        mark(f.status),
        f.title,
        f.id,
        f.millis
    );
    if f.status != Status::Proved {
        println!("    {}", f.message);
    }
    if let Some(cx) = &f.counterexample {
        if f.status == Status::Refuted || smt {
            let d = &cx.decoded;
            println!(
                "    counterexample: caller {}#{} in tenant {} · member: {} · roles: {:?}{}",
                d.req.caller.model,
                d.req.caller.id,
                d.req.tenant.unwrap_or_default(),
                d.req.member,
                d.req.roles,
                if d.req2.roles != d.req.roles {
                    format!(" (later only {:?})", d.req2.roles)
                } else {
                    String::new()
                }
            );
            // What the requests carry, as the operation they run in.
            let later = if d.req2.context != d.req.context {
                " (later)"
            } else {
                ""
            };
            for (name, value) in &d.req.context {
                println!("    context.{name}: {value:?}");
            }
            for (name, value) in d.req2.context.iter().filter(|_| !later.is_empty()) {
                println!("    context.{name}: {value:?}{later}");
            }
            // The calendar, when the rules read it.
            let c = d.req.clock;
            if c != proton_core::clock::Clock::default() {
                const DAYS: [&str; 7] = [
                    "Monday",
                    "Tuesday",
                    "Wednesday",
                    "Thursday",
                    "Friday",
                    "Saturday",
                    "Sunday",
                ];
                let day = DAYS.get((c.weekday - 1) as usize).copied().unwrap_or("?");
                println!(
                    "    at: {day} {:02}:{:02} in the tenant's time zone",
                    c.hour, c.minute
                );
            }
            println!("    records:");
            print!("{}", world(&d.world));
            if let Some(after) = &d.after {
                println!("    after the write:");
                print!("{}", world(after));
            }
            println!(
                "    replay through the evaluator: {}",
                if cx.replay_agrees {
                    "agrees"
                } else {
                    "DISAGREES (encoding bug)"
                }
            );
            println!(
                "    replay through Cedar:         {}",
                if cx.cedar_agrees {
                    "agrees"
                } else {
                    "DISAGREES (translation bug)"
                }
            );
            if let Some(agrees) = cx.sql_agrees {
                println!(
                    "    replay through SQL:           {}",
                    if agrees {
                        "agrees"
                    } else {
                        "DISAGREES (SQL translation bug)"
                    }
                );
            }
            for s in &cx.steps {
                let cedar = match &s.cedar {
                    Some(c) if !c.reached_cedar && c.judged() => "tenant guard".to_string(),
                    Some(c) if !c.errors.is_empty() => format!("error: {}", c.errors.join("; ")),
                    Some(c) if c.reasons.is_empty() => "no policy".to_string(),
                    Some(c) => c.reasons.join(", "),
                    None => "not run".to_string(),
                };
                println!(
                    "      {} {}  [cedar: {cedar}]",
                    if s.decision.allowed { "allow" } else { "deny " },
                    s.label
                );
                if verbose {
                    for line in s.decision.trace.render().lines() {
                        println!("        {line}");
                    }
                }
            }
        }
    }
    if smt {
        println!("{}", f.smt);
    }
}

pub fn findings(fs: &[Finding], verbose: bool, smt: bool) {
    let mut counts = [0usize; 4];
    for f in fs {
        let i = f.status as usize;
        counts[i] += 1;
        if verbose || smt || f.status != Status::Proved {
            finding(f, smt, verbose);
        }
    }
    println!(
        "\n{} checks: {} proved, {} refuted, {} unknown, {} skipped",
        fs.len(),
        counts[0],
        counts[1],
        counts[2],
        counts[3]
    );
}

pub fn diff(fs: &[Finding]) {
    let changed: Vec<&Finding> = fs.iter().filter(|f| f.status != Status::Proved).collect();
    if changed.is_empty() {
        println!("no access changed: both versions allow exactly the same requests");
        return;
    }
    for f in changed {
        println!(
            "\x1b[33m~\x1b[0m {} {}: {}  \x1b[90m[{}]\x1b[0m",
            f.model, f.property, f.message, f.id
        );
        if let Some(cx) = &f.counterexample {
            let d = &cx.decoded;
            println!(
                "    for example: caller {}#{} · member: {} · roles: {:?}",
                d.req.caller.model, d.req.caller.id, d.req.member, d.req.roles
            );
            print!("{}", world(&d.world));
        }
    }
}

pub fn release(r: &crate::release::Report) {
    if let Some(base) = &r.base {
        println!("compared with {}", base.get(..12).unwrap_or(base));
        diff(&r.access);
    }
    if !r.review.is_empty() {
        let state = if r.approved {
            "a person agreed"
        } else {
            "for a person to agree to"
        };
        println!("\n{state}:");
        for h in &r.review {
            println!("  {}", h.text);
        }
    }
    for t in &r.tables {
        println!(
            "\n{:?}: new migrations: {}",
            t.dialect,
            match t.migrations.len() {
                0 => "none".into(),
                _ => t.migrations.join(", "),
            }
        );
        for sql in &t.changes {
            println!("  {}", sql.replace('\n', "\n  "));
        }
    }
    if !r.operations.is_empty() {
        println!("\nother code: {}", r.operations.join(", "));
    }
    if !r.settings.is_empty() {
        println!("\nsettings:");
        for how in &r.settings {
            println!("  {how}");
        }
    }
    if !r.contract.is_empty() {
        println!("\nthe API:");
        for c in &r.contract {
            let mark = if c.breaks { "\x1b[33m!\x1b[0m" } else { "+" };
            println!("  {mark} {}", c.text);
        }
    }
    println!();
    for c in &r.checks {
        let mark = if c.passed {
            "\x1b[32m✓\x1b[0m"
        } else {
            "\x1b[31m✗\x1b[0m"
        };
        println!("{mark} {}: {}", c.name, c.message);
    }
    for n in &r.not_run {
        println!("\x1b[90m- not run: {n}\x1b[0m");
    }
    println!();
    for b in &r.blocked {
        println!("\x1b[31mblocked\x1b[0m {b}");
    }
    if r.ready {
        let on = match r.on {
            Some(Dialect::Postgres) => " for PostgreSQL",
            Some(Dialect::Sqlite) => " for SQLite",
            None => "",
        };
        println!("\x1b[32mready\x1b[0m{on}");
    }
}

/// The migrations a running database lacks, and what each blocks.
pub fn waiting(r: &crate::waiting::Report) {
    use crate::waiting::Blocks;
    let sqlite = r.dialect == proton_core::sql::Dialect::Sqlite;
    if r.files.is_empty() {
        println!("{} has every migration", r.database);
        return;
    }
    println!("{} lacks {} of the migrations:", r.database, r.files.len());
    for f in &r.files {
        println!("\n{}  {}", f.name, about(f.seconds));
        for b in &f.blocked {
            let who = match b.blocks {
                Blocks::ReadsAndWrites => "nobody reads or writes",
                _ => "nobody writes to",
            };
            println!(
                "  {who} {} ({} rows): {}",
                b.table,
                b.rows,
                about(b.seconds)
            );
        }
        for sql in &f.indexes {
            println!("  \x1b[33mthis index can be built while others write\x1b[0m: {sql}");
        }
        for sql in &f.unknown {
            println!("  \x1b[33mnot known what this takes\x1b[0m: {sql}");
        }
    }
    println!();
    if r.files.iter().any(|f| !f.indexes.is_empty()) {
        println!(
            "`{CLI} migrate --concurrent-indexes` writes such indexes to a file of their own."
        );
    }
    let all: f64 = r.files.iter().map(|f| f.seconds).sum();
    let who = match sqlite {
        true => "The app is away",
        false => "The new Atom does not answer",
    };
    println!(
        "{who} until all are done: {}. That is for a fast disk: try it on a restored copy to know.",
        about(all)
    );
}

fn about(seconds: f64) -> String {
    match seconds {
        s if s < 1.0 => "less than a second".into(),
        s if s < 90.0 => format!("about {s:.0} s"),
        s => format!("about {:.0} minutes", s / 60.0),
    }
}

pub fn matrix(m: &Matrix) {
    let mut current = String::new();
    let longest = |of: &dyn Fn(&proton_core::verify::Cell) -> usize| {
        m.cells.iter().map(of).max().unwrap_or(0)
    };
    let (target, role) = (longest(&|c| c.target.len()), longest(&|c| c.role.len()));
    for c in &m.cells {
        if c.model != current {
            current = c.model.clone();
            println!("\n{current}");
        }
        let cell = match c.kind {
            CellKind::Always => "\x1b[32malways\x1b[0m".to_string(),
            CellKind::Never => "\x1b[90mnever\x1b[0m".to_string(),
            CellKind::Unknown => "\x1b[33munknown\x1b[0m".to_string(),
            CellKind::Conditional => {
                format!("\x1b[36mif\x1b[0m {}", c.condition.as_deref().unwrap_or(""))
            }
        };
        println!("  {:<target$} {:<role$} {cell}", c.target, c.role);
    }
}

pub fn cases(rs: &[CaseResult], verbose: bool) {
    let mut failed = 0;
    for r in rs {
        let c = &r.case;
        let action = c.custom.as_deref().unwrap_or(c.action.as_str());
        let what = match &c.field {
            Some(f) => format!("{action} {}.{f}", c.model),
            None => format!("{action} {}", c.model),
        };
        let ok = if r.passed {
            "\x1b[32m✓\x1b[0m"
        } else {
            "\x1b[31m✗\x1b[0m"
        };
        let word = |b: bool| if b { "allow" } else { "deny" };
        println!(
            "{ok} {} {what}#{} → {} (expected {})",
            c.caller,
            c.id,
            word(r.cedar.allowed),
            word(c.expect)
        );
        if r.cedar.allowed != r.decision.allowed {
            println!(
                "    \x1b[31mCedar says {} but the policy IR says {}: translation bug\x1b[0m",
                word(r.cedar.allowed),
                word(r.decision.allowed)
            );
        }
        if let Some(w) = &c.why {
            println!("    {w}");
        }
        if verbose || !r.passed {
            println!("    {}", cedar_line(&r.cedar));
            for line in r.decision.trace.render().lines() {
                println!("    {line}");
            }
        }
        failed += usize::from(!r.passed);
    }
    println!("\n{} cases, {} failed", rs.len(), failed);
}

/// One line saying how Cedar decided.
pub fn cedar_line(c: &proton_core::cedar::CedarDecision) -> String {
    let verdict = if c.allowed { "allow" } else { "deny" };
    if !c.judged() {
        return format!("cedar: no decision ({})", c.errors.join("; "));
    }
    if !c.reached_cedar {
        return format!("cedar: {verdict} (tenant or membership check failed first)");
    }
    let mut s = if c.reasons.is_empty() {
        format!("cedar: {verdict} (no policy applies)")
    } else {
        format!("cedar: {verdict} by {}", c.reasons.join(", "))
    };
    if !c.errors.is_empty() {
        s.push_str(&format!(" · errors: {}", c.errors.join("; ")));
    }
    s
}

/// The `[[list]]` cases, as the evaluator finds them.
pub fn lists(rs: &[ListResult]) {
    if rs.is_empty() {
        return;
    }
    for r in rs {
        let c = &r.case;
        let ok = if r.passed {
            "\x1b[32m✓\x1b[0m"
        } else {
            "\x1b[31m✗\x1b[0m"
        };
        let search = c
            .search
            .as_ref()
            .map_or(String::new(), |s| format!(" searching {s:?}"));
        println!(
            "{ok} {} lists {}{search} → {:?}",
            c.caller, c.model, r.found
        );
        if !r.passed {
            let mut expect = c.expect.clone();
            expect.sort();
            println!("    expected {expect:?}");
        }
        if let Some(w) = &c.why {
            println!("    {w}");
        }
    }
    let failed = rs.iter().filter(|r| !r.passed).count();
    println!("{} lists, {failed} failed", rs.len());
}

/// The `[[call]]`s, as Atom ran them.
pub fn calls(all: &crate::calls::Calls) {
    for r in &all.results {
        let c = &r.call;
        let ok = match r.passed() {
            true => "\x1b[32m✓\x1b[0m",
            false => "\x1b[31m✗\x1b[0m",
        };
        let (caller, operation, id) = (&c.caller, &c.operation, c.id);
        println!("{ok} {caller} calls {operation} on {id} → {}", r.answer);
        for why in &r.wrong {
            println!("    {why}");
        }
        if let Some(why) = &c.why {
            println!("    {why}");
        }
    }
    match &all.not_run {
        Some(why) => println!("\x1b[33m{} calls not made: {why}\x1b[0m", all.of),
        None if all.of > 0 => println!("{} calls, {} failed", all.of, all.failing()),
        None => {}
    }
}

/// What an agent does, as it does it.
pub fn agent(e: &proton_harness::event::Event) {
    use proton_harness::event::{Change, Event, Outcome};
    match e {
        Event::Started { turn, agent } => println!("turn {turn}, {agent}"),
        Event::Text { text } | Event::Question { text } => println!("{text}"),
        Event::Tool { name, about, .. } => println!("\x1b[2m· {name} {about}\x1b[0m"),
        Event::ToolEnd {
            ok: false, output, ..
        } => {
            let last = output.lines().last().unwrap_or_default();
            println!("\x1b[33m  failed: {last}\x1b[0m");
        }
        Event::Conversation { .. } | Event::ToolEnd { .. } | Event::Usage { .. } => {}
        Event::Failure { message } => println!("\x1b[31m✗ {message}\x1b[0m"),
        Event::File { path, change } => {
            let sign = match change {
                Change::Added => '+',
                Change::Changed => '~',
                Change::Removed => '-',
            };
            println!("{sign} {path}");
        }
        Event::Checking => println!("checking"),
        Event::Checked {
            problems,
            before,
            held,
        } => {
            for p in problems {
                println!("\x1b[31m✗ {p}\x1b[0m");
            }
            for h in held {
                println!("\x1b[33m! {h}\x1b[0m");
            }
            if *before > 0 {
                println!("{before} failed before this turn already");
            }
        }
        Event::Repair { round } => println!("sent back, for the {round}. time"),
        Event::End { outcome } => println!(
            "{}",
            match outcome {
                Outcome::Done => "\x1b[32mdone\x1b[0m",
                Outcome::Failing => "\x1b[31mchecks still fail\x1b[0m",
                Outcome::Failed => "\x1b[31mthe agent failed\x1b[0m",
                Outcome::OutOfTime => "\x1b[31mit took too long\x1b[0m",
                Outcome::Waiting => "\x1b[33mwaits for you\x1b[0m: `agent accept` or `agent undo`",
                Outcome::Stopped => "stopped",
            }
        ),
    }
}

pub fn drift(r: &crate::drift::Report) {
    let d = match r.dialect {
        Dialect::Sqlite => "sqlite",
        Dialect::Postgres => "postgres",
    };
    if r.findings.is_empty() {
        println!(
            "migrations/{d} ({} files) give the tables Cedar describes",
            r.files
        );
        return;
    }
    for f in &r.findings {
        let place = match &f.file {
            Some(file) => format!("migrations/{d}/{file}"),
            None => format!("migrations/{d}: not in a migration yet"),
        };
        drift_finding(f, &place);
    }
}

pub fn drift_finding(f: &crate::drift::Finding, place: &str) {
    let (colour, what) = if f.error {
        ("31", "error")
    } else {
        ("33", "warning")
    };
    println!(
        "\x1b[{colour}m{what} {}\x1b[0m: {}\n  in {place}",
        f.code, f.message
    );
}

pub fn on_database(on: &crate::on_database::OnDatabase) {
    println!();
    if let Some(r) = &on.drift {
        drift(r);
    }
    println!("{}", on.tables);
    let differ = |r: &&crate::sandbox::SqlCase| r.sql_allowed != r.eval_allowed;
    for r in on.cases.iter().filter(differ) {
        println!(
            "\x1b[31m✗ {} and evaluator disagree on case {}\x1b[0m\n{}",
            on.database,
            r.index + 1,
            r.sql
        );
    }
    if !on.cases.iter().any(|r| differ(&r)) {
        println!(
            "{} agrees with the evaluator on all {} cases",
            on.database,
            on.cases.len()
        );
    }
    for l in on.lists.iter().filter(|l| !l.passed) {
        let search = (l.search.as_ref()).map_or(String::new(), |s| format!(" searching {s:?}"));
        let leaked = match l.leaked.is_empty() {
            true => String::new(),
            false => format!(", hidden fields returned: {}", l.leaked.join(", ")),
        };
        println!(
            "\x1b[31m✗ listing {}{search} as {} in tenant {:?}: expected {:?}, listed {:?}{leaked}\x1b[0m\n{}",
            l.model, l.caller, l.tenant, l.expected, l.listed, l.sql
        );
    }
    if !on.lists.is_empty() && on.lists.iter().all(|l| l.passed) {
        let n = on.lists.len();
        println!("every list ({n}) matches the evaluator, hidden fields hidden");
    }
    let says = |allowed| if allowed { "allows" } else { "denies" };
    let ran = || on.rls.iter().filter_map(|r| Some((r, r.rls_allowed?)));
    let mut agrees = !on.rls.is_empty();
    for (r, allowed) in ran().filter(|(r, a)| *a != r.eval_allowed) {
        agrees = false;
        println!(
            "\x1b[31m✗ row-level security and the evaluator disagree on case {}: RLS {}, evaluator {}\x1b[0m",
            r.index + 1,
            says(allowed),
            says(r.eval_allowed)
        );
    }
    if agrees {
        let n = ran().count();
        println!(
            "row-level security agrees with the evaluator on {n} cases ({} create or field-update cases not run)",
            on.rls.len() - n
        );
    }
    if on.access_tables > 0 {
        let n = on.access_tables;
        println!("every access table matches the evaluator ({n} lists)");
    }
    for w in &on.wrong {
        println!("\x1b[31m✗ {w}\x1b[0m");
    }
    if on.swept > 0 && on.wrong.is_empty() {
        let n = on.swept;
        println!("row-level security agrees with the evaluator on all {n} requests of the sweep");
    }
}
