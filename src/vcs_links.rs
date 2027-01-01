//! Adapt `links`, which lists the wikilinks of the Markdown working files of a working copy,
//! or of the text of a task, an artifact or a change, each with its target or the reason that
//! it names none.
//!
//! `links` reads the repository and the checkout from the locator of the current folder, as
//! the other `vcs` commands do, and each `--path PATH` relative to the current folder. It
//! builds `gos v links` of WKL-08, WKL-12 and WKL-14 of the wikilinks amendment. So it reads
//! the working files of the code and of the native compartments, and the sources `task:ID`,
//! `artifact:ID` and `change:ID`, and it runs the check `--private`. The read runs in one read
//! snapshot, takes no write lock and changes nothing.
//!
//! The command exits 0 when every link resolves, and 1 when a link is refused or a source
//! cannot be read. With `--private` it exits 1 when it lists a link or a source. It exits 64
//! for a usage error, 69 for a path form over a Git worktree or with `--repository` and no
//! working copy, and 78 for a SQLite file that admission refuses.
//!
//! Each row of text escapes the control characters and the bidirectional controls of what it
//! prints, by `visible`, so a working file or a ticket cannot send an escape sequence to the
//! terminal. `--json` escapes them as JSON does.
//!
//! ## Recommendations
//! Keep the output one row for each link, so that a script can read it with `--json`.
use crate::storage::{LinkSource, LinkTarget, LinksReport, LinksRequest, ResolvedLink};
use crate::wikilink::LinkKind;
use std::{ffi::OsString, io::Write, path::PathBuf, process::ExitCode};

/// Preserve admission, storage and output failures.
type Error = Box<dyn std::error::Error>;

/// The grammar of the command.
const USAGE: &str = "Usage: gos v links [--path PATH ...] [-r VERSION] [--compartment NAME] [--markdown] [--json] [--repository REPO]
       gos v links --private [--path PATH ...] [-r VERSION] [--markdown] [--json]
       gos v links task:ID|artifact:ID|change:ID ... [-r VERSION] [--json] [--repository REPO]";

/// The bidirectional controls of Unicode, which reorder the text that a terminal shows.
const BIDI: [char; 12] = [
    '\u{61c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}',
    '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
];

/// The words of the path forms over a Git worktree (WKL-13).
const GIT: &str = "gos v links reads no working file over a Git worktree in this build, because no code card pairs a check-in C with a Git commit yet; WKL-13 of the wikilinks amendment says so; nothing was read";

/// The words of a path form with `--repository` and no working copy (WKL-14).
const NO_WORKING_COPY: &str = "gossil: gos v links reads the working files of a working copy, and no working copy holds the current folder; with --repository and no working copy it reads only a source task:ID, artifact:ID or change:ID (WKL-14 of the wikilinks amendment)";

/// The parsed command line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Options {
    /// The value of `--repository`, if any.
    repository: Option<PathBuf>,
    /// The paths of `--path`, relative to the current folder.
    paths: Vec<String>,
    /// The version name of `-r`.
    version: Option<String>,
    /// The value of `--compartment`.
    compartment: Option<String>,
    /// Read any name as Markdown.
    markdown: bool,
    /// Print one JSON object for each row.
    json: bool,
    /// List only the links of the check of WKL-12.
    private: bool,
    /// The sources of the second form, such as `task:lpsw`, in the order given.
    entities: Vec<String>,
}

/// A refusal of the command line, with its exit status.
#[derive(Debug, PartialEq, Eq)]
struct Refused {
    /// 64 for a usage error.
    status: u8,
    /// The words.
    words: String,
}

/// Build a usage refusal.
/// # Arguments
/// * `words` - The reason.
/// # Returns
/// The refusal, of status 64, with the usage.
fn usage(words: impl std::fmt::Display) -> Refused {
    Refused {
        status: 64,
        words: format!("gossil: {words}\n{USAGE}"),
    }
}

