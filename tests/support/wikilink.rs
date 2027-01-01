//! Hold the cases of slice 1 of the wikilinks amendment. They are WKL-T01, the parse part of
//! WKL-T02 and WKL-T11, with the parse rules of WKL-03.
use super::*;

/// Parse a text that must hold exactly one link, and give it.
/// # Arguments
/// * `text` - The Markdown text.
/// # Returns
/// The one link.
fn one(text: &str) -> Wikilink<'_> {
    let links = parse(text);
    assert_eq!(links.len(), 1, "{text:?} gave {links:?}");
    links.into_iter().next().unwrap()
}

/// A path target of a part.
/// # Arguments
/// * `part` - The part.
/// * `path` - The path.
/// * `relative` - Whether the path is relative to the folder of the source.
/// # Returns
/// The parse result of such a target.
fn path<'a>(part: PathPart<'a>, path: &'a str, relative: bool) -> Result<Target<'a>, Refusal> {
    Ok(Target::Path {
        part,
        path,
        relative,
    })
}

/// WKL-T01: each row of the table of WKL-01 that gives a link gives it with its target.
#[test]
fn wkl_t01_the_links_of_the_table() {
    let link = one("[[x.md]]");
    assert_eq!(
        (link.kind, link.target, link.written),
        (LinkKind::Link, "x.md", "[[x.md]]")
    );
    assert_eq!(link.parsed, path(PathPart::Any, "x.md", false));

    let embed = one("![[img.png]]");
    assert_eq!(
        (embed.kind, embed.target, embed.written),
        (LinkKind::Embed, "img.png", "![[img.png]]")
    );
    assert_eq!(
        (embed.offset, embed.line, embed.column),
        (1, 1, 2),
        "the position is that of [["
    );

    let inner = one("[[a [[b]] c]]");
    assert_eq!((inner.target, inner.offset, inner.column), ("b", 4, 5));

    assert_eq!(
        one("[[ a.md ]]").target,
        "a.md",
        "the spaces at both ends are trimmed"
    );
    assert_eq!(
        one("[[\tx.md ]]").target,
        "\tx.md",
        "only the space U+0020 is trimmed, so a tab stays"
    );

    let broken = one("[[a\nb]]");
    assert_eq!(broken.target, "a\nb");
    assert_eq!(broken.parsed, Err(Refusal::LineBreak));

    let entity = one("[[a&amp;b]]");
    assert_eq!(entity.target, "a&amp;b", "no entity is decoded");
    assert_eq!(entity.parsed, path(PathPart::Any, "a&amp;b", false));
}

/// WKL-T01: each row of the table of WKL-01 that gives no link gives none.
#[test]
fn wkl_t01_the_texts_that_hold_no_link() {
    for text in [
        "[[]]",
        "`[[c.md]]`",
        "``` md\n[[f.md]]\n```\n",
        "~~~\n[[f.md]]\n~~~\n",
        "    [[i.md]]\n",
        "$[[m.md]]$",
        "$$\n[[m.md]]\n$$\n",
        "---\nx: [[meta.md]]\n---\n",
        "<!-- [[c.md]] -->",
        "\\[[x.md]]",
        "[[x.md\\]]",
    ] {
        assert_eq!(parse(text), Vec::new(), "{text:?}");
    }
}

/// WKL-T01: the facts of the pipe, in a paragraph and in a table cell.
#[test]
fn wkl_t01_the_facts_of_the_pipe() {
    let three = one("[[a|b|c]]");
    assert_eq!((three.target, three.label), ("a", Some("b|c")));

    let escaped = one("[[a\\|b|c]]");
    assert_eq!(
        (escaped.target, escaped.label),
        ("a\\", Some("b|c")),
        "a backslash escapes no pipe"
    );

    let empty = one("[[x|]]");
    assert_eq!((empty.target, empty.label), ("x", Some("")));

    assert_eq!(one("[[x]]").label, None);

    assert_eq!(
        parse("| h |\n|---|\n| [[u.md|M]] |\n"),
        Vec::new(),
        "the pipe ends the cell"
    );

    let table = "| h | i |\n|---|---|\n| a | [[t.md\\|L]] |\n";
    let cell = one(table);
    assert_eq!(
        (cell.target, cell.label),
        ("t.md", Some("L")),
        "the backslash before the pipe is dropped"
    );
    assert_eq!((cell.line, cell.column), (3, 7));

    let spaced = one("| h |\n|---|\n| [[t.md \\|L]] |\n");
    assert_eq!(
        spaced.target, "t.md",
        "the backslash is dropped before the trim"
    );

    let header = one("| [[h.md\\|H]] |\n|---|\n");
    assert_eq!(
        header.target, "h.md",
        "a cell of the header row is a table cell too"
    );

    let plain = one("| h |\n|---|\n| [[a\\\\]] |\n");
    assert_eq!(
        plain.target, "a\\\\",
        "with no pipe no backslash is dropped"
    );
}

