//! Finds the line and column of a byte offset in one source file.

/// The byte offsets where the lines after the first begin.
pub(crate) struct Lines(Vec<usize>);

impl Lines {
    pub fn new(text: &str) -> Self {
        let mut starts = vec![];
        let mut previous_cr = false;
        for (at, ch) in text.char_indices() {
            if matches!(ch, '\r' | '\u{2028}' | '\u{2029}') || ch == '\n' && !previous_cr {
                starts.push(at + ch.len_utf8());
            }
            previous_cr = ch == '\r';
        }
        Self(starts)
    }

    /// The line and column, counted from 1, of `offset` in the `text` that
    /// this index was made from. A column counts UTF-16 code units.
    pub fn position(&self, text: &str, offset: usize) -> (usize, usize) {
        let offset = text.floor_char_boundary(offset.min(text.len()));
        let line = self.0.partition_point(|&start| start <= offset);
        let start = line.checked_sub(1).map_or(0, |i| self.0[i]);
        let mut before = &text[start..offset];
        // `\r\n` is one line break, and the index holds the offset after its `\r`.
        if text[..start].ends_with('\r') {
            before = before.strip_prefix('\n').unwrap_or(before);
        }
        (line + 1, before.encode_utf16().count() + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::Lines;

    /// Reads all the text before the offset.
    fn scanned(text: &str, offset: usize) -> (usize, usize) {
        let before = &text[..text.floor_char_boundary(offset)];
        let before = before.replace("\r\n", "\n");
        let mut lines = before.split(['\r', '\n', '\u{2028}', '\u{2029}']);
        let last = lines.next_back().unwrap();
        (lines.count() + 1, last.encode_utf16().count() + 1)
    }

    #[test]
    fn agrees_with_reading_the_text_from_its_start() {
        for text in [
            "",
            "one line",
            "a\nbc\n\nd",
            "a\r\nb\r\n\r\nc\r",
            "\n\r\n\r\r\n\n",
            "é\u{2028}👍b\u{2029}\u{2029}👍👍\r\n👍",
        ] {
            let lines = Lines::new(text);
            for offset in 0..=text.len() {
                assert_eq!(
                    lines.position(text, offset),
                    scanned(text, offset),
                    "{text:?} at {offset}"
                );
            }
            let end = lines.position(text, text.len());
            assert_eq!(lines.position(text, text.len() + 9), end);
        }
    }

    #[test]
    fn counts_code_units_after_the_last_line_break() {
        let text = "a\r\n👍b";
        assert_eq!(Lines::new(text).position(text, text.len() - 1), (2, 3));
    }
}
