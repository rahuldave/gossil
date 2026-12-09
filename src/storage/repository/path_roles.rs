//! Read and write the path roles of COMP-09, which the local config row
//! `gossil-agentic-glob` holds.
//!
//! The row holds an ordered list of Fossil glob patterns, in the list format of
//! [`crate::glob`], the format of `ignore-glob`. `gos v init` writes
//! [`DEFAULT_AGENTIC_GLOB`], and an absent row means an empty list.
//!
//! A path that a pattern matches is an agentic path, and a path that matches no
//! pattern is a code path. TEMPORARY until step 6 of the build order, where
//! compartments own path patterns, the list guards add. A walk skips each new agentic
//! path, and add refuses a named one. A tracked path stays tracked when a later list
//! matches it, as with Fossil's `ignore-glob`, so a commit on `trunk` publishes a
//! tracked agentic working file. The list changes no commit.
//!
//! The row is local to the repository file. Fossil's network sync and clone do not
//! send it, because the name is not in the `aConfig` table of Fossil's `configure.c`.
//! `fossil clone FILE` keeps it, and a stock rebuild keeps it, because neither drops
//! the table `config`.
//!
//! A stored value must be the canonical encoding of a valid list, which
//! [`encode`] gives. `verify`, and each command that reads the list, refuses any
//! other value. The check is not part of the full proof that a write runs when stock
//! Fossil added an artifact, so a bad row by itself never blocks `set`. `gos v roles set`
//! replaces the value, even a value that is not valid, so that command is the recovery.
//!
//! ## Recommendations
//! Change the list only through [`LocalOwnerRepository::set_agentic_roles`]. Keep
//! [`check_pattern`] and [`encode`] the one grammar of the row.
use super::{AdmissionLimits, LocalOwnerRepository, ParseWork, StorageError, Value};
use crate::storage::{WriteTransaction, content::Budget};

/// The name of the config row that holds the list.
pub(super) const AGENTIC_GLOB: &str = "gossil-agentic-glob";

/// The list that `gos v init` writes, in its order.
pub const DEFAULT_AGENTIC_GLOB: [&str; 4] = [".agents/*", ".claude/*", ".jlog/*", ".agent/*"];

/// The largest stored list, in bytes. It is the ceiling of `ignore-glob` in an add.
const LIST_BYTES: usize = 1 << 20;

/// The most patterns of one list. It is the ceiling of `ignore-glob` in an add.
const PATTERNS: usize = 65_536;

/// The largest pattern, in bytes.
const PATTERN_BYTES: usize = 4096;

/// Check one pattern of the list.
///
/// A pattern is not empty, and has no control character, no leading or final `/`, and
/// no `.`, `..` or empty part, because no tracked path has one. It is at most 4096 bytes
/// long, the ceiling of a tracked path.
/// # Arguments
/// * `pattern` - The pattern as the person typed it.
/// # Returns
/// Success for a valid pattern.
/// # Errors
/// Gives the reason, with the pattern, for each other pattern.
pub(super) fn check_pattern(pattern: &str) -> Result<(), String> {
    let reason = if pattern.is_empty() {
        "is empty"
    } else if pattern.len() > PATTERN_BYTES {
        "is longer than 4096 bytes"
    } else if pattern.bytes().any(|b| b < 0x20 || b == 0x7f) {
        // This also refuses NUL, and the whitespace that the list format splits on
        // other than the space, so show can print one pattern on each line.
        "holds a control character, such as NUL, a tab or a newline"
    } else if pattern.starts_with('/') {
        "starts with /, but a pattern matches a path from the root of the checkout, which never starts with /"
    } else if pattern.split('/').any(|part| part == "..") {
        "has a .. part, which no tracked path has"
    } else if pattern.ends_with('/') {
        // A tracked path is a file, so a pattern that ends with `/` matches nothing,
        // and the files of the folder would stay code paths.
        "ends with /, so it matches no file; write .agents/* to match each file of a folder"
    } else if pattern.split('/').any(|part| part == ".") {
        "has a . part, which no tracked path has; start the pattern at the root of the checkout"
    } else if pattern.split('/').any(str::is_empty) {
        "has an empty part, as in a//b, which no tracked path has"
    } else {
        return Ok(());
    };
    Err(format!("the path pattern {pattern:?} {reason}"))
}

