use std::collections::HashSet;

use super::{postgres, Chunk, MAX_PASSAGES};
use crate::{
    db::Database,
    error::{db_err, AppError},
    state::AppState,
};

// A fixed, local concept model for the digest domain. Each axis groups
// related words, allowing a synonym match even when the literal terms have
// zero overlap. Changing these axes changes the model version. Vectors are
// derived in memory for one authorized query and are never persisted.
const DIGEST_CONCEPTS_V1: &[&[&str]] = &[
    &[
        "deadline",
        "deadlines",
        "due",
        "cutoff",
        "expires",
        "expiry",
    ],
    &[
        "submit",
        "submission",
        "file",
        "filing",
        "deliver",
        "send",
        "turn",
    ],
    &[
        "grant",
        "funding",
        "award",
        "subsidy",
        "stipend",
        "scholarship",
    ],
    &["meeting", "appointment", "session", "call", "conference"],
    &["payment", "pay", "invoice", "bill", "remittance", "fee"],
    &["renew", "renewal", "extend", "extension", "reapply"],
    &[
        "schedule", "calendar", "date", "dates", "timing", "timeline",
    ],
    &[
        "review",
        "approval",
        "approve",
        "authorize",
        "signoff",
        "decision",
    ],
    &["form", "application", "paperwork", "document", "documents"],
    &["task", "tasks", "action", "todo", "assignment"],
    &["contact", "owner", "assignee", "responsible", "delegate"],
    &[
        "urgent",
        "asap",
        "priority",
        "critical",
        "immediately",
        "soon",
    ],
    &["update", "revision", "revise", "amend", "change", "edit"],
    &["training", "course", "class", "lesson", "workshop"],
    &["travel", "trip", "flight", "itinerary", "booking"],
    &[
        "renewed",
        "complete",
        "completed",
        "finished",
        "done",
        "closed",
    ],
];

pub(super) const DIMENSIONS: usize = DIGEST_CONCEPTS_V1.len();

fn words(input: &str) -> HashSet<String> {
    input
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .filter(|word| {
            !matches!(
                word.as_str(),
                "a" | "an" | "the" | "to" | "in" | "on" | "for" | "of" | "and" | "my" | "any"
            )
        })
        .collect()
}

fn vector(words: &HashSet<String>) -> Option<String> {
    let axes: Vec<_> = DIGEST_CONCEPTS_V1
        .iter()
        .map(|axis| {
            if axis.iter().any(|term| words.contains(*term)) {
                "1"
            } else {
                "0"
            }
        })
        .collect();
    axes.contains(&"1").then(|| format!("[{}]", axes.join(",")))
}

pub(super) async fn rank(
    state: &AppState,
    purpose: &str,
    candidates: Vec<Chunk>,
) -> Result<Vec<Chunk>, AppError> {
    let query_words = words(purpose);
    let terms: Vec<_> = candidates.iter().map(|part| words(&part.text)).collect();
    let semantic = match (
        state.config.agents.pgvector,
        state.pool(),
        vector(&query_words),
    ) {
        (true, Database::Postgres(pool), Some(query_vector)) => {
            postgres::similarities(pool, query_vector, terms.iter().map(vector).collect())
                .await
                .map_err(db_err)?
        }
        _ => None,
    };

    let mut scored: Vec<_> = terms
        .into_iter()
        .zip(candidates)
        .map(|(terms, part)| (query_words.intersection(&terms).count() as f64, part))
        .collect();
    // Lexical overlap helps precision. A full concept match adds two exact
    // terms' worth of weight to preserve high-value synonym matches.
    for (index, score) in semantic.into_iter().flatten() {
        if let Some((rank, _)) = scored.get_mut(index as usize) {
            *rank += 2.0 * score.clamp(0.0, 1.0);
        }
    }
    scored.sort_by(|(a_score, a), (b_score, b)| {
        b_score
            .total_cmp(a_score)
            .then_with(|| a.source_id.cmp(&b.source_id))
            .then_with(|| a.start.cmp(&b.start))
    });

    // Two selected files can be byte-identical. Keep one cited copy of a
    // duplicate passage so that it does not crowd other evidence out.
    let mut seen = HashSet::new();
    Ok(scored
        .into_iter()
        .map(|(_, part)| part)
        .filter(|part| seen.insert((part.sha256.clone(), part.start, part.end)))
        .take(MAX_PASSAGES)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn related_concepts_can_match_without_sharing_keywords() {
        let query = words("Funding deadlines");
        let synonym = words("Subsidy cutoff");
        let unrelated = words("Conference schedule");
        assert_eq!(query.intersection(&synonym).count(), 0);
        assert_eq!(vector(&query), vector(&synonym));
        assert_ne!(vector(&query), vector(&unrelated));
        assert_eq!(vector(&words("banana")), None);
    }
}
