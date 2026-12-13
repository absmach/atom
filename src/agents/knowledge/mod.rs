//! Private digest sources. Stored passages are derived copies of files and
//! never grant access by themselves.

mod postgres;
mod ranking;
mod repo;
mod sqlite;

use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::contract::{Chunk, Citation, Scope};
use crate::{
    auth::AuthContext,
    authz::engine,
    db::DbExecutor,
    error::AppError,
    files::{self, Access},
    state::AppState,
};
use repo::{IndexKey, Passage, Source};

const MAX_FILES: usize = 4;
const MAX_FILE_BYTES: usize = 64 * 1024;
const MAX_PURPOSE_BYTES: usize = 512;
const MAX_PASSAGES: usize = 6;
const MAX_PASSAGE_BYTES: usize = 800;
const PARSER: &str = "utf8-v1";
const CLEANUP_BATCH: i64 = 16;

// The runtime owns one database per process. A cursor keeps each sweep
// bounded and lets successive sweeps reach every source. Restarting rescans
// the first page; correctness never depends on cleanup having run.
static CLEANUP_CURSOR: Mutex<Option<IndexKey>> = Mutex::new(None);

pub(crate) async fn authorize_owner(state: &AppState, scope: &Scope) -> Result<(), AppError> {
    if repo::active_owner(state.pool(), scope).await? {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

pub(crate) async fn authorize_owner_on(
    conn: &mut impl DbExecutor,
    scope: &Scope,
) -> Result<(), AppError> {
    if repo::active_owner(conn, scope).await? {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

async fn authorize_source(
    state: &AppState,
    scope: &Scope,
    auth: &AuthContext,
    id: Uuid,
) -> Result<Source, AppError> {
    let source = repo::source(state.pool(), scope, id)
        .await?
        .ok_or(AppError::Forbidden)?;
    engine::require_any_on_object(state.pool(), auth, "resource", id, &["read"]).await?;
    if source.public {
        return Err(AppError::Forbidden);
    }
    if source.size_bytes > MAX_FILE_BYTES as i64 {
        return Err(AppError::payload_too_large("agent source exceeds 64 KiB"));
    }
    if source.size_bytes == 0
        || !matches!(source.content_type.as_str(), "text/plain" | "text/markdown")
    {
        return Err(AppError::bad_request(
            "agent sources must be nonempty text or Markdown files",
        ));
    }
    Ok(source)
}

fn owner_auth(scope: &Scope) -> AuthContext {
    // Delegation is derived from a validated human session by the workflow.
    // No access token or Redis cache is carried into background decisions.
    AuthContext {
        entity_id: scope.owner_id,
        tenant_id: Some(scope.tenant_id),
        ..Default::default()
    }
}

async fn sources(state: &AppState, scope: &Scope, ids: &[Uuid]) -> Result<Vec<Source>, AppError> {
    authorize_owner(state, scope).await?;
    if ids.is_empty()
        || ids.len() > MAX_FILES
        || ids.iter().collect::<HashSet<_>>().len() != ids.len()
    {
        return Err(AppError::bad_request(
            "select between one and four distinct agent sources",
        ));
    }
    let auth = owner_auth(scope);
    let mut sources = Vec::with_capacity(ids.len());
    for id in ids {
        sources.push(authorize_source(state, scope, &auth, *id).await?);
    }
    authorize_owner(state, scope).await?;
    Ok(sources)
}

pub async fn validate(state: &AppState, scope: &Scope, ids: &[Uuid]) -> Result<(), AppError> {
    sources(state, scope, ids).await.map(|_| ())
}

/// The authorized version of a selected file, including files whose chunks
/// do not make the final passage budget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SourceStamp {
    pub(crate) source_id: Uuid,
    pub(crate) revision: i64,
    pub(crate) sha256: String,
}

pub(crate) async fn source_stamps(
    state: &AppState,
    scope: &Scope,
    ids: &[Uuid],
) -> Result<Vec<SourceStamp>, AppError> {
    Ok(ids
        .iter()
        .zip(sources(state, scope, ids).await?)
        .map(|(id, version)| SourceStamp {
            source_id: *id,
            revision: version.revision,
            sha256: version.sha256,
        })
        .collect())
}

fn source_changed() -> AppError {
    AppError::conflict("agent source changed")
}

async fn require_current(
    state: &AppState,
    scope: &Scope,
    ids: &[Uuid],
    expected: &[Source],
) -> Result<(), AppError> {
    if sources(state, scope, ids).await? == expected {
        Ok(())
    } else {
        Err(source_changed())
    }
}

fn split(text: &str) -> impl Iterator<Item = Passage> + '_ {
    let mut start = 0;
    std::iter::from_fn(move || {
        if start == text.len() {
            return None;
        }
        let mut end = (start + MAX_PASSAGE_BYTES).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        if end < text.len() {
            let draft = &text[start..end];
            if let Some(newline) = draft.rfind('\n').filter(|i| *i >= MAX_PASSAGE_BYTES / 2) {
                end = start + newline + 1;
            } else if let Some((i, ch)) = draft
                .char_indices()
                .rev()
                .find(|(i, ch)| *i >= MAX_PASSAGE_BYTES / 2 && ch.is_whitespace())
            {
                end = start + i + ch.len_utf8();
            }
        }
        let passage = Passage {
            start: start as i64,
            end: end as i64,
            text: text[start..end].to_owned(),
        };
        start = end;
        Some(passage)
    })
    .filter(|part| !part.text.trim().is_empty())
}

async fn ingest(
    state: &AppState,
    scope: &Scope,
    auth: &AuthContext,
    id: Uuid,
    expected: &Source,
) -> Result<(), AppError> {
    if repo::indexed(state.pool(), scope, id, expected).await? {
        return Ok(());
    }
    let (resource, file) = files::authorize_read(state, id, Access::Session(auth)).await?;
    if resource.tenant_id != Some(scope.tenant_id)
        || file.tenant_id != Some(scope.tenant_id)
        || resource.revision != expected.revision
        || file.sha256 != expected.sha256
        || file.size_bytes != expected.size_bytes
        || file.content_type != expected.content_type
        || file.public
    {
        return Err(source_changed());
    }

    let mut download = files::open(state, resource, file, None).await?;
    let mut bytes = Vec::with_capacity(expected.size_bytes as usize);
    while let Some(piece) = download.body.next().await {
        let piece = piece?;
        if piece.len() > MAX_FILE_BYTES - bytes.len() {
            return Err(AppError::payload_too_large("agent source exceeds 64 KiB"));
        }
        bytes.extend_from_slice(&piece);
    }
    let hash = ring::digest::digest(&ring::digest::SHA256, &bytes);
    if bytes.len() as i64 != expected.size_bytes || hex::encode(hash) != expected.sha256 {
        return Err(source_changed());
    }
    let text = std::str::from_utf8(&bytes)
        .ok()
        .filter(|text| !text.trim().is_empty() && !text.contains('\0'))
        .ok_or_else(|| AppError::bad_request("agent source must be nonempty UTF-8 text"))?;

    // The file store is external to the database. Confirm rights again
    // after streaming, then replace the index under the file's revision lock.
    authorize_owner(state, scope).await?;
    if authorize_source(state, scope, auth, id).await? != *expected {
        return Err(source_changed());
    }
    repo::replace(state.pool(), scope, id, expected, split(text)).await
}

pub async fn context(
    state: &AppState,
    scope: &Scope,
    ids: &[Uuid],
    purpose: &str,
) -> Result<Vec<Chunk>, AppError> {
    if purpose.len() > MAX_PURPOSE_BYTES {
        return Err(AppError::bad_request("agent purpose exceeds 512 bytes"));
    }
    // Gate the entire delegation before opening a source, including when a
    // later source in the list is cross-tenant or has lost its read grant.
    let expected = sources(state, scope, ids).await?;
    let auth = owner_auth(scope);
    for (id, version) in ids.iter().zip(&expected) {
        ingest(state, scope, &auth, *id, version).await?;
    }

    require_current(state, scope, ids, &expected).await?;
    let mut candidates = Vec::new();
    for (id, version) in ids.iter().zip(&expected) {
        let parts = repo::passages(state.pool(), scope, *id, version).await?;
        if parts.is_empty() {
            return Err(source_changed());
        }
        candidates.extend(parts.into_iter().map(|part| Chunk {
            source_id: *id,
            revision: version.revision,
            sha256: version.sha256.clone(),
            start: part.start,
            end: part.end,
            text: part.text,
        }));
    }
    let passages = ranking::rank(state, purpose, candidates).await?;

    require_current(state, scope, ids, &expected).await?;
    Ok(passages)
}

/// Check saved evidence against the live source and its indexed byte range.
/// Checkpoints may carry provenance alone with an empty text field.
pub async fn recheck(state: &AppState, scope: &Scope, chunks: &[Chunk]) -> Result<(), AppError> {
    if chunks.len() > MAX_PASSAGES {
        return Err(AppError::bad_request("too many agent passages"));
    }
    if chunks.is_empty() {
        return authorize_owner(state, scope).await;
    }
    let mut ids: Vec<_> = chunks.iter().map(|part| part.source_id).collect();
    ids.sort_unstable();
    ids.dedup();
    let expected = sources(state, scope, &ids).await?;
    let mut by_source = HashMap::with_capacity(ids.len());
    for (id, version) in ids.iter().zip(&expected) {
        by_source.insert(
            *id,
            (
                version,
                repo::passages(state.pool(), scope, *id, version).await?,
            ),
        );
    }
    for part in chunks {
        let (version, passages) = &by_source[&part.source_id];
        if part.revision != version.revision
            || part.sha256 != version.sha256
            || !passages.iter().any(|indexed| {
                indexed.start == part.start
                    && indexed.end == part.end
                    && (part.text.is_empty() || indexed.text == part.text)
            })
        {
            return Err(source_changed());
        }
    }
    require_current(state, scope, &ids, &expected).await
}

/// A citation can name only an exact range that was offered to this run.
pub fn validate_citations(passages: &[Chunk], citations: &[Citation]) -> Result<(), AppError> {
    let mut seen = HashSet::new();
    if citations.len() > MAX_PASSAGES
        || citations.iter().any(|citation| {
            !seen.insert((
                citation.source_id,
                citation.revision,
                citation.start,
                citation.end,
            )) || !passages.iter().any(|part| {
                part.source_id == citation.source_id
                    && part.revision == citation.revision
                    && part.start == citation.start
                    && part.end == citation.end
            })
        })
    {
        return Err(AppError::bad_request("invalid agent citation"));
    }
    Ok(())
}

pub async fn cleanup(state: &AppState) -> Result<(), AppError> {
    let cursor = *CLEANUP_CURSOR
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let keys = repo::cleanup_keys(state.pool(), cursor, CLEANUP_BATCH).await?;
    for &key in &keys {
        let scope = Scope {
            tenant_id: key.tenant_id,
            owner_id: key.owner_id,
        };
        // Remove unused copies as well as versions invalidated by a file
        // replacement. The final DELETE checks these conditions atomically.
        if repo::remove_stale(state.pool(), key).await? {
            continue;
        }
        if !repo::active_owner(state.pool(), &scope).await?
            || !engine::allows_any(
                state.pool(),
                &owner_auth(&scope),
                scope.owner_id,
                "resource",
                key.source_id,
                &["read"],
            )
            .await?
        {
            repo::remove_index(state.pool(), key).await?;
        }
    }
    let next = if keys.len() < CLEANUP_BATCH as usize {
        None
    } else {
        keys.last().copied()
    };
    *CLEANUP_CURSOR
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_preserve_utf8_byte_offsets_and_parser_bounds() {
        let text = format!("{}\n{}", "é".repeat(399), "期".repeat(700));
        let parts: Vec<_> = split(&text).collect();
        assert!(parts.len() > 2);
        assert_eq!(parts[0].end, 799);
        assert_eq!(parts.last().unwrap().end as usize, text.len());
        for part in &parts {
            assert!(part.text.len() <= MAX_PASSAGE_BYTES);
            assert_eq!(part.text, text[part.start as usize..part.end as usize]);
        }
        assert_eq!(
            parts.iter().map(|p| p.text.as_str()).collect::<String>(),
            text
        );
    }

    #[test]
    fn accepts_only_exact_offered_citations() {
        let id = Uuid::new_v4();
        let offered = [Chunk {
            source_id: id,
            revision: 1,
            sha256: "sha".into(),
            start: 0,
            end: 4,
            text: "éé".into(),
        }];
        let cite = Citation {
            source_id: id,
            revision: 1,
            start: 0,
            end: 4,
        };
        assert!(validate_citations(&offered, std::slice::from_ref(&cite)).is_ok());
        assert!(validate_citations(&offered, &[cite.clone(), cite.clone()]).is_err());
        for bad in [
            Citation {
                source_id: Uuid::new_v4(),
                ..cite.clone()
            },
            Citation {
                revision: 2,
                ..cite.clone()
            },
            Citation { start: 1, ..cite },
        ] {
            assert!(validate_citations(&offered, &[bad]).is_err());
        }
    }
}
