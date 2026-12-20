//! Colour for the editors: Cedar (schemas, policies, properties), the TOML
//! of the test cases, and SQL, each by a small lexer, and completion of
//! Cedar's words and the project's models and fields as one types.

use gpui_kit::component::input::{
    CompletionProvider, EditorState, FoldRange, HighlightStyleResolver, InputEdit,
    InputHighlighter, Rope, RopeExt as _,
};
use gpui_kit::*;
use lsp_types::{CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

const KEYWORDS: &[&str] = &[
    "entity",
    "enum",
    "in",
    "type",
    "action",
    "appliesTo",
    "namespace",
    "permit",
    "forbid",
    "when",
    "unless",
    "if",
    "then",
    "else",
    "has",
    "like",
    "is",
    "tags",
];
const TYPES: &[&str] = &[
    "String", "Long", "Bool", "Boolean", "Set", "Record", "Role", "Entity", "decimal", "ipaddr",
    "datetime", "duration",
];
const SPECIAL: &[&str] = &["principal", "resource", "context"];
const ANNOTATIONS: &[&str] = &[
    "tenant",
    "principal",
    "unique",
    "length",
    "default",
    "includes",
    "indexes",
    "materialize",
    "soft_delete",
    "table",
    "column",
    "through",
    "type",
    "pattern",
    "search",
    "grant",
    "grants",
    "login",
    "id",
    "as",
    "always",
    "never",
    "actions",
];

/// The language of a file, by its name.
pub fn language_of(name: &str) -> &'static str {
    if name.ends_with(".toml") {
        "toml"
    } else if name.ends_with(".sql") {
        "sql"
    } else {
        "cedar"
    }
}

/// Make `editor` colour `language` with these lexers.
pub fn install(editor: &mut EditorState, language: &'static str, cx: &mut Context<EditorState>) {
    editor.set_highlighter_factory(
        Rc::new(|lang: &str| Some(Box::new(Lexed::new(lang)) as Box<dyn InputHighlighter>)),
        cx,
    );
    editor.set_highlighter(language, cx);
}

/// The kinds of token of a text, by byte range, in order.
fn lex(lang: &str, text: &str) -> Vec<(Range<usize>, &'static str)> {
    match lang {
        "sql" => proton_core::sql::highlight(text)
            .into_iter()
            .map(|(r, t)| {
                use proton_core::sql::SqlToken::*;
                (
                    r,
                    match t {
                        Keyword => "keyword",
                        Text => "string",
                        Param => "variable.special",
                        Comment => "comment",
                    },
                )
            })
            .collect(),
        "toml" => lex_with(text, b'#', |line_start, word| {
            if line_start {
                "property"
            } else {
                word_kind(word)
            }
        }),
        _ => lex_with(text, b'/', |_, word| word_kind(word)),
    }
}

fn word_kind(w: &str) -> &'static str {
    if KEYWORDS.contains(&w) {
        "keyword"
    } else if w == "true" || w == "false" {
        "boolean"
    } else if SPECIAL.contains(&w) {
        "variable.special"
    } else if TYPES.contains(&w) || w.starts_with(|c: char| c.is_ascii_uppercase()) {
        "type"
    } else {
        ""
    }
}

/// A lexer for Cedar (`//` comments) and TOML (`#` comments, `[sections]`,
/// keys at the start of a line).
fn lex_with(
    text: &str,
    comment: u8,
    word: impl Fn(bool, &str) -> &'static str,
) -> Vec<(Range<usize>, &'static str)> {
    let b = text.as_bytes();
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut out = Vec::new();
    let (mut i, mut line_start) = (0, true);
    while i < b.len() {
        let s = i;
        let c = b[i];
        let kind = if c == comment && (comment == b'#' || b.get(i + 1) == Some(&b'/')) {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            "comment"
        } else if c == b'"' {
            i += 1;
            while i < b.len() && b[i] != b'"' && b[i] != b'\n' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i = (i + 1).min(b.len());
            "string"
        } else if c == b'[' && comment == b'#' && line_start {
            while i < b.len() && b[i] != b'\n' && b[i] != b']' {
                i += 1;
            }
            while i < b.len() && b[i] == b']' {
                i += 1;
            }
            "keyword"
        } else if c == b'@' {
            i += 1;
            while i < b.len() && ident(b[i]) {
                i += 1;
            }
            "attribute"
        } else if c.is_ascii_digit() {
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            "number"
        } else if ident(c) {
            while i < b.len() && ident(b[i]) {
                i += 1;
            }
            word(line_start, &text[s..i])
        } else if b"=!<>&|".contains(&c) {
            while i < b.len() && b"=!<>&|".contains(&b[i]) {
                i += 1;
            }
            "operator"
        } else {
            i += 1;
            ""
        };
        if !kind.is_empty() {
            out.push((s..i, kind));
        }
        if c == b'\n' {
            line_start = true;
        } else if !c.is_ascii_whitespace() {
            line_start = false;
        }
    }
    out
}

