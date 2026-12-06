//! Render the unified text of Fossil's `text_diff` for two files.
//!
//! The module is the text layer of `fossil diff`, ported from `contextDiff`,
//! `diff_context_lines` and `blob_to_utf8_no_bom` of Fossil's `src/diff.c` and
//! `src/blob.c`. It removes a UTF-8 byte order mark, converts UTF-16 with a byte
//! order mark to UTF-8, finds a binary file, and writes each hunk as Fossil does.
//! The line matching is [`super::line_diff`]. It opens no file and no database.
//!
//! Derived from Fossil 7e8ecf0ce4. Copyright (c) 2007 D. Richard Hipp.
//! Distributed under the 2-Clause BSD license.
//!
//! ## Recommendations
//! Give the bytes of both files whole, and write the hunks to a buffered writer.
use super::{DiffLimits, LineDiffOptions, line_diff};
use std::borrow::Cow;

/// The text that Fossil prints in place of the hunks of a binary file.
pub const BINARY: &str = "cannot compute difference between binary files\n";

/// The text that Fossil prints when a file became a symlink or stopped being one.
pub const SYMLINK: &str = "cannot compute difference between symlink and regular file\n";

/// The text that Gossil prints in place of the hunks of files over the diff limits.
pub const TOO_LARGE: &str = "cannot compute difference between files this large\n";

/// The longest line of a text file, as Fossil's `LENGTH_MASK`.
const LONGEST_LINE: usize = 32767;

/// The context that Fossil shows for a negative `-c`, which means all lines.
const ALL_LINES: i32 = 0x7ffffff;

/// Give the lines of context that `-c VALUE` selects, as Fossil's `diff_options` and
/// `diff_context_lines` do.
///
/// Fossil reads the value with `strtol`. A value that is not a whole number, or that
/// overflows, leaves the default of 5 lines. An empty value means 0 lines. A negative
/// value shows every line. A value past the range of a C `int` wraps, as the cast in
/// Fossil does.
/// # Arguments
/// * `value` - The value of `-c`, or `None` when the option is absent.
/// # Returns
/// The lines of context.
/// # Examples
/// ```
/// use gossil::diff::unified::context_lines;
/// assert_eq!(context_lines(None), 5);
/// assert_eq!(context_lines(Some("2")), 2);
/// assert_eq!(context_lines(Some("0")), 0);
/// assert_eq!(context_lines(Some("x")), 5);
/// assert_eq!(context_lines(Some("-1")), 0x7ffffff);
/// ```
pub fn context_lines(value: Option<&str>) -> i32 {
    let n = match value.and_then(strtol) {
        Some(n) => n,
        None => return 5,
    };
    if n < 0 { ALL_LINES } else { n }
}

/// Read a whole C `long` as `strtol` does, and cast it to `int` as Fossil does.
/// # Arguments
/// * `text` - The text.
/// # Returns
/// The number, or `None` when text is left after it or it overflows.
fn strtol(text: &str) -> Option<i32> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let negative = bytes.get(i) == Some(&b'-');
    if matches!(bytes.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let digits = bytes[i..].iter().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 {
        // With no digits, strtol ends at the start, so only an empty value is whole.
        return text.is_empty().then_some(0);
    }
    if i + digits != bytes.len() {
        return None;
    }
    let mut n: i64 = 0;
    for &b in &bytes[i..] {
        let digit = i64::from(b - b'0');
        n = if negative {
            n.checked_mul(10)?.checked_sub(digit)?
        } else {
            n.checked_mul(10)?.checked_add(digit)?
        };
    }
    // The cast of Fossil keeps the low 32 bits.
    Some(n as i32)
}

