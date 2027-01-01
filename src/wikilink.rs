//! Find the wikilinks of a Markdown text, and split each one into its parts.
//!
//! A wikilink is text such as `[[agent:.agents/plan.md#Next steps|the plan]]`. This module builds
//! slice 1 of the wikilinks amendment of the specification. It holds rule WKL-01, which says what a
//! wikilink is, and WKL-07, the anchor and the label. It also holds the parse parts of WKL-02, the
//! prefix and the body, and of WKL-03, the form of a path. It finds no target. The resolver of
//! `gos v links` reads the SQLite file and finds the task, the check-in or the working file that a
//! link names.
//!
//! The parser is pulldown-cmark 0.13.6 with [`Options::all`], the option set of the terminal of
//! Gest, so a link that the terminal of Gest shows is a link here. So a code span, a code block, math,
//! a metadata block and an HTML comment hold no link, and `[[a [[b]] c]]` holds only `[[b]]`.
//!
//! [`parse`] gives each link in the order of the text. Each link carries its position, its kind, its
//! target, its label and its anchor. [`Wikilink::parsed`] gives the prefix and the body, or the
//! [`Refusal`] of a target that no SQLite file can change. This module reads no SQLite file and does no
//! I/O.
//!
//! ## Recommendations
//! Keep [`parse`] the one reader of the text of a link, so that every command reads a link the same
//! way.
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use std::fmt;

/// Whether a link shows its target in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    /// `[[x.md]]`, a link.
    Link,
    /// `![[x.png]]`, an embed, which resolves as a link does.
    Embed,
}

/// A prefix that names a kind of target other than a path (WKL-02). Each is lower case only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KindWord {
    /// `task:`, a Gest task.
    Task,
    /// `artifact:`, a Gest artifact.
    Artifact,
    /// `change:`, a logical change.
    Change,
    /// `checkin:`, a check-in of any part.
    Checkin,
    /// `point:`, a point of a change.
    Point,
    /// `git:`, a Git commit, which v1 refuses.
    Git,
}

impl KindWord {
    /// Each kind word, in the order that a refusal lists them.
    pub const ALL: [KindWord; 6] = [
        KindWord::Task,
        KindWord::Artifact,
        KindWord::Change,
        KindWord::Checkin,
        KindWord::Point,
        KindWord::Git,
    ];

    /// Give the word as a link writes it.
    /// # Returns
    /// The word, such as `task`.
    /// # Examples
    /// ```
    /// use gossil::wikilink::KindWord;
    /// assert_eq!(KindWord::Checkin.as_str(), "checkin");
    /// ```
    pub fn as_str(self) -> &'static str {
        match self {
            KindWord::Task => "task",
            KindWord::Artifact => "artifact",
            KindWord::Change => "change",
            KindWord::Checkin => "checkin",
            KindWord::Point => "point",
            KindWord::Git => "git",
        }
    }

    /// Find the kind word that a prefix spells, in lower case only.
    ///
    /// A resolver calls it on [`Wikilink::prefix`] to tell a kind word from `main` and from the
    /// name of a compartment (WKL-02), also when [`Wikilink::parsed`] holds a refusal.
    /// # Arguments
    /// * `prefix` - The text before the first `:` of a target.
    /// # Returns
    /// The kind word, or `None` for each other prefix, such as `Task`, which is not in lower case.
    /// # Examples
    /// ```
    /// use gossil::wikilink::KindWord;
    /// assert_eq!(KindWord::of("task"), Some(KindWord::Task));
    /// assert_eq!(KindWord::of("Task"), None);
    /// assert_eq!(KindWord::of("main"), None);
    /// ```
    pub fn of(prefix: &str) -> Option<KindWord> {
        KindWord::ALL
            .into_iter()
            .find(|word| word.as_str() == prefix)
    }
}

/// Say why a name of a compartment can never be the prefix of a link, by the syntax of [`parse`].
///
/// The parser ends a target at `]]`, and starts a new link at a later `[[`. It drops each `[`
/// right after the opening `[[`. It takes the label after the first `|`, the anchor after the
/// first `#`, and the prefix before the first `:`. A prefix that holds `/` is no prefix, so the
/// text before the `:` is a path. A name with none of these forms comes back from
/// `[[NAME:x.md]]` as the prefix, as written. The name must also have no white space at its ends
/// and no line break, which the caller checks.
/// # Arguments
/// * `name` - The name of a compartment.
/// # Returns
/// The reason, or `None` when a link can use the name as its prefix.
/// # Examples
/// ```
/// use gossil::wikilink::prefix_syntax;
/// assert_eq!(prefix_syntax("agent"), None);
/// assert_eq!(prefix_syntax("a]b[c"), None);
/// assert!(prefix_syntax("a:b").is_some());
/// assert!(prefix_syntax("[a").is_some());
/// ```
pub fn prefix_syntax(name: &str) -> Option<&'static str> {
    if name.contains([':', '|', '#', '/']) {
        Some("holds :, |, # or /, which a wikilink reads as syntax")
    } else if name.starts_with('[') || name.contains("[[") {
        Some("starts with [ or holds [[, which a wikilink reads as the start of a link")
    } else if name.contains("]]") {
        Some("holds ]], which ends a wikilink")
    } else {
        None
    }
}