/// Encode a list in the Fossil glob list format, as one config value.
///
/// The patterns are joined by commas. A pattern that holds a comma or a space, or that
/// starts with a quote, is quoted with `'`, or with `"` when it holds `'`.
/// # Arguments
/// * `patterns` - Valid patterns, in order.
/// # Returns
/// The value, which [`crate::glob::glob_create`] parses back into the same patterns.
/// # Errors
/// Refuses an empty list, an invalid pattern, a pattern that needs quotes and holds
/// both quote kinds, and a list over 1 MiB or of more than 65,536 patterns.
pub(super) fn encode<S: AsRef<str>>(patterns: &[S]) -> Result<String, String> {
    if patterns.is_empty() {
        return Err("the list of path patterns is empty; give at least one pattern".into());
    }
    if patterns.len() > PATTERNS {
        return Err(format!(
            "the list has {} path patterns, more than the {PATTERNS} that one list may have",
            patterns.len()
        ));
    }
    let mut value = String::new();
    for pattern in patterns {
        let pattern = pattern.as_ref();
        check_pattern(pattern)?;
        if !value.is_empty() {
            value.push(',');
        }
        let quoted = pattern.contains([',', ' ']) || pattern.starts_with(['\'', '"']);
        if !quoted {
            value.push_str(pattern);
        } else if !pattern.contains('\'') {
            value.push('\'');
            value.push_str(pattern);
            value.push('\'');
        } else if !pattern.contains('"') {
            value.push('"');
            value.push_str(pattern);
            value.push('"');
        } else {
            return Err(format!(
                "the path pattern {pattern:?} needs quotes, because it holds a comma or a space or starts with a quote, and it holds both ' and \", so the Fossil glob list format cannot hold it"
            ));
        }
        if value.len() > LIST_BYTES {
            return Err(format!(
                "the list of path patterns is longer than the {LIST_BYTES} bytes that one list may have"
            ));
        }
    }
    Ok(value)
}

/// Give the limits of a parse of the list.
/// # Returns
/// The ceilings of [`crate::glob`]. A tracked path is far shorter than a candidate
/// may be.
fn glob_limits() -> crate::glob::Limits {
    crate::glob::Limits {
        list_bytes: LIST_BYTES,
        candidate_bytes: LIST_BYTES,
        patterns: PATTERNS,
        expression_bytes: LIST_BYTES,
    }
}

/// The refusal of a stored value that is not a valid list.
/// # Arguments
/// * `reason` - Why the value is not valid.
/// # Returns
/// The refusal, which names the row and the command that sets it again.
fn invalid(reason: &str) -> StorageError {
    StorageError::state(format!(
        "the config row {AGENTIC_GLOB} does not hold a valid list of path patterns ({reason}); no gos command wrote it so. Set the list again with gos v roles set, which replaces it"
    ))
}

/// Decode a stored value into its patterns.
/// # Arguments
/// * `value` - The value of the row, as text.
/// # Returns
/// The parsed list.
/// # Errors
/// Refuses a value that is not the encoding of a valid list by [`encode`].
fn decode(value: &str) -> Result<crate::glob::Glob, StorageError> {
    let glob = crate::glob::glob_create(Some(value.as_bytes()), glob_limits())
        .map_err(|error| invalid(&error.to_string()))?;
    let patterns = glob
        .patterns()
        // The value is UTF-8, and the parser splits it only at ASCII bytes, so each
        // pattern is UTF-8 too. A lossy reading changes nothing, and the comparison
        // with the canonical value below refuses any other result.
        .map(|pattern| String::from_utf8_lossy(pattern).into_owned())
        .collect::<Vec<_>>();
    match encode(&patterns) {
        Ok(canonical) if canonical == value => Ok(glob),
        Ok(_) => Err(invalid(
            "the value is not in the form that gos v roles set writes",
        )),
        Err(reason) => Err(invalid(&reason)),
    }
}