/// Remove a UTF-8 byte order mark, or convert UTF-16 that starts with a byte order
/// mark to UTF-8, as Fossil's `blob_to_utf8_no_bom` does on Unix.
///
/// Like Fossil, the UTF-8 case keeps the bytes up to the first NUL after the mark, and
/// the UTF-16 case stops at the first zero unit. UTF-16 that starts with a mark and
/// then a zero unit counts as UTF-32 and stays as it is. Other bytes stay as they are.
/// # Arguments
/// * `bytes` - The bytes of one file.
/// # Returns
/// The bytes to compare.
/// # Examples
/// ```
/// use gossil::diff::unified::without_bom;
/// assert_eq!(&*without_bom(b"\xef\xbb\xbfa\n"), b"a\n");
/// assert_eq!(&*without_bom(b"\xff\xfea\x00\n\x00"), b"a\n");
/// assert_eq!(&*without_bom(b"plain"), b"plain");
/// ```
pub fn without_bom(bytes: &[u8]) -> Cow<'_, [u8]> {
    if let Some(rest) = bytes.strip_prefix(b"\xef\xbb\xbf") {
        let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
        return Cow::Borrowed(&rest[..end]);
    }
    if bytes.len() < 2 || (bytes.len() >= 4 && bytes[2] == 0 && bytes[3] == 0) {
        return Cow::Borrowed(bytes);
    }
    let little = match (bytes[0], bytes[1]) {
        (0xff, 0xfe) => true,
        (0xfe, 0xff) => false,
        _ => return Cow::Borrowed(bytes),
    };
    let mut units = bytes.to_vec();
    if !little {
        // Fossil swaps the bytes of each pair from the end, so an odd first byte stays.
        let mut i = units.len();
        while i > 1 {
            units.swap(i - 1, i - 2);
            i -= 2;
        }
    }
    // Fossil appends zero bytes before it converts, so a final odd byte pairs with one.
    units.push(0);
    Cow::Owned(utf16_to_utf8(&units[2..]))
}

/// Convert little-endian UTF-16 units to UTF-8 as SQLite's `sqlite3VdbeMemTranslate`
/// does, up to the first zero unit.
///
/// A unit in the surrogate range takes the next unit as its pair without a check, as
/// SQLite's `READ_UTF16LE` does. The conversion drops a final odd byte, so the caller pads it.
/// # Arguments
/// * `bytes` - The units after the byte order mark.
/// # Returns
/// The UTF-8 bytes.
fn utf16_to_utf8(bytes: &[u8]) -> Vec<u8> {
    let units: Vec<u32> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u32::from(u16::from_le_bytes(pair)))
        .take_while(|&unit| unit != 0)
        .collect();
    let mut out = Vec::with_capacity(units.len() * 3);
    let mut i = 0;
    while i < units.len() {
        let mut c = units[i];
        i += 1;
        if (0xd800..0xe000).contains(&c) && i < units.len() {
            let c2 = units[i];
            i += 1;
            c = (c2 & 0x03ff) + ((c & 0x003f) << 10) + (((c & 0x03c0) + 0x0040) << 10);
        }
        if c < 0x80 {
            out.push(c as u8);
        } else if c < 0x800 {
            out.push(0xc0 | (c >> 6) as u8);
            out.push(0x80 | (c & 0x3f) as u8);
        } else if c < 0x10000 {
            out.push(0xe0 | (c >> 12) as u8);
            out.push(0x80 | ((c >> 6) & 0x3f) as u8);
            out.push(0x80 | (c & 0x3f) as u8);
        } else {
            out.push(0xf0 | ((c >> 18) & 0x07) as u8);
            out.push(0x80 | ((c >> 12) & 0x3f) as u8);
            out.push(0x80 | ((c >> 6) & 0x3f) as u8);
            out.push(0x80 | (c & 0x3f) as u8);
        }
    }
    out
}

/// Split text into its lines, without the LF, as Fossil's `break_into_lines` does.
/// # Arguments
/// * `bytes` - The text, after [`without_bom`].
/// # Returns
/// The lines, or `None` for a binary file: one with a NUL or a line over 32,767 bytes.
fn text_lines(bytes: &[u8]) -> Option<Vec<&[u8]>> {
    if bytes.contains(&0) {
        return None;
    }
    let mut lines = Vec::new();
    if bytes.is_empty() {
        return Some(lines);
    }
    for raw in bytes.split_inclusive(|&b| b == b'\n') {
        let line = raw.strip_suffix(b"\n").unwrap_or(raw);
        if line.len() > LONGEST_LINE {
            return None;
        }
        lines.push(line);
    }
    Some(lines)
}

