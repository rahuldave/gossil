//! Adapt `links`, which lists the wikilinks of the Markdown working files of a working copy,
//! each with its target or the reason that it names none.
//!
//! `links` reads the repository and the checkout from the locator of the current folder, as
//! the other `vcs` commands do, and each `--path PATH` relative to the current folder. It
//! builds `gos v links` of WKL-08 and WKL-14 of the wikilinks amendment for the working files
//! of the code and of the native compartments. The read runs in one read snapshot, takes no
//! write lock and changes nothing.
//!
//! The command exits 0 when every link resolves, and 1 when a link is refused or a source
//! cannot be read. It exits 64 for a usage error, 69 over a Git worktree and for a form that
//! this build lacks, and 78 for a SQLite file that admission refuses.
//!
//! ## Recommendations
//! Keep the output one row for each link, so that a script can read it with `--json`.
use crate::storage::{LinkSource, LinkTarget, LinksReport, LinksRequest, ResolvedLink};
use crate::wikilink::LinkKind;
use std::{ffi::OsString, io::Write, path::PathBuf, process::ExitCode};

/// Preserve admission, storage and output failures.
type Error = Box<dyn std::error::Error>;

/// The grammar of the command.
const USAGE: &str = "Usage: gos v links [--path PATH ...] [-r VERSION] [--compartment NAME] [--markdown] [--json] [--repository REPO]";

/// The words of a form of the second half of slice 2, which this build lacks.
const LATER: &str = "this build reads the links of working files only; the sources task:ID, artifact:ID and change:ID and the check --private come in the next build of the wikilinks amendment";

/// The words of the path forms over a Git worktree (WKL-13).
const GIT: &str = "gos v links reads no working file over a Git worktree in this build, because no code card pairs a check-in C with a Git commit yet; WKL-13 of the wikilinks amendment says so; nothing was read";

/// The words of `--repository` with no working copy, before the entity sources are built.
const NO_WORKING_COPY: &str = "gossil: gos v links reads the working files of a working copy, and no working copy holds the current folder; with --repository and no working copy, this build reads no link, because the sources task:ID, artifact:ID and change:ID come in its next build";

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
}

/// A refusal of the command line, with its exit status.
#[derive(Debug, PartialEq, Eq)]
struct Refused {
    /// 64 for a usage error, 69 for a form that this build lacks.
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
/// Refuses `--private` and a source of a task, an artifact or a change with status 69, and
/// each other unknown or repeated option, a positional word, a missing value and a value
/// that is not UTF-8 with status 64.
fn options(args: &[OsString]) -> Result<Options, Refused> {
    let mut parsed = Options {
        repository: None,
        paths: Vec::new(),
        version: None,
        compartment: None,
        markdown: false,
        json: false,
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
            "--private" => {
                return Err(Refused {
                    status: 69,
                    words: format!("gossil: links --private is not built yet: {LATER}"),
                });
            }
            _ if ["task:", "artifact:", "change:"]
                .iter()
                .any(|kind| text.starts_with(kind)) =>
            {
                return Err(Refused {
                    status: 69,
                    words: format!("gossil: links {text} is not built yet: {LATER}"),
                });
            }
            _ if !text.starts_with('-') => {
                return Err(usage(format!(
                    "links names each working file with --path PATH, not {text:?}"
                )));
            }
            _ => return Err(usage(format!("unknown or duplicate links option {text}"))),
        }
    }
    Ok(parsed)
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
/// # Returns
/// The row, with no newline.
fn link_row(source: &LinkSource, link: &ResolvedLink, json: bool) -> String {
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
            "anchor_checked": false, "resolved": resolved, "refusal": refusal,
        })
        .to_string();
    }
    let mut row = format!(
        "{}:{}:{} {} -> ",
        source_name(source),
        link.line,
        link.column,
        link.written.replace(['\n', '\r'], " ")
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
    if let Some(anchor) = &link.anchor {
        row.push_str(&format!(", anchor {anchor:?} unchecked"));
    }
    row
}

