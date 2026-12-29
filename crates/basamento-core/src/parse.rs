//! `parse`: the first [`Parser`]. Markdown and plain text are read as UTF-8; PDFs are read
//! page by page in a child process. A file that cannot be read gives the reason it is skipped.

use std::path::Path;

use crate::commands::{Commands, PdfReader};
use crate::contract::{Content, Parser};
use crate::filter::Value;
use crate::frontmatter;
use crate::frontmatter::Field;
use crate::pdf::child::PdfRunner;
use crate::pdf::clean::clean;
use crate::pdf::PdfText;
use crate::scan::{self, Kind};

/// Version of the Markdown and text output. Raise it whenever what [`Documents`] returns for
/// such a file changes, so the parsed text cached under the old version is not used. Version 3
/// replaces U+0000 with a space.
pub const PARSE_VERSION_TEXT: u32 = 3;

/// Version of the PDF output; raised the same way as [`PARSE_VERSION_TEXT`]. Version 5 replaces
/// U+0000 with a space. Version 4 drops the drawing instructions before the text is read.
/// Version 3 reads spaces from glyph positions. Version 2 adds OCR of the pages with no text.
pub const PARSE_VERSION_PDF: u32 = 5;

/// Why a PDF with no text layer is not indexed.
const SCANNED: &str = "scanned: no text layer";

/// Parses the files of a folder. A PDF is read from disk through `runner`, under `root`,
/// because the child process reads the file by its path. A file whose extension has a
/// command in `[parse.commands]` is read by that command instead.
#[derive(Debug, Clone)]
pub struct Documents<'a> {
    root: &'a Path,
    runner: &'a PdfRunner,
    commands: Commands,
}

impl<'a> Documents<'a> {
    #[must_use]
    /// Creates the parser for a folder.
    pub fn new(root: &'a Path, runner: &'a PdfRunner) -> Self {
        Self::with_commands(root, runner, Commands::default())
    }

    /// Like [`Documents::new`], with the commands of the collection.
    #[must_use]
    pub fn with_commands(root: &'a Path, runner: &'a PdfRunner, commands: Commands) -> Self {
        Self {
            root,
            runner,
            commands,
        }
    }
}

impl Parser for Documents<'_> {
    fn version(&self, rel: &str) -> u32 {
        match scan::kind_of(Path::new(rel)) {
            Some(Kind::Pdf) => PARSE_VERSION_PDF,
            _ => PARSE_VERSION_TEXT,
        }
    }

    fn state(&self) -> String {
        self.commands.state_text()
    }

    fn settings(&self, rel: &str) -> String {
        let is_pdf = matches!(scan::kind_of(Path::new(rel)), Some(Kind::Pdf));
        self.commands.settings_for(rel, is_pdf)
    }

    fn parse(&self, rel: &str, bytes: &[u8]) -> Result<Content, String> {
        let path = self.root.join(rel);
        if self.commands.argv_for(rel).is_some() {
            return self.command_content(rel, &path);
        }
        match scan::kind_of(Path::new(rel)) {
            Some(Kind::Pdf) => pdf_content(&path, self.runner, &self.commands),
            Some(Kind::Markdown) => text_of(bytes).map(|text| markdown_content(&text)),
            _ => text_of(bytes).map(plain),
        }
    }
}

impl Documents<'_> {
    /// The text a configured command gives for `rel`.
    fn command_content(&self, rel: &str, path: &Path) -> Result<Content, String> {
        self.commands.check_allowed()?;
        let argv = self.commands.argv_for(rel).unwrap_or_default();
        self.commands
            .run(argv, path, None)
            .map(without_nul)
            .map(plain)
    }
}

/// Every U+0000 in parsed text becomes one space, so no passage, heading path, title or field
/// ever holds one. Only U+0000 is changed.
fn without_nul(text: String) -> String {
    text.replace('\0', " ")
}

/// A front-matter field with no U+0000 in its name or text values.
fn without_nul_field(mut field: Field) -> Field {
    field.name = without_nul(field.name);
    field.values = field
        .values
        .into_iter()
        .map(|value| match value {
            Value::Text(text) => Value::Text(without_nul(text)),
            other => other,
        })
        .collect();
    field
}

