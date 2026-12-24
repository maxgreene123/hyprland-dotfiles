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
    // Its character, its length, and the columns that keep a line in the list
    // item whose marker it started behind.
    let mut open_fence: Option<(char, usize, usize)> = None;
    let mut offset = 0;
    for (index, raw) in content.split_inclusive('\n').enumerate() {
        let line = raw.strip_suffix('\n').unwrap_or(raw);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let body = line.trim_start_matches([' ', '\t']);
        let indent = columns(&line[..line.len() - body.len()]);
        // It ends with that list item, closed or not.
        open_fence = open_fence.filter(|(.., item)| body.is_empty() || indent >= *item);
        if let Some((opened, length, _)) = open_fence {
            // Only a bare run of the same character, at least as long, closes it.
            if fence(line).is_some_and(|(mark, run, bare)| bare && mark == opened && run >= length)
            {
                open_fence = None;
            }
        } else if let Some((mark, run, _)) = fence(after_list_markers(line)) {
            let before = &line[..line.len() - after_list_markers(line).len()];
            let marked = !before.trim().is_empty();
            let item = if marked { columns(before) } else { 0 };
            open_fence = Some((mark, run, item));
        } else {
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

/// The columns `text` takes at the start of a line: a tab reaches the next
/// multiple of four.
fn columns(text: &str) -> usize {
    let after = |column, byte| column + if byte == b'\t' { 4 - column % 4 } else { 1 };
    text.bytes().fold(0, after)
}

/// A list item whose text starts with `[ ]`, `[x]` or `[X]` and a space, as
/// in Obsidian: `[x](a.md)` is a link. `offset` is where the line starts in
/// the file.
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
    if !text.is_empty() && !text.starts_with(char::is_whitespace) {
        return None;
    }
    Some(Task {
        line: number,
        checked,
        text: text.trim().to_owned(),
        depth: columns(indent) / 4,
        mark: offset + line.len() - mark.len(),
    })
}

/// What follows the list markers a line starts with; the line without its
/// indent when there are none.
fn after_list_markers(line: &str) -> &str {
    let mut body = line.trim_start();
    while let Some(text) = after_list_marker(body).filter(|text| text.starts_with([' ', '\t'])) {
        body = text.trim_start();
    }
    body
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
        let content = "- [ ] a\n* [x] b \n+ [X]\tc\n12. [ ] d\n3) [ ] e\n\t  - [ ] f\n        - [x] g\n\
                       -[ ] no space\n- [] empty\n1 [ ] no dot\n. [ ] no number\n- [y] other mark\n\
                       -\u{3000}[ ] wide space\n  \t- [ ]\n- [x](a.md) link\n- [ ][ref]\n";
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

    /// Such a fence ends with its list item, closed or not.
    #[test]
    fn a_fence_can_start_on_a_list_marker_line() {
        let content = "- ```sh\n  - [ ] hidden\n  ```\n- [ ] shown\n1. ~~~\n\n   - [ ] hidden\n\
                       - [ ] shown\n- - ``` never closed\n\t- [ ] hidden\n  - [ ] shown\n";
        let lines: Vec<usize> = parse(content).iter().map(|t| t.line).collect();
        assert_eq!(lines, [4, 8, 11]);
        // Inside a fence, a run after a marker is code.
        assert!(parse("```\n- ```\n- [ ] hidden\n").is_empty());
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
