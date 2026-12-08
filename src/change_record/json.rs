//! Parse strict JSON and write canonical JSON for planned-change payloads.
//!
//! The parser is step 2 of ENC-06 in record-encoding.md. It takes UTF-8 with no byte order
//! mark, no duplicate key, at most 8 nested levels and at most 65536 elements in one array, and no
//! number other than an unsigned decimal integer. It accepts the insignificant whitespace of
//! JSON, because step 8 of ENC-06, the comparison with the canonical bytes, refuses it later.
//! The writer gives the canonical bytes of ENC-01.
use std::collections::BTreeMap;

use super::Allowance;

/// Most nested levels of arrays and objects, where the top object is level 1 (ENC-06).
pub(crate) const MAX_DEPTH: usize = 8;

/// Most elements of one array (ENC-06).
pub(crate) const MAX_ELEMENTS: usize = 65_536;

/// The bytes of the UTF-8 byte order mark, which a payload must not start with (ENC-01).
const BOM: [u8; 3] = [0xef, 0xbb, 0xbf];

/// One parsed JSON value of a version 1 payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Value {
    /// The literal `null`.
    Null,
    /// The literal `true` or `false`.
    Bool(bool),
    /// An unsigned decimal integer, the only number form of version 1.
    Int(u64),
    /// A string, decoded from its escapes.
    Str(String),
    /// An array, in the order of its elements.
    Array(Vec<Value>),
    /// An object, whose keys are unique and kept in byte order.
    Object(BTreeMap<String, Value>),
}

/// Parse one strict JSON value that fills the whole input.
///
/// # Arguments
/// * `bytes` - The complete payload bytes.
/// * `allowance` - The work allowance that the parse charges. It charges every byte of the
///   input, then one node for each value.
///
/// # Returns
/// The parsed value.
///
/// # Errors
/// Returns a short diagnostic, with the byte offset where it applies, for each of these
/// faults. They are a byte order mark, invalid UTF-8, an exhausted allowance, a syntax error,
/// a lone surrogate, a duplicate key, a level over 8, an array over 65536 elements or a
/// number of another form. The parser
/// stops at the first such fault.
pub(crate) fn parse(bytes: &[u8], allowance: &mut Allowance) -> Result<Value, String> {
    if bytes.starts_with(&BOM) {
        return Err("byte order mark".to_owned());
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Err("invalid UTF-8".to_owned());
    };
    allowance.take_bytes(bytes.len())?;
    let mut parser = Parser {
        text,
        at: 0,
        allowance,
    };
    parser.space();
    let value = parser.value(1)?;
    parser.space();
    if parser.at != text.len() {
        return Err(parser.fail("bytes after the value"));
    }
    Ok(value)
}

/// The state of one parse, which is the text, the offset of the next byte and the allowance.
struct Parser<'a> {
    /// The whole payload, already checked as UTF-8.
    text: &'a str,
    /// The byte offset of the next unread byte.
    at: usize,
    /// The work allowance that each value charges.
    allowance: &'a mut Allowance,
}