/// The patterns of a parsed list, as text.
/// # Arguments
/// * `glob` - A list that [`decode`] accepted, so each pattern is UTF-8.
/// # Returns
/// The patterns, in order.
fn texts(glob: &crate::glob::Glob) -> Vec<String> {
    glob.patterns()
        .map(|pattern| String::from_utf8_lossy(pattern).into_owned())
        .collect()
}

/// The path roles of the repository, as an add reads them.
pub(super) struct Roles(Option<crate::glob::Glob>);

impl Roles {
    /// Tell whether a path is agentic.
    /// # Arguments
    /// * `path` - A tracked path, relative to the root of the checkout.
    /// # Returns
    /// Whether a pattern matches the path. With no list, no path is agentic.
    /// # Errors
    /// Refuses a path over 1 MiB, far over the ceiling of a tracked path.
    pub(super) fn agentic(&self, path: &str) -> Result<bool, StorageError> {
        let Some(glob) = &self.0 else {
            return Ok(false);
        };
        glob.glob_match(path.as_bytes())
            .map(|index| index > 0)
            .map_err(|error| StorageError::caused("path role match", error))
    }

    /// Tell whether the list keeps a named path out of add.
    ///
    /// TEMPORARY until step 6 of the build order, where compartments own path patterns.
    /// The list guards a path when a pattern matches the path, or one of its folders, as
    /// a walk would leave that folder out. A folder is tried as it is and with a final
    /// `/`, as the walk of `fossil add DIR` tries a folder against `ignore-glob`.
    /// # Arguments
    /// * `path` - A named path, relative to the root of the working copy.
    /// * `directory` - Whether the path names a folder.
    /// # Returns
    /// Whether add must refuse the path.
    /// # Errors
    /// Refuses a path over 1 MiB.
    pub(super) fn guards(&self, path: &str, directory: bool) -> Result<bool, StorageError> {
        if self.agentic(path)? || (directory && self.agentic(&format!("{path}/"))?) {
            return Ok(true);
        }
        for (end, _) in path.match_indices('/') {
            let folder = &path[..end];
            if self.agentic(folder)? || self.agentic(&format!("{folder}/"))? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Give the parsed list, for the rules of a walk.
    /// # Returns
    /// The list, or `None` when the row is absent.
    pub(super) fn into_glob(self) -> Option<crate::glob::Glob> {
        self.0
    }
}

impl WriteTransaction<'_> {
    /// Read the stored list of path patterns.
    /// # Returns
    /// The parsed list, or `None` when the row is absent.
    /// # Errors
    /// Refuses a value that is not text or not a valid list, and SQL failures.
    pub(super) async fn agentic_roles(&mut self) -> Result<Roles, StorageError> {
        let rows = self
            .query_bound(
                "SELECT typeof(value),CAST(value AS BLOB) FROM config WHERE name=?1",
                vec![Value::Text(AGENTIC_GLOB.into())],
            )
            .await?;
        match rows.as_slice() {
            [] => Ok(Roles(None)),
            // The name is the primary key of `config`, so the query gives one row at most.
            [row, ..] => match row.as_slice() {
                [Value::Text(kind), Value::Blob(bytes)] if kind == "text" => {
                    let value = std::str::from_utf8(bytes)
                        .map_err(|_| invalid("the value is not UTF-8"))?;
                    decode(value).map(|glob| Roles(Some(glob)))
                }
                _ => Err(invalid("the value is not text")),
            },
        }
    }

    /// Write the default list, as an init command does when it creates a repository.
    /// # Returns
    /// Success after the write.
    /// # Errors
    /// Gives SQL failures.
    pub(super) async fn write_default_roles(&mut self) -> Result<(), StorageError> {
        let value = encode(&DEFAULT_AGENTIC_GLOB).map_err(StorageError::state)?;
        self.execute_bound(
            "INSERT INTO config(name,value,mtime) VALUES(?1,?2,unixepoch())",
            vec![Value::Text(AGENTIC_GLOB.into()), Value::Text(value)],
        )
        .await?;
        Ok(())
    }
}

impl LocalOwnerRepository {
    /// Read the list of path patterns that make a path agentic.
    ///
    /// The read runs the checks of every command first, in one read transaction, and
    /// changes nothing.
    /// # Arguments
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The patterns in their stored order, or an empty list when the row is absent.
    /// # Errors
    /// Gives each refusal of the admission, a stored value that is not a valid list,
    /// and SQL failures.
    pub async fn agentic_roles(
        &mut self,
        limits: AdmissionLimits,
    ) -> Result<Vec<String>, StorageError> {
        let mut budget = Budget::new(limits.content)?;
        ParseWork::new(limits.parser)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            Ok(tx
                .agentic_roles()
                .await?
                .0
                .as_ref()
                .map(texts)
                .unwrap_or_default())
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }

    /// Replace the list of path patterns that make a path agentic.
    ///
    /// The write first checks each pattern and the list, then runs the checks of every
    /// write, and writes the row in the same transaction. It changes no tracked working
    /// file. It also replaces a stored value that is not valid.
    /// # Arguments
    /// * `patterns` - The new list, in order, with at least one pattern.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The patterns as stored.
    /// # Errors
    /// Refuses an invalid list before it opens a transaction, each refusal of a write,
    /// and SQL failures. A refusal changes nothing.
    pub async fn set_agentic_roles(
        &mut self,
        patterns: &[&str],
        limits: AdmissionLimits,
    ) -> Result<Vec<String>, StorageError> {
        let value = encode(patterns).map_err(StorageError::state)?;
        let mut budget = Budget::new(limits.content)?;
        ParseWork::new(limits.parser)?;
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            tx.execute_bound(
                "REPLACE INTO config(name,value,mtime) VALUES(?1,?2,unixepoch())",
                vec![Value::Text(AGENTIC_GLOB.into()), Value::Text(value)],
            )
            .await?;
            Ok(tx
                .agentic_roles()
                .await?
                .0
                .as_ref()
                .map(texts)
                .unwrap_or_default())
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A list longer than the ceiling is refused, and a path longer than the ceiling of a
    /// candidate is refused by the match, not taken as a code path.
    #[test]
    fn ceilings_are_refused() {
        let long = "a".repeat(PATTERN_BYTES - 2) + "/*";
        let many = vec![long; LIST_BYTES / PATTERN_BYTES + 1];
        let error = encode(&many).unwrap_err();
        assert!(error.contains("longer than"), "{error}");
        let roles = Roles(Some(decode(".agents/*").unwrap()));
        assert!(roles.agentic(&"a".repeat(LIST_BYTES + 1)).is_err());
        assert!(!Roles(None).agentic(".agents/a").unwrap());
    }

    /// Parse a stored value as Fossil does.
    fn parsed(value: &str) -> Vec<String> {
        texts(&crate::glob::glob_create(Some(value.as_bytes()), glob_limits()).unwrap())
    }

    /// ROLE-T01: the default list, in its order, with no quotes.
    #[test]
    fn the_default_list_is_plain() {
        assert_eq!(
            encode(&DEFAULT_AGENTIC_GLOB).unwrap(),
            ".agents/*,.claude/*,.jlog/*,.agent/*"
        );
        assert!(decode(".agents/*,.claude/*,.jlog/*,.agent/*").is_ok());
    }

    /// ROLE-T08: a comma, a space and each quote survive the round trip.
    #[test]
    fn quotes_keep_each_pattern() {
        let lists: &[&[&str]] = &[
            &[
                "a,b",
                "c d",
                "it's",
                "say \"hi\"",
                "'lead",
                "\"lead",
                "x'y,z",
                "plain",
            ],
            &["a\"b'c"],
            &["*"],
        ];
        for list in lists {
            let value = encode(list).unwrap();
            assert_eq!(parsed(&value), *list, "{value}");
            assert!(decode(&value).is_ok(), "{value}");
        }
        assert_eq!(encode(&["a,b"]).unwrap(), "'a,b'");
        assert_eq!(encode(&["it's here"]).unwrap(), "\"it's here\"");
    }

    /// ROLE-T07: each invalid pattern is refused with its reason.
    #[test]
    fn invalid_patterns_are_refused() {
        for (pattern, reason) in [
            ("", "is empty"),
            ("/a/*", "starts with /"),
            ("../x", ".. part"),
            ("a/../b", ".. part"),
            ("a/..", ".. part"),
            (".agents/", "ends with /"),
            ("./.agents/*", "a . part"),
            ("a/./b", "a . part"),
            (".", "a . part"),
            ("a//b", "empty part"),
            ("a\0b", "control character"),
            ("a\tb", "control character"),
            ("a\nb", "control character"),
            ("a\u{7f}", "control character"),
            ("it's, \"x\"", "both"),
            ("'a\"", "both"),
        ] {
            let error = encode(&[pattern]).unwrap_err();
            assert!(error.contains(reason), "{pattern:?}: {error}");
        }
        assert!(encode(&["x".repeat(4097)]).unwrap_err().contains("4096"));
        assert!(encode(&["x".repeat(4096)]).is_ok());
        assert!(encode::<&str>(&[]).unwrap_err().contains("empty"));
        assert!(
            encode(&vec!["a"; PATTERNS + 1])
                .unwrap_err()
                .contains("more than")
        );
        // A `..` inside a name is not a `..` part.
        assert!(encode(&["a..b/*", "..x", "x.."]).is_ok());
    }

    /// CAT-T14: only the canonical encoding of a valid list is a valid value.
    #[test]
    fn only_canonical_values_are_valid() {
        for value in [
            "",
            " ",
            ".agents/*, .claude/*",
            ".agents/*,,.claude/*",
            "'a'",
            "''",
            "/a",
            "a,../b",
            "'a",
            "a\tb",
        ] {
            assert!(decode(value).is_err(), "{value:?}");
        }
        let error = decode("").unwrap_err().to_string();
        assert!(error.contains("gos v roles set"), "{error}");
    }

    /// ROLE-T02 and ROLE-T03: matching is anchored and case-sensitive, and `*` takes `/`.
    #[test]
    fn roles_match_from_the_root() {
        let roles = Roles(Some(
            decode(&encode(&DEFAULT_AGENTIC_GLOB).unwrap()).unwrap(),
        ));
        for path in [
            ".agents/a.md",
            ".claude/settings.json",
            ".jlog/run/x.log",
            ".agent/a/b.md",
        ] {
            assert!(roles.agentic(path).unwrap(), "{path}");
        }
        for path in [
            "src/a.rs",
            ".gest/gest.db",
            ".agent",
            "x/.agent/y",
            ".Agent/a",
            ".agentsx/a",
        ] {
            assert!(!roles.agentic(path).unwrap(), "{path}");
        }
        for list in [".agent/*", ".agent/**"] {
            let roles = Roles(Some(decode(list).unwrap()));
            assert!(roles.agentic(".agent/a/b.md").unwrap());
            assert!(!roles.agentic(".claude/x").unwrap());
        }
        assert!(!Roles(None).agentic(".agents/a.md").unwrap());
    }

    /// The guard of add takes a named path that a pattern matches, or one of whose
    /// folders a pattern matches, with or without a final `/`.
    #[test]
    fn the_guard_takes_a_path_and_each_of_its_folders() {
        let roles = Roles(Some(decode(".claude/*,scratch,notes.txt").unwrap()));
        for (path, directory) in [
            (".claude/a.json", false),
            (".claude", true),
            (".claude/deep", true),
            ("scratch", true),
            ("scratch/a/b", false),
            ("notes.txt", false),
        ] {
            assert!(roles.guards(path, directory).unwrap(), "{path}");
        }
        for (path, directory) in [
            (".claude", false),
            ("src/notes.txt", false),
            ("scratchy/a", false),
            ("src", true),
        ] {
            assert!(!roles.guards(path, directory).unwrap(), "{path}");
        }
        assert!(!Roles(None).guards("scratch", true).unwrap());
        assert!(Roles(Some(decode("a").unwrap())).into_glob().is_some());
    }
}
