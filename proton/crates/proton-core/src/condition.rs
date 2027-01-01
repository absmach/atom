//! A matrix condition in words: the solver's Cedar expression split into
//! the alternatives that allow (any one of them) and the clauses each needs
//! (all of them), each clause said plainly: `resource.customer ==
//! principal` reads "customer is the caller".

/// Begins the clause of a rule for the steps of an operation: `during
/// Item.reserve`.
pub const DURING: &str = "during ";

/// Begins the clause of what was shared with the caller: `the caller was given
/// alarm_reader`.
pub const GIVEN: &str = "the caller was given ";

/// The alternatives of a condition, each a list of clauses that must all
/// hold.
pub fn explain(condition: &str) -> Vec<Vec<String>> {
    split(condition, "||")
        .into_iter()
        .map(|alt| said(split(alt, "&&")))
        .collect()
}

/// The clauses of one way in words, each said once.
fn said(way: Vec<&str>) -> Vec<String> {
    let mut clauses: Vec<String> = Vec::new();
    for c in way {
        let said = clause(c);
        if !clauses.contains(&said) {
            clauses.push(said);
        }
    }
    // "customer is the caller" already says it is set.
    let said: Vec<String> = clauses
        .iter()
        .filter(|c| !c.ends_with(" is set"))
        .cloned()
        .collect();
    clauses.retain(|c| match c.strip_suffix(" is set") {
        Some(f) => !said.iter().any(|o| o.starts_with(&format!("{f} is "))),
        None => true,
    });
    clauses
}

/// The field and its values, when every alternative is `field == value` for
/// the same field.
fn one_field(alts: &[&str]) -> Option<(String, Vec<String>)> {
    let pairs: Option<Vec<(String, String)>> = alts
        .iter()
        .map(|a| {
            let (l, r) = a.split_once("==")?;
            let whole = split(a, "&&").len() == 1 && !r.contains("principal");
            whole.then(|| (term(l), r.trim().to_string()))
        })
        .collect();
    let pairs = pairs.filter(|p| p.iter().all(|x| x.0 == p[0].0))?;
    let field = pairs[0].0.clone();
    Some((field, pairs.into_iter().map(|p| p.1).collect()))
}

/// Like [`explain`], with every choice spelled out: no clause hides an "or"
/// between different things, so each way can be read on its own. A condition
/// with too many ways stays as `explain` gives it.
pub fn ways(condition: &str) -> Vec<Vec<String>> {
    const MANY: usize = 32;
    fn spell(s: &str) -> Option<Vec<Vec<&str>>> {
        let alts = split(s, "||");
        if alts.len() > 1 && one_field(&alts).is_none() {
            let each: Option<Vec<_>> = alts.into_iter().map(spell).collect();
            let all: Vec<_> = each?.into_iter().flatten().collect();
            return (all.len() <= MANY).then_some(all);
        }
        let parts = split(s, "&&");
        if parts.len() == 1 {
            return Some(vec![vec![unwrap(s)]]);
        }
        let mut all: Vec<Vec<&str>> = vec![Vec::new()];
        for part in parts {
            let choices = spell(part)?;
            all = all
                .iter()
                .flat_map(|a| choices.iter().map(|c| [a.as_slice(), c].concat()))
                .collect();
            if all.len() > MANY {
                return None;
            }
        }
        Some(all)
    }
    match spell(condition) {
        Some(all) => all.into_iter().map(said).collect(),
        None => explain(condition),
    }
}

/// A one-line summary: the first clause, and how many more there are.
pub fn summary(condition: &str) -> String {
    let alts = explain(condition);
    let first = alts
        .first()
        .and_then(|a| a.first())
        .cloned()
        .unwrap_or_default();
    let more = alts.iter().map(Vec::len).sum::<usize>().saturating_sub(1);
    match (alts.len(), more) {
        (1, 0) => format!("if {first}"),
        (1, n) => format!("if {first} +{n}"),
        (n, _) => format!("if {first} … ({n} ways)"),
    }
}

/// `s` without parentheses around the whole of it.
fn unwrap(mut s: &str) -> &str {
    loop {
        s = s.trim();
        if !(s.starts_with('(') && s.ends_with(')')) || closing(s) != Some(s.len() - 1) {
            return s;
        }
        s = &s[1..s.len() - 1];
    }
}

/// Where the parenthesis that opens `s` closes.
fn closing(s: &str) -> Option<usize> {
    let mut depth = 0;
    let mut quoted = false;
    for (i, c) in s.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// `s` split at `op` outside parentheses and strings.
fn split<'a>(s: &'a str, op: &str) -> Vec<&'a str> {
    let s = unwrap(s);
    let (mut out, mut start, mut depth, mut quoted) = (Vec::new(), 0, 0i32, false);
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => quoted = !quoted,
            b'(' if !quoted => depth += 1,
            b')' if !quoted => depth -= 1,
            _ if !quoted && depth == 0 && s[i..].starts_with(op) => {
                out.push(unwrap(&s[start..i]));
                i += op.len();
                start = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(unwrap(&s[start..]));
    out
}

