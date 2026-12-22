//! The checkboxes of a Markdown file: list items that start with `[ ]` or
//! `[x]`, outside fenced code blocks.

use serde::Serialize;

#[derive(Serialize)]
pub struct Task {
    /// 1-based; a line ends at `\n`.
    pub line: usize,
    pub checked: bool,
    pub text: String,
    /// Indent in steps of four columns.
    pub depth: usize,
    /// Byte offset in the file of the character between the brackets.
    #[serde(skip)]
    pub mark: usize,
}

pub fn parse(content: &str) -> Vec<Task> {
    let mut tasks = Vec::new();
    let mut open_fence = None;
    let mut offset = 0;
    for (index, raw) in content.split_inclusive('\n').enumerate() {
        let line = raw.strip_suffix('\n').unwrap_or(raw);
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some((mark, run, bare)) = fence(line) {
            open_fence = match open_fence {
                None => Some((mark, run)),
                // Only a bare run of the same character, at least as long, closes it.
                Some((opened, length)) if bare && mark == opened && run >= length => None,
                still_open => still_open,
            };
        } else if open_fence.is_none() {
            tasks.extend(task(line, index + 1, offset));
        }
        offset += raw.len();
    }
    tasks
}

/// The run of three or more backticks or tildes that opens or closes a
/// fence: its character, its length and whether nothing follows it.
fn fence(line: &str) -> Option<(char, usize, bool)> {
    let body = line.trim_start();
    let mark = body.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let rest = body.trim_start_matches(mark);
    let run = body.len() - rest.len();
    // More backticks on the line make it inline code.
    let inline = mark == '`' && rest.contains('`');
    (run >= 3 && !inline).then_some((mark, run, rest.trim().is_empty()))
}

/// A list item whose text starts with `[ ]`, `[x]` or `[X]`. `offset` is
/// where the line starts in the file.
fn task(line: &str, number: usize, offset: usize) -> Option<Task> {
    let item = line.trim_start_matches([' ', '\t']);
    let indent = &line[..line.len() - item.len()];
    let after_marker = after_list_marker(item)?;
    let bracket = after_marker.trim_start();
    if bracket.len() == after_marker.len() {
        return None;
    }
    let mark = bracket.strip_prefix('[')?;
    let checked = match mark.bytes().next()? {
        b' ' => false,
        b'x' | b'X' => true,
        _ => return None,
    };
    let text = mark[1..].strip_prefix(']')?;
    // A tab reaches the next multiple of four columns.
    let tab_or_space = |column, byte| column + if byte == b'\t' { 4 - column % 4 } else { 1 };
    Some(Task {
        line: number,
        checked,
        text: text.trim().to_owned(),
        depth: indent.bytes().fold(0, tab_or_space) / 4,
        mark: offset + line.len() - mark.len(),
    })
}

/// What follows a bullet (`-`, `*`, `+`) or a number with `.` or `)`.
fn after_list_marker(item: &str) -> Option<&str> {
    let unnumbered = item.trim_start_matches(|c: char| c.is_ascii_digit());
    if unnumbered.len() < item.len() {
        unnumbered.strip_prefix(['.', ')'])
    } else {
        item.strip_prefix(['-', '*', '+'])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One line per task: line number, box, depth and text.
    fn summary(content: &str) -> String {
        let line = |t: Task| {
            let mark = if t.checked { 'x' } else { ' ' };
            format!("{} [{mark}] {} {}\n", t.line, t.depth, t.text)
        };
        parse(content).into_iter().map(line).collect()
    }

    #[test]
    fn markers_indent_and_text() {
        let content = "- [ ] a\n* [x] b \n+ [X]\tc\n12. [ ] d\n3) [ ]e\n\t  - [ ] f\n        - [x] g\n\
                       -[ ] no space\n- [] empty\n1 [ ] no dot\n. [ ] no number\n- [y] other mark\n\
                       -\u{3000}[ ] wide space\n  \t- [ ]\n";
        let expected = "1 [ ] 0 a\n2 [x] 0 b\n3 [x] 0 c\n4 [ ] 0 d\n5 [ ] 0 e\n6 [ ] 1 f\n7 [x] 2 g\n\
                        13 [ ] 0 wide space\n14 [ ] 1 \n";
        assert_eq!(summary(content), expected);
    }

    #[test]
    fn fences_hide_examples() {
        let content = "```md\n- [ ] hidden\n~~~\n- [ ] still hidden\n````\n- [ ] shown\n  ~~~~\n\
                       - [ ] hidden\n~~~\n- [ ] hidden too\n~~~~~\n- [ ] shown again\n";
        let lines: Vec<usize> = parse(content).iter().map(|t| t.line).collect();
        assert_eq!(lines, [6, 12]);
        // Text after the run: it closes no fence, and opens one unless the
        // backticks close on the same line.
        let closing = "```sh\n``` no\n- [ ] hidden\n``` \n- [ ] shown\n";
        assert_eq!(parse(closing)[0].line, 5);
        assert_eq!(parse("```run``` it\n- [ ] a\n").len(), 1);
        assert!(parse("~~~ a`b\n- [ ] a\n").is_empty());
        // An unclosed fence hides the rest; two backticks are no fence.
        assert!(parse("```\n- [ ] a\n").is_empty());
        assert_eq!(parse("``\n- [ ] a\n").len(), 1);
    }

    #[test]
    fn lines_end_at_newlines_only() {
        // CRLF is one ending and stays out of the text; a form feed, a lone
        // CR and U+2028 end nothing.
        let content = "x\r\n- [ ] two\r\n\u{c}- [ ] no task\n- [x] four\u{2028}- [ ] a\r- [ ] b";
        let expected = "2 [ ] 0 two\n4 [x] 0 four\u{2028}- [ ] a\r- [ ] b\n";
        assert_eq!(summary(content), expected);
        // Each task knows where its box is in the file.
        let tasks = parse(content).into_iter();
        let boxes: Vec<&str> = tasks.map(|t| &content[t.mark - 1..t.mark + 2]).collect();
        assert_eq!(boxes, ["[ ]", "[x]"]);
    }
}
