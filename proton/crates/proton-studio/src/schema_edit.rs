//! Small edits to a Cedar schema's text, made in place so the rest of the
//! file (comments, annotations, layout) stays as it was: add or remove an
//! attribute, make one optional, add or remove an entity.

use std::ops::Range;

/// What an attribute declaration looks like in the text.
#[derive(Debug, Clone, PartialEq)]
pub struct Attr {
    pub name: String,
    pub optional: bool,
    /// From its first annotation (or its name) through its trailing comma
    /// when it has one.
    pub span: Range<usize>,
    /// The `?` when optional, otherwise where it would go.
    pub mark: Range<usize>,
    /// From the name through the end of the type.
    pub decl: Range<usize>,
}

#[derive(Debug, Clone)]
pub struct Entity {
    /// From the first annotation or `entity` through the closing `;`.
    pub span: Range<usize>,
    /// Inside the braces, when it has a body.
    pub body: Option<Range<usize>>,
    /// Where `{ … }` would go when it has none (just before the `;`).
    pub end: usize,
}

#[derive(Debug, PartialEq)]
enum Tok {
    Ident(String),
    Str,
    Punct(char),
}

/// Tokens with their byte ranges; comments and whitespace are skipped.
fn lex(src: &str) -> Vec<(Tok, Range<usize>)> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c == b'/' && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if c == b'"' {
            let start = i;
            i += 1;
            while i < b.len() && b[i] != b'"' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i = (i + 1).min(b.len());
            out.push((Tok::Str, start..i));
        } else if c.is_ascii_alphanumeric() || c == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push((Tok::Ident(src[start..i].to_string()), start..i));
        } else {
            let ch = src[i..].chars().next().unwrap();
            out.push((Tok::Punct(ch), i..i + ch.len_utf8()));
            i += ch.len_utf8();
        }
    }
    out
}

fn is_ident(t: &Tok, s: &str) -> bool {
    matches!(t, Tok::Ident(x) if x == s)
}

/// The start of the annotations (`@name("…")`) just before token `at`.
fn annotations_start(toks: &[(Tok, Range<usize>)], at: usize) -> usize {
    let mut i = at;
    // Walk back over `@ name ( "…" )` and bare `@ name`.
    loop {
        let mut j = i;
        if j >= 1 && toks[j - 1].0 == Tok::Punct(')') {
            j -= 1;
            while j > 0 && toks[j].0 != Tok::Punct('(') {
                j -= 1;
            }
        }
        if j >= 2 && matches!(toks[j - 1].0, Tok::Ident(_)) && toks[j - 2].0 == Tok::Punct('@') {
            i = j - 2;
        } else {
            break;
        }
    }
    toks.get(i).map_or(0, |t| t.1.start)
}

/// Find `entity <name> …;` declaring exactly this one name.
pub fn find_entity(src: &str, name: &str) -> Option<Entity> {
    let toks = lex(src);
    let mut i = 0;
    while i + 1 < toks.len() {
        if is_ident(&toks[i].0, "entity") && is_ident(&toks[i + 1].0, name) {
            let start = annotations_start(&toks, i);
            // `entity A, B` declares several: not ours to rewrite.
            if toks.get(i + 2).is_some_and(|t| t.0 == Tok::Punct(',')) {
                return None;
            }
            let mut j = i + 2;
            let mut depth = 0;
            let mut body = None;
            let mut open = None;
            while j < toks.len() {
                match toks[j].0 {
                    Tok::Punct('{') => {
                        if depth == 0 {
                            open = Some(toks[j].1.end);
                        }
                        depth += 1;
                    }
                    Tok::Punct('}') => {
                        depth -= 1;
                        if depth == 0 {
                            body = open.map(|o| o..toks[j].1.start);
                        }
                    }
                    Tok::Punct(';') if depth == 0 => {
                        return Some(Entity {
                            span: start..toks[j].1.end,
                            body,
                            end: toks[j].1.start,
                        });
                    }
                    // An enum entity has no attributes to edit.
                    Tok::Ident(ref s) if s == "enum" && depth == 0 => return None,
                    _ => {}
                }
                j += 1;
            }
            return None;
        }
        i += 1;
    }
    None
}