impl Parser<'_> {
    /// Look at the next byte without reading it.
    ///
    /// # Returns
    /// The next byte, or `None` at the end of the input.
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    /// Make a diagnostic that names the current byte offset.
    ///
    /// # Arguments
    /// * `what` - What is wrong.
    ///
    /// # Returns
    /// The diagnostic text.
    fn fail(&self, what: &str) -> String {
        format!("{what} at byte {}", self.at)
    }

    /// Skip the insignificant whitespace of JSON, which is space, tab, line feed and carriage
    /// return.
    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    /// Read one value that starts at the current offset.
    ///
    /// # Arguments
    /// * `depth` - The level that an array or object here would have.
    ///
    /// # Returns
    /// The value.
    ///
    /// # Errors
    /// Returns the diagnostic of the first fault in the value.
    fn value(&mut self, depth: usize) -> Result<Value, String> {
        self.allowance.take_node()?;
        match self.peek() {
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => self.string().map(Value::Str),
            Some(b't') => self.literal("true", Value::Bool(true)),
            Some(b'f') => self.literal("false", Value::Bool(false)),
            Some(b'n') => self.literal("null", Value::Null),
            Some(b'0'..=b'9') => self.number(),
            Some(b'-') => Err(self.fail("number with a sign")),
            _ => Err(self.fail("expected a value")),
        }
    }

    /// Read a lowercase literal.
    ///
    /// # Arguments
    /// * `word` - The literal, `true`, `false` or `null`.
    /// * `value` - The value that the literal gives.
    ///
    /// # Returns
    /// The value.
    ///
    /// # Errors
    /// Returns a diagnostic when the bytes are not the literal.
    fn literal(&mut self, word: &str, value: Value) -> Result<Value, String> {
        if self.text[self.at..].starts_with(word) {
            self.at += word.len();
            Ok(value)
        } else {
            Err(self.fail("unknown literal"))
        }
    }

    /// Read an unsigned decimal integer with no leading zero, fraction or exponent.
    ///
    /// # Returns
    /// The integer.
    ///
    /// # Errors
    /// Returns a diagnostic for a leading zero, a fraction, an exponent or a value over the
    /// range of `u64`.
    fn number(&mut self) -> Result<Value, String> {
        let text = self.text;
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        let digits = &text[start..self.at];
        if digits.len() > 1 && digits.starts_with('0') {
            return Err(self.fail("number with a leading zero"));
        }
        if matches!(self.peek(), Some(b'.' | b'e' | b'E')) {
            return Err(self.fail("number with a fraction or an exponent"));
        }
        match digits.parse::<u64>() {
            Ok(number) => Ok(Value::Int(number)),
            Err(_) => Err(self.fail("number too large")),
        }
    }

    /// Read a string from its opening quote to its closing quote.
    ///
    /// # Returns
    /// The decoded string.
    ///
    /// # Errors
    /// Returns a diagnostic for an unescaped control character, a bad escape, a lone
    /// surrogate or a missing closing quote.
    fn string(&mut self) -> Result<String, String> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let start = self.at;
            while matches!(self.peek(), Some(byte) if byte != b'"' && byte != b'\\' && byte >= 0x20)
            {
                self.at += 1;
            }
            out.push_str(&self.text[start..self.at]);
            match self.peek() {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => out.push(self.escape()?),
                Some(_) => return Err(self.fail("control character in a string")),
                None => return Err(self.fail("unterminated string")),
            }
        }
    }

    /// Read one escape that starts at a backslash.
    ///
    /// # Returns
    /// The character that the escape gives.
    ///
    /// # Errors
    /// Returns a diagnostic for an unknown escape, a bad `\u` escape or a lone surrogate.
    fn escape(&mut self) -> Result<char, String> {
        let letter = self.text.as_bytes().get(self.at + 1).copied();
        self.at += 2;
        match letter {
            Some(b'"') => Ok('"'),
            Some(b'\\') => Ok('\\'),
            Some(b'/') => Ok('/'),
            Some(b'b') => Ok('\u{8}'),
            Some(b'f') => Ok('\u{c}'),
            Some(b'n') => Ok('\n'),
            Some(b'r') => Ok('\r'),
            Some(b't') => Ok('\t'),
            Some(b'u') => self.unicode(),
            _ => Err(self.fail("unknown escape")),
        }
    }

    /// Read four hex digits of a `\u` escape.
    ///
    /// # Returns
    /// The code unit.
    ///
    /// # Errors
    /// Returns a diagnostic when the next four bytes are not hex digits.
    fn hex4(&mut self) -> Result<u32, String> {
        let digits = self
            .text
            .get(self.at..self.at + 4)
            .filter(|digits| digits.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let Some(digits) = digits else {
            return Err(self.fail("bad \\u escape"));
        };
        self.at += 4;
        Ok(u32::from_str_radix(digits, 16).unwrap_or(0))
    }

    /// Read the code units of a `\u` escape, with the low half of a surrogate pair.
    ///
    /// # Returns
    /// The character.
    ///
    /// # Errors
    /// Returns a diagnostic for bad hex digits or a lone surrogate.
    fn unicode(&mut self) -> Result<char, String> {
        let high = self.hex4()?;
        let code = match high {
            0xD800..=0xDBFF => {
                if !self.text[self.at..].starts_with("\\u") {
                    return Err(self.fail("lone surrogate"));
                }
                self.at += 2;
                let low = self.hex4()?;
                if !(0xDC00..=0xDFFF).contains(&low) {
                    return Err(self.fail("lone surrogate"));
                }
                0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00)
            }
            0xDC00..=0xDFFF => return Err(self.fail("lone surrogate")),
            other => other,
        };
        // Every code here is a scalar value, so the replacement character never appears.
        Ok(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER))
    }

    /// Read an object, refusing a duplicate key and a level over the limit.
    ///
    /// # Arguments
    /// * `depth` - The level of this object.
    ///
    /// # Returns
    /// The object.
    ///
    /// # Errors
    /// Returns the diagnostic of the first fault.
    fn object(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err(self.fail("nesting over 8 levels"));
        }
        self.at += 1;
        let mut map = BTreeMap::new();
        self.space();
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(Value::Object(map));
        }
        loop {
            self.space();
            if self.peek() != Some(b'"') {
                return Err(self.fail("expected a key"));
            }
            let key = self.string()?;
            self.space();
            if self.peek() != Some(b':') {
                return Err(self.fail("expected a colon"));
            }
            self.at += 1;
            self.space();
            let value = self.value(depth + 1)?;
            if map.insert(key, value).is_some() {
                return Err(self.fail("duplicate key"));
            }
            self.space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    return Ok(Value::Object(map));
                }
                _ => return Err(self.fail("expected a comma or a closing brace")),
            }
        }
    }

    /// Read an array, refusing a level or an element over the limits.
    ///
    /// # Arguments
    /// * `depth` - The level of this array.
    ///
    /// # Returns
    /// The array.
    ///
    /// # Errors
    /// Returns the diagnostic of the first fault.
    fn array(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err(self.fail("nesting over 8 levels"));
        }
        self.at += 1;
        let mut items = Vec::new();
        self.space();
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(Value::Array(items));
        }
        loop {
            if items.len() == MAX_ELEMENTS {
                return Err(self.fail("array over 65536 elements"));
            }
            self.space();
            items.push(self.value(depth + 1)?);
            self.space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Value::Array(items));
                }
                _ => return Err(self.fail("expected a comma or a closing bracket")),
            }
        }
    }
}

