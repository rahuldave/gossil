//! Print one page of authenticated checkout ancestry as bounded compact NDJSON.
//!
//! With `--format text`, the page is the text of `fossil timeline` for a person, from
//! `text_page`. That text may change between versions, and the NDJSON does not.
//!
//! Opening admission is a separate operation. The history API completes its own
//! transaction before this adapter preflights, reserves and serializes output.
//! The page holds the newest 20 entries unless `-n`/`--limit` and `--offset` say
//! otherwise, as in `fossil timeline`.
//!
//! ## Recommendations
//! Open the checkout first, then run the command in its folder, which gives the
//! repository and the checkout through its locator.
use crate::storage::RecordedCheckin;
use serde::Serialize;
use std::{ffi::OsString, io::Write, path::PathBuf};

/// Preserve original grammar, UTF-8, storage, allocation, serialization and I/O causes.
type Error = Box<dyn std::error::Error>;
/// Exact supported grammar, shared by standalone help and option failures.
const USAGE: &str = "Usage: gossil vcs timeline|log [--repository REPO] [--checkout ID] [-n|--limit N] [--offset P] [--format json|text] [--compartment NAME [-r VERSION]]";
/// The entries of a page when no limit is given, as `fossil timeline` prints 20 lines.
const DEFAULT_LIMIT: usize = 20;
/// The refusal of a limit that is not a decimal integer.
const BAD_LIMIT: &str = "timeline --limit requires an integer";
/// The refusal of an offset that is not a nonnegative decimal integer.
const BAD_OFFSET: &str = "timeline --offset requires a nonnegative integer";

/// Parsed storage-free help or complete checkout selections.
enum Request {
    /// Standalone help requires no storage observation.
    Help,
    /// Complete selectors, from the flags or the locator, for existing locator admission,
    /// and the page.
    Read {
        /// Supplied existing repository filename.
        repository: PathBuf,
        /// Exact nonempty bounded UTF-8 registration identity.
        checkout: String,
        /// The count of newest entries to skip.
        offset: usize,
        /// The most entries to print, or 0 for every remaining entry.
        limit: usize,
        /// Print text for a person, and not NDJSON.
        text: bool,
        /// The value of `--compartment`, or `None` for every part.
        compartment: Option<String>,
        /// The value of `-r`, the version whose notes the chain ends at.
        version: Option<String>,
    },
}