/// Parse the arguments of `links`.
/// # Arguments
/// * `args` - The arguments after the command name.
/// # Returns
/// The options.
/// # Errors
/// Refuses with status 64 each unknown or repeated option, a positional word other than a
/// source `task:ID`, `artifact:ID` or `change:ID`, a missing value, a value that is not
/// UTF-8, a source of the second form beside `--path`, `--compartment`, `--markdown` or
/// `--private`, and `--private` with `--compartment`.
fn options(args: &[OsString]) -> Result<Options, Refused> {
    let mut parsed = Options {
        repository: None,
        paths: Vec::new(),
        version: None,
        compartment: None,
        markdown: false,
        json: false,
        private: false,
        entities: Vec::new(),
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if let Some(name) = crate::vcs_open::compartment_option(
            "links",
            arg,
            &mut args,
            parsed.compartment.is_some(),
        ) {
            parsed.compartment = Some(name.map_err(usage)?);
            continue;
        }
        let text = arg
            .to_str()
            .ok_or_else(|| usage("links arguments must be UTF-8"))?;
        let mut value = |what: &str| {
            args.next()
                .ok_or_else(|| usage(format!("{text} requires {what}")))?
                .to_str()
                .map(str::to_owned)
                .ok_or_else(|| usage(format!("the value of {text} must be UTF-8")))
        };
        match text {
            "--repository" if parsed.repository.is_none() => {
                parsed.repository = Some(PathBuf::from(value("REPO")?));
            }
            "--path" => parsed.paths.push(value("PATH")?),
            "-r" | "--revision" if parsed.version.is_none() => {
                parsed.version = Some(value("VERSION")?);
            }
            "--markdown" if !parsed.markdown => parsed.markdown = true,
            "--json" if !parsed.json => parsed.json = true,
            "--private" if !parsed.private => parsed.private = true,
            _ if ["task:", "artifact:", "change:"]
                .iter()
                .any(|kind| text.starts_with(kind)) =>
            {
                parsed.entities.push(text.to_owned());
            }
            _ if !text.starts_with('-') => {
                return Err(usage(format!(
                    "links names each working file with --path PATH, and a source as task:ID, artifact:ID or change:ID, not {:?}",
                    visible(text)
                )));
            }
            _ => {
                return Err(usage(format!(
                    "unknown or duplicate links option {}",
                    visible(text)
                )));
            }
        }
    }
    if !parsed.entities.is_empty()
        && (!parsed.paths.is_empty()
            || parsed.compartment.is_some()
            || parsed.markdown
            || parsed.private)
    {
        return Err(usage(
            "a source task:ID, artifact:ID or change:ID takes no --path, --compartment, --markdown or --private: --private checks the working files of the code, and no task is public",
        ));
    }
    if parsed.private && parsed.compartment.is_some() {
        return Err(usage(
            "links --private reads the working files of the code alone, and takes no --compartment, because no compartment is public",
        ));
    }
    Ok(parsed)
}

/// Escape what a row of text prints, so that a working file or a ticket cannot send an
/// escape sequence to the terminal or reorder the row.
///
/// A line feed, a carriage return and a tab print as `\n`, `\r` and `\t`. Each other control
/// character, U+0000 to U+001F and U+007F to U+009F, and each bidirectional control, U+061C,
/// U+200E, U+200F, U+202A to U+202E and U+2066 to U+2069, prints as `\u{HEX}`, as Rust writes
/// it. Each other character, a backslash included, prints as it is, so `--json` is the exact
/// form of a text that holds `\u{`.
/// # Arguments
/// * `text` - The text.
/// # Returns
/// The text with each such character escaped.
fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || BIDI.contains(&c) => {
                out.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
    out
}

/// Escape a message of standard error by the rule of [`visible`], and keep its line feeds.
/// # Arguments
/// * `text` - The message.
/// # Returns
/// The message, each of its rows escaped.
fn visible_lines(text: &str) -> String {
    text.split('\n').map(visible).collect::<Vec<_>>().join("\n")
}

/// Give the short form of a hash.
/// # Arguments
/// * `hash` - The full hash.
/// # Returns
/// Its first 10 digits.
fn short(hash: &str) -> &str {
    hash.get(..10).unwrap_or(hash)
}