/// The part that a path names (WKL-02).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathPart<'a> {
    /// No prefix, so the path searches the code and each native compartment.
    Any,
    /// The prefix `main`, in lower case only, which names the code.
    Main,
    /// Any other prefix, which names a native compartment by its exact name. The resolver refuses a
    /// name that no compartment has, the empty name of `[[:x.md]]` included.
    Named(&'a str),
}

/// What a link names, as the text alone tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target<'a> {
    /// A target of a kind word, such as `task:ID`. The body is not checked here.
    Entity {
        /// The kind word.
        kind: KindWord,
        /// The text after the first `:`, not empty.
        body: &'a str,
    },
    /// A path in the code or in a native compartment.
    Path {
        /// The part that the prefix names.
        part: PathPart<'a>,
        /// The path as written, not empty. It is not simplified here.
        path: &'a str,
        /// True for a path with no prefix that starts with `./` or `../`, which is relative to the
        /// folder of the working file that holds the link (WKL-03).
        relative: bool,
    },
}

/// Why a target names nothing, whatever the SQLite file holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The target holds a line break (WKL-01).
    LineBreak,
    /// The target, or its body after the prefix, is empty, as in `[[task:]]` and `[[#Next steps]]`
    /// (WKL-02).
    Empty,
    /// A path starts with `/` (WKL-03). The suggestion is the target without the leading `/`, when
    /// that target names the same path of the same part.
    LeadingSlash {
        /// The target to write instead, such as `x.md` for `/x.md`.
        suggestion: Option<String>,
    },
    /// A path after a prefix starts with `./` or `../`, as in `[[main:./x.md]]`, but such a path is
    /// always from the root (WKL-03).
    RelativeAfterPrefix,
}

impl fmt::Display for Refusal {
    /// Write the reason in the words that a command prints.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::LineBreak => f.write_str("the target holds a line break"),
            Refusal::Empty => f.write_str("the target is empty"),
            Refusal::LeadingSlash { suggestion: Some(form) } => write!(
                f,
                "a path is from the root of the working copy and never starts with /; write [[{form}]]"
            ),
            Refusal::LeadingSlash { suggestion: None } => {
                f.write_str("a path is from the root of the working copy and never starts with /")
            }
            Refusal::RelativeAfterPrefix => f.write_str(
                "a path after a prefix is from the root of the working copy, so it may not start with ./ or ../",
            ),
        }
    }
}

/// One wikilink of a Markdown text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wikilink<'a> {
    /// The byte offset of `[[` in the text, also for an embed.
    pub offset: usize,
    /// The number of the row of text that holds `[[`, from 1. `\n`, `\r\n` and `\r` each end a row.
    pub line: usize,
    /// The column of `[[` in its row, from 1, in Unicode scalar values.
    pub column: usize,
    /// The link as written, with the `!` of an embed.
    pub written: &'a str,
    /// A link or an embed.
    pub kind: LinkKind,
    /// The target, with its anchor. It is the text between `[[` and the first pipe or `]]`, with the
    /// ASCII spaces at both ends trimmed. In a table cell, one `\` before the pipe is dropped first.
    pub target: &'a str,
    /// The text between the first pipe and `]]` as written, or `None` with no pipe. It is a raw slice
    /// of the text, so smart punctuation and entities stay as written.
    pub label: Option<&'a str>,
    /// The text after the first `#` of the target, or `None` with no `#`. It is not checked against
    /// the headings of the target (WKL-07).
    pub anchor: Option<&'a str>,
    /// The text before the first `:` of the target without its anchor, when that text holds no `/`,
    /// or `None`. A kind word and `main` are prefixes too. By WKL-02 a resolver checks a prefix that
    /// is no kind word and not `main` against the names of the native compartments first, before it
    /// reads [`Wikilink::parsed`], so that `[[https://example.org]]` is refused for its prefix.
    pub prefix: Option<&'a str>,
    /// The prefix and the body of the target, or the reason that the target names nothing.
    pub parsed: Result<Target<'a>, Refusal>,
}