/// Read a count of entries in the decimal spelling that Fossil reads.
/// # Arguments
/// * `text` - The value of the option.
/// * `signed` - True when a leading `-` is allowed. A negative limit counts lines,
///   and each entry is one line, so its size is the count.
/// # Returns
/// The count, or `None` for an empty value, a sign that is not allowed or any
/// other character. A count above the largest `usize` is the largest `usize`.
fn count(text: &str, signed: bool) -> Option<usize> {
    let digits = match text.strip_prefix('-') {
        Some(rest) if signed => rest,
        _ => text,
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(digits.bytes().fold(0_usize, |n, b| {
        n.saturating_mul(10).saturating_add(usize::from(b - b'0'))
    }))
}

/// Parse unique exact selectors and page options before any storage observation.
/// # Arguments
/// * `args` - Suffix after either timeline or log.
/// # Returns
/// Standalone help or complete bounded selections, each from its flag or the locator.
/// # Errors
/// Refuses missing/duplicate/unknown options, positional/filter/equals forms,
/// non-UTF-8/NUL/empty selectors, excessive argument or selector lengths, and a
/// limit or offset that is not an integer.
fn request(args: &[OsString]) -> Result<Request, Error> {
    if matches!(args, [arg] if arg == "--help" || arg == "-h") {
        return Ok(Request::Help);
    }
    if args.len() > 14 {
        return Err(USAGE.into());
    }
    let (mut repository, mut checkout, mut offset, mut limit) = (None, None, None, None);
    let mut text_format = None;
    let mut compartment = None;
    let mut version = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if let Some(name) =
            crate::vcs_open::compartment_option("timeline", arg, &mut args, compartment.is_some())
        {
            compartment = Some(name?);
            continue;
        }
        let Some(name) = arg.to_str().filter(|name| {
            [
                "--repository",
                "--checkout",
                "-n",
                "--limit",
                "--offset",
                "--format",
                "-r",
            ]
            .contains(name)
        }) else {
            return Err(USAGE.into());
        };
        let value = args.next().ok_or("timeline option requires a value")?;
        let text = value.to_str().ok_or("timeline selector must be UTF-8")?;
        if name == "--repository" || name == "--checkout" {
            let maximum = if name == "--repository" { 4096 } else { 1024 };
            if text.is_empty() || text.contains('\0') || text.len() > maximum {
                return Err("timeline selector limit or spelling".into());
            }
        }
        match name {
            "--repository" if repository.is_none() => repository = Some(PathBuf::from(text)),
            "--checkout" if checkout.is_none() => checkout = Some(text.to_owned()),
            "-r" if version.is_none() && !text.is_empty() => version = Some(text.to_owned()),
            "--offset" if offset.is_none() => offset = Some(count(text, false).ok_or(BAD_OFFSET)?),
            "-n" | "--limit" if limit.is_none() => {
                limit = Some(count(text, true).ok_or(BAD_LIMIT)?)
            }
            "--format" if text_format.is_none() => {
                text_format = Some(match text {
                    "json" => false,
                    "text" => true,
                    _ => {
                        return Err(format!(
                            "timeline --format takes json or text, not {text:?}\n{USAGE}"
                        )
                        .into());
                    }
                });
            }
            _ => return Err(USAGE.into()),
        }
    }
    let (repository, checkout) = crate::vcs_open::infer_selection(repository, checkout)?;
    Ok(Request::Read {
        repository,
        checkout,
        offset: offset.unwrap_or(0),
        limit: limit.unwrap_or(DEFAULT_LIMIT),
        text: text_format.unwrap_or(false),
        compartment,
        version,
    })
}

/// Print one page of check-ins as text for a person, in the form of `fossil timeline`.
///
/// A line that starts `===` gives the day, and each check-in has one line: the time,
/// the first 10 letters of the hash, `*PRIVATE*` for a private check-in, the comment on
/// one line, and the user and the tags. A check-in C of a compartment also names its
/// compartment. Unlike the NDJSON, the text may change.
/// # Arguments
/// * `rows` - The page, newest first.
/// # Returns
/// The text.
/// # Errors
/// Refuses a date, actor or comment that is not UTF-8.
pub(crate) fn text_page(rows: &[RecordedCheckin]) -> Result<Vec<u8>, Error> {
    let mut output = String::new();
    let mut day: Option<&str> = None;
    for row in rows {
        let row = JsonRow::borrow(row)?;
        // A native date always has a day and a time; a shorter one prints as it is.
        let date_part = row.date.get(..10).unwrap_or(row.date);
        let (date, time) = (date_part, row.date.get(11..19).unwrap_or(""));
        if day != Some(date) {
            output.push_str(&format!("=== {date} ===\n"));
            day = Some(date);
        }
        let short = row.hash.get(..10).unwrap_or(row.hash);
        let private = if row.private { "*PRIVATE* " } else { "" };
        let comment: String = row.comment.split_whitespace().collect::<Vec<_>>().join(" ");
        output.push_str(&format!(
            "{time} [{short}] {private}{comment} (user: {}",
            row.actor
        ));
        if !row.tags.is_empty() {
            output.push_str(&format!(" tags: {}", row.tags.join(", ")));
        }
        if row.compartment != MAIN {
            output.push_str(&format!(" compartment: {}", row.compartment));
        }
        // A check-in C names the code check-in of its card (CBR-02).
        if let Some(code) = row.code {
            output.push_str(&format!(" code: {}", code.get(..10).unwrap_or(code)));
        }
        output.push_str(")\n");
    }
    Ok(output.into_bytes())
}