/// Give the name of a source as a link names it: a path of the code bare, and a path of a
/// compartment after the name of the compartment.
/// # Arguments
/// * `source` - The source.
/// # Returns
/// The name.
fn source_name(source: &LinkSource) -> String {
    match source.part.as_deref() {
        None | Some("main") => source.path.clone(),
        Some(part) => format!("{part}:{}", source.path),
    }
}

/// Describe a target in the words of the text output.
/// # Arguments
/// * `target` - The target.
/// # Returns
/// The words after `->`.
fn describe(target: &LinkTarget) -> String {
    match target {
        LinkTarget::Path {
            part,
            path,
            kind,
            checkin,
            pending,
            purged,
            privacy,
            ..
        } => {
            let mut words = format!("{part} {path}");
            if *kind != crate::storage::PathKind::File {
                words.push_str(&format!(" ({})", kind.as_str()));
            }
            if *pending {
                words.push_str(", a pending add of the working copy");
            } else {
                match checkin {
                    Some(hash) => words.push_str(&format!(" at {}", short(hash))),
                    None => words.push_str(" at no check-in"),
                }
            }
            if let Some(at) = purged {
                words.push_str(&format!(", purged on {at}"));
            }
            format!("{words} ({})", privacy.as_str())
        }
        LinkTarget::Task {
            title,
            status,
            privacy,
            ..
        } => format!("task {title:?} {status} ({})", privacy.as_str()),
        LinkTarget::Artifact {
            kind,
            title,
            privacy,
            ..
        } => format!("artifact {kind} {title:?} ({})", privacy.as_str()),
        LinkTarget::Change {
            title,
            done,
            privacy,
            ..
        } => format!(
            "change {title:?} {} ({})",
            if *done { "done" } else { "open" },
            privacy.as_str()
        ),
        LinkTarget::Checkin {
            hash,
            part,
            branch,
            unavailable,
            privacy,
        } => {
            let mut words = format!(
                "checkin {} {part} {} ({})",
                short(hash),
                branch.as_deref().unwrap_or("(no branch)"),
                privacy.as_str()
            );
            for line in unavailable {
                words.push_str(&format!("; {line}"));
            }
            words
        }
        LinkTarget::Point {
            hash,
            change,
            privacy,
        } => format!(
            "point:{} of the change {change} ({})",
            short(hash),
            privacy.as_str()
        ),
    }
}

/// Give the JSON fields of a target (WKL-09).
/// # Arguments
/// * `target` - The target.
/// # Returns
/// The object.
fn target_json(target: &LinkTarget) -> serde_json::Value {
    use serde_json::json;
    match target {
        LinkTarget::Path {
            part,
            path,
            kind,
            checkin,
            artifact,
            pending,
            purged,
            privacy,
        } => json!({
            "type": "path", "part": part, "path": path, "kind": kind.as_str(),
            "checkin": checkin, "artifact": artifact, "pending": pending, "purged": purged,
            "privacy": privacy.as_str(),
        }),
        LinkTarget::Task {
            id,
            title,
            status,
            privacy,
        } => json!({
            "type": "task", "id": id, "title": title, "status": status,
            "privacy": privacy.as_str(),
        }),
        LinkTarget::Artifact {
            id,
            kind,
            title,
            privacy,
        } => json!({
            "type": "artifact", "id": id, "kind": kind, "title": title,
            "privacy": privacy.as_str(),
        }),
        LinkTarget::Change {
            key,
            title,
            done,
            privacy,
        } => json!({
            "type": "change", "id": key, "title": title, "done": done,
            "privacy": privacy.as_str(),
        }),
        LinkTarget::Checkin {
            hash,
            part,
            branch,
            unavailable,
            privacy,
        } => json!({
            "type": "checkin", "hash": hash, "part": part, "branch": branch,
            "unavailable": unavailable, "privacy": privacy.as_str(),
        }),
        LinkTarget::Point {
            hash,
            change,
            privacy,
        } => json!({
            "type": "point", "hash": hash, "change": change, "privacy": privacy.as_str(),
        }),
    }
}