/// Write the canonical bytes of a value (ENC-01).
///
/// Object members come in the byte order of their keys. Arrays keep the order of the value,
/// so the caller sorts each set first.
///
/// # Arguments
/// * `value` - The value to write.
///
/// # Returns
/// The canonical bytes, with no whitespace and no final newline.
pub(crate) fn canonical(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write(value, &mut out);
    out
}

/// Append the canonical bytes of a value.
///
/// # Arguments
/// * `value` - The value to write.
/// * `out` - The buffer that receives the bytes.
fn write(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(true) => out.extend_from_slice(b"true"),
        Value::Bool(false) => out.extend_from_slice(b"false"),
        Value::Int(number) => out.extend_from_slice(number.to_string().as_bytes()),
        Value::Str(text) => write_string(text, out),
        Value::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write(item, out);
            }
            out.push(b']');
        }
        Value::Object(map) => {
            out.push(b'{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_string(key, out);
                out.push(b':');
                write(item, out);
            }
            out.push(b'}');
        }
    }
}

/// Append a string with exactly the escapes of the ENC-01 table.
///
/// # Arguments
/// * `text` - The string.
/// * `out` - The buffer that receives the bytes.
fn write_string(text: &str, out: &mut Vec<u8>) {
    out.push(b'"');
    for character in text.chars() {
        match character {
            '"' => out.extend_from_slice(b"\\\""),
            '\\' => out.extend_from_slice(b"\\\\"),
            '\u{8}' => out.extend_from_slice(b"\\b"),
            '\u{c}' => out.extend_from_slice(b"\\f"),
            '\n' => out.extend_from_slice(b"\\n"),
            '\r' => out.extend_from_slice(b"\\r"),
            '\t' => out.extend_from_slice(b"\\t"),
            control if u32::from(control) < 0x20 => {
                out.extend_from_slice(format!("\\u{:04x}", u32::from(control)).as_bytes());
            }
            other => {
                let mut buffer = [0; 4];
                out.extend_from_slice(other.encode_utf8(&mut buffer).as_bytes());
            }
        }
    }
    out.push(b'"');
}