/// The target is the raw slice of the text. pulldown-cmark 0.13.6 drops a backslash at the start of
/// its own target when an ASCII punctuation character follows it, and decodes no other escape, so
/// the raw slice keeps that backslash.
#[test]
fn a_leading_backslash_escape_stays_in_the_target() {
    let escaped = one("[[\\#x]]");
    assert_eq!((escaped.target, escaped.anchor), ("\\#x", Some("x")));
    assert_eq!(crate_target("\\#x"), "#x");
    assert_eq!(one("[[a\\`b]]").target, "a\\`b");
    assert_eq!(one("[[\\a]]").target, "\\a");
}

/// pulldown-cmark 0.13.6 reads `[[^n]note.md]]` as one wikilink, and drops `^n]` from its own target,
/// as the start of a footnote reference. The raw slice of WKL-01 keeps it, so Gossil and the terminal
/// of Gest find the same link and name other targets. A backslash before `]]` keeps the link open.
#[test]
fn the_crate_drops_a_footnote_start_from_its_target() {
    let footnote = one("x [[^n]note.md]]");
    assert_eq!(
        (footnote.target, footnote.offset, footnote.parsed.is_ok()),
        ("^n]note.md", 2, true)
    );
    assert_eq!(
        reference("x [[^n]note.md]]"),
        [("note.md".to_owned(), false)]
    );
    assert_eq!(one("[[^ab]task:x]]").prefix, Some("^ab]task"));
    assert_eq!(one("[[^]x]]").target, "^]x");

    let bracket = one("[[a\\]]b]]");
    assert_eq!((bracket.target, bracket.written), ("a\\]]b", "[[a\\]]b]]"));
}

/// WKL-T01: the line number, the column and the byte offset of each link.
#[test]
fn wkl_t01_the_position_of_each_link() {
    let text = "The plan for the parser is [[agent:.agents/plan.md|the agent's plan]].\n\
                The work is [[task:lpswkmnopqrstuvwxyzklmnopqrstuvw]], which started at [[checkin:3f9a01c2d4e5]].\n";
    let links = parse(text);
    let places: Vec<_> = links.iter().map(|l| (l.line, l.column)).collect();
    assert_eq!(
        places,
        [(1, 28), (2, 13), (2, 73)],
        "the positions of the example of WKL-12"
    );
    for link in &links {
        assert_eq!(&text[link.offset..link.offset + 2], "[[");
    }

    let crlf = parse("a\r\nb\rc\n\n  é ![[x]] [[y]]");
    let places: Vec<_> = crlf.iter().map(|l| (l.line, l.column, l.offset)).collect();
    assert_eq!(
        places,
        [(5, 6, 14), (5, 12, 20)],
        "CRLF and CR end a row, and é is one column"
    );
}

/// WKL-T01: a link in a heading, a list, a quote, a footnote and the text of another link is a link,
/// and a nested link gives only the inner link.
#[test]
fn wkl_t01_links_in_other_blocks() {
    let text = "# H [[h.md]]\n\n- [[li.md]]\n\n> [[q.md]]\n\n[^1]\n\n[^1]: [[fn.md]]\n\n[see [[in.md]]](u)\n\n[[a|[[b]]]]\n";
    let targets: Vec<_> = parse(text).iter().map(|l| l.target).collect();
    assert_eq!(targets, ["h.md", "li.md", "q.md", "fn.md", "in.md", "b"]);
}

