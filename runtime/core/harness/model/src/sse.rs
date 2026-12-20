//! Server-sent events: the form a model service streams a response in.

/// Reads the events of a stream as its bytes arrive. An event is the `data`
/// lines before a blank line, joined by a line feed. A line may end in a
/// line feed, a carriage return, or both.
#[derive(Default)]
pub(crate) struct Events {
    /// The bytes of the line in progress.
    line: Vec<u8>,
    /// The data of the event in progress.
    data: Option<String>,
    /// Whether the last byte read was a carriage return, so that a line
    /// feed after it ends no second line.
    after_return: bool,
    ready: std::collections::VecDeque<String>,
}

impl Events {
    fn end_line(&mut self) {
        let line = String::from_utf8_lossy(&std::mem::take(&mut self.line)).into_owned();
        if line.is_empty() {
            if let Some(data) = self.data.take() {
                self.ready.push_back(data);
            }
            return;
        }
        let Some(value) = line.strip_prefix("data:") else {
            // The event's name repeats the `type` of its data, and a line
            // that starts with a colon is a comment.
            return;
        };
        let value = value.strip_prefix(' ').unwrap_or(value);
        match &mut self.data {
            Some(data) => {
                data.push('\n');
                data.push_str(value);
            }
            None => self.data = Some(value.to_owned()),
        }
    }

    /// Adds bytes of the stream.
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            let after_return = std::mem::replace(&mut self.after_return, byte == b'\r');
            match byte {
                b'\n' if after_return => {}
                b'\n' | b'\r' => self.end_line(),
                _ => self.line.push(byte),
            }
        }
    }

    /// The data of the next complete event.
    pub(crate) fn next(&mut self) -> Option<String> {
        self.ready.pop_front()
    }

    /// Whether the stream stopped inside an event: after a line with no
    /// end, or after data with no blank line.
    pub(crate) fn incomplete(&self) -> bool {
        self.data.is_some() || self.line.iter().any(|byte| !byte.is_ascii_whitespace())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(chunks: &[&str]) -> (Vec<String>, bool) {
        let mut events = Events::default();
        let mut read = Vec::new();
        for chunk in chunks {
            events.push(chunk.as_bytes());
            while let Some(event) = events.next() {
                read.push(event);
            }
        }
        (read, events.incomplete())
    }

    #[test]
    fn an_event_is_the_data_before_a_blank_line() {
        let (read, incomplete) = events(&["event: a\ndata: {\"n\":1}\n\ndata: [DONE]\n\n"]);
        assert_eq!(read, ["{\"n\":1}", "[DONE]"]);
        assert!(!incomplete);
    }

    #[test]
    fn an_event_split_at_any_byte_is_read_the_same() {
        let whole = "event: a\r\ndata: one\r\ndata: two\r\n\r\n: comment\n\ndata:three\n\n";
        let (expected, _) = events(&[whole]);
        assert_eq!(expected, ["one\ntwo", "three"]);
        for at in 1..whole.len() {
            let (read, incomplete) = events(&[&whole[..at], &whole[at..]]);
            assert_eq!(read, expected, "split at {at}");
            assert!(!incomplete);
        }
    }

    #[test]
    fn a_stream_that_stops_inside_an_event_is_incomplete() {
        assert!(events(&["data: {\"n\":"]).1);
        assert!(events(&["data: {\"n\":1}\n"]).1);
        let (read, incomplete) = events(&["data: one\n\n\n"]);
        assert_eq!(read, ["one"]);
        assert!(!incomplete);
    }

    #[test]
    fn bytes_that_are_not_utf_8_do_not_stop_the_reader() {
        let mut events = Events::default();
        events.push(b"data: a\xffb\n\n");
        assert_eq!(events.next().as_deref(), Some("a\u{fffd}b"));
    }
}