#[cfg(test)]
mod tests {
    //! Check the strict parser and the canonical writer on small inputs.
    use super::*;

    /// Parse with a fresh allowance.
    ///
    /// # Arguments
    /// * `text` - The input.
    ///
    /// # Returns
    /// The parse result.
    fn parse_text(text: &[u8]) -> Result<Value, String> {
        parse(text, &mut Allowance::default())
    }

    /// Assert that the input fails with a diagnostic that contains the given words.
    ///
    /// # Arguments
    /// * `text` - The input.
    /// * `words` - Words that the diagnostic must contain.
    fn refused(text: &[u8], words: &str) {
        let diagnostic = parse_text(text).expect_err("the parse must fail");
        assert!(
            diagnostic.contains(words),
            "{diagnostic:?} lacks {words:?} for {text:?}"
        );
    }

    /// ENC-T06: each escape of the ENC-01 table, and non-ASCII text, round trips to the same bytes.
    #[test]
    fn each_escape_of_the_table_round_trips() {
        let cases: [(&str, &[u8]); 12] = [
            ("a\"b", b"\"a\\\"b\""),
            ("\tx", b"\"\\tx\""),
            ("\u{1}", b"\"\\u0001\""),
            ("\u{1f}", b"\"\\u001f\""),
            ("é", b"\"\xc3\xa9\""),
            ("/", b"\"/\""),
            ("\\", b"\"\\\\\""),
            ("\u{8}\u{c}\n\r", b"\"\\b\\f\\n\\r\""),
            ("\u{7f}", b"\"\x7f\""),
            (" ", b"\" \""),
            ("\u{1f600}", "\"\u{1f600}\"".as_bytes()),
            ("", b"\"\""),
        ];
        for (text, bytes) in cases {
            let value = Value::Str(text.to_owned());
            assert_eq!(canonical(&value), bytes, "{text:?}");
            assert_eq!(parse_text(bytes), Ok(value), "{text:?}");
        }
    }