/// Give the row of one link.
/// # Arguments
/// * `source` - The source of the link.
/// * `link` - The link.
/// * `json` - Whether to give a JSON object.
/// * `private` - Whether the row is one of the check `--private`, which names a short body.
/// # Returns
/// The row, with no newline. A row of text is not yet escaped by [`visible`].
fn link_row(source: &LinkSource, link: &ResolvedLink, json: bool, private: bool) -> String {
    if json {
        let (resolved, refusal) = match &link.result {
            Ok(target) => (target_json(target), serde_json::Value::Null),
            Err(refusal) => (
                serde_json::Value::Null,
                serde_json::json!({"reason": refusal.reason, "candidates": refusal.candidates}),
            ),
        };
        return serde_json::json!({
            "source": source.path, "part": source.part, "line": link.line,
            "column": link.column, "offset": link.offset, "written": link.written,
            "kind": if link.kind == LinkKind::Embed { "embed" } else { "link" },
            "target": link.target, "label": link.label, "anchor": link.anchor,
            "anchor_checked": false, "short": link.short, "resolved": resolved,
            "refusal": refusal,
        })
        .to_string();
    }
    let mut row = format!(
        "{}:{}:{} {} -> ",
        source_name(source),
        link.line,
        link.column,
        link.written
    );
    match &link.result {
        Ok(target) => row.push_str(&describe(target)),
        Err(refusal) => {
            row.push_str(&format!("refused: {}", refusal.reason));
            if !refusal.candidates.is_empty() {
                row.push_str(&format!("; candidates: {}", refusal.candidates.join(", ")));
            }
        }
    }
    if let (true, Some(length), Ok(target)) = (private, link.short, &link.result) {
        let unit = match target {
            LinkTarget::Checkin { .. } | LinkTarget::Point { .. } => "digits",
            _ => "letters",
        };
        row.push_str(&format!(", a prefix of {length} {unit}"));
    }
    if let Some(anchor) = &link.anchor {
        row.push_str(&format!(", anchor {anchor:?} unchecked"));
    }
    row
}

/// Print the report.
/// # Arguments
/// * `report` - The report.
/// * `json` - Whether to print JSON objects.
/// * `private` - Whether the report is the check `--private`, which lists only the links that
///   it finds, so that each listed link makes the command fail.
/// * `out` - Standard output.
/// # Returns
/// True when every link resolved and every source was read, and with `private` when the
/// report lists no link and no source.
/// # Errors
/// Refuses a failed write.
fn print(
    report: &LinksReport,
    json: bool,
    private: bool,
    out: &mut dyn Write,
) -> std::io::Result<bool> {
    let mut clean = true;
    for source in &report.sources {
        match &source.links {
            Ok(links) => {
                for link in links {
                    clean &= link.result.is_ok() && !private;
                    let row = link_row(source, link, json, private);
                    if json {
                        writeln!(out, "{row}")?;
                    } else {
                        writeln!(out, "{}", visible(&row))?;
                    }
                }
            }
            Err(reason) => {
                clean = false;
                if json {
                    let row = serde_json::json!({
                        "source": source.path, "part": source.part, "refusal": {"reason": reason},
                    });
                    writeln!(out, "{row}")?;
                } else {
                    let row = visible(&format!("{}: cannot read: {reason}", source_name(source)));
                    writeln!(out, "{row}")?;
                }
            }
        }
    }
    Ok(clean)
}