/// The difference of two text files, as COPY/DELETE/INSERT triples and the lines.
pub struct Script<'a> {
    /// The lines of the old file.
    from: Vec<&'a [u8]>,
    /// The lines of the new file.
    to: Vec<&'a [u8]>,
    /// The triples, flat, with the final zero triple.
    edits: Vec<i64>,
    /// The end of the triples that change a line, Fossil's `mxr`.
    end: usize,
}

/// What `text_diff` gives for two files.
pub enum Text<'a> {
    /// One of the files is binary. Fossil prints [`BINARY`].
    Binary,
    /// The files are over the limits of the line diff. Gossil prints [`TOO_LARGE`].
    TooLarge,
    /// The files are text.
    Script(Script<'a>),
}

/// Compare two text files as Fossil's `text_diff` does.
///
/// Pass each file through [`without_bom`] first, as Fossil's `text_diff` converts both.
/// # Arguments
/// * `from` - The old bytes.
/// * `to` - The new bytes.
/// * `limits` - The limits of the line diff.
/// # Returns
/// [`Text::Binary`], [`Text::TooLarge`] for files over the limits, or [`Text::Script`].
/// # Examples
/// ```
/// use gossil::diff::{DiffLimits, unified::{Text, text_diff}};
/// let Text::Script(script) = text_diff(b"a\nb\n", b"a\nc\n", DiffLimits::default()) else {
///     panic!("text");
/// };
/// let mut out = Vec::new();
/// script.write(5, &mut |bytes| { out.extend_from_slice(bytes); Ok(()) }).unwrap();
/// assert_eq!(out, b"@@ -1,2 +1,2 @@\n a\n-b\n+c\n");
/// ```
pub fn text_diff<'a>(from: &'a [u8], to: &'a [u8], limits: DiffLimits) -> Text<'a> {
    let (Some(from_lines), Some(to_lines)) = (text_lines(from), text_lines(to)) else {
        return Text::Binary;
    };
    // The lines above passed the binary test, so each failure of the line diff is a limit.
    let Ok(edits) = line_diff(from, to, LineDiffOptions::default(), limits) else {
        return Text::TooLarge;
    };
    let edits: Vec<i64> = edits
        .iter()
        .flat_map(|e| [e.copy, e.delete, e.insert])
        .map(|n| n as i64)
        .collect();
    let mut end = edits.len();
    while end > 2 && edits[end - 1] == 0 && edits[end - 2] == 0 {
        end -= 3;
    }
    Text::Script(Script {
        from: from_lines,
        to: to_lines,
        edits,
        end,
    })
}

/// Write one line of a hunk: its prefix, its text and an LF.
/// # Arguments
/// * `out` - The output.
/// * `prefix` - The prefix: space, `-`, `+`, or the first byte of a header.
/// * `text` - The rest of the line, with no LF.
/// # Returns
/// Success after the write.
/// # Errors
/// Gives the first failure of `out`.
fn line(
    out: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
    prefix: u8,
    text: &[u8],
) -> std::io::Result<()> {
    out(&[prefix])?;
    out(text)?;
    out(b"\n")
}