/// Find each wikilink of a Markdown text.
///
/// The text is read by pulldown-cmark with [`Options::all`]. Each link that it gives as a link or an
/// image of type `WikiLink` is a link here, in the order of the text.
/// # Arguments
/// * `markdown` - The Markdown text.
/// # Returns
/// Each link, with a [`Refusal`] in [`Wikilink::parsed`] for a target that names nothing.
/// # Examples
/// ```
/// use gossil::wikilink::{parse, PathPart, Target};
/// let links = parse("See [[agent:.agents/plan.md#Next steps|the plan]] and `[[task:x]]`.");
/// assert_eq!(links.len(), 1);
/// let link = &links[0];
/// assert_eq!((link.line, link.column, link.offset), (1, 5, 4));
/// assert_eq!(link.target, "agent:.agents/plan.md#Next steps");
/// assert_eq!(link.label, Some("the plan"));
/// assert_eq!(link.anchor, Some("Next steps"));
/// assert_eq!(
///     link.parsed,
///     Ok(Target::Path { part: PathPart::Named("agent"), path: ".agents/plan.md", relative: false })
/// );
/// ```
pub fn parse(markdown: &str) -> Vec<Wikilink<'_>> {
    let mut rows = RowStarts::of(markdown);
    let mut cells = 0usize;
    let mut links = Vec::new();
    for (event, range) in Parser::new_ext(markdown, Options::all()).into_offset_iter() {
        let kind = match event {
            Event::Start(Tag::TableCell) => {
                cells += 1;
                continue;
            }
            Event::End(TagEnd::TableCell) => {
                cells = cells.saturating_sub(1);
                continue;
            }
            Event::Start(Tag::Link {
                link_type: LinkType::WikiLink { .. },
                ..
            }) => LinkKind::Link,
            Event::Start(Tag::Image {
                link_type: LinkType::WikiLink { .. },
                ..
            }) => LinkKind::Embed,
            _ => continue,
        };
        let in_cell = cells > 0;
        let written = markdown.get(range.clone());
        links.extend(
            written.and_then(|w| split_link(markdown, &mut rows, range.start, w, kind, in_cell)),
        );
    }
    links
}

/// Split the text of one link into its parts.
/// # Arguments
/// * `markdown` - The whole text, for the position.
/// * `rows` - The start of each row of the text.
/// * `start` - The byte offset of the link, at its `!` for an embed.
/// * `written` - The link as written.
/// * `kind` - A link or an embed.
/// * `in_cell` - Whether the link is in a table cell.
/// # Returns
/// The link, or `None` when the text does not have the form `[[...]]`, which pulldown-cmark 0.13.6
/// never gives.
fn split_link<'a>(
    markdown: &'a str,
    rows: &mut RowStarts,
    start: usize,
    written: &'a str,
    kind: LinkKind,
    in_cell: bool,
) -> Option<Wikilink<'a>> {
    let bang = usize::from(kind == LinkKind::Embed);
    let inner = written
        .get(bang..)?
        .strip_prefix("[[")?
        .strip_suffix("]]")?;
    let (mut raw_target, label) = match inner.split_once('|') {
        Some((target, label)) => (target, Some(label)),
        None => (inner, None),
    };
    // In a table cell a pipe must be written as `\|`, and the parser keeps the `\` in the target.
    if in_cell && label.is_some() {
        raw_target = raw_target.strip_suffix('\\').unwrap_or(raw_target);
    }
    let target = raw_target.trim_matches(' ');
    let offset = start + bang;
    let (line, column) = rows.position(markdown, offset);
    let parts = split_target(target);
    Some(Wikilink {
        offset,
        line,
        column,
        written,
        kind,
        target,
        label,
        anchor: parts.anchor,
        prefix: parts.prefix,
        parsed: parts.parsed,
    })
}

/// The parts of a target.
struct Parts<'a> {
    /// The text after the first `#`.
    anchor: Option<&'a str>,
    /// The text before the first `:` with no `/` in it.
    prefix: Option<&'a str>,
    /// The target without its anchor, or the reason that it names nothing.
    parsed: Result<Target<'a>, Refusal>,
}

