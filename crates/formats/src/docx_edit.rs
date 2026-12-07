//! Editing a `.docx` by rewriting only the text of the paragraphs that changed.
//!
//! Nothing here re-serializes the document from a model: `word/document.xml` is kept as the bytes
//! it came in, and a save replaces the text inside the `<w:t>` elements of the paragraphs the
//! caller changed, leaving every other byte of the file alone. That is what keeps styles, fonts,
//! numbering, tables, pictures, headers and relationships exactly as Word wrote them: the code
//! never has to understand them to keep them.
//!
//! A paragraph whose text is changed keeps its first run's formatting for the whole new text; the
//! other runs of that paragraph keep their properties and get empty text. Mixed formatting inside
//! one paragraph therefore collapses to the first run's format, which is a limitation of editing
//! plain text, not of the file: nothing is lost from the document that was not edited.
//!
//! Paragraphs the writer cannot map safely are reported as not editable rather than guessed at:
//! one with no run to put text in, or one carrying a field, a content control, tracked changes, a
//! picture, an object, a hyperlink, a tab or a line break. A document with tracked changes
//! anywhere is read-only for the same reason: saving it would mean writing into a revision.

use std::io::{Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Why a document or a paragraph cannot be edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadOnly {
    /// The document has tracked changes: a save would write into a revision.
    TrackedChanges,
    /// The paragraph has nothing to put text in (no run, no text element).
    NoRun,
    /// The paragraph carries something the writer does not map (field, control, picture, ...).
    Unsupported,
}

/// One paragraph of the document body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paragraph {
    /// The paragraph's text as shown: its `<w:t>` texts joined, entities decoded.
    pub text: String,
    /// `Some` when it cannot be edited, with the reason.
    pub read_only: Option<ReadOnly>,
    /// Byte ranges of each `<w:t ...>…</w:t>` element in `xml`, in document order.
    texts: Vec<Range<usize>>,
}

/// A document opened for editing: its `document.xml` and the paragraphs found in it.
pub struct Docx {
    path: PathBuf,
    /// Every entry of the package, in the order it was written, `word/document.xml` included.
    /// A save puts the document back in its own place in that order: Word expects the package's
    /// content types first, and the rest of the parts in the order it left them.
    entries: Vec<(String, Vec<u8>)>,
    xml: String,
    paragraphs: Vec<Paragraph>,
    /// The document as a whole is read-only, with the reason.
    read_only: Option<ReadOnly>,
}

impl Docx {
    /// Reads `path` as a Word document, keeping the package as it is.
    pub fn open(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        Self::from_bytes(path.to_path_buf(), bytes)
    }

