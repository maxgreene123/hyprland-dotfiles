//! The command line `ObsidianTodos.qml` sends.

use std::path::PathBuf;
use std::str::FromStr;

pub const USAGE: &str = "usage: obsidian-todos --file PATH <status|add|toggle|undo|open> \
                         [--text=T] [--line N] [--expect-text=T] [--checked true|false]";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Status,
    Add,
    Toggle,
    Undo,
    Open,
}

#[derive(Debug)]
pub struct Args {
    pub file: PathBuf,
    pub action: Action,
    /// The task to add.
    pub text: Option<String>,
    /// The task to toggle, as `status` last reported it.
    pub line: Option<usize>,
    pub expect_text: Option<String>,
    pub checked: bool,
}

/// Options go in any order around the action, as `--name value` or
/// `--name=value`. A value is taken as it is, so a task may start with `-`.
pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut args = args.into_iter();
    let (mut file, mut action, mut text, mut line, mut expect_text) =
        (None, None, None, None, None);
    let mut checked = false;
    while let Some(arg) = args.next() {
        let Some(option) = arg.strip_prefix("--") else {
            if action.replace(parse_action(&arg)?).is_some() {
                return Err("more than one action".into());
            }
            continue;
        };
        let (name, inline) = match option.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (option, None),
        };
        let mut value = || {
            let value = inline.clone().or_else(|| args.next());
            value.ok_or(format!("--{name} needs a value"))
        };
        match name {
            "file" => file = Some(PathBuf::from(value()?)),
            "text" => text = Some(value()?),
            "expect-text" => expect_text = Some(value()?),
            "line" => line = Some(typed(name, &value()?)?),
            "checked" => checked = typed(name, &value()?)?,
            _ => return Err(format!("unknown option --{name}")),
        }
    }
    Ok(Args {
        file: file.ok_or("--file is required")?,
        action: action.ok_or("an action is required")?,
        text,
        line,
        expect_text,
        checked,
    })
}

fn parse_action(word: &str) -> Result<Action, String> {
    Ok(match word {
        "status" => Action::Status,
        "add" => Action::Add,
        "toggle" => Action::Toggle,
        "undo" => Action::Undo,
        "open" => Action::Open,
        _ => return Err(format!("unknown action {word:?}")),
    })
}

fn typed<T: FromStr>(name: &str, value: &str) -> Result<T, String> {
    let invalid = |_| format!("--{name} cannot be {value:?}");
    value.parse().map_err(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(line: &str) -> Result<Args, String> {
        parse(line.split(' ').map(str::to_owned))
    }

    #[test]
    fn options_in_any_order_and_either_form() {
        let line = "--checked=true --text -x toggle --line 12 --file=/v/a=b.md --expect-text=-y";
        let args = parsed(line).unwrap();
        assert_eq!(args.file, PathBuf::from("/v/a=b.md"));
        assert_eq!(args.action, Action::Toggle);
        assert_eq!(args.text.as_deref(), Some("-x"));
        assert_eq!(args.expect_text.as_deref(), Some("-y"));
        assert_eq!((args.line, args.checked), (Some(12), true));
        // Nothing optional is set unless given.
        let status = parsed("--file /v/TODO.md status").unwrap();
        assert_eq!(status.action, Action::Status);
        assert!(status.text.is_none() && status.line.is_none() && !status.checked);
    }

    #[test]
    fn missing_and_invalid_arguments() {
        for (line, problem) in [
            ("status", "--file is required"),
            ("--file x", "an action is required"),
            ("--file x remove", "unknown action \"remove\""),
            ("--file x add -x", "unknown action \"-x\""),
            ("--file x add undo", "more than one action"),
            ("--file x add --tex=a", "unknown option --tex"),
            ("--file x add --text", "--text needs a value"),
            ("--file x toggle --line abc", "--line cannot be \"abc\""),
            ("--file x toggle --line -1", "--line cannot be \"-1\""),
            ("--file x toggle --line=", "--line cannot be \"\""),
            ("--file x add --checked=yes", "--checked cannot be \"yes\""),
        ] {
            assert_eq!(parsed(line).unwrap_err(), problem, "{line}");
        }
    }
}