/// The editor's highlighter: the whole text lexed again on every change
/// (project files are small).
struct Lexed {
    lang: &'static str,
    tokens: Vec<(Range<usize>, &'static str)>,
}

impl Lexed {
    fn new(lang: &str) -> Self {
        let lang = match lang {
            "sql" => "sql",
            "toml" => "toml",
            _ => "cedar",
        };
        Self {
            lang,
            tokens: Vec::new(),
        }
    }
}

impl InputHighlighter for Lexed {
    fn language(&self) -> SharedString {
        self.lang.into()
    }

    fn update(
        &mut self,
        _: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        self.tokens = lex(self.lang, &text.to_string());
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut out = Vec::new();
        let mut at = range.start;
        let first = self.tokens.partition_point(|(r, _)| r.end <= range.start);
        for (r, kind) in &self.tokens[first..] {
            if r.start >= range.end {
                break;
            }
            let (s, e) = (r.start.max(at), r.end.min(range.end));
            if s >= e {
                continue;
            }
            if s > at {
                out.push((at..s, HighlightStyle::default()));
            }
            out.push((s..e, resolver.style(kind).unwrap_or_default()));
            at = e;
        }
        if at < range.end {
            out.push((at..range.end, HighlightStyle::default()));
        }
        out
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

/// Completes Cedar: its keywords and types, Proton's annotations after `@`,
/// and the names the project defines (models, fields, roles, actions).
pub struct CedarCompletion {
    pub names: Rc<RefCell<Vec<String>>>,
    /// The open file is Cedar: the test cases file gets no completion.
    pub cedar: Rc<std::cell::Cell<bool>>,
}

impl CompletionProvider for CedarCompletion {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _: CompletionContext,
        _: &mut Window,
        _: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let items = if self.cedar.get() {
            items(text, offset, &self.names.borrow())
        } else {
            Vec::new()
        };
        Task::ready(Ok(CompletionResponse::Array(items)))
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        !new_text.is_empty()
            && new_text
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '@')
    }
}

/// The word (letters, digits, `_`) that ends at byte `offset`, and its range.
pub fn word_before(text: &Rope, offset: usize) -> (String, lsp_types::Range) {
    let offset = offset.min(text.len());
    let before = text.slice(..offset).to_string();
    let word: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let range = lsp_types::Range {
        start: text.offset_to_position(offset - word.len()),
        end: text.offset_to_position(offset),
    };
    (word, range)
}

/// Whether the end of `line` is inside a `//` comment or a string: no
/// completion there (an email in a string is not an annotation).
fn in_comment_or_string(line: &str) -> bool {
    let (mut quoted, mut escaped) = (false, false);
    let b = line.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        match c {
            _ if escaped => escaped = false,
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            b'/' if !quoted && b.get(i + 1) == Some(&b'/') => return true,
            _ => {}
        }
    }
    quoted
}

/// An item that replaces `range`, the whole word before the caret. Without
/// it the menu replaces from where it opened: from an `@` it was opened by,
/// or from the middle of a word typed into.
pub fn completion(
    label: &str,
    kind: CompletionItemKind,
    range: lsp_types::Range,
) -> CompletionItem {
    CompletionItem {
        label: label.to_string(),
        kind: Some(kind),
        text_edit: Some(lsp_types::CompletionTextEdit::Edit(lsp_types::TextEdit {
            range,
            new_text: label.to_string(),
        })),
        ..Default::default()
    }
}

/// What completion offers at `offset`: each item replaces just the word
/// before the caret, so an `@` before it stays.
fn items(text: &Rope, offset: usize, names: &[String]) -> Vec<CompletionItem> {
    let (word, range) = word_before(text, offset);
    let before = text.slice(..offset.min(text.len())).to_string();
    let before = &before[..before.len() - word.len()];
    if in_comment_or_string(before.rsplit('\n').next().unwrap_or("")) {
        return Vec::new();
    }
    let annotation = before.ends_with('@');
    let item = |label: &str, kind| completion(label, kind, range);
    let fits = |w: &str| w.to_lowercase().starts_with(&word.to_lowercase()) && w != word;
    if annotation {
        ANNOTATIONS
            .iter()
            .filter(|a| fits(a))
            .map(|a| item(a, CompletionItemKind::PROPERTY))
            .collect()
    } else if word.is_empty() {
        Vec::new()
    } else {
        names
            .iter()
            .filter(|n| fits(n))
            .map(|n| item(n, CompletionItemKind::FIELD))
            .chain(
                KEYWORDS
                    .iter()
                    .chain(SPECIAL)
                    .filter(|k| fits(k))
                    .map(|k| item(k, CompletionItemKind::KEYWORD)),
            )
            .chain(
                TYPES
                    .iter()
                    .filter(|t| fits(t))
                    .map(|t| item(t, CompletionItemKind::CLASS)),
            )
            .collect()
    }
}