/// Choose the exit status of a failure, as the product entry does, and print the failure
/// with each row escaped by [`visible`].
/// # Arguments
/// * `error` - The failure.
/// # Returns
/// 78 for a SQLite file that admission refuses, 69 for a request that this build lacks, 64
/// for a request whose form the command does not take, and 1 for each other failure.
fn failed(error: &(dyn std::error::Error + 'static)) -> ExitCode {
    eprintln!("{}", visible_lines(&error.to_string()));
    if crate::storage::unusable(error) {
        ExitCode::from(78)
    } else if crate::storage::unsupported(error) {
        ExitCode::from(69)
    } else if crate::storage::usage_refused(error) {
        ExitCode::from(64)
    } else {
        ExitCode::FAILURE
    }
}

/// Find the working copy of the current folder, and refuse a path form over a Git worktree
/// or with a SQLite file and no working copy.
/// # Arguments
/// * `repository` - The value of `--repository`, if any.
/// * `entities` - Whether the command reads sources of the second form, which need no
///   working copy and read over a Git worktree.
/// # Returns
/// The repository, and the checkout or `None` for `--repository` with no working copy.
/// # Errors
/// Refuses a path form at a root that holds `.git`, and with `--repository` and no working
/// copy, with status 69, and the refusals of [`crate::vcs_open::infer_selection`].
fn selection(
    repository: Option<PathBuf>,
    entities: bool,
) -> Result<(PathBuf, Option<String>), Error> {
    let here = std::fs::canonicalize(std::env::current_dir()?)?;
    match (crate::vcs_open::marker(&here)?, repository) {
        (None, Some(repository)) if entities => Ok((repository, None)),
        (None, Some(_)) => Err(Box::new(crate::storage::Unsupported(
            NO_WORKING_COPY.to_owned(),
        ))),
        // With no marker and no `--repository`, `infer_selection` gives its refusal.
        (marker, repository) => {
            if let Some((root, Some(_))) = &marker
                && !entities
                && std::fs::symlink_metadata(root.join(".git")).is_ok()
            {
                return Err(Box::new(crate::storage::Unsupported(format!(
                    "gossil: {GIT}"
                ))));
            }
            let (repository, checkout) = crate::vcs_open::infer_selection(repository, None)?;
            Ok((repository, Some(checkout)))
        }
    }
}

/// Run `links`.
/// # Arguments
/// * `args` - The arguments after the command name.
/// # Returns
/// The exit status.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn run(args: &[OsString]) -> ExitCode {
    let options = match options(args) {
        Ok(options) => options,
        Err(refused) => {
            eprintln!("{}", refused.words);
            return ExitCode::from(refused.status);
        }
    };
    let (repository, checkout) =
        match selection(options.repository.clone(), !options.entities.is_empty()) {
            Ok(found) => found,
            Err(error) => return failed(&*error),
        };
    let paths = match crate::vcs_open::tree_paths(options.paths.clone()) {
        Ok(paths) => paths,
        Err(error) => return failed(&*error),
    };
    let tracking = crate::vcs_open::tracking_limits();
    let attempt = || {
        let (repository, checkout, paths, options) = (
            repository.clone(),
            checkout.clone(),
            paths.clone(),
            options.clone(),
        );
        async move {
            let (mut owner, checkout) = match checkout {
                Some(checkout) => {
                    let (owner, view) =
                        crate::vcs_open::admit_existing_read(repository, checkout).await?;
                    (owner, Some(view.checkout_id))
                }
                // A source of the second form reads a SQLite file with no working copy.
                None => (
                    crate::vcs_open::open_owner(
                        &repository,
                        crate::vcs_open::limits(),
                        crate::vcs_open::Access::Read,
                    )
                    .await?,
                    None,
                ),
            };
            let report = owner
                .resolve_links(
                    checkout.as_deref(),
                    LinksRequest {
                        version: options.version.as_deref(),
                        paths: &paths,
                        compartment: options.compartment.as_deref(),
                        markdown: options.markdown,
                        entities: &options.entities,
                        private: options.private,
                    },
                    crate::vcs_open::limits(),
                    tracking,
                )
                .await?;
            Ok::<LinksReport, Error>(report)
        }
    };
    let report = match tokio::runtime::Builder::new_current_thread()
        .build()
        .map_err(Error::from)
        .and_then(|runtime| {
            runtime.block_on(crate::vcs_open::retry_locked(attempt, |error: &Error| {
                crate::vcs_open::retry_unprinted(false, &**error)
            }))
        }) {
        Ok(report) => report,
        Err(error) => return failed(&*error),
    };
    let mut stdout = std::io::stdout().lock();
    match print(&report, options.json, options.private, &mut stdout).and_then(|clean| {
        stdout.flush()?;
        Ok(clean)
    }) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => failed(&error),
    }
}