impl Script<'_> {
    /// Say whether the script changes no line, so that Fossil prints no hunk.
    ///
    /// Adding or removing the final LF alone changes no line.
    /// # Returns
    /// `true` when there is no hunk.
    pub fn is_empty(&self) -> bool {
        self.end == 0
    }

    /// Write the hunks, as Fossil's `contextDiff` does with no line numbers.
    /// # Arguments
    /// * `context` - The lines of context, from [`context_lines`].
    /// * `out` - Takes the text, a line or a part of a line at a time.
    /// # Returns
    /// Success after the last hunk.
    /// # Errors
    /// Gives the first failure of `out`.
    pub fn write(
        &self,
        context: i32,
        out: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let r_at = |i: usize| self.edits.get(i).copied().unwrap_or(0);
        let n_context = i64::from(context);
        // Fossil compares with `(int)nContext*2`, which wraps for a huge context.
        let twice = i64::from(context.wrapping_mul(2));
        let mxr = self.end;
        let (mut a, mut b) = (0i64, 0i64);
        let mut r = 0usize;
        while r < mxr {
            let mut nr = 1usize;
            while 3 * nr < mxr && r_at(r + nr * 3) > 0 && r_at(r + nr * 3) < twice {
                nr += 1;
            }
            let (mut na, mut nb, skip);
            if r_at(r) > n_context {
                na = n_context;
                nb = n_context;
                skip = r_at(r) - n_context;
            } else {
                na = r_at(r);
                nb = r_at(r);
                skip = 0;
            }
            for i in 0..nr {
                na += r_at(r + i * 3 + 1);
                nb += r_at(r + i * 3 + 2);
            }
            let tail = r_at(r + nr * 3);
            if tail > n_context {
                na += n_context;
                nb += n_context;
            } else {
                na += tail;
                nb += tail;
            }
            for i in 1..nr {
                na += r_at(r + i * 3);
                nb += r_at(r + i * 3);
            }
            // An empty side starts at 0, so that patch takes the hunk.
            let header = format!(
                "@@ -{},{} +{},{} @@",
                if na > 0 { a + skip + 1 } else { a + skip },
                na,
                if nb > 0 { b + skip + 1 } else { b + skip },
                nb
            );
            line(out, b'@', &header.as_bytes()[1..])?;
            a += skip;
            b += skip;
            let m = r_at(r) - skip;
            for j in 0..m {
                line(out, b' ', self.from[(a + j) as usize])?;
            }
            a += m;
            b += m;
            for i in 0..nr {
                let m = r_at(r + i * 3 + 1);
                for j in 0..m {
                    line(out, b'-', self.from[(a + j) as usize])?;
                }
                a += m;
                let m = r_at(r + i * 3 + 2);
                for j in 0..m {
                    line(out, b'+', self.to[(b + j) as usize])?;
                }
                b += m;
                if i + 1 < nr {
                    let m = r_at(r + i * 3 + 3);
                    for j in 0..m {
                        line(out, b' ', self.from[(a + j) as usize])?;
                    }
                    a += m;
                    b += m;
                }
            }
            let m = tail.min(n_context);
            for j in 0..m {
                line(out, b' ', self.from[(a + j) as usize])?;
            }
            r += 3 * nr;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    //! Check the renderer against hunks that Fossil 2.29 printed.
    use super::*;

    /// Render two texts with a context, or name the verdict.
    fn render(from: &str, to: &str, context: i32) -> String {
        render_with(from, to, context, DiffLimits::default())
    }

    /// Render two texts with a context under limits, or name the verdict.
    fn render_with(from: &str, to: &str, context: i32, limits: DiffLimits) -> String {
        match text_diff(from.as_bytes(), to.as_bytes(), limits) {
            Text::Binary => "binary".into(),
            Text::TooLarge => "large".into(),
            Text::Script(script) => {
                let mut out = Vec::new();
                script
                    .write(context, &mut |bytes| {
                        out.extend_from_slice(bytes);
                        Ok(())
                    })
                    .unwrap();
                String::from_utf8(out).unwrap()
            }
        }
    }

    /// Hunks join when the copy between them is under twice the context, and each
    /// side of an empty file starts at 0. Like Fossil, the last hunk takes a final
    /// copy under twice the context whole.
    #[test]
    fn hunks_follow_fossil() {
        let old: String = (1..=20).map(|n| format!("{n}\n")).collect();
        let new: String = (1..=20)
            .map(|n| match n {
                3 => "three\n".to_owned(),
                17 => "seventeen\n".to_owned(),
                n => format!("{n}\n"),
            })
            .collect();
        assert_eq!(
            render(&old, &new, 2),
            "@@ -1,5 +1,5 @@\n 1\n 2\n-3\n+three\n 4\n 5\n@@ -15,6 +15,6 @@\n 15\n 16\n-17\n+seventeen\n 18\n 19\n 20\n"
        );
        let joined = render(&old, &new, 7);
        assert!(joined.starts_with("@@ -1,20 +1,20 @@\n"), "{joined}");
        assert_eq!(render("", "a\nb\n", 5), "@@ -0,0 +1,2 @@\n+a\n+b\n");
        assert_eq!(render("a\n", "", 5), "@@ -1,1 +0,0 @@\n-a\n");
        assert_eq!(render("a\n", "a", 5), "");
        assert_eq!(render("a\nb\n", "a\nc\n", 0), "@@ -2,1 +2,1 @@\n-b\n+c\n");
        assert_eq!(
            render("a\nb\n", "a\nc\n", ALL_LINES),
            "@@ -1,2 +1,2 @@\n a\n-b\n+c\n"
        );
        // A huge context wraps in Fossil's `int`, so each change gets its own hunk.
        let huge = render("a\nb\nc\nd\n", "x\nb\nc\ny\n", 0x4000_0001);
        assert_eq!(huge.matches("@@").count(), 4, "{huge}");
    }

    /// A NUL or a line over 32,767 bytes makes a file binary.
    #[test]
    fn binary_files_have_no_script() {
        assert_eq!(render("a\0", "a", 5), "binary");
        assert_eq!(render("a", &"x".repeat(LONGEST_LINE + 1), 5), "binary");
        assert_eq!(render("a", &"x".repeat(LONGEST_LINE), 5).lines().count(), 3);
        let tight = DiffLimits {
            max_input_bytes: 1,
            ..DiffLimits::default()
        };
        assert_eq!(render_with("a\n", "b\n", 5, tight), "large");
    }

    /// The context value follows `strtol` and Fossil's defaults.
    #[test]
    fn context_values_follow_strtol() {
        for (value, lines) in [
            ("", 0),
            ("  3", 3),
            ("+4", 4),
            ("-0", 0),
            ("-7", ALL_LINES),
            ("3x", 5),
            (" ", 5),
            ("-", 5),
            ("99999999999999999999", 5),
            ("4294967297", 1),
        ] {
            assert_eq!(context_lines(Some(value)), lines, "{value:?}");
        }
    }

    /// The byte order marks follow `blob_to_utf8_no_bom`.
    #[test]
    fn byte_order_marks_follow_fossil() {
        assert_eq!(&*without_bom(b"\xef\xbb\xbfa\0b"), b"a");
        assert_eq!(&*without_bom(b"\xfe\xff\x00a\x00\n"), b"a\n");
        assert_eq!(
            &*without_bom(b"\xff\xfe\x00\x00a\x00"),
            b"\xff\xfe\x00\x00a\x00"
        );
        assert_eq!(&*without_bom(b"\xff"), b"\xff");
        assert_eq!(&*without_bom(b"\xff\xfe"), b"");
        // A final odd byte becomes one last unit, as with Fossil's appended zero bytes.
        assert_eq!(&*without_bom(b"\xff\xfeb\x00\n\x00c"), b"b\nc");
        // Big-endian swaps from the end, so an odd length shifts the pairs, as in Fossil.
        assert_eq!(
            &*without_bom(b"\xfe\xff\x00b\x00\nc"),
            "\u{ff}\u{6362}\n".as_bytes()
        );
        // A pair of surrogates gives one scalar, and the text stops at a zero unit.
        assert_eq!(
            &*without_bom(b"\xff\xfe\x3d\xd8\x00\xde\x00\x00b\x00"),
            "\u{1f600}".as_bytes()
        );
        // Two and three byte forms, and a lone surrogate at the end.
        assert_eq!(
            &*without_bom(b"\xff\xfe\xe9\x00\xac\x20\x00\xd8"),
            b"\xc3\xa9\xe2\x82\xac\xed\xa0\x80"
        );
    }
}
