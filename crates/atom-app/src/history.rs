//! Applied app migrations must be an unchanged prefix of the project.
//! Compare names in Rust, independently of the database's text collation.

use ring::digest::{digest, SHA256};

pub(super) fn checksum(sql: &str) -> Vec<u8> {
    digest(&SHA256, sql.as_bytes()).as_ref().to_vec()
}

/// Only a ledger created before checksums may be bootstrapped. Validate the
/// entire prefix before writing its baseline or running any pending SQL.
pub(super) fn verify(
    files: &[(String, String)],
    applied: &mut [(String, Option<Vec<u8>>)],
    legacy: bool,
) -> Result<(), sqlx::Error> {
    applied.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    for (i, (name, stored)) in applied.iter().enumerate() {
        let Some((_, sql)) = files.get(i).filter(|(file, _)| file == name) else {
            return Err(sqlx::Error::Protocol(format!(
                "app migration history diverges at applied file {name}. Restore the original ordered files"
            )));
        };
        match stored {
            None if legacy => continue,
            Some(bytes) if *bytes == checksum(sql) => continue,
            _ => return Err(sqlx::Error::Protocol(format!(
                "missing or mismatched checksum for applied app migration {name}. Restore the original file and add a forward migration"
            ))),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unchanged_history_can_be_extended() {
        let files = vec![("a.sql".into(), "A".into()), ("b.sql".into(), "B".into())];
        let mut rows = vec![("a.sql".into(), Some(checksum("A")))];
        verify(&files, &mut rows, false).unwrap();
        assert!(verify(&files[1..], &mut rows, false).is_err());
        assert!(verify(&[], &mut rows, true).is_err());
        rows[0].1 = Some(checksum("changed"));
        assert!(verify(&files, &mut rows, false).is_err());
        rows[0].1 = None;
        assert!(verify(&files, &mut rows, false).is_err());
        verify(&files, &mut rows, true).unwrap();
    }
}