/// WKL-T02, the parse part, checks that the first `:` with no `/` before it ends a prefix.
#[test]
fn wkl_t02_the_prefix() {
    let bare = one("[[docs/a:b.md]]");
    assert_eq!(
        (bare.prefix, bare.parsed),
        (None, path(PathPart::Any, "docs/a:b.md", false))
    );

    let named = one("[[a:b.md]]");
    assert_eq!(
        (named.prefix, named.parsed),
        (Some("a"), path(PathPart::Named("a"), "b.md", false))
    );

    let main = one("[[main:a:b.md]]");
    assert_eq!(
        (main.prefix, main.parsed),
        (Some("main"), path(PathPart::Main, "a:b.md", false))
    );

    let url = one("[[https://example.org]]");
    assert_eq!(
        url.prefix,
        Some("https"),
        "the resolver refuses the prefix https first"
    );
    assert!(matches!(
        url.parsed,
        Err(Refusal::LeadingSlash { .. }) | Ok(_)
    ));

    let task = one("[[task:lpsw:x/y]]");
    assert_eq!(
        task.parsed,
        Ok(Target::Entity {
            kind: KindWord::Task,
            body: "lpsw:x/y"
        })
    );
    for (word, kind) in ["task", "artifact", "change", "checkin", "point", "git"]
        .iter()
        .zip(KindWord::ALL)
    {
        let text = format!("[[{word}:ab]]");
        assert_eq!(one(&text).parsed, Ok(Target::Entity { kind, body: "ab" }));
        assert_eq!(kind.as_str(), *word);
    }
    for upper in ["Task", "TASK", "Main", "MAIN"] {
        let text = format!("[[{upper}:x.md]]");
        assert_eq!(
            one(&text).parsed,
            path(PathPart::Named(upper), "x.md", false),
            "{upper} is no kind word"
        );
    }
    let empty_name = one("[[:x.md]]");
    assert_eq!(
        (empty_name.prefix, empty_name.parsed),
        (Some(""), path(PathPart::Named(""), "x.md", false))
    );
}

/// The parse part of WKL-03 reads a relative path, a leading `/` and a relative path after a prefix.
#[test]
fn wkl_03_the_form_of_a_path() {
    assert_eq!(
        one("[[notes.md]]").parsed,
        path(PathPart::Any, "notes.md", false)
    );
    assert_eq!(
        one("[[./notes.md]]").parsed,
        path(PathPart::Any, "./notes.md", true)
    );
    assert_eq!(
        one("[[../../x.md]]").parsed,
        path(PathPart::Any, "../../x.md", true)
    );
    assert_eq!(
        one("[[..]]").parsed,
        path(PathPart::Any, "..", false),
        "the resolver simplifies it"
    );
    assert_eq!(
        one("[[main:./x.md]]").parsed,
        Err(Refusal::RelativeAfterPrefix)
    );
    assert_eq!(
        one("[[agent:../x.md]]").parsed,
        Err(Refusal::RelativeAfterPrefix)
    );

    for (text, suggestion) in [
        ("[[/x.md]]", Some("x.md")),
        ("[[//x.md#S|L]]", Some("x.md#S")),
        ("[[main:/x.md]]", Some("main:x.md")),
        ("[[agent:/a:b.md]]", Some("agent:a:b.md")),
        ("[[/a:b.md]]", None),
        ("[[/./x.md]]", None),
        ("[[/../x.md]]", None),
        ("[[main:/./x.md]]", None),
        ("[[/]]", None),
    ] {
        let suggestion = suggestion.map(str::to_owned);
        assert_eq!(
            one(text).parsed,
            Err(Refusal::LeadingSlash { suggestion }),
            "{text}"
        );
    }
}