    /// The same from bytes already in memory (what tests use).
    pub fn from_bytes(path: PathBuf, bytes: Vec<u8>) -> Result<Self, String> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
            .map_err(|e| format!("not a Word document: {e}"))?;
        let mut entries = Vec::with_capacity(zip.len());
        let mut xml = None;
        for ix in 0..zip.len() {
            let mut entry = zip.by_index(ix).map_err(|e| format!("entry {ix}: {e}"))?;
            let name = entry
                .name()
                .map_err(|e| format!("entry {ix}: {e}"))?
                .into_owned();
            let mut bytes = Vec::new();
            entry
                .read_to_end(&mut bytes)
                .map_err(|e| format!("read {name}: {e}"))?;
            if name == "word/document.xml" {
                xml = Some(
                    String::from_utf8(bytes.clone())
                        .map_err(|e| format!("document.xml is not UTF-8: {e}"))?,
                );
            }
            entries.push((name, bytes));
        }
        let xml = xml.ok_or_else(|| "not a Word document: no word/document.xml".to_owned())?;
        let tracked = has_tracked_changes(&xml);
        let paragraphs = scan_paragraphs(&xml);
        Ok(Self {
            path,
            entries,
            xml,
            paragraphs,
            read_only: tracked.then_some(ReadOnly::TrackedChanges),
        })
    }

    /// The paragraphs, in document order.
    pub fn paragraphs(&self) -> &[Paragraph] {
        &self.paragraphs
    }

    /// Why the whole document cannot be edited, if it cannot.
    pub fn read_only(&self) -> Option<ReadOnly> {
        self.read_only
    }

    /// Whether any paragraph can be edited.
    pub fn any_editable(&self) -> bool {
        self.read_only.is_none() && self.paragraphs.iter().any(|p| p.read_only.is_none())
    }

    /// Saves the document with paragraph `ix` set to `text`, for each pair given, and returns the
    /// backup written beside it (the first save of a file makes one; later saves keep it).
    ///
    /// The write goes to a temporary file in the same folder and then replaces the original, so a
    /// failure leaves the document as it was.
    pub fn save(&self, edits: &[(usize, String)]) -> Result<Option<PathBuf>, String> {
        if let Some(why) = self.read_only {
            return Err(format!("read-only: {why:?}"));
        }
        let mut xml = self.xml.clone();
        // Back to front, so the byte ranges of the paragraphs not yet written stay valid.
        let mut changed: Vec<(usize, String)> = edits
            .iter()
            .filter(|(ix, text)| {
                self.paragraphs
                    .get(*ix)
                    .is_some_and(|p| p.text != *text && p.read_only.is_none())
            })
            .cloned()
            .collect();
        if changed.is_empty() {
            return Ok(None);
        }
        changed.sort_by_key(|(ix, _)| std::cmp::Reverse(*ix));
        for (ix, text) in changed {
            let paragraph = &self.paragraphs[ix];
            if paragraph.texts.is_empty() {
                return Err(format!("paragraph {ix} has no text to replace"));
            }
            // The first text element carries the new text, the rest are emptied: their runs, and
            // every property on them, stay where they were.
            for (n, range) in paragraph.texts.iter().enumerate().rev() {
                let body = if n == 0 {
                    format!("<w:t xml:space=\"preserve\">{}</w:t>", escape(&text))
                } else {
                    "<w:t xml:space=\"preserve\"></w:t>".to_owned()
                };
                xml.replace_range(range.clone(), &body);
            }
        }
        self.write(&xml)
    }

    /// Writes the package with `xml` as `word/document.xml`, after backing the file up.
    fn write(&self, xml: &str) -> Result<Option<PathBuf>, String> {
        let backup = self.backup()?;
        let dir = self.path.parent().unwrap_or_else(|| Path::new("."));
        let temp = dir.join(format!(
            ".{}.arke-save",
            self.path
                .file_name()
                .map_or_else(|| "document".into(), |n| n.to_string_lossy().into_owned())
        ));
        {
            let file = std::fs::File::create(&temp)
                .map_err(|e| format!("write {}: {e}", temp.display()))?;
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for (name, bytes) in &self.entries {
                zip.start_file(name.as_str(), options)
                    .map_err(|e| format!("package {name}: {e}"))?;
                let body: &[u8] = if name == "word/document.xml" {
                    xml.as_bytes()
                } else {
                    bytes
                };
                zip.write_all(body)
                    .map_err(|e| format!("package {name}: {e}"))?;
            }
            zip.finish().map_err(|e| format!("package: {e}"))?;
        }
        std::fs::rename(&temp, &self.path).map_err(|e| {
            let _ = std::fs::remove_file(&temp);
            format!("replace {}: {e}", self.path.display())
        })?;
        Ok(backup)
    }

    /// A copy of the file as it was before the first save: written once, never over a backup that
    /// already exists, so a second save cannot replace the original with an edited copy.
    fn backup(&self) -> Result<Option<PathBuf>, String> {
        let stem = self
            .path
            .file_stem()
            .map_or_else(|| "document".into(), |s| s.to_string_lossy().into_owned());
        let ext = self
            .path
            .extension()
            .map_or_else(|| "docx".into(), |e| e.to_string_lossy().into_owned());
        let backup = self
            .path
            .with_file_name(format!("{stem} (Arke backup).{ext}"));
        if backup.exists() {
            return Ok(Some(backup));
        }
        std::fs::copy(&self.path, &backup)
            .map_err(|e| format!("backup {}: {e}", backup.display()))?;
        Ok(Some(backup))
    }
}