/// Borrow a row in the exact public output key order without cloning strings.
#[derive(Serialize)]
struct JsonRow<'a> {
    /// Full verified native hash, counted once in the source byte bound.
    hash: &'a str,
    /// Exact native date token represented as a JSON string.
    date: &'a str,
    /// Exact decoded native actor represented as a JSON string.
    actor: &'a str,
    /// Exact decoded native comment represented as a JSON string.
    comment: &'a str,
    /// Native private visibility; false only for the final shared root.
    private: bool,
    /// The branch of the check-in, or `null` when it has none.
    branch: Option<&'a str>,
    /// The name of each `sym-` tag of the check-in, sorted by bytes.
    tags: &'a [String],
    /// The name of the compartment of the check-in, `main` for the code.
    compartment: &'a str,
    /// The code check-in or Git commit that the code card of a check-in C names, or
    /// absent for a check-in with no card.
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'a str>,
}

/// The name of the compartment of the code.
const MAIN: &str = "main";
impl<'a> JsonRow<'a> {
    /// Borrow exact native bytes after strict UTF-8 conversion of every byte field.
    /// # Arguments
    /// * `row` - Completed authenticated API result; no storage is observed here.
    /// # Returns
    /// Borrowed JSON string fields with no loss, normalization or date reformatting.
    /// # Errors
    /// Preserves the original UTF-8 failure for date, actor or comment.
    fn borrow(row: &'a RecordedCheckin) -> Result<Self, Error> {
        Ok(Self {
            hash: &row.hash,
            date: std::str::from_utf8(&row.date)?,
            actor: std::str::from_utf8(&row.actor)?,
            comment: std::str::from_utf8(&row.comment)?,
            private: row.private,
            branch: row.branch.as_deref(),
            tags: &row.tags,
            compartment: row.compartment.as_deref().unwrap_or(MAIN),
            code: row.code.as_deref(),
        })
    }
}

/// Accumulate one checked worst-case row bound including exact fixed JSON syntax.
/// # Arguments
/// * `previous` - Complete bound already required by preceding rows.
/// * `source` - Summed hash/date/actor/comment/branch/tag/compartment UTF-8 source
///   bytes, each counted once.
/// * `private` - Selects true (four bytes) or false (five bytes).
/// * `tags` - The count of tags, each with two quotes and at most one comma.
/// # Returns
/// Updated bound using six output bytes per source byte, exact syntax and one LF.
/// # Errors
/// Refuses multiplication/addition overflow or a capacity exceeding `isize::MAX`.
fn row_bound(previous: usize, source: usize, private: bool, tags: usize) -> Result<usize, Error> {
    // `,"branch":` and `null` or two quotes, then `,"tags":[` and `]`, then
    // `,"compartment":` and two quotes.
    let fixed = if private { 61 } else { 62 } + 10 + 4 + 10 + 17;
    previous
        .checked_add(source.checked_mul(6).ok_or("timeline JSON size overflow")?)
        .and_then(|value| value.checked_add(fixed))
        .and_then(|value| value.checked_add(tags.checked_mul(3)?))
        .filter(|value| *value <= isize::MAX as usize)
        .ok_or_else(|| "timeline JSON size overflow".into())
}

/// Preflight every field and the complete serialization capacity.
///
/// `limit` bounds the output of each row. The page bounds the count of rows, so
/// the output has no ceiling that a long history reaches.
/// # Arguments
/// * `rows` - Complete checked API result in native ancestry order.
/// * `limit` - Separate output capacity of one row, from the total decoded ceiling of the CLI.
/// # Returns
/// Complete worst-case capacity before any output buffer allocation.
/// # Errors
/// Refuses invalid UTF-8, arithmetic/platform overflow or a row over its capacity.
fn output_bound(rows: &[RecordedCheckin], limit: usize) -> Result<usize, Error> {
    let mut total = 0;
    for row in rows {
        let row = JsonRow::borrow(row)?;
        let source = [
            row.hash.len(),
            row.date.len(),
            row.actor.len(),
            row.comment.len(),
            row.branch.map_or(0, str::len),
            row.compartment.len(),
            row.code.map_or(0, str::len),
        ]
        .into_iter()
        .chain(row.tags.iter().map(String::len))
        .try_fold(0_usize, usize::checked_add)
        .ok_or("timeline JSON source size overflow")?;
        // A check-in C adds `,"code":` and two quotes.
        let code = if row.code.is_some() { 10 } else { 0 };
        if row_bound(0, source, row.private, row.tags.len())? + code > limit {
            return Err("timeline JSON output limit".into());
        }
        total = row_bound(total, source, row.private, row.tags.len())?
            .checked_add(code)
            .ok_or("timeline JSON size overflow")?;
    }
    Ok(total)
}