/// WKL-T11: the anchor, the label, and the empty targets.
#[test]
fn wkl_t11_the_anchor_and_the_label() {
    let anchored = one("[[agent:.agents/plan.md#Next steps]]");
    assert_eq!(anchored.anchor, Some("Next steps"));
    assert_eq!(
        anchored.parsed,
        path(PathPart::Named("agent"), ".agents/plan.md", false)
    );

    let labelled = one("[[agent:.agents/plan.md#Next steps|plan]]");
    assert_eq!(
        (labelled.anchor, labelled.label),
        (Some("Next steps"), Some("plan"))
    );

    let raw = one("[[x.md|it's -- \"done\"]]");
    assert_eq!(
        raw.label,
        Some("it's -- \"done\""),
        "the label keeps its plain quotes and dashes"
    );

    let marked = one("[[x.md|*em* `c` &amp;]]");
    assert_eq!(marked.label, Some("*em* `c` &amp;"));

    let wrapped = one("[[x.md|the\nlabel]]");
    assert_eq!(
        (wrapped.label, wrapped.parsed.is_ok()),
        (Some("the\nlabel"), true)
    );

    let hashes = one("[[a#b#c]]");
    assert_eq!(
        (hashes.anchor, hashes.parsed),
        (Some("b#c"), path(PathPart::Any, "a", false))
    );

    let colon_in_anchor = one("[[a.md#x:y]]");
    assert_eq!(
        (colon_in_anchor.prefix, colon_in_anchor.anchor),
        (None, Some("x:y"))
    );

    for text in [
        "[[task:]]",
        "[[main:]]",
        "[[#Next steps]]",
        "[[ ]]",
        "[[agent:#x]]",
    ] {
        assert_eq!(one(text).parsed, Err(Refusal::Empty), "{text}");
    }
}

/// The words of each refusal.
#[test]
fn each_refusal_has_its_words() {
    let words = [
        (Refusal::LineBreak, "the target holds a line break"),
        (Refusal::Empty, "the target is empty"),
        (
            Refusal::LeadingSlash {
                suggestion: Some("x.md".into()),
            },
            "a path is from the root of the working copy and never starts with /; write [[x.md]]",
        ),
        (
            Refusal::LeadingSlash { suggestion: None },
            "a path is from the root of the working copy and never starts with /",
        ),
        (
            Refusal::RelativeAfterPrefix,
            "a path after a prefix is from the root of the working copy, so it may not start with ./ or ../",
        ),
    ];
    for (refusal, text) in words {
        assert_eq!(refusal.to_string(), text);
    }
}

/// The links of one long row cost time linear in the row. In review, a debug build took about 21 s
/// for these 400,000 links when it counted the characters from the start of the row for each link.
/// The count from the last link took 0.6 s.
#[test]
fn the_links_of_one_long_row_cost_linear_time() {
    let text = "[[a]] é ".repeat(400_000);
    let started = std::time::Instant::now();
    let links = parse(&text);
    let took = started.elapsed();
    assert_eq!(links.len(), 400_000);
    let last = links.last().unwrap();
    assert_eq!((last.line, last.column), (1, 399_999 * 8 + 1));
    assert!(took.as_secs() < 5, "took {took:?}");
}

/// A small generator of pseudo-random numbers, so that the property test needs no crate.
struct XorShift(u64);

impl XorShift {
    /// Give the next number.
    /// # Returns
    /// A number below `bound`.
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }
}

/// The splitting rules hold for random texts. Each link of pulldown-cmark is a link here, in its
/// order, at a `[[`. It has the target before the first pipe, the label after it, and the position of
/// its offset.
#[test]
fn the_splitting_rules_hold_for_random_texts() {
    const PIECES: [&str; 26] = [
        "[[",
        "]]",
        "[[",
        "]]",
        "![[",
        "]] ",
        "[",
        "]",
        "|",
        "\\",
        "\\|",
        "#",
        ":",
        "/",
        "./",
        "a",
        "b.md",
        " ",
        "\n",
        "\r\n",
        "!",
        "`",
        "| x |\n|---|\n| ",
        "> ",
        "é",
        "main:",
    ];
    let mut random = XorShift(0x9e37_79b9_7f4a_7c15);
    let mut seen = 0;
    for _ in 0..20_000 {
        let mut text = String::new();
        for _ in 0..random.below(16) {
            text.push_str(PIECES[random.below(PIECES.len())]);
        }
        let expected = reference(&text);
        let links = parse(&text);
        assert_eq!(links.len(), expected.len(), "{text:?}");
        for (link, (dest, in_cell)) in links.iter().zip(expected) {
            seen += 1;
            assert_eq!(&text[link.offset..link.offset + 2], "[[", "{text:?}");
            let bang = usize::from(link.kind == LinkKind::Embed);
            let start = link.offset - bang;
            assert_eq!(
                &text[start..start + link.written.len()],
                link.written,
                "{text:?}"
            );
            let inner = &link.written[bang + 2..link.written.len() - 2];
            let (raw, label) = match inner.split_once('|') {
                Some((raw, label)) => (raw, Some(label)),
                None => (inner, None),
            };
            if raw.contains(['\n', '\r']) {
                // The crate drops the spaces at the ends of each row of text, and the target is refused.
                assert_eq!(link.parsed, Err(Refusal::LineBreak), "{text:?}");
            } else {
                assert_eq!(
                    crate_target(raw),
                    dest,
                    "the raw target is the target of the parser: {text:?}"
                );
            }
            assert_eq!(link.label, label);
            let cut = if in_cell && label.is_some() {
                raw.strip_suffix('\\').unwrap_or(raw)
            } else {
                raw
            };
            assert_eq!(link.target, cut.trim_matches(' '), "{text:?}");
            let before = &text[..link.offset];
            let row = before.matches(['\n', '\r']).count() - before.matches("\r\n").count() + 1;
            let start = before.rfind(['\n', '\r']).map_or(0, |at| at + 1);
            assert_eq!(
                (link.line, link.column),
                (row, before[start..].chars().count() + 1),
                "{text:?}"
            );
        }
    }
    assert!(seen > 1000, "the generator gave only {seen} links");
}

