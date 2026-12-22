//! A new app from documents the person already has: a spec, a design doc,
//! notes. They are copied into the project, with a text copy of each PDF and
//! Word file, for the agent that drafts the plan and the one that builds it.

use anyhow::{bail, Context as _, Result};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where the documents are kept, relative to the project.
pub const SPEC: &str = ".proton/spec";

/// The kinds of files read, for the file dialog's note and the check.
pub const KINDS: [&str; 5] = ["md", "markdown", "txt", "pdf", "docx"];

/// What became of the documents: their paths in the project, for the agent,
/// and what could not be turned into text.
#[derive(Debug, Default)]
pub struct Taken {
    pub files: Vec<String>,
    pub notes: Vec<String>,
}

/// Copy `files` into the project's [`SPEC`] folder, with a `.txt` beside each
/// PDF and Word file.
pub fn take(dir: &Path, files: &[PathBuf]) -> Result<Taken> {
    let into = dir.join(SPEC);
    fs::create_dir_all(&into).with_context(|| format!("creating {}", into.display()))?;
    let mut taken = Taken::default();
    for file in files {
        let ext = extension(file);
        if !KINDS.contains(&ext.as_str()) {
            bail!(
                "{} is not a PDF, Markdown, Word (.docx) or text file",
                file.display()
            );
        }
        let name = file.file_name().context("a file without a name")?;
        let to = into.join(name);
        if fs::canonicalize(file).ok() != fs::canonicalize(&to).ok() {
            fs::copy(file, &to).with_context(|| format!("copying {}", file.display()))?;
        }
        // What another document of this name said is not in this one.
        let txt = into.join(format!("{}.txt", name.to_string_lossy()));
        if matches!(ext.as_str(), "pdf" | "docx") && txt.exists() {
            fs::remove_file(&txt).with_context(|| format!("removing {}", txt.display()))?;
        }
        let shown = |p: &Path| p.strip_prefix(dir).unwrap_or(p).display().to_string();
        taken.files.push(shown(&to));
        let text = match ext.as_str() {
            "pdf" => pdf_text(&to),
            "docx" => docx_text(&to),
            _ => continue,
        };
        match text {
            Ok(text) if !text.trim().is_empty() => {
                fs::write(&txt, text).with_context(|| format!("writing {}", txt.display()))?;
                taken.files.push(shown(&txt));
            }
            Ok(_) => taken.notes.push(format!(
                "{} has no text (a scan?): the agent reads it as it is",
                shown(&to)
            )),
            Err(e) => taken.notes.push(format!(
                "{} could not be turned into text ({e:#}): the agent reads it as it is",
                shown(&to)
            )),
        }
    }
    Ok(taken)
}

fn extension(file: &Path) -> String {
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("");
    ext.to_ascii_lowercase()
}

/// A PDF's text, by poppler's `pdftotext`, which keeps the layout of tables.
fn pdf_text(file: &Path) -> Result<String> {
    let out = Command::new("pdftotext")
        .args(["-layout", "-enc", "UTF-8"])
        .arg(file)
        .arg("-")
        .output()
        .context("pdftotext (poppler) is not installed")?;
    if !out.status.success() {
        bail!("pdftotext: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A Word file's text: its paragraphs, one per line, with table cells
/// separated by tabs.
fn docx_text(file: &Path) -> Result<String> {
    let mut zip = zip::ZipArchive::new(fs::File::open(file)?)?;
    let mut xml = String::new();
    zip.by_name("word/document.xml")
        .context("not a Word document")?
        .read_to_string(&mut xml)?;
    paragraphs(&xml)
}

fn paragraphs(xml: &str) -> Result<String> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    let (mut out, mut in_text) = (String::new(), false);
    loop {
        match reader.read_event()? {
            Event::Start(e) if e.local_name().as_ref() == b"t" => in_text = true,
            Event::End(e) => match e.local_name().as_ref() {
                b"t" => in_text = false,
                b"p" => out.push('\n'),
                b"tc" => out.push('\t'),
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                b"tab" => out.push('\t'),
                b"br" => out.push('\n'),
                _ => {}
            },
            Event::Text(t) if in_text => out.push_str(&t.decode()?),
            Event::GeneralRef(r) if in_text => {
                let name = r.decode()?;
                let c = match name.as_ref() {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    n => n
                        .strip_prefix("#x")
                        .map_or_else(
                            || n.strip_prefix('#').and_then(|d| d.parse().ok()),
                            |h| u32::from_str_radix(h, 16).ok(),
                        )
                        .and_then(char::from_u32),
                };
                out.extend(c);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{paragraphs, take, SPEC};
    use std::io::Write as _;

    const DOC: &str = r#"<w:document xmlns:w="w"><w:body>
<w:p><w:r><w:t>Orders &amp; lines&#x2019;</w:t></w:r></w:p>
<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Order</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t xml:space="preserve">a customer's</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
</w:body></w:document>"#;

    #[test]
    fn a_word_file_becomes_text() {
        let text = paragraphs(DOC).unwrap();
        assert_eq!(text, "Orders & lines\u{2019}\nOrder\n\ta customer's\n\t");

        let dir = std::env::temp_dir().join(format!("proton-spec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let docx = dir.join("Spec.DOCX");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&docx).unwrap());
        zip.start_file(
            "word/document.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(DOC.as_bytes()).unwrap();
        zip.finish().unwrap();
        let md = dir.join("notes.md");
        std::fs::write(&md, "# Notes").unwrap();

        let app = dir.join("app");
        let taken = take(&app, &[docx, md]).unwrap();
        assert_eq!(
            taken.files,
            [
                format!("{SPEC}/Spec.DOCX"),
                format!("{SPEC}/Spec.DOCX.txt"),
                format!("{SPEC}/notes.md"),
            ]
        );
        let txt = app.join(SPEC).join("Spec.DOCX.txt");
        let text = std::fs::read_to_string(&txt).unwrap();
        assert!(text.starts_with("Orders & lines"), "{text}");

        // Another in its place, of which no text can be had, leaves none.
        std::fs::write(dir.join("Spec.DOCX"), "not a zip").unwrap();
        let taken = take(&app, &[dir.join("Spec.DOCX")]).unwrap();
        assert_eq!(taken.files, [format!("{SPEC}/Spec.DOCX")]);
        assert_eq!(taken.notes.len(), 1);
        assert!(!txt.exists());
        assert!(take(&app, &[dir.join("x.exe")]).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
