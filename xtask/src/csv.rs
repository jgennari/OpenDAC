//! Minimal strict CSV reader matching Python's `csv.reader(strict=True)` for
//! the analyzer exports used by the audio tooling.

/// One parsed CSV record and the physical line on which it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub fields: Vec<String>,
    pub line: usize,
}

pub struct Reader<'a> {
    text: &'a str,
    pos: usize,
    line: usize,
    pending_newline: bool,
}

impl<'a> Reader<'a> {
    pub fn new(text: &'a str) -> Self {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        Self {
            text,
            pos: 0,
            line: 1,
            pending_newline: false,
        }
    }

    pub fn line(&self) -> usize {
        self.line
    }

    fn bytes(&self) -> &'a [u8] {
        self.text.as_bytes()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes().get(self.pos).copied()
    }

    fn note_line_advance(&mut self) {
        if self.pending_newline {
            self.line += 1;
            self.pending_newline = false;
        }
    }

    fn consume_newline(&mut self) {
        if self.peek() == Some(b'\r') {
            self.pos += 1;
            if self.peek() == Some(b'\n') {
                self.pos += 1;
            }
        } else if self.peek() == Some(b'\n') {
            self.pos += 1;
        }
        self.pending_newline = true;
    }

    fn next_quoted(&mut self) -> Result<String, String> {
        let mut field = Vec::new();
        self.pos += 1;
        loop {
            if self.pos >= self.bytes().len() {
                return Err("unexpected end of data".into());
            }
            self.note_line_advance();
            let byte = self.bytes()[self.pos];
            self.pos += 1;
            if byte == b'"' {
                if self.peek() == Some(b'"') {
                    self.pos += 1;
                    field.push(b'"');
                    continue;
                }
                break;
            }
            if byte == b'\r' || byte == b'\n' {
                field.push(byte);
                if byte == b'\r' && self.peek() == Some(b'\n') {
                    self.pos += 1;
                    field.push(b'\n');
                }
                self.pending_newline = true;
                continue;
            }
            field.push(byte);
        }
        match self.peek() {
            None | Some(b',') | Some(b'\r') | Some(b'\n') => {}
            _ => return Err("',' expected after '\"'".into()),
        }
        String::from_utf8(field).map_err(|_| "invalid UTF-8".to_string())
    }

    fn next_unquoted(&mut self) -> Result<String, String> {
        let start = self.pos;
        while let Some(byte) = self.peek() {
            if byte == b',' || byte == b'\r' || byte == b'\n' {
                break;
            }
            self.pos += 1;
        }
        String::from_utf8(self.bytes()[start..self.pos].to_vec())
            .map_err(|_| "invalid UTF-8".to_string())
    }

    /// Read the next record, returning `None` at end of input. Empty lines
    /// produce an empty field list, matching Python's `csv.reader`.
    pub fn next_record(&mut self) -> Result<Option<Record>, String> {
        self.note_line_advance();
        if self.pos >= self.bytes().len() {
            return Ok(None);
        }
        if matches!(self.peek(), Some(b'\r' | b'\n')) {
            self.consume_newline();
            return Ok(Some(Record {
                fields: Vec::new(),
                line: self.line,
            }));
        }
        let mut fields = Vec::new();
        loop {
            if self.peek() == Some(b'"') {
                fields.push(self.next_quoted()?);
            } else {
                fields.push(self.next_unquoted()?);
            }
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    if self.pos >= self.bytes().len() {
                        fields.push(String::new());
                        break;
                    }
                }
                Some(b'\r' | b'\n') => {
                    self.consume_newline();
                    break;
                }
                None => break,
                _ => return Err("',' expected after '\"'".into()),
            }
        }
        Ok(Some(Record {
            fields,
            line: self.line,
        }))
    }
}

/// Iterate records from a string slice.
pub fn records(text: &str) -> impl Iterator<Item = Result<Record, String>> + '_ {
    let mut reader = Reader::new(text);
    std::iter::from_fn(move || reader.next_record().transpose())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quotes_newlines_and_blank_lines() {
        let parsed: Vec<Record> = records("a,b\n\"x\"\"y\",2\n\n\"line1\nline2\",3\n")
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(parsed[0].fields, vec!["a", "b"]);
        assert_eq!(parsed[1].fields, vec!["x\"y", "2"]);
        assert_eq!(parsed[1].line, 2);
        assert!(parsed[2].fields.is_empty());
        assert_eq!(parsed[2].line, 3);
        assert_eq!(parsed[3].fields, vec!["line1\nline2", "3"]);
        assert_eq!(parsed[3].line, 5);
    }

    #[test]
    fn strips_bom_and_rejects_malformed_quotes() {
        let parsed: Vec<Record> = records("\u{feff}time_s,left_v,right_v\n0,1,2\n")
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(parsed[0].fields, vec!["time_s", "left_v", "right_v"]);
        assert_eq!(parsed[1].fields, vec!["0", "1", "2"]);
        assert!(records("a,b\n\"unclosed\n").any(|record| record.is_err()));
        assert!(records("a,b\n\"x\"y,2\n").any(|record| record.is_err()));
    }

    #[test]
    fn preserves_empty_trailing_fields_and_whitespace() {
        let parsed: Vec<Record> = records("a,b\n\"x\",\n x , y \n,\n")
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(parsed[1].fields, vec!["x", ""]);
        assert_eq!(parsed[2].fields, vec![" x ", " y "]);
        assert_eq!(parsed[3].fields, vec!["", ""]);
    }
}