/// The target that pulldown-cmark 0.13.6 gives for a raw target. It differs from the raw slice in
/// two cases. It drops a backslash at the start of the target when an ASCII punctuation character
/// follows it. And it drops a start `^LABEL]`, with a LABEL that is not empty, as the start of a
/// footnote reference. It keeps each other byte.
/// # Arguments
/// * `raw` - The raw target.
/// # Returns
/// The target of the crate.
fn crate_target(raw: &str) -> &str {
    if let Some(rest) = raw.strip_prefix('\\')
        && rest.starts_with(|c: char| c.is_ascii_punctuation())
    {
        return rest;
    }
    if let Some(rest) = raw.strip_prefix('^')
        && let Some(end) = rest.find(']')
        && end > 0
    {
        return &rest[end + 1..];
    }
    raw
}

/// The target of each wikilink of pulldown-cmark, and whether it is in a table cell.
/// # Arguments
/// * `text` - The Markdown text.
/// # Returns
/// Each target, in order.
fn reference(text: &str) -> Vec<(String, bool)> {
    let mut cells = 0usize;
    let mut found = Vec::new();
    for event in Parser::new_ext(text, Options::all()) {
        match event {
            Event::Start(Tag::TableCell) => cells += 1,
            Event::End(TagEnd::TableCell) => cells -= 1,
            Event::Start(
                Tag::Link {
                    link_type: LinkType::WikiLink { .. },
                    dest_url,
                    ..
                }
                | Tag::Image {
                    link_type: LinkType::WikiLink { .. },
                    dest_url,
                    ..
                },
            ) => found.push((dest_url.into_string(), cells > 0)),
            _ => {}
        }
    }
    found
}

/// A name of a compartment that [`prefix_syntax`] accepts comes back from a link, an embed and a
/// link in a table cell as the prefix, as written, and each name that it refuses does not. The names
/// put each printable ASCII character, and each pair of brackets, at the start, in the middle and at
/// the end of a name.
#[test]
fn prefix_syntax_refuses_exactly_the_names_that_no_link_gives_as_its_prefix() {
    let mut marks: Vec<String> = (b'!'..=b'~')
        .map(|byte| char::from(byte).to_string())
        .collect();
    marks.extend(["[[", "]]", "[]", "][", "\\|", "é"].map(str::to_owned));
    let mut names = Vec::new();
    for mark in &marks {
        names.extend([
            mark.clone(),
            format!("{mark}a"),
            format!("a{mark}"),
            format!("a{mark}b"),
        ]);
    }
    let mut wrong = Vec::new();
    for name in &names {
        let texts = [
            format!("see [[{name}:x.md]] here\n"),
            format!("see ![[{name}:x.md]] here\n"),
            format!("| h |\n|---|\n| [[{name}:x.md\\|l]] |\n"),
        ];
        let linked = texts.iter().all(|text| {
            let links = parse(text);
            links.len() == 1 && links[0].prefix == Some(name.as_str())
        });
        if prefix_syntax(name).is_none() != linked {
            wrong.push(format!("{name:?}: {:?}", prefix_syntax(name)));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