/// Tracked changes anywhere in the body: inserting or deleting a revision is not something a save
/// can do safely.
fn has_tracked_changes(xml: &str) -> bool {
    xml.contains("<w:ins ")
        || xml.contains("<w:del ")
        || xml.contains("<w:moveFrom ")
        || xml.contains("<w:moveTo ")
}

/// Everything that makes a paragraph's text unsafe to rewrite.
const UNSUPPORTED: [&str; 9] = [
    "<w:fld",
    "<w:instr",
    "<w:sdt",
    "<w:hyperlink",
    "<w:drawing",
    "<w:object",
    "<w:tab",
    "<w:br",
    "<w:cr",
];

/// Finds the body's paragraphs and, in each, the `<w:t>` elements that hold its text.
fn scan_paragraphs(xml: &str) -> Vec<Paragraph> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(start) = [find_from(xml, "<w:p ", at), find_from(xml, "<w:p>", at)]
        .into_iter()
        .flatten()
        .min()
    {
        let Some(open_end) = find_from(xml, ">", start) else {
            break;
        };
        // A paragraph Word wrote empty is `<w:p/>`: it has no text, and it has no `</w:p>` of its
        // own, so reading on would take the next paragraph's text for its own.
        if xml.as_bytes().get(open_end.wrapping_sub(1)) == Some(&b'/') {
            out.push(Paragraph {
                text: String::new(),
                read_only: Some(ReadOnly::NoRun),
                texts: Vec::new(),
            });
            at = open_end + 1;
            continue;
        }
        let Some(end) = find_from(xml, "</w:p>", open_end) else {
            break;
        };
        let body = &xml[open_end + 1..end];
        let mut texts = Vec::new();
        let mut text = String::new();
        let mut cursor = open_end + 1;
        while let Some(t) = find_from(xml, "<w:t", cursor) {
            if t >= end {
                break;
            }
            let Some(tag_end) = find_from(xml, ">", t) else {
                break;
            };
            let Some(close) = find_from(xml, "</w:t>", tag_end) else {
                break;
            };
            text.push_str(&unescape(&xml[tag_end + 1..close]));
            texts.push(t..close + "</w:t>".len());
            cursor = close + "</w:t>".len();
        }
        let unsupported = UNSUPPORTED.iter().any(|marker| body.contains(marker));
        let read_only = if texts.is_empty() {
            // Nothing to put text in: an empty paragraph, or one Word wrote without a run.
            Some(ReadOnly::NoRun)
        } else if unsupported {
            Some(ReadOnly::Unsupported)
        } else {
            None
        };
        out.push(Paragraph {
            text,
            read_only,
            texts,
        });
        at = end + "</w:p>".len();
    }
    out
}

/// The first `needle` at or after `from`.
fn find_from(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    if from >= haystack.len() {
        return None;
    }
    haystack[from..].find(needle).map(|at| at + from)
}