/// The attributes declared in an entity's body.
pub fn attributes(src: &str, body: &Range<usize>) -> Vec<Attr> {
    let toks: Vec<(Tok, Range<usize>)> = lex(&src[body.clone()])
        .into_iter()
        .map(|(t, r)| (t, r.start + body.start..r.end + body.start))
        .collect();
    let mut out = Vec::new();
    let mut i = 0;
    let mut depth = 0i32;
    while i < toks.len() {
        match &toks[i].0 {
            Tok::Punct('{') | Tok::Punct('<') => depth += 1,
            Tok::Punct('}') | Tok::Punct('>') => depth -= 1,
            Tok::Ident(name) if depth == 0 => {
                let after = toks.get(i + 1).map(|t| &t.0);
                let (optional, colon) = match after {
                    Some(Tok::Punct('?')) => (true, i + 2),
                    _ => (false, i + 1),
                };
                if toks.get(colon).is_some_and(|t| t.0 == Tok::Punct(':')) {
                    let start = annotations_start(&toks, i);
                    // The type runs to the next comma at this depth.
                    let mut j = colon + 1;
                    let mut d = 0;
                    while j < toks.len() {
                        match toks[j].0 {
                            Tok::Punct('{') | Tok::Punct('<') => d += 1,
                            Tok::Punct('}') | Tok::Punct('>') => d -= 1,
                            Tok::Punct(',') if d == 0 => break,
                            _ => {}
                        }
                        j += 1;
                    }
                    let end = match toks.get(j) {
                        Some(t) => t.1.end,
                        None => toks[j - 1].1.end,
                    };
                    let name_end = toks[i].1.end;
                    out.push(Attr {
                        name: name.clone(),
                        optional,
                        span: start..end,
                        mark: if optional {
                            toks[i + 1].1.clone()
                        } else {
                            name_end..name_end
                        },
                        decl: toks[i].1.start..toks[j - 1].1.end,
                    });
                    i = j + 1;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

fn splice(src: &str, r: Range<usize>, with: &str) -> String {
    format!("{}{}{}", &src[..r.start], with, &src[r.end..])
}

/// The indentation of the line `at` is on.
fn indent_at(src: &str, at: usize) -> &str {
    let line = src[..at].rfind('\n').map_or(0, |i| i + 1);
    let rest = &src[line..];
    &rest[..rest.len() - rest.trim_start_matches([' ', '\t']).len()]
}

/// Add `decl` (e.g. `@length("1,80") title?: String`) as the entity's last
/// attribute.
pub fn add_attr(src: &str, entity: &str, decl: &str) -> Result<String, String> {
    let e = find_entity(src, entity)
        .ok_or_else(|| format!("no editable `entity {entity}` in this file"))?;
    let Some(body) = e.body else {
        return Ok(splice(src, e.end..e.end, &format!(" {{\n  {decl},\n}}")));
    };
    let attrs = attributes(src, &body);
    let text = &src[body.clone()];
    match attrs.last() {
        Some(last) => {
            let indent = indent_at(src, last.span.start).to_string();
            let needs_comma = !src[last.span.clone()].trim_end().ends_with(',');
            if needs_comma {
                let at = last.span.end;
                return Ok(splice(src, at..at, &format!(",\n{indent}{decl},")));
            }
            // After the rest of the line when only a comment follows.
            let line_end = src[last.span.end..]
                .find('\n')
                .map_or(src.len(), |i| last.span.end + i);
            let rest = src[last.span.end..line_end].trim();
            let at = if rest.is_empty() || rest.starts_with("//") {
                line_end
            } else {
                last.span.end
            };
            Ok(splice(src, at..at, &format!("\n{indent}{decl},")))
        }
        None if text.trim().is_empty() => Ok(splice(src, body, &format!("\n  {decl},\n"))),
        None => Ok(splice(src, body.end..body.end, &format!("\n  {decl},\n"))),
    }
}

/// Remove an attribute, with its annotations and the rest of its line when
/// nothing else is on it.
pub fn remove_attr(src: &str, entity: &str, attr: &str) -> Result<String, String> {
    let e = find_entity(src, entity)
        .ok_or_else(|| format!("no editable `entity {entity}` in this file"))?;
    let body = e
        .body
        .ok_or_else(|| format!("`{entity}` declares no attributes here"))?;
    let a = attributes(src, &body)
        .into_iter()
        .find(|a| a.name == attr)
        .ok_or_else(|| format!("`{attr}` is not declared in `{entity}` here"))?;
    let mut r = a.span.clone();
    let line_start = src[..r.start].rfind('\n').map_or(0, |i| i + 1);
    if src[line_start..r.start].trim().is_empty() {
        r.start = line_start;
        let line_end = src[r.end..].find('\n').map_or(src.len(), |i| r.end + i + 1);
        if src[r.end..line_end].trim().is_empty() {
            r.end = line_end;
        }
    }
    Ok(splice(src, r, ""))
}

pub fn set_optional(src: &str, entity: &str, attr: &str, optional: bool) -> Result<String, String> {
    let e = find_entity(src, entity)
        .ok_or_else(|| format!("no editable `entity {entity}` in this file"))?;
    let body = e
        .body
        .ok_or_else(|| format!("`{entity}` declares no attributes here"))?;
    let a = attributes(src, &body)
        .into_iter()
        .find(|a| a.name == attr)
        .ok_or_else(|| format!("`{attr}` is not declared in `{entity}` here"))?;
    Ok(match (a.optional, optional) {
        (false, true) => splice(src, a.mark.clone(), "?"),
        (true, false) => splice(src, a.mark.clone(), ""),
        _ => src.to_string(),
    })
}

/// Rewrite an attribute's name, optionality and type, and its `@type`
/// annotation (`type_of` is its value, like `timestamp`, or none); other
/// annotations stay as they are.
pub fn update_attr(
    src: &str,
    entity: &str,
    attr: &str,
    name: &str,
    optional: bool,
    ty: &str,
    type_of: Option<&str>,
) -> Result<String, String> {
    let e = find_entity(src, entity)
        .ok_or_else(|| format!("no editable `entity {entity}` in this file"))?;
    let body = e
        .body
        .ok_or_else(|| format!("`{entity}` declares no attributes here"))?;
    let attrs = attributes(src, &body);
    let a = attrs
        .iter()
        .find(|a| a.name == attr)
        .ok_or_else(|| format!("`{attr}` is not declared in `{entity}` here"))?;
    if name != attr && attrs.iter().any(|x| x.name == name) {
        return Err(format!("`{entity}` already has `{name}`"));
    }
    let decl = format!("{name}{}: {ty}", if optional { "?" } else { "" });
    let mut out = splice(src, a.decl.clone(), &decl);
    // The `@type(…)` among the annotations before the name, with the space after it.
    let anns = &src[a.span.start..a.decl.start];
    let existing = anns.find("@type").and_then(|at| {
        let close = anns[at..].find(')')? + at + 1;
        let rest = &anns[close..];
        let space = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        Some(a.span.start + at..a.span.start + close + space)
    });
    let wanted = type_of.map(|t| format!("@type(\"{t}\") "));
    match (existing, wanted) {
        (Some(r), Some(w)) => out = splice(&out, r, &w),
        (Some(r), None) => out = splice(&out, r, ""),
        (None, Some(w)) => out = splice(&out, a.decl.start..a.decl.start, &w),
        (None, None) => {}
    }
    Ok(out)
}

/// Where the `entity` keyword of a declaration is, and the text of its
/// `@indexes("…")` when it has one.
fn indexes_of(src: &str, entity: &str) -> Result<(usize, Option<Range<usize>>), String> {
    let e = find_entity(src, entity)
        .ok_or_else(|| format!("no editable `entity {entity}` in this file"))?;
    let toks = lex(&src[e.span.clone()]);
    let kw = toks
        .iter()
        .position(|(t, _)| is_ident(t, "entity"))
        .ok_or("no `entity` keyword")?;
    let at = (1..kw).find(|&i| is_ident(&toks[i].0, "indexes") && toks[i - 1].0 == Tok::Punct('@'));
    let text = match at {
        Some(i) => match toks.get(i + 2) {
            Some((Tok::Str, r)) => Some(e.span.start + r.start + 1..e.span.start + r.end - 1),
            _ => return Err("@indexes takes a string".into()),
        },
        None => None,
    };
    Ok((e.span.start + toks[kw].1.start, text))
}

/// Add an index (field names, in order) to an entity's `@indexes`, or give
/// it the annotation when it has none.
pub fn add_index(src: &str, entity: &str, fields: &[String]) -> Result<String, String> {
    let (kw, text) = indexes_of(src, entity)?;
    let list = fields.join(", ");
    if let Some(r) = text {
        let sep = if src[r.clone()].trim().is_empty() {
            ""
        } else {
            "; "
        };
        return Ok(splice(src, r.end..r.end, &format!("{sep}{list}")));
    }
    let line = src[..kw].rfind('\n').map_or(0, |i| i + 1);
    let indent = indent_at(src, kw).to_string();
    Ok(splice(
        src,
        line..line,
        &format!("{indent}@indexes(\"{list}\")\n"),
    ))
}

/// Take an index (field names, in order) out of an entity's `@indexes`, and
/// the annotation with its last one.
pub fn remove_index(src: &str, entity: &str, fields: &[String]) -> Result<String, String> {
    let (kw, text) = indexes_of(src, entity)?;
    let r = text.ok_or_else(|| format!("`{entity}` has no @indexes"))?;
    let all: Vec<&str> = src[r.clone()].split(';').map(str::trim).collect();
    let is = |ix: &str| ix.split(',').map(str::trim).eq(fields.iter());
    let kept: Vec<&str> = all.iter().copied().filter(|ix| !is(ix)).collect();
    if kept.len() == all.len() {
        return Err(format!(
            "`{entity}` does not declare an index on {}",
            fields.join(", ")
        ));
    }
    if kept.iter().any(|ix| !ix.is_empty()) {
        return Ok(splice(src, r, &kept.join("; ")));
    }
    // From the `@` through the `)`, and the space up to what follows.
    let start = src[..r.start].rfind('@').unwrap_or(r.start);
    let close = src[r.end..kw].find(')').map_or(r.end, |i| r.end + i + 1);
    let rest = &src[close..kw];
    let space = rest.len() - rest.trim_start().len();
    Ok(splice(src, start..close + space, ""))
}

/// Append an entity declaration at the end of the file.
pub fn add_entity(src: &str, decl: &str) -> String {
    let mut s = src.trim_end().to_string();
    s.push_str("\n\n");
    s.push_str(decl);
    s.push('\n');
    s
}

/// Remove an entity declaration, with its annotations and the blank line
/// after it.
pub fn remove_entity(src: &str, entity: &str) -> Result<String, String> {
    let e = find_entity(src, entity)
        .ok_or_else(|| format!("no editable `entity {entity}` in this file"))?;
    let mut r = e.span;
    let line_start = src[..r.start].rfind('\n').map_or(0, |i| i + 1);
    if src[line_start..r.start].trim().is_empty() {
        r.start = line_start;
    }
    let rest = &src[r.end..];
    let skip = rest.len() - rest.trim_start_matches([' ', '\t', '\n']).len();
    r.end += skip.min(rest.find("\n\n").map_or(skip, |i| i + 2));
    Ok(splice(src, r, ""))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = r#"// Projects
@tenant
entity Workspace {
  @length("1,80") name: String,
  admin: Role,
};

entity Status enum ["draft", "active"];

entity User;

entity Task {
  title: String,
  @type("timestamp") due?: Long,
  tags: Set<User>,   // assignees
};
"#;

    #[test]
    fn finds_attributes_with_their_annotations() {
        let e = find_entity(SRC, "Task").unwrap();
        let attrs = attributes(SRC, &e.body.unwrap());
        let names: Vec<_> = attrs
            .iter()
            .map(|a| (a.name.as_str(), a.optional))
            .collect();
        assert_eq!(names, [("title", false), ("due", true), ("tags", false)]);
        assert_eq!(
            &SRC[attrs[1].span.clone()],
            r#"@type("timestamp") due?: Long,"#
        );
        assert!(
            find_entity(SRC, "Status").is_none(),
            "enums are not editable"
        );
    }

    #[test]
    fn adds_and_removes_attributes_in_place() {
        let s = add_attr(SRC, "Task", "done: Bool").unwrap();
        assert!(
            s.contains("  tags: Set<User>,   // assignees\n  done: Bool,\n};"),
            "{s}"
        );
        let s = remove_attr(&s, "Task", "due").unwrap();
        assert!(s.contains("  title: String,\n  tags: Set<User>,"), "{s}");
        assert_eq!(
            remove_attr(&s, "Task", "done")
                .unwrap()
                .matches("done")
                .count(),
            0
        );
        // A body-less declaration gets one.
        let s = add_attr(SRC, "User", "nick?: String").unwrap();
        assert!(s.contains("entity User {\n  nick?: String,\n};"), "{s}");
    }

    #[test]
    fn rewrites_an_attribute_and_its_type_annotation() {
        let s = update_attr(SRC, "Task", "due", "deadline", false, "Long", Some("date")).unwrap();
        assert!(s.contains(r#"  @type("date") deadline: Long,"#), "{s}");
        let s = update_attr(SRC, "Task", "due", "due", true, "String", None).unwrap();
        assert!(s.contains("  due?: String,\n"), "{s}");
        let s = update_attr(
            SRC,
            "Task",
            "title",
            "title",
            false,
            "Long",
            Some("timestamp"),
        )
        .unwrap();
        assert!(s.contains(r#"  @type("timestamp") title: Long,"#), "{s}");
        let s = update_attr(SRC, "Workspace", "name", "label", false, "String", None).unwrap();
        assert!(
            s.contains(r#"  @length("1,80") label: String,"#),
            "other annotations stay: {s}"
        );
        let s = update_attr(SRC, "Task", "tags", "tags", false, "Set<Workspace>", None).unwrap();
        assert!(s.contains("  tags: Set<Workspace>,   // assignees"), "{s}");
        assert!(update_attr(SRC, "Task", "title", "due", false, "Long", None).is_err());
    }

    #[test]
    fn adds_indexes() {
        let f = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let s = add_index(SRC, "Task", &f(&["title", "due"])).unwrap();
        assert!(
            s.contains("entity User;\n\n@indexes(\"title, due\")\nentity Task {"),
            "{s}"
        );
        let s = add_index(&s, "Task", &f(&["tags"])).unwrap();
        assert!(
            s.contains("@indexes(\"title, due; tags\")\nentity Task {"),
            "{s}"
        );
        // After other annotations, on the entity's own line.
        let s = add_index(SRC, "Workspace", &f(&["name"])).unwrap();
        assert!(
            s.contains("@tenant\n@indexes(\"name\")\nentity Workspace {"),
            "{s}"
        );
    }

    #[test]
    fn removes_indexes() {
        let f = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let one = add_index(SRC, "Task", &f(&["title", "due"])).unwrap();
        let two = add_index(&one, "Task", &f(&["due"])).unwrap();
        assert_eq!(remove_index(&two, "Task", &f(&["due"])).unwrap(), one);
        // The annotation goes with its last index.
        assert_eq!(
            remove_index(&one, "Task", &f(&["title", "due"])).unwrap(),
            SRC
        );
        let beside = "@tenant @indexes(\"name\") @doc(\"x\") entity A { name: String };";
        assert_eq!(
            remove_index(beside, "A", &f(&["name"])).unwrap(),
            "@tenant @doc(\"x\") entity A { name: String };"
        );
        // The order of the fields tells two indexes apart.
        assert!(remove_index(&one, "Task", &f(&["due", "title"])).is_err());
        assert!(remove_index(SRC, "Task", &f(&["due"])).is_err());
    }

    #[test]
    fn toggles_optional() {
        let s = set_optional(SRC, "Task", "title", true).unwrap();
        assert!(s.contains("  title?: String,"));
        let s = set_optional(&s, "Task", "due", false).unwrap();
        assert!(s.contains(r#"@type("timestamp") due: Long,"#));
    }

    #[test]
    fn adds_and_removes_entities() {
        let s = add_entity(SRC, "entity Note in [Workspace] {\n  body: String,\n};");
        assert!(s.ends_with("};\n\nentity Note in [Workspace] {\n  body: String,\n};\n"));
        let s = remove_entity(&s, "Note").unwrap();
        assert_eq!(s.trim_end(), SRC.trim_end());
        let s = remove_entity(SRC, "Workspace").unwrap();
        assert!(s.starts_with("// Projects\nentity Status"), "{s}");
    }
}