/// Split a target into its anchor, its prefix and its body (WKL-02, WKL-03).
/// # Arguments
/// * `target` - The trimmed target, with its anchor.
/// # Returns
/// The parts of the target.
fn split_target(target: &str) -> Parts<'_> {
    let (rest, anchor) = match target.split_once('#') {
        Some((rest, anchor)) => (rest, Some(anchor)),
        None => (target, None),
    };
    let (prefix, body) = match rest.split_once(':') {
        Some((prefix, body)) if !prefix.contains('/') => (Some(prefix), body),
        _ => (None, rest),
    };
    let parsed = if target.contains(['\n', '\r']) {
        Err(Refusal::LineBreak)
    } else if body.is_empty() {
        Err(Refusal::Empty)
    } else {
        match prefix.map(|p| (p, KindWord::of(p))) {
            Some((_, Some(kind))) => Ok(Target::Entity { kind, body }),
            Some(("main", None)) => path_target(prefix, PathPart::Main, body, anchor),
            Some((name, None)) => path_target(prefix, PathPart::Named(name), body, anchor),
            None => path_target(None, PathPart::Any, body, anchor),
        }
    };
    Parts {
        anchor,
        prefix,
        parsed,
    }
}

/// Check the form of a path (WKL-03).
/// # Arguments
/// * `prefix` - The prefix as written, or `None`.
/// * `part` - The part that the prefix names.
/// * `path` - The path, not empty.
/// * `anchor` - The anchor, for the suggestion of a refusal.
/// # Returns
/// The path target.
/// # Errors
/// Refuses a path that starts with `/`, and a path after a prefix that starts with `./` or `../`.
fn path_target<'a>(
    prefix: Option<&str>,
    part: PathPart<'a>,
    path: &'a str,
    anchor: Option<&str>,
) -> Result<Target<'a>, Refusal> {
    if let Some(stripped) = path.strip_prefix('/') {
        let stripped = stripped.trim_start_matches('/');
        let mut form = prefix.map(|p| format!("{p}:")).unwrap_or_default();
        form.push_str(stripped);
        if let Some(anchor) = anchor {
            form.push('#');
            form.push_str(anchor);
        }
        // Offer the form only when it names the same path of the same part. `[[/a:b.md]]` without
        // its `/` would read the prefix `a`, and `[[/./x.md]]` would be relative.
        let same = matches!(
            split_target(&form).parsed,
            Ok(Target::Path { part: p, path: q, relative: false }) if p == part && q == stripped
        );
        return Err(Refusal::LeadingSlash {
            suggestion: same.then_some(form),
        });
    }
    let relative = path.starts_with("./") || path.starts_with("../");
    if relative && part != PathPart::Any {
        return Err(Refusal::RelativeAfterPrefix);
    }
    Ok(Target::Path {
        part,
        path,
        relative,
    })
}

/// The byte offset of the start of each row of a text, and the last position that it gave.
struct RowStarts {
    /// The start of each row, the first at 0.
    starts: Vec<usize>,
    /// The row, the byte offset and the column of the last position, so that the links of one long
    /// row cost time linear in the row, and not quadratic.
    last: (usize, usize, usize),
}

impl RowStarts {
    /// Find the rows of a text. `\n`, `\r\n` and `\r` each end a row, as in CommonMark.
    /// # Arguments
    /// * `text` - The text.
    /// # Returns
    /// The start of each row, the first at 0.
    fn of(text: &str) -> RowStarts {
        let bytes = text.as_bytes();
        let mut starts = vec![0];
        let mut at = 0;
        while at < bytes.len() {
            match bytes[at] {
                b'\r' if bytes.get(at + 1) == Some(&b'\n') => {
                    at += 2;
                    starts.push(at);
                }
                b'\r' | b'\n' => {
                    at += 1;
                    starts.push(at);
                }
                _ => at += 1,
            }
        }
        RowStarts {
            starts,
            last: (1, 0, 1),
        }
    }

    /// Give the row and the column of a byte offset, both from 1.
    /// # Arguments
    /// * `text` - The text that the rows come from.
    /// * `offset` - A byte offset at a character boundary.
    /// # Returns
    /// The row and the column, in Unicode scalar values.
    fn position(&mut self, text: &str, offset: usize) -> (usize, usize) {
        let row = self.starts.partition_point(|&start| start <= offset);
        let (last_row, last_offset, last_column) = self.last;
        // pulldown-cmark gives the links in the order of the text, so count from the last link of
        // the row when there is one before this offset.
        let (from, column) = if row == last_row && last_offset <= offset {
            (last_offset, last_column)
        } else {
            (self.starts[row - 1], 1)
        };
        let column = column + text.get(from..offset).map_or(0, |s| s.chars().count());
        self.last = (row, offset, column);
        (row, column)
    }
}

#[cfg(test)]
#[path = "../tests/support/wikilink.rs"]
mod tests;