#[cfg(test)]
mod tests {
    //! Check the grammar and the rows without a repository.
    use super::*;
    use crate::storage::{LinkRefusal, PathKind, Privacy};

    /// Turn string slices into arguments.
    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    /// The parser takes each option once, and refuses each other form with its status.
    #[test]
    fn flags_parse_or_name_what_is_wrong() {
        let parsed = options(&args(&[
            "--path",
            "b.md",
            "-r",
            "trunk",
            "--path",
            "a",
            "--markdown",
            "--json",
            "--compartment",
            "agent",
            "--repository",
            "r",
        ]))
        .unwrap();
        assert_eq!(parsed.paths, ["b.md", "a"]);
        assert_eq!(parsed.version.as_deref(), Some("trunk"));
        assert_eq!(parsed.compartment.as_deref(), Some("agent"));
        assert!(parsed.markdown && parsed.json);
        assert_eq!(parsed.repository, Some(PathBuf::from("r")));
        assert_eq!(options(&[]).unwrap().paths, Vec::<String>::new());
        let parsed = options(&args(&["task:lpsw", "change:kq", "-r", "v", "--json"])).unwrap();
        assert_eq!(parsed.entities, ["task:lpsw", "change:kq"]);
        assert!(
            options(&args(&["--private", "--path", "d"]))
                .unwrap()
                .private
        );
        for (extra, status, words) in [
            (&["--private", "--private"][..], 64, "duplicate"),
            (&["task:lpsw", "--path", "a"], 64, "takes no --path"),
            (&["task:lpsw", "--private"], 64, "no task is public"),
            (&["artifact:kq", "--markdown"], 64, "takes no --path"),
            (
                &["change:kq", "--compartment", "agent"],
                64,
                "takes no --path",
            ),
            (
                &["--private", "--compartment", "agent"],
                64,
                "no compartment is public",
            ),
            (&["Task:kq"], 64, "not \"Task:kq\""),
            (&["x.md"], 64, "not \"x.md\""),
            (&["--frob"], 64, "unknown or duplicate links option --frob"),
            (&["--json", "--json"], 64, "duplicate"),
            (&["-r", "a", "-r", "b"], 64, "duplicate"),
            (&["--path"], 64, "--path requires PATH"),
            (&["--compartment"], 64, "requires NAME"),
        ] {
            let refused = options(&args(extra)).unwrap_err();
            assert_eq!(refused.status, status, "{extra:?}");
            assert!(
                refused.words.contains(words),
                "{extra:?}: {}",
                refused.words
            );
        }
    }

    /// Each row names its source, its place and its target or refusal, in text and JSON.
    #[test]
    fn rows_name_the_source_the_place_and_the_target() {
        let link = |result| ResolvedLink {
            line: 2,
            column: 5,
            offset: 9,
            written: "[[a.md]]".into(),
            kind: LinkKind::Link,
            target: "a.md".into(),
            label: None,
            anchor: Some("Top".into()),
            short: None,
            result,
        };
        let source = LinkSource {
            part: Some("agent".into()),
            path: "n.md".into(),
            links: Ok(Vec::new()),
        };
        let path = LinkTarget::Path {
            part: "main".into(),
            path: "a.md".into(),
            kind: PathKind::File,
            checkin: Some("0123456789abcdef".into()),
            artifact: Some("ff".into()),
            pending: false,
            purged: Some("2026-12-31".into()),
            privacy: Privacy::Public,
        };
        assert_eq!(
            link_row(&source, &link(Ok(path.clone())), false, false),
            "agent:n.md:2:5 [[a.md]] -> main a.md at 0123456789, purged on 2026-12-31 (public), anchor \"Top\" unchecked"
        );
        let refusal = LinkRefusal {
            reason: "no".into(),
            candidates: vec!["[[main:A.md]]".into()],
        };
        assert_eq!(
            link_row(&source, &link(Err(refusal)), false, false),
            "agent:n.md:2:5 [[a.md]] -> refused: no; candidates: [[main:A.md]], anchor \"Top\" unchecked"
        );
        let json: serde_json::Value =
            serde_json::from_str(&link_row(&source, &link(Ok(path)), true, false)).unwrap();
        assert_eq!(json["resolved"]["type"], "path");
        assert_eq!(json["anchor_checked"], false);
        assert_eq!(json["refusal"], serde_json::Value::Null);
        assert_eq!(json["part"], "agent");
        let refusal = LinkRefusal {
            reason: "no".into(),
            candidates: vec!["[[main:A.md]]".into()],
        };
        let json: serde_json::Value =
            serde_json::from_str(&link_row(&source, &link(Err(refusal)), true, false)).unwrap();
        assert_eq!(json["resolved"], serde_json::Value::Null);
        assert_eq!(json["refusal"]["reason"], "no");
        assert_eq!(
            json["refusal"]["candidates"],
            serde_json::json!(["[[main:A.md]]"])
        );
        // A path that names no check-in.
        let none = LinkTarget::Path {
            part: "main".into(),
            path: "d".into(),
            kind: PathKind::Folder,
            checkin: None,
            artifact: None,
            pending: false,
            purged: None,
            privacy: Privacy::Private,
        };
        assert_eq!(describe(&none), "main d (folder) at no check-in (private)");
    }