/// A term with `resource.` and `context.` dropped and the caller named.
fn term(t: &str) -> String {
    let t = t.trim();
    if t == "principal" {
        return "the caller".into();
    }
    t.replace("resource.", "")
        .replace("context.", "")
        .replace("principal", "the caller")
}

fn temporal(a: &str, b: &str) -> bool {
    [a, b]
        .iter()
        .any(|t| t.contains("now") || t.trim_end().ends_with("At"))
}

/// One clause, said plainly.
fn clause(c: &str) -> String {
    let c = unwrap(c);
    // A choice of values for one field: status is "a" or "b".
    let alts = split(c, "||");
    if alts.len() > 1 {
        if let Some((field, values)) = one_field(&alts) {
            return format!("{field} is {}", values.join(" or "));
        }
        return alts
            .iter()
            .map(|a| clause(a))
            .collect::<Vec<_>>()
            .join(", or ");
    }
    let all = split(c, "&&");
    if all.len() > 1 {
        let all: Vec<String> = all.iter().map(|a| clause(a)).collect();
        return all.join(" and ");
    }
    if let Some(rest) = c.strip_prefix('!') {
        return format!("not ({})", clause(rest));
    }
    // A function has the name of no operation.
    let name = ["context.operation == ", "context.function == "];
    if let Some(name) = name.iter().find_map(|code| c.strip_prefix(code)) {
        return format!("{DURING}{}", name.trim_matches('"'));
    }
    if let Some(grant) = c.strip_prefix("granted(") {
        return format!("{GIVEN}{}", grant.trim_matches(['"', ')']));
    }
    if let Some(list) = c.strip_suffix(".contains(principal)") {
        return format!("the caller is in {}", term(list));
    }
    if let Some((_, f)) = c.split_once(" has ") {
        return format!("{} is set", term(f));
    }
    for (op, word) in [
        ("==", "is"),
        ("!=", "is not"),
        (">=", ""),
        ("<=", ""),
        (">", ""),
        ("<", ""),
        (" in ", "is in"),
    ] {
        let Some((l, r)) = c.split_once(op) else {
            continue;
        };
        let (l, r) = (term(l), term(r));
        let word = match (word, op, temporal(&l, &r)) {
            ("", ">", true) => "is after",
            ("", "<", true) => "is before",
            ("", ">=", true) => "is not before",
            ("", "<=", true) => "is not after",
            ("", ">", false) => "is more than",
            ("", "<", false) => "is less than",
            ("", ">=", false) => "is at least",
            ("", "<=", false) => "is at most",
            (w, _, _) => w,
        };
        return match r.as_str() {
            "true" if op == "==" => l,
            "false" if op == "==" => format!("not {l}"),
            _ => format!("{l} {word} {r}"),
        };
    }
    term(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::either;

    #[test]
    fn grants_are_said_together() {
        let c = r#"granted("reader") || resource.author == principal || granted("editor") || (granted("guest") && resource.open)"#;
        assert_eq!(
            either(&explain(c)),
            "author is the caller, or the caller was given guest and open, or the caller was given reader or editor"
        );
    }

    #[test]
    fn a_condition_reads_as_ways_and_clauses() {
        let c = r#"(resource.bookedBy == principal && resource.startsAt < resource.endsAt) || (resource has customer && resource.customer == principal && (resource.status == "pending" || resource.status == "confirmed") && resource.service.active == true && resource.startsAt > context.now)"#;
        let got = explain(c);
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(
            got[0],
            ["bookedBy is the caller", "startsAt is before endsAt"]
        );
        assert_eq!(
            got[1],
            [
                "customer is the caller",
                r#"status is "pending" or "confirmed""#,
                "service.active",
                "startsAt is after now"
            ],
            "the set check folds into the equality"
        );
        assert_eq!(summary(c), "if bookedBy is the caller … (2 ways)");
        assert_eq!(
            summary("resource has customer && resource.customer == principal"),
            "if customer is the caller"
        );
    }

    #[test]
    fn ways_spell_out_a_choice_inside_a_clause() {
        let c = r#"(principal is human) && (resource.post.author == principal || resource.post.reviewers.contains(principal)) && (resource.state == "a" || resource.state == "b")"#;
        let state = r#"state is "a" or "b""#;
        assert_eq!(
            ways(c),
            [
                ["the caller is human", "post.author is the caller", state],
                [
                    "the caller is human",
                    "the caller is in post.reviewers",
                    state
                ],
            ]
        );
        assert_eq!(
            clause("resource.a == 1 || (resource.b == 2 && resource.c == 3)"),
            "a is 1, or b is 2 and c is 3"
        );
    }

    #[test]
    fn plain_words_for_each_kind_of_clause() {
        assert_eq!(clause("resource.price >= 10"), "price is at least 10");
        assert_eq!(
            clause("principal in resource.members"),
            "the caller is in members"
        );
        assert_eq!(
            clause("resource.post.reviewers.contains(principal)"),
            "the caller is in post.reviewers"
        );
        assert_eq!(clause("resource.done == false"), "not done");
        assert_eq!(clause("resource has note"), "note is set");
        assert_eq!(clause("!(resource.draft == true)"), "not (draft)");
    }
}
