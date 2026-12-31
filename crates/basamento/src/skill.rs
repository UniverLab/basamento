//! The agent skill that `basamento skill` prints: how to search, how to set a collection up and
//! measure it, and how to cite. Its text and reference files live in `skill/`, embedded here.

use std::process::ExitCode;

use basamento::output::{out, out_line};
use basamento_core::Result;

/// The skill text: `skill/SKILL.md`, read as Markdown with its frontmatter.
pub const SKILL: &str = include_str!("skill/SKILL.md");

/// The reference files, by name, in the order `--list` prints them.
pub const REFERENCES: [(&str, &str); 3] = [
    ("setup.md", include_str!("skill/references/setup.md")),
    ("settings.md", include_str!("skill/references/settings.md")),
    ("evaluate.md", include_str!("skill/references/evaluate.md")),
];

/// Writes the skill to standard output. `references` also prints every reference file after it;
/// `list` prints only their names, one per line.
pub fn print(references: bool, list: bool) -> Result<ExitCode> {
    if list {
        return list_names();
    }
    out(with_version(SKILL))?;
    if references {
        for (name, text) in REFERENCES {
            out(format!("\n=== references/{name} ===\n\n{text}"))?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Writes the names of the reference files.
fn list_names() -> Result<ExitCode> {
    for (name, _) in REFERENCES {
        out_line(name)?;
    }
    Ok(ExitCode::SUCCESS)
}

/// The skill with one line naming the binary version, placed after the closing frontmatter fence.
fn with_version(skill: &str) -> String {
    let line = format!("Basamento {}", env!("CARGO_PKG_VERSION"));
    match skill.find("\n---\n") {
        Some(end) => {
            let (head, tail) = skill.split_at(end + "\n---\n".len());
            format!("{head}\n{line}\n{tail}")
        }
        None => format!("{line}\n\n{skill}"),
    }
}