    /// A row of text escapes each control character and each bidirectional control, and
    /// keeps each other character, a backslash and a quote included.
    #[test]
    fn rows_of_text_escape_control_characters() {
        assert_eq!(
            visible("a\u{1b}[31mred\u{7}\u{9b}\u{0}\n\r\t\u{202e}x\\u{1b} it's \"q\" é"),
            "a\\u{1b}[31mred\\u{7}\\u{9b}\\u{0}\\n\\r\\t\\u{202e}x\\u{1b} it's \"q\" é"
        );
        assert_eq!(visible_lines("a\u{1b}\nb"), "a\\u{1b}\nb");
        let link = ResolvedLink {
            line: 1,
            column: 1,
            offset: 0,
            written: "[[x\u{1b}]2;t\u{7}|l\nm]]".into(),
            kind: LinkKind::Link,
            target: "x\u{1b}]2;t\u{7}".into(),
            label: Some("l\nm".into()),
            anchor: None,
            short: None,
            result: Err(LinkRefusal {
                reason: "no part holds path x\u{1b}]2;t\u{7}".into(),
                candidates: vec!["[[main:\u{1b}c]]".into()],
            }),
        };
        let source = LinkSource {
            part: None,
            path: "task:kkkk".into(),
            links: Ok(vec![link]),
        };
        let unreadable = LinkSource {
            part: Some("main".into()),
            path: "d\u{1b}.md".into(),
            links: Err("bad \u{1b}[2J".into()),
        };
        let report = LinksReport {
            sources: vec![source, unreadable],
        };
        let mut text = Vec::new();
        assert!(!print(&report, false, false, &mut text).unwrap());
        let text = String::from_utf8(text).unwrap();
        assert!(
            !text.chars().any(|c| c.is_control() && c != '\n'),
            "{text:?}"
        );
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(text.starts_with("task:kkkk:1:1 [[x\\u{1b}]2;t\\u{7}|l\\nm]] -> refused"));
        assert!(
            text.contains("d\\u{1b}.md: cannot read: bad \\u{1b}[2J"),
            "{text}"
        );
        // JSON keeps the exact text, escaped as JSON escapes it.
        let mut json = Vec::new();
        print(&report, true, false, &mut json).unwrap();
        let json = String::from_utf8(json).unwrap();
        assert!(
            !json.chars().any(|c| c.is_control() && c != '\n'),
            "{json:?}"
        );
        let first: serde_json::Value = serde_json::from_str(json.lines().next().unwrap()).unwrap();
        assert_eq!(first["written"], "[[x\u{1b}]2;t\u{7}|l\nm]]");
    }