/// Serialize complete ordered NDJSON only after one full output reservation.
/// # Arguments
/// * `rows` - Complete checked API result, borrowed without cloning metadata or strings.
/// * `limit` - Finite separate serialization capacity of one row.
/// # Returns
/// Compact key-ordered NDJSON with exactly one LF per row and no extra output.
/// # Errors
/// Preserves UTF-8, bound, allocation or serializer failure before stdout is touched.
pub(crate) fn serialize(rows: &[RecordedCheckin], limit: usize) -> Result<Vec<u8>, Error> {
    let capacity = output_bound(rows, limit)?;
    let mut output = Vec::new();
    output.try_reserve_exact(capacity)?;
    for row in rows {
        serde_json::to_writer(&mut output, &JsonRow::borrow(row)?)?;
        output.push(b'\n');
    }
    Ok(output)
}

/// Write the already complete bounded response, retaining the original stream cause.
/// # Arguments
/// * `writer` - Selected stdout stream or a test-owned failing writer.
/// * `output` - Complete response after admission, checked completion and serialization.
/// # Returns
/// Success after the entire response was written.
/// # Errors
/// Preserves original I/O failures; an I/O failure may leave partial stdout.
fn write_output(mut writer: impl Write, output: &[u8]) -> Result<(), Error> {
    writer.write_all(output)?;
    Ok(())
}

/// Admit an existing locator, complete the history API and then write bounded NDJSON.
///
/// The admission and the page read one snapshot and take no write lock.
/// # Arguments
/// * `args` - Command suffix; standalone help requires no repository or checkout.
/// # Returns
/// Success after complete help or history output; both `timeline` and `log` use this adapter.
/// # Errors
/// Preserves selector, admission, checked API, capacity, UTF-8, serializer and stdout causes.
/// Opening admission and the API each own separate operation ledgers; serialization
/// owns a separate capacity of one row, the total decoded ceiling of the CLI,
/// [`crate::storage::UNMETERED`]. A lock timeout runs the command once more through
/// [`crate::vcs_open::retry_locked`].
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn run(args: &[OsString]) -> Result<(), Error> {
    let Request::Read {
        repository,
        checkout,
        offset,
        limit,
        text,
        compartment,
        version,
    } = request(args)?
    else {
        return write_output(std::io::stdout().lock(), format!("{USAGE}\n").as_bytes());
    };
    let rows = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(
            || {
                let (repository, checkout) = (repository.clone(), checkout.clone());
                let compartment = compartment.clone();
                let version = version.clone();
                async move {
                    let (mut owner, view) =
                        crate::vcs_open::admit_existing_read(repository, checkout).await?;
                    owner
                        .recorded_timeline_at(
                            &view.checkout_id,
                            compartment.as_deref(),
                            version.as_deref(),
                            offset,
                            limit,
                            crate::vcs_open::limits(),
                        )
                        .await
                        .map_err(Error::from)
                }
            },
            |error: &Error| crate::vcs_open::is_locked(&**error),
        ))?;
    let capacity = usize::try_from(crate::vcs_open::limits().content.max_total_decoded_bytes)?;
    // The bound of the JSON also bounds the text, which escapes nothing.
    let output = if text {
        output_bound(&rows, capacity)?;
        text_page(&rows)?
    } else {
        serialize(&rows, capacity)?
    };
    write_output(std::io::stdout().lock(), &output)
}

