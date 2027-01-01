# Wikilinks

The `gossil::wikilink` module finds the wikilinks of a Markdown text and splits each one into its parts.
A wikilink is text such as `[[agent:.agents/plan.md#Next steps|the plan]]`, and an embed is the same
text after `!`. The module reads no SQLite file and does no I/O. The command `gos v links` calls it, on
a Markdown working file or on the text of a task, an artifact or a change. The command then reads the
SQLite file to find the task, the check-in or the working file that each link names, as the [command
reference](cli.md#list-the-wikilinks-of-the-working-files) says. Before a public commit, the check
`gos v links --private` lists each link in the working files of the code that names a private thing.

`gossil::wikilink` builds slice 1 of `wikilinks-amendment.md` of the specification. It holds the
rules WKL-01 and WKL-07, and the parse parts of WKL-02 and WKL-03.

## Find the links of a text

`parse(markdown)` returns a `Vec<Wikilink>`, one entry for each link, in the order of the text.

```rust
use gossil::wikilink::{parse, PathPart, Target};

let links = parse("See [[agent:.agents/plan.md#Next steps|the plan]] and `[[task:x]]`.");
assert_eq!(links.len(), 1);
let link = &links[0];
assert_eq!((link.line, link.column, link.offset), (1, 5, 4));
assert_eq!(link.label, Some("the plan"));
assert_eq!(link.anchor, Some("Next steps"));
assert_eq!(
    link.parsed,
    Ok(Target::Path { part: PathPart::Named("agent"), path: ".agents/plan.md", relative: false })
);
```

The parser is pulldown-cmark 0.13.6 with `Options::all()`, the options of the terminal of Gest. So a link
that the terminal of Gest shows is a link here. A code span, a code block, math, a metadata block and an
HTML comment hold no link. The text `[[a [[b]] c]]` holds only the link `[[b]]`.

## Read the parts of a link

A `Wikilink` has these fields:

| Field | Value |
|---|---|
| `offset` | The byte offset of `[[`, also for an embed |
| `line`, `column` | The row and the column of `[[`, both from 1; the column counts Unicode scalar values |
| `written` | The link as written, with the `!` of an embed |
| `kind` | `LinkKind::Link` or `LinkKind::Embed` |
| `target` | The text before the first pipe or `]]`, with the ASCII spaces at both ends trimmed |
| `label` | The text after the first pipe as written, or `None` |
| `anchor` | The text after the first `#` of the target, or `None` |
| `prefix` | The text before the first `:` of the target without its anchor, when that text holds no `/`, or `None` |
| `parsed` | A `Target`, or the `Refusal` of a target that names nothing |

The rows end at `\n`, `\r\n` and `\r`, as in CommonMark. In a table cell, a pipe is written as `\|`, and
the module drops that `\` from the target.

A `Target` is one of two kinds:

- **`Target::Entity`** holds a kind word and its body, as in `task:ID`. The kind words are `task`,
  `artifact`, `change`, `checkin`, `point` and `git`, in lower case only.
- **`Target::Path`** holds a part and a path. The part is `PathPart::Any` with no prefix,
  or `PathPart::Main` for `main:`. Each other prefix gives `PathPart::Named`, which names a native
  compartment by its exact name.

A path with no prefix that starts with `./` or `../` is relative to the folder of the working file that
holds the link. Each other path starts at the root of the working copy.

## The refusals that no SQLite file can change

`parsed` holds a `Refusal` for a target that names nothing, whatever the SQLite file holds:

| Refusal | Example |
|---|---|
| `LineBreak` | A target that holds a line break |
| `Empty` | `[[task:]]` and `[[#Next steps]]` |
| `LeadingSlash` | `[[/x.md]]`, with the suggestion `x.md` |
| `RelativeAfterPrefix` | `[[main:./x.md]]` |

`LeadingSlash` gives a suggestion only when the target without its `/` names the same path of the same
part. So `[[/a:b.md]]` gets no suggestion, because `[[a:b.md]]` names the compartment `a`. The text of
each refusal is the text that `gos v links` prints after `refused:`.

By WKL-02, a resolver checks a prefix that is no kind word and not `main` against the names of the
native compartments, before it reads `parsed`. So `[[https://example.org]]` is refused for its prefix `https`, and not read as a path.

## Tell a kind word from a prefix

`KindWord::of(text)` gives the kind word of a prefix, or `None` for each other text. It reads the
lower case only, as the parser does:

```rust
use gossil::wikilink::KindWord;

assert_eq!(KindWord::of("task"), Some(KindWord::Task));
assert_eq!(KindWord::of("Task"), None);
assert_eq!(KindWord::of("main"), None);
```

`gos v compartment new` refuses a kind word as the name of a compartment, in any letter case, so a
prefix is never both. In a SQLite file of an older build that holds such a name, the resolver reads the prefix as the kind word.

## Tell a name that no link can spell

`prefix_syntax(name)` gives the reason that no link can use a name of a compartment as its prefix, or
`None`. The parser ends a target at `]]`, and starts a new link at a later `[[`. It drops each `[`
right after the opening `[[`. It takes the label after the first `|`, the anchor after the first `#`,
and the prefix before the first `:`. A prefix that holds `/` is no prefix.

So the function gives a reason for a name that holds `:`, `|`, `#`, `/`, `[[` or `]]`, or that starts
with `[`. A lone `[` or `]` after the first character is no syntax:

```rust
use gossil::wikilink::prefix_syntax;

assert_eq!(prefix_syntax("agent"), None);
assert_eq!(prefix_syntax("a]b[c"), None);
assert!(prefix_syntax("a:b").is_some());
assert!(prefix_syntax("[a").is_some());
```

`gos v compartment new` refuses such a name with status 64. A SQLite file of an older build may hold
one. Each command still reads it by its name, and `gos v links` leaves it out of the list of prefixes
in the refusal of an unknown prefix. The test
`prefix_syntax_refuses_exactly_the_names_that_no_link_gives_as_its_prefix` checks the function against
the parser. It puts each printable ASCII character at the start, in the middle and at the end of a
name. For each name it parses a link, an embed and a link in a table cell.

## What stock Fossil does with a wikilink

Stock Fossil reads no wikilink. A run of the pinned Fossil 2.29 on 2026-12-31 gave these facts, which
the ignored test `wkl_t18_t19_stock_fossil_and_the_links_of_a_public_working_file` of
`tests/links_cli.rs` checks:

- In the test, a public working file holds `[[agent:.agents/plan.md]]`, `[[task:ID]]`,
  `[[checkin:HASH]]` of a private check-in and `[[point:PREFIX]]`. A clone of either form and a push of
  the working file hold its text. They hold no check-in C, no task, no change, no point, no artifact of
  the private check-in and no `backlink` row.
- A task whose description holds `[[checkin:HASH]]`, `[[agent:x.md]]` and `[HASH]` gets one `backlink`
  row in `fossil clone --private` and in a ticket configuration import, for `[HASH]` alone. Fossil's
  `backlink_extract` reads `[HASH]` and `[/info/HASH]`, and no `[[...]]`.

## Tests

The cases of the parser are in `tests/support/wikilink.rs`, and the cases of `gos v links` are in
`tests/links_cli.rs`. Both are keyed by the rules of the specification, such as WKL-T01.