    /// The check names a short body, and fails on each row that it prints.
    #[test]
    fn rows_of_the_check_name_a_short_body() {
        let link = |target: LinkTarget| ResolvedLink {
            line: 1,
            column: 1,
            offset: 0,
            written: "[[x]]".into(),
            kind: LinkKind::Link,
            target: "x".into(),
            label: None,
            anchor: None,
            short: Some(12),
            result: Ok(target),
        };
        let source = LinkSource {
            part: Some("main".into()),
            path: "a.md".into(),
            links: Ok(Vec::new()),
        };
        let checkin = link(LinkTarget::Checkin {
            hash: "ab".repeat(20),
            part: "main".into(),
            branch: Some("trunk".into()),
            unavailable: Vec::new(),
            privacy: Privacy::Public,
        });
        assert!(
            link_row(&source, &checkin, false, true).ends_with("(public), a prefix of 12 digits")
        );
        assert!(link_row(&source, &checkin, false, false).ends_with("(public)"));
        let task = link(LinkTarget::Task {
            id: "k".repeat(32),
            title: "T".into(),
            status: "open".into(),
            privacy: Privacy::Private,
        });
        assert!(
            link_row(&source, &task, false, true).ends_with("(private), a prefix of 12 letters")
        );
        let json: serde_json::Value =
            serde_json::from_str(&link_row(&source, &task, true, true)).unwrap();
        assert_eq!(json["short"], 12);
        let report = LinksReport {
            sources: vec![LinkSource {
                links: Ok(vec![task]),
                ..source.clone()
            }],
        };
        assert!(!print(&report, false, true, &mut Vec::new()).unwrap());
        let empty = LinksReport {
            sources: vec![source],
        };
        assert!(print(&empty, false, true, &mut Vec::new()).unwrap());
    }

    /// The parser refuses an argument or a value that is not UTF-8, and takes `--repository`
    /// and `--revision`.
    #[test]
    fn arguments_that_are_not_utf8_are_usage_errors() {
        use std::os::unix::ffi::OsStringExt;
        let bad = OsString::from_vec(vec![0xff]);
        assert_eq!(options(std::slice::from_ref(&bad)).unwrap_err().status, 64);
        let refused = options(&[OsString::from("--path"), bad]).unwrap_err();
        assert_eq!(refused.status, 64);
        assert!(refused.words.contains("must be UTF-8"), "{}", refused.words);
        let parsed = options(&args(&["--repository", "r", "--revision", "v"])).unwrap();
        assert_eq!(parsed.repository, Some(PathBuf::from("r")));
        assert_eq!(parsed.version.as_deref(), Some("v"));
    }

    /// The JSON of each kind of target holds its type, its full ID or hash and its privacy.
    #[test]
    fn each_target_gives_its_json() {
        let cases = [
            (
                LinkTarget::Task {
                    id: "kkkk".into(),
                    title: "T".into(),
                    status: "open".into(),
                    privacy: Privacy::Private,
                },
                serde_json::json!({"type": "task", "id": "kkkk", "title": "T", "status": "open", "privacy": "private"}),
            ),
            (
                LinkTarget::Artifact {
                    id: "kkkl".into(),
                    kind: "git source".into(),
                    title: "web".into(),
                    privacy: Privacy::Public,
                },
                serde_json::json!({"type": "artifact", "id": "kkkl", "kind": "git source", "title": "web", "privacy": "public"}),
            ),
            (
                LinkTarget::Change {
                    key: "kkkm".into(),
                    title: "C".into(),
                    done: true,
                    privacy: Privacy::Private,
                },
                serde_json::json!({"type": "change", "id": "kkkm", "title": "C", "done": true, "privacy": "private"}),
            ),
            (
                LinkTarget::Checkin {
                    hash: "ab".repeat(32),
                    part: "main".into(),
                    branch: None,
                    unavailable: vec!["u".into()],
                    privacy: Privacy::Public,
                },
                serde_json::json!({"type": "checkin", "hash": "ab".repeat(32), "part": "main", "branch": null, "unavailable": ["u"], "privacy": "public"}),
            ),
            (
                LinkTarget::Point {
                    hash: "cd".repeat(32),
                    change: "kkkm".into(),
                    privacy: Privacy::Private,
                },
                serde_json::json!({"type": "point", "hash": "cd".repeat(32), "change": "kkkm", "privacy": "private"}),
            ),
        ];
        for (target, expected) in cases {
            assert_eq!(target_json(&target), expected);
        }
    }
}