#[cfg(test)]
/// Check bounded wire encoding independently of admitted storage fixtures.
mod tests {
    use super::*;

    /// The text form groups the check-ins by day, as `fossil timeline` does.
    #[test]
    fn text_page_follows_fossil() {
        let checkin =
            |hash: &str, date: &[u8], comment: &[u8], private, tags: &[&str]| RecordedCheckin {
                hash: hash.into(),
                date: date.to_vec(),
                actor: b"me".to_vec(),
                comment: comment.to_vec(),
                private,
                branch: None,
                tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
                compartment: None,
                code: None,
            };
        let rows = [
            checkin(
                "0123456789abcdef",
                b"2026-12-02T09:00:00.000",
                b"two\nlines",
                true,
                &[],
            ),
            checkin(
                "fedcba9876543210",
                b"2026-12-01T10:00:00",
                b"one",
                false,
                &["trunk", "v1"],
            ),
            checkin(
                "aaaaaaaaaaaaaaaa",
                b"2026-12-01T09:00:00",
                b"root",
                false,
                &["trunk"],
            ),
        ];
        assert_eq!(
            String::from_utf8(text_page(&rows).unwrap()).unwrap(),
            "=== 2026-12-02 ===\n09:00:00 [0123456789] *PRIVATE* two lines (user: me)\n=== 2026-12-01 ===\n10:00:00 [fedcba9876] one (user: me tags: trunk, v1)\n09:00:00 [aaaaaaaaaa] root (user: me tags: trunk)\n"
        );
        let format = |value: &str| {
            request(&arguments(&[
                "--repository",
                "r",
                "--checkout",
                "c",
                "--format",
                value,
            ]))
        };
        assert!(matches!(
            format("text").unwrap(),
            Request::Read { text: true, .. }
        ));
        assert!(matches!(
            format("json").unwrap(),
            Request::Read { text: false, .. }
        ));
        assert!(
            format("html")
                .err()
                .unwrap()
                .to_string()
                .contains("--format takes json or text")
        );
    }

    /// Build a small wire-only row whose four source fields each have known byte length.
    /// # Arguments
    /// * `private` - Exact boolean spelling selected for the row.
    /// # Returns
    /// Owned fixture metadata independent of the formatter and API implementation.
    fn row(private: bool) -> RecordedCheckin {
        RecordedCheckin {
            hash: "h".into(),
            date: b"D".to_vec(),
            actor: b"U".to_vec(),
            comment: b"C".to_vec(),
            private,
            branch: None,
            tags: Vec::new(),
            compartment: None,
            code: None,
        }
    }