/// The names a project defines, for completion.
pub fn names(schema: &proton_core::Schema) -> Vec<String> {
    let mut out: Vec<String> = schema.models.keys().cloned().collect();
    for m in schema.models.values() {
        out.extend(m.fields.keys().cloned());
    }
    out.extend(schema.roles.iter().cloned());
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::lex;

    fn kinds(lang: &str, text: &str) -> Vec<(String, &'static str)> {
        lex(lang, text)
            .into_iter()
            .map(|(r, k)| (text[r].to_string(), k))
            .collect()
    }

    #[test]
    fn cedar_words_annotations_strings_and_comments() {
        let got = kinds(
            "cedar",
            "// a note\n@tenant\nentity Shop { @length(\"1,80\") name: String, owner: Role };",
        );
        for want in [
            ("// a note", "comment"),
            ("@tenant", "attribute"),
            ("entity", "keyword"),
            ("Shop", "type"),
            ("@length", "attribute"),
            ("\"1,80\"", "string"),
            ("String", "type"),
            ("Role", "type"),
        ] {
            assert!(
                got.contains(&(want.0.to_string(), want.1)),
                "{want:?} in {got:?}"
            );
        }
        assert!(
            !got.iter().any(|(t, _)| t == "name"),
            "fields stay plain: {got:?}"
        );
        let policy = kinds(
            "cedar",
            "permit (principal, action, resource) when { resource.owner == principal };",
        );
        assert!(
            policy.contains(&("principal".into(), "variable.special")),
            "{policy:?}"
        );
        assert!(policy.contains(&("==".into(), "operator")), "{policy:?}");
    }

    #[test]
    fn completing_an_annotation_keeps_its_at() {
        use gpui_kit::component::input::{Rope, RopeExt as _};
        let text = Rope::from("entity A { @ty");
        let got = super::items(&text, text.len(), &[]);
        let edit = got
            .iter()
            .find(|i| i.label == "type")
            .and_then(|i| match &i.text_edit {
                Some(lsp_types::CompletionTextEdit::Edit(e)) => Some(e.clone()),
                _ => None,
            });
        let e = edit.expect("an edit for @type");
        let (s, end) = (
            text.position_to_offset(&e.range.start),
            text.position_to_offset(&e.range.end),
        );
        let done = format!(
            "{}{}{}",
            &text.to_string()[..s],
            e.new_text,
            &text.to_string()[end..]
        );
        assert_eq!(done, "entity A { @type");
    }

    #[test]
    fn no_completion_in_comments_or_strings() {
        use gpui_kit::component::input::Rope;
        let names = vec!["owner".to_string()];
        for text in [
            "// the ow",
            "@length(\"1,8\") name: String, // @ty",
            "context.email == \"mia@fad",
            "x == \"a \\\" ow",
        ] {
            let rope = Rope::from(text);
            assert!(super::items(&rope, rope.len(), &names).is_empty(), "{text}");
        }
        let rope = Rope::from("x == \"a\" && resource.ow");
        assert_eq!(
            super::items(&rope, rope.len(), &names).len(),
            1,
            "after a closed string"
        );
    }

    /// Typing into a word already there: the whole word is replaced, not
    /// only what was typed since the menu opened.
    #[test]
    fn completing_inside_a_word_replaces_all_of_it() {
        use gpui_kit::component::input::{Rope, RopeExt as _};
        let text = Rope::from("resource.own");
        let names = vec!["owner".to_string()];
        let got = super::items(&text, text.len(), &names);
        let Some(lsp_types::CompletionTextEdit::Edit(e)) = &got[0].text_edit else {
            panic!("{got:?}")
        };
        assert_eq!(text.position_to_offset(&e.range.start), "resource.".len());
    }

    #[test]
    fn toml_sections_keys_and_values() {
        let got = kinds(
            "toml",
            "# cases\n[[case]]\ncaller = \"user:1\"\nexpect = true\nid = 3\n",
        );
        for want in [
            ("# cases", "comment"),
            ("[[case]]", "keyword"),
            ("caller", "property"),
            ("\"user:1\"", "string"),
            ("true", "boolean"),
            ("3", "number"),
        ] {
            assert!(
                got.contains(&(want.0.to_string(), want.1)),
                "{want:?} in {got:?}"
            );
        }
    }
}
