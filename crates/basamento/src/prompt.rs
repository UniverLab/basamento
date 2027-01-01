//! Asks the person on the terminal. The engine never shows a question: the binary passes
//! [`ask`] to it wherever a confirmation is needed.

use std::io::{self, BufRead, IsTerminal};

use basamento_core::prompt::{Answer, Prompt};

use crate::output;

/// Shows `prompt` on the terminal and reads the answer. Without a terminal nothing is shown
/// and the answer is [`Answer::NoTerminal`]; a yes is `y` or `yes` in any case.
pub fn ask(prompt: &Prompt) -> Answer {
    if !io::stdin().is_terminal() {
        return Answer::NoTerminal;
    }
    if output::out(format_prompt(&prompt.text)).is_err() {
        return Answer::No;
    }
    let mut answer = String::new();
    if io::stdin().lock().read_line(&mut answer).is_err() {
        return Answer::No;
    }
    match answer.trim().to_ascii_lowercase().as_str() {
        "y" | "yes" => Answer::Yes,
        _ => Answer::No,
    }
}

/// Wraps `text` inside the wizard output context while preserving a trailing space so the
/// user's reply stays after `[y/N] `. Outside the wizard `text` is unchanged.
fn format_prompt(text: &str) -> String {
    if !output::wizard_wrap() {
        return text.to_owned();
    }
    let trailing = if text.ends_with(' ') { " " } else { "" };
    format!("{}{trailing}", output::wrap_for_wizard(text.trim_end()))
}

#[cfg(test)]
mod tests {
    use super::format_prompt;
    use crate::output;

    #[test]
    fn format_prompt_wraps_inside_wizard_and_keeps_trailing_space() {
        let long = format!(
            "Send 42 passages (~10,000 tokens) to https://api.example.invalid/very/long/endpoint/path/{}? [y/N] ",
            "segment/".repeat(8)
        );
        assert_eq!(format_prompt(&long), long);
        output::with_wizard_wrap(|| {
            let wrapped = format_prompt(&long);
            assert!(wrapped.ends_with("[y/N] "), "{wrapped:?}");
            assert!(wrapped.lines().count() > 1, "{wrapped}");
            let width = output::terminal_width();
            for line in wrapped.lines() {
                assert!(
                    line.chars().count() <= width || line.starts_with("https://"),
                    "prompt line exceeds {width}: {line}"
                );
            }
        });
    }
}