    /// Convert literal option spellings into operating-system arguments.
    /// # Arguments
    /// * `values` - Exact test-owned tokens.
    /// # Returns
    /// Complete owned argument vector.
    fn arguments(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    /// Keep standalone help storage-free and require both unique exact bounded selectors.
    /// # Panics
    /// Panics if grammar becomes ambiguous, implicit or permissive about invalid text.
    fn exact_options_and_standalone_help() {
        for flag in ["-h", "--help"] {
            assert!(matches!(
                request(&arguments(&[flag])).unwrap(),
                Request::Help
            ));
        }
        for values in [
            vec!["--repository", "../repo", "--checkout", "work"],
            vec!["--checkout", "work", "--repository", "../repo"],
        ] {
            assert!(
                matches!(request(&arguments(&values)).unwrap(), Request::Read { repository, checkout, offset: 0, limit: 20, text: false, compartment: None, .. } if repository == std::path::Path::new("../repo") && checkout == "work")
            );
        }
        // Outside a checkout, a missing flag is taken from no locator, so it is refused.
        for (values, expected) in [
            (vec![], "no checkout holds"),
            (vec!["--repository"], "timeline option requires a value"),
            (vec!["--checkout"], "timeline option requires a value"),
            (vec!["--repository", "repo"], "no checkout holds"),
            (vec!["--checkout", "work"], "no checkout holds"),
        ] {
            let error = request(&arguments(&values)).err().unwrap().to_string();
            assert!(error.starts_with(expected), "{values:?}: {error}");
        }
        for values in [
            vec!["--repository", "repo", "--repository", "other"],
            vec!["--checkout", "work", "--checkout", "other"],
            vec![
                "--repository",
                "repo",
                "--checkout",
                "work",
                "--repository",
                "other",
            ],
            vec![
                "--checkout",
                "work",
                "--repository",
                "repo",
                "--checkout",
                "other",
            ],
            vec!["--help", "--repository", "repo"],
            vec!["--repository=repo", "--checkout", "work"],
            vec!["--repository", "repo", "--checkout=work"],
            vec!["current"],
            vec!["--limit=1", "--repository", "repo", "--checkout", "work"],
            vec!["--limit", "1", "--limit", "2"],
            vec!["-n", "1", "--limit", "2"],
            vec!["--offset", "1", "--offset", "2"],
            vec![
                "--repository",
                "repo",
                "--checkout",
                "work",
                "-n",
                "1",
                "--offset",
                "1",
                "extra",
            ],
            vec!["--repository", "repo", "--checkout", "work", "extra"],
        ] {
            assert_eq!(
                request(&arguments(&values)).err().unwrap().to_string(),
                USAGE,
                "{values:?}"
            );
        }
        use std::os::unix::ffi::OsStringExt;
        for (flag, counterpart, valid, maximum) in [
            ("--repository", "--checkout", "work", 4096),
            ("--checkout", "--repository", "repo", 1024),
        ] {
            let boundary = "x".repeat(maximum);
            for selected_first in [true, false] {
                let complete = |value: OsString| {
                    if selected_first {
                        vec![flag.into(), value, counterpart.into(), valid.into()]
                    } else {
                        vec![counterpart.into(), valid.into(), flag.into(), value]
                    }
                };
                let (expected_repo, expected_checkout) = if flag == "--repository" {
                    (boundary.as_str(), valid)
                } else {
                    (valid, boundary.as_str())
                };
                assert!(matches!(
                    request(&complete(boundary.clone().into())).unwrap(),
                    Request::Read { repository, checkout, .. }
                        if repository == std::path::Path::new(expected_repo)
                            && checkout == expected_checkout
                ));
                for invalid in [
                    String::new(),
                    "nul\0value".to_owned(),
                    "x".repeat(maximum + 1),
                ] {
                    assert_eq!(
                        request(&complete(invalid.into()))
                            .err()
                            .unwrap()
                            .to_string(),
                        "timeline selector limit or spelling"
                    );
                }
                assert_eq!(
                    request(&complete(OsString::from_vec(vec![0xff])))
                        .err()
                        .unwrap()
                        .to_string(),
                    "timeline selector must be UTF-8"
                );
            }
        }
    }

    #[test]
    /// Read the page options as `fossil timeline` does, and refuse each bad value.
    /// # Panics
    /// Panics if a limit or an offset is read wrongly or a bad value is admitted.
    fn page_options_follow_fossil() {
        let base = ["--repository", "repo", "--checkout", "work"];
        let read = |values: &[&str]| match request(&arguments(values)) {
            Ok(Request::Read { offset, limit, .. }) => Ok((offset, limit)),
            Ok(Request::Help) => Err("help".to_string()),
            Err(error) => Err(error.to_string()),
        };
        let page = |extra: &[&str]| {
            let mut values = base.to_vec();
            values.extend_from_slice(extra);
            read(&values)
        };
        assert_eq!(read(&["-h"]), Err("help".into()));
        assert_eq!(page(&[]), Ok((0, 20)));
        assert_eq!(page(&["-n", "5"]), Ok((0, 5)));
        assert_eq!(page(&["--limit", "5"]), Ok((0, 5)));
        // A negative limit counts lines, and each entry is one line.
        assert_eq!(page(&["-n", "-7"]), Ok((0, 7)));
        assert_eq!(page(&["--limit", "0"]), Ok((0, 0)));
        assert_eq!(page(&["--limit", "-0"]), Ok((0, 0)));
        assert_eq!(page(&["--offset", "3", "-n", "2"]), Ok((3, 2)));
        assert_eq!(page(&["--offset", "0"]), Ok((0, 20)));
        assert_eq!(
            page(&["--limit", "99999999999999999999999999"]),
            Ok((0, usize::MAX))
        );
        let mut first = vec!["-n", "4", "--offset", "1"];
        first.extend_from_slice(&base);
        assert!(matches!(
            request(&arguments(&first)).unwrap(),
            Request::Read {
                offset: 1,
                limit: 4,
                ..
            }
        ));
        for bad in ["", "-", "x", "1x", "+1", " 1", "1.5", "--1", "0x10"] {
            assert_eq!(page(&["--limit", bad]), Err(BAD_LIMIT.into()), "{bad:?}");
            assert_eq!(page(&["-n", bad]), Err(BAD_LIMIT.into()), "{bad:?}");
            assert_eq!(page(&["--offset", bad]), Err(BAD_OFFSET.into()), "{bad:?}");
        }
        assert_eq!(page(&["--offset", "-1"]), Err(BAD_OFFSET.into()));
        assert_eq!(
            page(&["--limit"]),
            Err("timeline option requires a value".into())
        );
        use std::os::unix::ffi::OsStringExt;
        let mut values = arguments(&base);
        values.extend([OsString::from("-n"), OsString::from_vec(vec![0xff])]);
        assert_eq!(
            request(&values).err().unwrap().to_string(),
            "timeline selector must be UTF-8"
        );
        let mut values = arguments(&base);
        values.extend([OsString::from_vec(vec![0xff]), OsString::from("1")]);
        assert_eq!(request(&values).err().unwrap().to_string(), USAGE);
    }

    #[test]
    /// Count each source field once, cap each row exactly, and reserve the exact total.
    /// # Panics
    /// Panics on a wrong fixed overhead, double-counted hash, reset ledger or permissive cap.
    fn independent_fixed_overhead_exact_one_under_per_row_and_zero() {
        let true_skeleton = b"{\"hash\":\"\",\"date\":\"\",\"actor\":\"\",\"comment\":\"\",\"private\":true,\"branch\":null,\"tags\":[],\"compartment\":\"\"}\n";
        let false_skeleton = b"{\"hash\":\"\",\"date\":\"\",\"actor\":\"\",\"comment\":\"\",\"private\":false,\"branch\":null,\"tags\":[],\"compartment\":\"\"}\n";
        assert_eq!(true_skeleton.len(), 102);
        assert_eq!(false_skeleton.len(), 103);
        let rows = [row(true), row(false)];
        // Four one-byte source values and the compartment `main` per row:
        // 6*(1+1+1+1+4) + literal syntax.
        let expected = 2 * 6 * 8 + true_skeleton.len() + false_skeleton.len();
        assert_eq!(output_bound(&rows, expected).unwrap(), 301);
        // The cap bounds each row, and the page bounds the count of rows.
        assert_eq!(output_bound(&rows, 151).unwrap(), 301);
        assert!(output_bound(&rows, 150).is_err());
        assert!(output_bound(&[row(true)], 150).is_ok());
        let output = serialize(&rows, expected).unwrap();
        assert_eq!(output, b"{\"hash\":\"h\",\"date\":\"D\",\"actor\":\"U\",\"comment\":\"C\",\"private\":true,\"branch\":null,\"tags\":[],\"compartment\":\"main\"}\n{\"hash\":\"h\",\"date\":\"D\",\"actor\":\"U\",\"comment\":\"C\",\"private\":false,\"branch\":null,\"tags\":[],\"compartment\":\"main\"}\n");
        assert_eq!(
            output.capacity(),
            expected,
            "serialization must fit its single reservation"
        );
        assert_eq!(serialize(&rows, 151).unwrap(), output);
        assert!(serialize(&rows, 150).is_err());
        assert_eq!(output_bound(&[], 0).unwrap(), 0);
        assert!(serialize(&[], 0).unwrap().is_empty());
        // A branch and tags count their bytes six times and three bytes of syntax for
        // each tag, so the output fits its bound.
        let mut named = row(false);
        named.branch = Some("trunk".into());
        named.tags = vec!["trunk".into(), "v1".into()];
        let bound = output_bound(std::slice::from_ref(&named), usize::MAX).unwrap();
        assert_eq!(bound, 6 * (4 + 5 + 5 + 2 + 4) + 103 + 6);
        let output = serialize(std::slice::from_ref(&named), bound).unwrap();
        assert!(output.len() <= bound);
        assert!(
            output.ends_with(
                b",\"private\":false,\"branch\":\"trunk\",\"tags\":[\"trunk\",\"v1\"],\"compartment\":\"main\"}\n"
            )
        );
        assert!(row_bound(0, usize::MAX, false, 0).is_err());
        assert!(row_bound(usize::MAX, 0, true, 0).is_err());
        assert!(row_bound(0, isize::MAX as usize / 6, false, 0).is_err());
        assert!(row_bound(0, 0, false, usize::MAX).is_err());
    }

    #[test]
    /// Escape every supported control form and preserve multibyte Unicode without normalization.
    /// # Panics
    /// Panics on wrong standard JSON escapes, source-byte arithmetic or ownership changes.
    fn literal_control_escapes_unicode_quotes_and_backslash() {
        let mut row = row(true);
        row.actor = vec![0, 1, 8, 9, 10, 11, 12, 13, 31];
        row.comment = "é雪\"\\".as_bytes().to_vec();
        let actor_pointer = row.actor.as_ptr();
        let comment_pointer = row.comment.as_ptr();
        // h1 + D1 + nine control bytes + é2/雪3/quote1/backslash1 + main4 =22.
        let expected_bound = 6 * 22 + 102;
        assert_eq!(
            output_bound(std::slice::from_ref(&row), expected_bound).unwrap(),
            234
        );
        let output = serialize(std::slice::from_ref(&row), expected_bound).unwrap();
        assert_eq!(output, "{\"hash\":\"h\",\"date\":\"D\",\"actor\":\"\\u0000\\u0001\\b\\t\\n\\u000b\\f\\r\\u001f\",\"comment\":\"é雪\\\"\\\\\",\"private\":true,\"branch\":null,\"tags\":[],\"compartment\":\"main\"}\n".as_bytes());
        assert_eq!(row.actor.as_ptr(), actor_pointer);
        assert_eq!(row.comment.as_ptr(), comment_pointer);
        assert_eq!(output.capacity(), expected_bound);
    }

    #[test]
    /// Refuse invalid UTF-8 in each native byte field before any output is produced.
    /// # Panics
    /// Panics if encoding becomes lossy, normalizes bytes or hides the original UTF-8 cause.
    fn every_byte_field_requires_strict_utf8() {
        for field in 0..3 {
            let mut row = row(false);
            match field {
                0 => row.date = vec![0xff],
                1 => row.actor = vec![0xff],
                _ => row.comment = vec![0xff],
            }
            let error = serialize(&[row], 4096).unwrap_err();
            assert!(error.downcast_ref::<std::str::Utf8Error>().is_some());
        }
    }

    #[test]
    /// Preserve original writer errors and write exactly the already-complete response.
    /// # Panics
    /// Panics if output changes, failures are swallowed or the original I/O kind is lost.
    fn output_io_cause_and_complete_bytes() {
        let mut output = Vec::new();
        write_output(&mut output, b"complete\n").unwrap();
        assert_eq!(output, b"complete\n");
        let mut destination = [];
        let error = write_output(destination.as_mut_slice(), b"complete\n").unwrap_err();
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::WriteZero
        );
    }
}