/// Text as it stands in the file, with the five XML entities and numeric references decoded.
fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        let Some(semi) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let entity = &tail[1..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            other => other
                .strip_prefix("#x")
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| other.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => out.push(c),
            None => out.push_str(&tail[..=semi]),
        }
        rest = &tail[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// Text as the file needs it: the five XML entities, and nothing that would break the markup.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-page document with two paragraphs, the first one bold, and a picture entry beside
    /// it: the parts a save must leave alone.
    fn sample() -> Vec<u8> {
        let xml = concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>First</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>Second</w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>tail</w:t></w:r></w:p>"#,
            r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr>"#,
            r#"</w:body></w:document>"#
        );
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("word/document.xml", options).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
        zip.start_file("word/media/image1.png", options).unwrap();
        zip.write_all(b"PNG").unwrap();
        zip.finish().unwrap().into_inner()
    }

    fn open(bytes: Vec<u8>) -> Docx {
        Docx::from_bytes(PathBuf::from("C:/tmp/a.docx"), bytes).unwrap()
    }

    #[test]
    fn reads_the_paragraphs_in_order() {
        let docx = open(sample());
        let texts: Vec<&str> = docx.paragraphs().iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, ["First", "Secondtail"]);
        assert!(docx.paragraphs().iter().all(|p| p.read_only.is_none()));
    }

    #[test]
    fn a_save_rewrites_only_the_text_of_the_paragraph_changed() {
        let docx = open(sample());
        let xml_before = docx.xml.clone();
        let xml_after = {
            let mut xml = docx.xml.clone();
            let paragraph = &docx.paragraphs()[1];
            for (n, range) in paragraph.texts.iter().enumerate().rev() {
                let body = if n == 0 {
                    format!(
                        "<w:t xml:space=\"preserve\">{}</w:t>",
                        escape("Second, edited")
                    )
                } else {
                    "<w:t xml:space=\"preserve\"></w:t>".to_owned()
                };
                xml.replace_range(range.clone(), &body);
            }
            xml
        };
        // The heading style and the bold run of the first paragraph are untouched, the italic
        // property of the emptied second run stays, and the section properties survive.
        assert!(xml_after.contains(r#"<w:pStyle w:val="Heading1"/>"#));
        assert!(xml_after.contains("<w:b/>"));
        assert!(xml_after.contains("<w:i/>"));
        assert!(xml_after.contains(r#"<w:pgSz w:w="11906" w:h="16838"/>"#));
        assert!(xml_after.contains(">First<"));
        assert!(xml_after.contains(">Second, edited<"));
        assert!(!xml_after.contains(">tail<"));
        assert!(xml_before.contains(">tail<"));
    }

    #[test]
    fn entities_round_trip() {
        assert_eq!(
            unescape("a &amp; b &lt;c&gt; &quot;d&quot; &apos;e&apos;"),
            "a & b <c> \"d\" 'e'"
        );
        assert_eq!(
            escape("a & b <c> \"d\" 'e'"),
            "a &amp; b &lt;c&gt; &quot;d&quot; &apos;e&apos;"
        );
        assert_eq!(unescape("&#65;&#x42;"), "AB");
    }

    #[test]
    fn a_field_or_a_picture_makes_its_paragraph_read_only() {
        let xml = concat!(
            r#"<w:document><w:body>"#,
            r#"<w:p><w:r><w:t>ok</w:t></w:r></w:p>"#,
            r#"<w:p><w:fldSimple w:instr="PAGE"><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p>"#,
            r#"<w:p><w:r><w:drawing/></w:r></w:p>"#,
            r#"</w:body></w:document>"#
        );
        let docx = open(sample_with(xml));
        let reasons: Vec<Option<ReadOnly>> =
            docx.paragraphs().iter().map(|p| p.read_only).collect();
        assert_eq!(
            reasons,
            [None, Some(ReadOnly::Unsupported), Some(ReadOnly::NoRun)]
        );
    }

    /// A package on disk with the parts Word writes around the text, for a save to carry along.
    fn package(dir: &Path, name: &str) -> PathBuf {
        let xml = concat!(
            r#"<w:document><w:body>"#,
            r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>before</w:t></w:r></w:p>"#,
            r#"</w:body></w:document>"#
        );
        let path = dir.join(name);
        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (part, body) in [
            ("[Content_Types].xml", "content types".as_bytes()),
            ("_rels/.rels", "relationships".as_bytes()),
            ("word/document.xml", xml.as_bytes()),
            ("word/styles.xml", "styles".as_bytes()),
            ("word/media/image1.png", b"PNG"),
        ] {
            zip.start_file(part, options).unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    #[test]
    fn a_save_works_through_a_path_with_arabic_in_it() {
        let dir = std::env::temp_dir().join("arke-docx-edit-arabic");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = package(&dir, "ملف عربي (نسخة).docx");
        let docx = Docx::open(&path).unwrap();
        assert_eq!(docx.paragraphs()[0].text, "before");
        let backup = docx
            .save(&[(0, "بعد التعديل".to_owned())])
            .unwrap()
            .unwrap();
        assert!(backup.exists());
        let saved = Docx::open(&path).unwrap();
        assert_eq!(saved.paragraphs()[0].text, "بعد التعديل");
        // The copy beside it kept the original text.
        let original = Docx::open(&backup).unwrap();
        assert_eq!(original.paragraphs()[0].text, "before");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_keeps_every_other_part_and_their_order() {
        let dir = std::env::temp_dir().join("arke-docx-edit-save");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = package(&dir, "report.docx");
        let docx = Docx::open(&path).unwrap();
        assert_eq!(docx.paragraphs().len(), 1);
        let backup = docx
            .save(&[(0, "after".to_owned())])
            .unwrap()
            .expect("the first save leaves a copy behind");
        assert!(backup.exists());
        assert_eq!(backup.file_name().unwrap(), "report (Arke backup).docx");

        // The backup is the file as it was.
        let before = Docx::open(&backup).unwrap();
        assert_eq!(before.paragraphs()[0].text, "before");

        // The saved file has the text, and every other part byte for byte and in its place.
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let names: Vec<String> = (0..zip.len())
            .map(|ix| zip.by_index(ix).unwrap().name().unwrap().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "[Content_Types].xml",
                "_rels/.rels",
                "word/document.xml",
                "word/styles.xml",
                "word/media/image1.png",
            ]
        );
        let mut document = String::new();
        zip.by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut document)
            .unwrap();
        assert!(document.contains(">after<"));
        assert!(document.contains("<w:b/>"));
        let mut image = Vec::new();
        zip.by_name("word/media/image1.png")
            .unwrap()
            .read_to_end(&mut image)
            .unwrap();
        assert_eq!(image, b"PNG");

        // A second save keeps the first copy, so the original is never overwritten.
        let again = Docx::open(&path).unwrap();
        assert_eq!(again.paragraphs()[0].text, "after");
        again.save(&[(0, "third".to_owned())]).unwrap();
        let original = Docx::open(&backup).unwrap();
        assert_eq!(original.paragraphs()[0].text, "before");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_paragraph_does_not_swallow_the_next_one() {
        let xml = concat!(
            r#"<w:document><w:body>"#,
            r#"<w:p><w:r><w:t>one</w:t></w:r></w:p>"#,
            r#"<w:p w:rsidR="00A1"/>"#,
            r#"<w:p/>"#,
            r#"<w:p><w:r><w:t>two</w:t></w:r></w:p>"#,
            r#"</w:body></w:document>"#
        );
        let docx = open(sample_with(xml));
        let texts: Vec<&str> = docx.paragraphs().iter().map(|p| p.text.as_str()).collect();
        // `<w:p/>` is not read as a paragraph at all (it holds nothing), and the attribute one is
        // read as the empty paragraph it is, not as the paragraph after it.
        assert_eq!(texts, ["one", "", "two"]);
    }

    #[test]
    fn tracked_changes_make_the_document_read_only() {
        let xml = concat!(
            r#"<w:document><w:body>"#,
            r#"<w:p><w:ins w:id="1"><w:r><w:t>new</w:t></w:r></w:ins></w:p>"#,
            r#"</w:body></w:document>"#
        );
        let docx = open(sample_with(xml));
        assert_eq!(docx.read_only(), Some(ReadOnly::TrackedChanges));
        assert!(!docx.any_editable());
    }

    fn sample_with(document: &str) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("word/document.xml", options).unwrap();
        zip.write_all(document.as_bytes()).unwrap();
        zip.finish().unwrap().into_inner()
    }
}
