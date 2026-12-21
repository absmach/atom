//! Completion for SQL: its keywords, and the tables and columns there are.

use gpui_kit::component::input::{CompletionProvider, Rope};
use gpui_kit::*;
use lsp_types::{CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse};
use std::cell::RefCell;
use std::rc::Rc;

const KEYWORDS: &[&str] = &[
    "SELECT", "FROM", "WHERE", "AND", "OR", "NOT", "IN", "IS", "NULL", "EXISTS", "JOIN", "LEFT",
    "INNER", "ON", "AS", "GROUP", "BY", "ORDER", "HAVING", "LIMIT", "OFFSET", "DISTINCT", "COUNT",
    "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE", "CASE", "WHEN", "THEN", "ELSE", "END",
    "LIKE", "BETWEEN", "ASC", "DESC", "UNION", "WITH",
];

/// Completes the word before the cursor from SQL keywords and the schema's
/// table and column names.
pub struct SqlCompletion {
    names: Rc<RefCell<Vec<String>>>,
}

impl SqlCompletion {
    /// The names are those `names` holds when a word is completed.
    pub fn new(names: Rc<RefCell<Vec<String>>>) -> Self {
        Self { names }
    }
}

/// The keywords and names that complete the word before `offset`; each
/// replaces the whole word.
fn matches(text: &Rope, offset: usize, names: &[String]) -> Vec<CompletionItem> {
    let (prefix, range) = crate::syntax::word_before(text, offset);
    let prefix = prefix.as_str();
    if prefix.is_empty() {
        return Vec::new();
    }
    let p = prefix.to_lowercase();
    let item = |label: &str, kind| crate::syntax::completion(label, kind, range);
    names
        .iter()
        .filter(|n| n.to_lowercase().starts_with(&p) && n.as_str() != prefix)
        .map(|n| item(n, CompletionItemKind::FIELD))
        .chain(
            KEYWORDS
                .iter()
                .filter(|k| k.to_lowercase().starts_with(&p) && !k.eq_ignore_ascii_case(prefix))
                .map(|k| item(k, CompletionItemKind::KEYWORD)),
        )
        .collect()
}

impl CompletionProvider for SqlCompletion {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _: CompletionContext,
        _: &mut Window,
        _: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let items = matches(text, offset, &self.names.borrow());
        Task::ready(Ok(CompletionResponse::Array(items)))
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        !new_text.is_empty() && new_text.chars().all(|c| c.is_alphanumeric() || c == '_')
    }
}

#[cfg(test)]
mod tests {
    use super::{matches, Rope};
    use gpui_kit::component::input::RopeExt as _;

    fn labels(text: &str, names: &[String]) -> Vec<String> {
        let text = Rope::from(text);
        matches(&text, text.len(), names)
            .into_iter()
            .map(|i| i.label)
            .collect()
    }

    #[test]
    fn completes_the_word_before_the_cursor() {
        let names = vec![
            "project".to_string(),
            "project_member".to_string(),
            "status".to_string(),
        ];
        assert_eq!(
            labels("SELECT * FROM proj", &names),
            ["project", "project_member"]
        );
        assert_eq!(labels("SELECT * FROM t wh", &names), ["WHERE", "WHEN"]);
        assert!(labels("SELECT ", &names).is_empty());
    }

    /// The whole word is replaced, even when the menu opened partway into it.
    #[test]
    fn a_completion_replaces_the_whole_word() {
        let text = Rope::from("SELECT * FROM proj");
        let items = matches(&text, text.len(), &["project".to_string()]);
        let Some(lsp_types::CompletionTextEdit::Edit(e)) = &items[0].text_edit else {
            panic!("{items:?}")
        };
        assert_eq!(
            text.position_to_offset(&e.range.start),
            "SELECT * FROM ".len()
        );
        assert_eq!(e.new_text, "project");
    }
}