/// Plain text, with no fields and no Markdown rules.
fn plain(text: String) -> Content {
    Content::Text {
        markdown: false,
        text,
        fields: Vec::new(),
        fields_ok: true,
    }
}

/// A Markdown file: its YAML block is read into fields and taken out of the text.
fn markdown_content(text: &str) -> Content {
    let text = without_nul(text.to_owned());
    let (fields, text) = frontmatter::split(&text);
    let (fields, fields_ok) = match fields {
        Ok(fields) => (fields.into_iter().map(without_nul_field).collect(), true),
        Err(_) => (Vec::new(), false),
    };
    Content::Text {
        markdown: true,
        text,
        fields,
        fields_ok,
    }
}

/// The paragraphs of a PDF, read by the reader `[parse] pdf` chooses; or the reason it is
/// skipped. A built-in reader runs in a child process.
fn pdf_content(path: &Path, runner: &PdfRunner, commands: &Commands) -> Result<Content, String> {
    let text = match &commands.pdf {
        PdfReader::Default => runner.extract(path)?,
        PdfReader::Lopdf => runner.extract_lopdf(path)?,
        PdfReader::Custom(_, argv) => return custom_content(path, argv, commands),
    };
    match text {
        PdfText::Pages(pages) => {
            pages_content(path, pages.into_iter().map(without_nul).collect(), commands)
        }
        PdfText::Scanned => Err(SCANNED.to_owned()),
        PdfText::Encrypted => Err("encrypted".to_owned()),
    }
}

/// The text of a PDF that a custom reader command gave. Its output is the whole text; a form
/// feed separates the pages. One trailing form feed is ignored, and an empty page keeps its
/// number, so a page with no text still goes to OCR.
fn custom_content(path: &Path, argv: &[String], commands: &Commands) -> Result<Content, String> {
    commands.check_allowed()?;
    let output = without_nul(commands.run_raw(argv, path, None)?);
    if !output.contains('\u{c}') {
        let text = output.trim();
        if text.is_empty() {
            return pages_content(path, vec![String::new()], commands);
        }
        return Ok(plain(text.to_owned()));
    }
    let body = output.strip_suffix('\u{c}').unwrap_or(&output);
    let pages: Vec<String> = body.split('\u{c}').map(str::to_owned).collect();
    pages_content(path, pages, commands)
}

/// The text of the pages of a PDF. Pages with no text go to the OCR command when one is
/// configured: a command with `{page}` runs once per blank page; one without runs once for a
/// file whose pages are all blank. Otherwise the pages are indexed as they are.
fn pages_content(path: &Path, pages: Vec<String>, commands: &Commands) -> Result<Content, String> {
    let pages: Vec<String> = pages.into_iter().map(without_nul).collect();
    let blank: Vec<usize> = pages
        .iter()
        .enumerate()
        .filter(|(_, text)| text.trim().is_empty())
        .map(|(index, _)| index)
        .collect();
    let per_page = commands.ocr.iter().any(|arg| arg.contains("{page}"));
    let whole_file = blank.len() == pages.len();
    if blank.is_empty() || commands.ocr.is_empty() || (!per_page && !whole_file) {
        return paragraphs(&pages);
    }
    commands.check_allowed()?;
    if !per_page {
        return commands
            .run(&commands.ocr, path, None)
            .map(without_nul)
            .map(plain);
    }
    let mut pages = pages;
    for index in blank {
        let text = without_nul(commands.ocr_page(path, index + 1)?);
        if let Some(slot) = pages.get_mut(index) {
            *slot = text;
        }
    }
    paragraphs(&pages)
}

/// The paragraphs of the pages, or the reason a PDF with no text is skipped.
fn paragraphs(pages: &[String]) -> Result<Content, String> {
    let paragraphs = clean(pages);
    if paragraphs.is_empty() {
        Err(SCANNED.to_owned())
    } else {
        Ok(Content::Pages(paragraphs))
    }
}