/// Print the report.
/// # Arguments
/// * `report` - The report.
/// * `json` - Whether to print JSON objects.
/// * `out` - Standard output.
/// # Returns
/// True when every link resolved and every source was read.
/// # Errors
/// Refuses a failed write.
fn print(report: &LinksReport, json: bool, out: &mut dyn Write) -> std::io::Result<bool> {
    let mut clean = true;
    for source in &report.sources {
        match &source.links {
            Ok(links) => {
                for link in links {
                    clean &= link.result.is_ok();
                    writeln!(out, "{}", link_row(source, link, json))?;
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
                    writeln!(out, "{}: cannot read: {reason}", source_name(source))?;
                }
            }
        }
    }
    Ok(clean)
}

/// Choose the exit status of a failure, as the product entry does.
/// # Arguments
/// * `error` - The failure.
/// # Returns
/// 78 for a SQLite file that admission refuses, 69 for a request that this build lacks, and
/// 1 for each other failure.
fn failed(error: &(dyn std::error::Error + 'static)) -> ExitCode {
    eprintln!("{error}");
    if crate::storage::unusable(error) {
        ExitCode::from(78)
    } else if crate::storage::unsupported(error) {
        ExitCode::from(69)
    } else {
        ExitCode::FAILURE
    }
}

/// Find the working copy of the current folder, and refuse a Git worktree and a SQLite
/// file with no working copy.
/// # Arguments
/// * `repository` - The value of `--repository`, if any.
/// # Returns
/// The repository and the checkout.
/// # Errors
/// Refuses `.git` at the root and `--repository` with no working copy with status 69, and
/// the refusals of [`crate::vcs_open::infer_selection`].
fn selection(repository: Option<PathBuf>) -> Result<(PathBuf, String), Error> {
    let here = std::fs::canonicalize(std::env::current_dir()?)?;
    match crate::vcs_open::marker(&here)? {
        Some((root, Some(_))) => {
            if std::fs::symlink_metadata(root.join(".git")).is_ok() {
                return Err(Box::new(crate::storage::Unsupported(format!(
                    "gossil: {GIT}"
                ))));
            }
        }
        None if repository.is_some() => {
            return Err(Box::new(crate::storage::Unsupported(
                NO_WORKING_COPY.to_owned(),
            )));
        }
        _ => {}
    }
    crate::vcs_open::infer_selection(repository, None)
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
    let (repository, checkout) = match selection(options.repository.clone()) {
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
            let (mut owner, view) =
                crate::vcs_open::admit_existing_read(repository, checkout).await?;
            let report = owner
                .resolve_links(
                    &view.checkout_id,
                    LinksRequest {
                        version: options.version.as_deref(),
                        paths: &paths,
                        compartment: options.compartment.as_deref(),
                        markdown: options.markdown,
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
    match print(&report, options.json, &mut stdout).and_then(|clean| {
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
        for (extra, status, words) in [
            (&["--private"][..], 69, "--private is not built yet"),
            (&["task:lpsw"], 69, "task:lpsw is not built yet"),
            (&["change:kq"], 69, "not built yet"),
            (&["artifact:kq"], 69, "not built yet"),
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
            link_row(&source, &link(Ok(path.clone())), false),
            "agent:n.md:2:5 [[a.md]] -> main a.md at 0123456789, purged on 2026-12-31 (public), anchor \"Top\" unchecked"
        );
        let refusal = LinkRefusal {
            reason: "no".into(),
            candidates: vec!["[[main:A.md]]".into()],
        };
        assert_eq!(
            link_row(&source, &link(Err(refusal)), false),
            "agent:n.md:2:5 [[a.md]] -> refused: no; candidates: [[main:A.md]], anchor \"Top\" unchecked"
        );
        let json: serde_json::Value =
            serde_json::from_str(&link_row(&source, &link(Ok(path)), true)).unwrap();
        assert_eq!(json["resolved"]["type"], "path");
        assert_eq!(json["anchor_checked"], false);
        assert_eq!(json["refusal"], serde_json::Value::Null);
        assert_eq!(json["part"], "agent");
        let refusal = LinkRefusal {
            reason: "no".into(),
            candidates: vec!["[[main:A.md]]".into()],
        };
        let json: serde_json::Value =
            serde_json::from_str(&link_row(&source, &link(Err(refusal)), true)).unwrap();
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