    /// Escapes that the writer does not use still parse, so that step 8 can refuse them.
    #[test]
    fn other_escapes_parse_to_the_same_string() {
        assert_eq!(
            parse_text(br#""\/\u00e9\ud83d\ude00\u0041""#),
            Ok(Value::Str("/é\u{1f600}A".to_owned()))
        );
    }

    /// The writer sorts the keys, keeps the array order and drops the whitespace.
    #[test]
    fn the_writer_sorts_keys_and_keeps_array_order() {
        let value = parse_text(br#" {"b" : [true, false, null, 1], "a" : {} , "c": []} "#)
            .expect("valid JSON");
        assert_eq!(
            canonical(&value),
            br#"{"a":{},"b":[true,false,null,1],"c":[]}"#
        );
    }

    /// Each syntax fault, number form and encoding fault is refused with its diagnostic.
    #[test]
    fn each_fault_is_refused() {
        let cases: [(&[u8], &str); 29] = [
            (b"\xef\xbb\xbf{}", "byte order mark"),
            (b"{\"a\":\"\xff\"}", "invalid UTF-8"),
            (b"{\"a\":\"\xed\xa0\x80\"}", "invalid UTF-8"),
            (br#"{"a":"\ud800"}"#, "lone surrogate"),
            (br#"{"a":"\ud800\u0041"}"#, "lone surrogate"),
            (br#"{"a":"\udc00"}"#, "lone surrogate"),
            (br#"{"a":"\ud800x"}"#, "lone surrogate"),
            (br#"{"a":"\u12"}"#, "bad \\u escape"),
            (br#"{"a":"\u12g4"}"#, "bad \\u escape"),
            (br#"{"a":"\x"}"#, "unknown escape"),
            (b"{\"a\":\"\\", "unknown escape"),
            (b"{\"a\":\"\x01\"}", "control character"),
            (b"{\"a\":\"abc", "unterminated string"),
            (br#"{"a":1,"a":2}"#, "duplicate key"),
            (br#"{"a":-1}"#, "sign"),
            (br#"{"a":01}"#, "leading zero"),
            (br#"{"a":1.0}"#, "fraction"),
            (br#"{"a":1e3}"#, "exponent"),
            (br#"{"a":99999999999999999999}"#, "too large"),
            (br#"{"a":True}"#, "expected a value"),
            (br#"{"a":nul}"#, "unknown literal"),
            (br#"{"a":1}x"#, "bytes after the value"),
            (br#"{a:1}"#, "expected a key"),
            (br#"{"a" 1}"#, "expected a colon"),
            (br#"{"a":1 "b":2}"#, "comma or a closing brace"),
            (br#"[1 2]"#, "comma or a closing bracket"),
            (br#"[1,]"#, "expected a value"),
            (b"", "expected a value"),
            (br#"{"a":tru}"#, "unknown literal"),
        ];
        for (text, words) in cases {
            refused(text, words);
        }
    }

    /// ENC-T07: eight levels of arrays or objects parse, and nine are refused.
    #[test]
    fn eight_levels_parse_and_nine_are_refused() {
        let eight = format!("{}{}", "[".repeat(8), "]".repeat(8));
        assert!(parse_text(eight.as_bytes()).is_ok());
        refused(
            format!("{}{}", "[".repeat(9), "]".repeat(9)).as_bytes(),
            "nesting over 8 levels",
        );
        let objects = format!("{}1{}", "{\"a\":".repeat(8), "}".repeat(8));
        assert!(parse_text(objects.as_bytes()).is_ok());
        refused(
            format!("{}1{}", "{\"a\":".repeat(9), "}".repeat(9)).as_bytes(),
            "nesting over 8 levels",
        );
    }

    /// ENC-T07: an array of 65536 elements parses, and one of 65537 is refused.
    #[test]
    fn an_array_holds_at_most_65536_elements() {
        let full = format!("[{}0]", "0,".repeat(MAX_ELEMENTS - 1));
        assert!(parse_text(full.as_bytes()).is_ok());
        let over = format!("[{}0]", "0,".repeat(MAX_ELEMENTS));
        refused(over.as_bytes(), "array over 65536 elements");
    }

    /// The parse charges every byte first, then one node for each value.
    #[test]
    fn the_allowance_charges_bytes_and_nodes() {
        let mut allowance = Allowance::new(4, 10);
        assert_eq!(
            parse(b"[1,2]", &mut allowance),
            Err("work allowance of bytes exhausted".to_owned())
        );
        let mut allowance = Allowance::new(5, 2);
        assert_eq!(
            parse(b"[1,2]", &mut allowance),
            Err("work allowance of nodes exhausted".to_owned())
        );
        let mut allowance = Allowance::new(10, 10);
        assert!(parse(b"[1,2]", &mut allowance).is_ok());
        assert_eq!((allowance.bytes(), allowance.nodes()), (5, 7));
    }

    /// ENC-T06: the deviation reason of the worked examples, with a tab, quotes and `é`, round
    /// trips to the same bytes.
    #[test]
    fn the_reason_of_the_examples_round_trips() {
        let bytes = r#"{"reason":"Base moved to A's amend:\t\"main\", café","relation":null}"#;
        let value = parse_text(bytes.as_bytes()).expect("valid JSON");
        assert_eq!(canonical(&value), bytes.as_bytes());
    }
}