/// The text of a file, or the reason it cannot be indexed.
fn text_of(bytes: &[u8]) -> Result<String, String> {
    let text = String::from_utf8(bytes.to_vec()).map_err(|_| "not UTF-8".to_owned())?;
    if text.trim().is_empty() {
        return Err("empty".to_owned());
    }
    Ok(without_nul(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{Cut, Strategy};
    use crate::plan::Limits;

    fn markdown_cut() -> Cut<'static> {
        static CHARS: crate::chunk::Chars = crate::chunk::Chars;
        Cut {
            limits: Limits {
                max_chars: 1600,
                overlap_chars: 200,
            },
            strategy: Strategy::Markdown,
            threshold: crate::config::SEMANTIC_THRESHOLD,
            measure: &CHARS,
            sentence_vectors: None,
            parent_max: None,
            context: false,
            model: None,
        }
    }

    #[test]
    fn empty_and_non_utf8_files_are_skipped_with_a_reason() {
        assert_eq!(text_of(b"  \n"), Err("empty".to_owned()));
        assert_eq!(text_of(&[0xff, 0xfe]), Err("not UTF-8".to_owned()));
        assert_eq!(text_of(b"hello"), Ok("hello".to_owned()));
    }

    #[test]
    fn nul_in_markdown_never_reaches_text_headings_or_fields() {
        let runner = crate::pipeline::pdf_runner().expect("runner");
        let parser = Documents::new(Path::new("."), &runner);
        let bytes =
            b"---\ntitle: \"The \\0 Doc\"\nk: \"x\\0y\"\n---\n# Head\x00ing\n\nBody a\x00b.\n";
        let content = parser.parse("notes/nul.md", bytes).expect("parsed");
        let Content::Text {
            text,
            fields,
            fields_ok,
            ..
        } = content
        else {
            panic!("markdown parses to text");
        };
        assert!(fields_ok);
        assert!(!text.contains('\0'), "{text:?}");
        for field in &fields {
            assert!(!field.name.contains('\0'), "{field:?}");
            for value in &field.values {
                if let Value::Text(found) = value {
                    assert!(!found.contains('\0'), "{found:?}");
                }
            }
        }
        let nul_field = fields.iter().find(|field| field.name == "k").expect("k");
        let texts: Vec<&str> = nul_field
            .values
            .iter()
            .filter_map(|value| match value {
                Value::Text(found) => Some(found.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["x y"]);
        let passages = crate::chunk::chunk_markdown(&text, &markdown_cut()).expect("chunks");
        assert!(!passages.is_empty());
        for passage in &passages {
            assert!(!passage.text.contains('\0'), "{passage:?}");
            assert!(!passage.heading_path.contains('\0'), "{passage:?}");
        }
        assert!(passages
            .iter()
            .any(|passage| passage.heading_path == "Head ing"));
    }

    #[test]
    fn nul_from_a_parse_command_never_reaches_the_text() {
        use std::collections::BTreeMap;
        let runner = crate::pipeline::pdf_runner().expect("runner");
        let commands = Commands {
            map: BTreeMap::from([(
                "nul".to_owned(),
                vec![
                    "sh".to_owned(),
                    "-c".to_owned(),
                    "printf 'a\\000b'".to_owned(),
                ],
            )]),
            ocr: Vec::new(),
            timeout: std::time::Duration::from_secs(crate::config::DEFAULT_TIMEOUT_SECONDS),
            pdf: PdfReader::Default,
            allowed: true,
        };
        let parser = Documents::with_commands(Path::new("."), &runner, commands);
        let content = parser.parse("notes/nul.nul", b"ignored").expect("parsed");
        let Content::Text { text, .. } = content else {
            panic!("a command parses to text");
        };
        assert_eq!(text, "a b");
        let passages = crate::chunk::chunk_text(&text, &markdown_cut()).expect("chunks");
        assert!(!passages.is_empty());
        for passage in &passages {
            assert!(!passage.text.contains('\0'), "{passage:?}");
            assert!(!passage.heading_path.contains('\0'), "{passage:?}");
        }
    }
}
