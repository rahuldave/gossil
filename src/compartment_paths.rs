//! Check, store and load the path patterns of a native compartment, and find two
//! compartments that claim one path.
//!
//! A compartment owns an ordered list of Fossil glob patterns (decision 1 of the section
//! "Owner decisions of 2026-12-08, later: a compartment owns path patterns" of the
//! compartment addressing amendment). The list is the J field `gossil_paths` of the
//! private registry ticket of the compartment (point t), and its value is the JSON array
//! of the patterns, in order, as `serde_json` writes it with no space.
//!
//! [`check_pattern`] is the one grammar of a pattern. [`Claims`] tells which compartment
//! claims a path, for `gos v add` and `gos v commit`. This module holds no storage and no
//! I/O.
//!
//! ## Recommendations
//! Keep [`check_list`] the one check of a stored list, so that the writer and the full
//! proof hold one rule.
use crate::glob::{Glob, Limits, glob_from_patterns};

/// The list that a new compartment takes when the command names no pattern, in its order
/// (point u). `gos i init` gives it to the compartment `agent`, and until a compartment
/// holds a pattern of it, add keeps the paths of that pattern out of every branch.
pub const DEFAULT_PATTERNS: [&str; 4] = [".agents/*", ".claude/*", ".jlog/*", ".agent/*"];

/// The largest list, in bytes of its patterns. It is the ceiling of `ignore-glob` in an add.
pub(crate) const LIST_BYTES: usize = 1 << 20;

/// The most patterns of one list. It is the ceiling of `ignore-glob` in an add.
pub(crate) const PATTERNS: usize = 65_536;

/// The largest pattern, in bytes.
pub(crate) const PATTERN_BYTES: usize = 4096;

/// The folder of the files of Gossil in a working copy.
const GOSSIL_FOLDER: &str = ".gossil";

/// Check one pattern.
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
/// # Examples
/// ```
/// use gossil::compartment_paths::check_pattern;
/// assert!(check_pattern("internal_docs/*").is_ok());
/// assert!(check_pattern("/abs").is_err());
/// assert!(check_pattern("a/../b").is_err());
/// ```
pub fn check_pattern(pattern: &str) -> Result<(), String> {
    let reason = if pattern.is_empty() {
        "is empty"
    } else if pattern.len() > PATTERN_BYTES {
        "is longer than 4096 bytes"
    } else if pattern.bytes().any(|b| b < 0x20 || b == 0x7f) {
        // This also refuses NUL, and the whitespace that a list splits on other than
        // the space, so show can print one pattern on each line.
        "holds a control character, such as NUL, a tab or a newline"
    } else if pattern.starts_with('/') {
        "starts with /, but a pattern matches a path from the root of the checkout, which never starts with /"
    } else if pattern.split('/').any(|part| part == "..") {
        "has a .. part, which no tracked path has"
    } else if pattern.ends_with('/') {
        // A tracked path is a file, so a pattern that ends with `/` matches nothing.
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

/// Tell whether a pattern can name the folder `.gossil` of a working copy.
///
/// The folder holds the files of Gossil (point s). A
/// pattern names it when its first part, the text before its first `/`, matches the name
/// `.gossil` as a glob, with ASCII letters folded, since a file system may ignore case.
/// So `.gossil/*`, `.GOSSIL`, `[.]gossil/*`, `?gossil/*`, `.g*` and `*` are refused. A
/// pattern of a kind of working file, such as `*.notes.md`, is kept, because its first
/// part cannot match the name `.gossil`, and Gossil records no working file below it.
/// # Arguments
/// * `pattern` - A pattern that [`check_pattern`] accepts.
/// # Returns
/// Whether the first part of the pattern matches `.gossil`.
fn names_gossil_folder(pattern: &str) -> bool {
    let first = pattern.split('/').next().unwrap_or_default();
    let folded = [first.to_ascii_lowercase()];
    // A first part that the matcher refuses is over every ceiling, so it is refused too.
    PathMatcher::new(&folded)
        .and_then(|matcher| matcher.first_match(GOSSIL_FOLDER))
        .map_or(true, |found| found.is_some())
}

/// Check a whole list.
///
/// Each pattern passes [`check_pattern`] and does not name the folder `.gossil`. No
/// pattern comes twice. The list has at most 65,536 patterns of at most 1 MiB in all. An
/// empty list is valid, for a compartment of records or captures only (decision 4).
/// # Arguments
/// * `patterns` - The patterns, in order.
/// # Returns
/// Success for a valid list.
/// # Errors
/// Gives the first reason, with the pattern.
/// # Examples
/// ```
/// use gossil::compartment_paths::check_list;
/// assert!(check_list(&[".claude/*".to_owned(), "*.notes.md".to_owned()]).is_ok());
/// assert!(check_list(&[]).is_ok());
/// assert!(check_list(&["a".to_owned(), "a".to_owned()]).is_err());
/// assert!(check_list(&[".gossil/*".to_owned()]).is_err());
/// ```
pub fn check_list(patterns: &[String]) -> Result<(), String> {
    if patterns.len() > PATTERNS {
        return Err(format!(
            "the list has {} path patterns, more than the {PATTERNS} that one list may have",
            patterns.len()
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut bytes = 0usize;
    for pattern in patterns {
        check_pattern(pattern)?;
        // `show --paths` prints the list one pattern on each line, and `--paths-from` must
        // read it back, so a list holds no pattern that `parse_lines` drops or refuses.
        if pattern.starts_with('#') || pattern.starts_with('!') || pattern != pattern.trim() {
            return Err(format!(
                "the path pattern {pattern:?} starts with # or !, or with or ends with a space, so a list of --paths-from could not hold it"
            ));
        }
        if names_gossil_folder(pattern) {
            return Err(format!(
                "the path pattern {pattern:?} can match the folder .gossil, which holds the files of Gossil and belongs to no compartment; its first part, before the first /, must not match the name .gossil"
            ));
        }
        if !seen.insert(pattern.as_str()) {
            return Err(format!(
                "the path pattern {pattern:?} comes twice in the list"
            ));
        }
        bytes = bytes.saturating_add(pattern.len());
        if bytes > LIST_BYTES {
            return Err(format!(
                "the list of path patterns is longer than the {LIST_BYTES} bytes that one list may have"
            ));
        }
    }
    Ok(())
}

/// Read the patterns of a working file in the form of a `.gitignore` (D4).
///
/// Each line holds one pattern. A blank line, and a line whose first character is `#`,
/// hold none. A final `\r` of a line is dropped. A line that starts with `!` is a
/// negation in Git, which a Fossil glob does not have, so it is refused by its line number.
/// The list then passes [`check_list`].
/// # Arguments
/// * `text` - The text of the working file.
/// # Returns
/// The patterns, in the order of their lines.
/// # Errors
/// Refuses a line that starts with `!`, and a pattern or a list that [`check_list`]
/// refuses, each with its line number.
/// # Examples
/// ```
/// use gossil::compartment_paths::parse_lines;
/// assert_eq!(parse_lines("# notes\n\n.claude/*\r\ninternal_docs/*\n").unwrap(),
///            vec![".claude/*".to_owned(), "internal_docs/*".to_owned()]);
/// assert!(parse_lines("a\n!b\n").unwrap_err().contains("line 2"));
/// ```
pub fn parse_lines(text: &str) -> Result<Vec<String>, String> {
    let mut patterns: Vec<String> = Vec::new();
    for (index, line) in text.split('\n').enumerate() {
        let number = index + 1;
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('!') {
            return Err(format!(
                "line {number} starts with !, a negation in Git that a Fossil glob has not; write the patterns to keep, one on each line"
            ));
        }
        if line != line.trim() {
            return Err(format!(
                "line {number} starts or ends with a space; a pattern holds no space at its ends"
            ));
        }
        patterns.push(line.to_owned());
        check_list(&patterns).map_err(|reason| format!("line {number}: {reason}"))?;
    }
    Ok(patterns)
}

/// Give the stored value of a list, which is the JSON array of its patterns with no space.
/// # Arguments
/// * `patterns` - The patterns, in order.
/// # Returns
/// The JSON value.
pub(crate) fn to_json(patterns: &[String]) -> serde_json::Value {
    serde_json::Value::Array(
        patterns
            .iter()
            .map(|pattern| serde_json::Value::String(pattern.clone()))
            .collect(),
    )
}

/// Read a stored value back into its patterns.
/// # Arguments
/// * `value` - The decoded text of the J field `gossil_paths`.
/// # Returns
/// The patterns, or `None` for a value that is not a JSON array of strings in the form
/// that [`to_json`] gives, or a list that [`check_list`] refuses.
pub(crate) fn from_json(value: &str) -> Option<Vec<String>> {
    let patterns: Vec<String> = serde_json::from_str(value).ok()?;
    let canonical = serde_json::to_string(&to_json(&patterns)).ok()?;
    (canonical == value && check_list(&patterns).is_ok()).then_some(patterns)
}

/// The matcher of one list.
pub struct PathMatcher(Glob);

impl PathMatcher {
    /// Build the matcher of a list.
    /// # Arguments
    /// * `patterns` - A list that [`check_list`] accepts.
    /// # Returns
    /// The matcher.
    /// # Errors
    /// Refuses a list over the ceilings of [`check_list`].
    pub fn new(patterns: &[String]) -> Result<Self, String> {
        glob_from_patterns(
            patterns,
            Limits {
                list_bytes: LIST_BYTES,
                candidate_bytes: LIST_BYTES,
                patterns: PATTERNS,
                expression_bytes: LIST_BYTES,
            },
        )
        .map(Self)
        .map_err(|error| error.to_string())
    }

    /// Give the first pattern that matches a path.
    /// # Arguments
    /// * `path` - A path from the root of the working copy.
    /// # Returns
    /// The index of the first matching pattern, from 0, or `None`.
    /// # Errors
    /// Refuses a path over 1 MiB, far over the ceiling of a tracked path.
    pub fn first_match(&self, path: &str) -> Result<Option<usize>, String> {
        self.0
            .glob_match(path.as_bytes())
            .map(|index| index.checked_sub(1))
            .map_err(|error| error.to_string())
    }
}

/// Two compartments that claim one path, or one pattern (point s).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overlap {
    /// The path that both match, or `None` when both lists hold the same pattern.
    pub path: Option<String>,
    /// The name of the first compartment and its pattern that matches.
    pub first: (String, String),
    /// The name of the second compartment and its pattern that matches.
    pub second: (String, String),
}

impl std::fmt::Display for Overlap {
    /// Describe the overlap, with both compartments and both patterns.
    /// # Errors
    /// Returns the formatter error if writing fails.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ((a, p), (b, q)) = (&self.first, &self.second);
        match &self.path {
            Some(path) => write!(
                f,
                "the path {path} matches the pattern {p:?} of the compartment {a} and the pattern {q:?} of the compartment {b}; two compartments may not claim one path"
            ),
            None if p == q => write!(
                f,
                "the compartments {a} and {b} both hold the pattern {p:?}; two compartments may not claim one path"
            ),
            None => write!(
                f,
                "the pattern {p:?} of the compartment {a} and the pattern {q:?} of the compartment {b} differ only in letter case, so both claim the same paths; two compartments may not claim one path"
            ),
        }
    }
}

/// Find two compartments that claim one pattern or one known path (point s).
///
/// The check is by the paths that the caller knows, and by equal patterns, and not by the
/// patterns alone, because two patterns such as `*.md` and `notes/*` never meet in many
/// working copies.
/// # Arguments
/// * `lists` - The name and the list of each compartment with patterns.
/// * `paths` - The known paths, each from the root of the working copy.
/// # Returns
/// The first overlap, or `None`.
/// # Errors
/// Refuses a list that [`PathMatcher::new`] refuses, and a path over 1 MiB.
pub fn find_overlap<'a>(
    lists: &[(String, Vec<String>)],
    paths: impl IntoIterator<Item = &'a str>,
) -> Result<Option<Overlap>, String> {
    // A pattern claims a path also with ASCII letters folded, as `Claims` does, so two
    // patterns that differ only in case claim the same paths.
    let mut owners: std::collections::BTreeMap<String, (&str, &String)> =
        std::collections::BTreeMap::new();
    for (name, list) in lists {
        for pattern in list {
            if let Some((other, first)) =
                owners.insert(pattern.to_ascii_lowercase(), (name, pattern))
                && other != name
            {
                return Ok(Some(Overlap {
                    path: None,
                    first: (other.to_owned(), first.clone()),
                    second: (name.clone(), pattern.clone()),
                }));
            }
        }
    }
    let matchers = lists
        .iter()
        .map(|(name, list)| {
            let lower: Vec<String> = list.iter().map(|p| p.to_ascii_lowercase()).collect();
            Ok((name, list, PathMatcher::new(&lower)?))
        })
        .collect::<Result<Vec<_>, String>>()?;
    for path in paths {
        let folded = path.to_ascii_lowercase();
        let mut found: Option<(&String, &String)> = None;
        for (name, list, matcher) in &matchers {
            if let Some(index) = matcher.first_match(&folded)? {
                let pattern = &list[index];
                match found {
                    None => found = Some((name, pattern)),
                    Some((first, first_pattern)) => {
                        return Ok(Some(Overlap {
                            path: Some(path.to_owned()),
                            first: (first.clone(), first_pattern.clone()),
                            second: ((*name).clone(), pattern.clone()),
                        }));
                    }
                }
            }
        }
    }
    Ok(None)
}

/// One pattern that claims a path, with the compartment that holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Claim<'a> {
    /// The compartment that holds the pattern, or `None` for a pattern of
    /// [`DEFAULT_PATTERNS`] that no compartment holds yet (point u).
    pub compartment: Option<&'a str>,
    /// The registry ID of that compartment, 32 letters from `k` to `z`, when the claims
    /// were built with [`Claims::with_ids`]. Add stores it in the column `compartment` of
    /// the row of the working file.
    pub id: Option<&'a str>,
    /// The pattern, as stored.
    pub pattern: &'a str,
}

/// The patterns of one compartment, with a matcher of the patterns as stored and one of
/// the patterns with ASCII letters folded to lower case.
struct ClaimList {
    /// The compartment, or `None` for the default patterns that no compartment holds.
    compartment: Option<String>,
    /// The registry ID of the compartment, when it is known.
    id: Option<String>,
    /// The patterns, in order.
    patterns: Vec<String>,
    /// The matcher of the patterns as stored.
    exact: PathMatcher,
    /// The matcher of the patterns with ASCII letters folded.
    folded: PathMatcher,
}

impl ClaimList {
    /// Build the matchers of one list.
    /// # Arguments
    /// * `compartment` - The compartment, or `None`.
    /// * `id` - The registry ID of the compartment, or `None` when it is not known.
    /// * `patterns` - Its patterns, at least one.
    /// # Returns
    /// The list.
    /// # Errors
    /// Refuses a list over the ceilings of [`PathMatcher::new`].
    fn new(
        compartment: Option<String>,
        id: Option<String>,
        patterns: Vec<String>,
    ) -> Result<Self, String> {
        let lower: Vec<String> = patterns.iter().map(|p| p.to_ascii_lowercase()).collect();
        Ok(Self {
            exact: PathMatcher::new(&patterns)?,
            folded: PathMatcher::new(&lower)?,
            compartment,
            id,
            patterns,
        })
    }
}

/// The paths that the compartments claim, which no code branch may record.
///
/// Each pattern of each native compartment claims the paths that it matches. So does
/// each pattern of [`DEFAULT_PATTERNS`] that no compartment holds, until a compartment
/// holds it (point u). A pattern also claims a path that it matches with ASCII letters
/// folded to lower case, on every system, because a file system such as the default
/// one of macOS ignores case, and there `.Claude/a` names the working file `.claude/a`.
///
/// Add tracks a path that a native compartment claims for that compartment, and commit
/// records it on the private branch `gossil-compartment/ID` of the compartment. A path
/// that only a default pattern claims stays out of every branch.
pub struct Claims(Vec<ClaimList>);

impl Claims {
    /// Build the claims of the compartments.
    /// # Arguments
    /// * `compartments` - The name and the patterns of each native compartment, in the
    ///   order of its registry ID.
    /// # Returns
    /// The claims, with the default patterns that no compartment holds last.
    /// # Errors
    /// Refuses a list over the ceilings of [`PathMatcher::new`].
    /// # Examples
    /// ```
    /// use gossil::compartment_paths::Claims;
    /// let claims = Claims::new(&[("notes".to_owned(), vec!["notes/*".to_owned()])]).unwrap();
    /// assert_eq!(claims.claim("notes/a.md").unwrap().unwrap().compartment, Some("notes"));
    /// assert_eq!(claims.claim(".Claude/a").unwrap().unwrap().compartment, None);
    /// assert!(claims.claim("src/a.rs").unwrap().is_none());
    /// ```
    pub fn new(compartments: &[(String, Vec<String>)]) -> Result<Self, String> {
        let named: Vec<(Option<String>, String, Vec<String>)> = compartments
            .iter()
            .map(|(name, patterns)| (None, name.clone(), patterns.clone()))
            .collect();
        Self::build(&named)
    }

    /// Build the claims of the compartments, with the registry ID of each, which
    /// [`Claim::id`] then gives.
    /// # Arguments
    /// * `compartments` - The ID, the name and the patterns of each native compartment,
    ///   in the order of its registry ID.
    /// # Returns
    /// The claims, with the default patterns that no compartment holds last.
    /// # Errors
    /// Refuses a list over the ceilings of [`PathMatcher::new`].
    /// # Examples
    /// ```
    /// use gossil::compartment_paths::Claims;
    /// let id = "k".repeat(32);
    /// let claims =
    ///     Claims::with_ids(&[(id.clone(), "notes".to_owned(), vec!["notes/*".to_owned()])])
    ///         .unwrap();
    /// assert_eq!(claims.claim("notes/a.md").unwrap().unwrap().id, Some(id.as_str()));
    /// ```
    pub fn with_ids(compartments: &[(String, String, Vec<String>)]) -> Result<Self, String> {
        let named: Vec<(Option<String>, String, Vec<String>)> = compartments
            .iter()
            .map(|(id, name, patterns)| (Some(id.clone()), name.clone(), patterns.clone()))
            .collect();
        Self::build(&named)
    }

    /// Build the claims from the optional ID, the name and the patterns of each
    /// compartment.
    /// # Arguments
    /// * `compartments` - Each compartment, in the order of its registry ID.
    /// # Returns
    /// The claims, with the default patterns that no compartment holds last.
    /// # Errors
    /// Refuses a list over the ceilings of [`PathMatcher::new`].
    fn build(compartments: &[(Option<String>, String, Vec<String>)]) -> Result<Self, String> {
        let mut lists = Vec::new();
        for (id, name, patterns) in compartments {
            if !patterns.is_empty() {
                lists.push(ClaimList::new(
                    Some(name.clone()),
                    id.clone(),
                    patterns.clone(),
                )?);
            }
        }
        let unclaimed: Vec<String> = DEFAULT_PATTERNS
            .iter()
            .filter(|pattern| {
                !compartments
                    .iter()
                    .any(|(_, _, list)| list.iter().any(|held| held == *pattern))
            })
            .map(|pattern| (*pattern).to_owned())
            .collect();
        if !unclaimed.is_empty() {
            lists.push(ClaimList::new(None, None, unclaimed)?);
        }
        Ok(Self(lists))
    }

    /// Give the first pattern that claims a path.
    /// # Arguments
    /// * `path` - A path from the root of the working copy.
    /// # Returns
    /// The claim, or `None` for a code path.
    /// # Errors
    /// Refuses a path over 1 MiB.
    pub fn claim(&self, path: &str) -> Result<Option<Claim<'_>>, String> {
        let folded = path.to_ascii_lowercase();
        for list in &self.0 {
            let index = match list.exact.first_match(path)? {
                Some(index) => Some(index),
                None => list.folded.first_match(&folded)?,
            };
            if let Some(index) = index {
                return Ok(Some(Claim {
                    compartment: list.compartment.as_deref(),
                    id: list.id.as_deref(),
                    pattern: &list.patterns[index],
                }));
            }
        }
        Ok(None)
    }

    /// Give the claim of an entry of a walk. A folder is also tried with a final `/`, as
    /// the walk of `fossil add DIR` tries a folder against `ignore-glob`.
    /// # Arguments
    /// * `path` - The path of the entry from the root.
    /// * `directory` - Whether the entry is a folder.
    /// # Returns
    /// The claim, or `None`.
    /// # Errors
    /// Refuses a path over 1 MiB.
    pub fn entry(&self, path: &str, directory: bool) -> Result<Option<Claim<'_>>, String> {
        if let Some(claim) = self.claim(path)? {
            return Ok(Some(claim));
        }
        if directory {
            return self.claim(&format!("{path}/"));
        }
        Ok(None)
    }

    /// Give the claim of a path that add names. The claim is of the path, or of one of
    /// its folders, as a walk would leave that folder out.
    /// # Arguments
    /// * `path` - The named path from the root.
    /// * `directory` - Whether the path names a folder.
    /// # Returns
    /// The claim, or `None`.
    /// # Errors
    /// Refuses a path over 1 MiB.
    pub fn named(&self, path: &str, directory: bool) -> Result<Option<Claim<'_>>, String> {
        if let Some(claim) = self.entry(path, directory)? {
            return Ok(Some(claim));
        }
        for (end, _) in path.match_indices('/') {
            if let Some(claim) = self.entry(&path[..end], true)? {
                return Ok(Some(claim));
            }
        }
        Ok(None)
    }

    /// Give each pattern of a compartment with a known registry ID, which add tracks.
    /// # Returns
    /// The patterns, in the order of the claims.
    /// # Examples
    /// ```
    /// use gossil::compartment_paths::Claims;
    /// let id = "k".repeat(32);
    /// let claims =
    ///     Claims::with_ids(&[(id, "notes".to_owned(), vec!["notes/*".to_owned()])]).unwrap();
    /// assert_eq!(claims.native_patterns(), ["notes/*"]);
    /// ```
    pub fn native_patterns(&self) -> Vec<&str> {
        self.0
            .iter()
            .filter(|list| list.id.is_some())
            .flat_map(|list| list.patterns.iter().map(String::as_str))
            .collect()
    }

    /// Give every pattern, each once, in the order of the claims.
    /// # Returns
    /// The patterns.
    pub fn patterns(&self) -> Vec<&str> {
        let mut seen = std::collections::BTreeSet::new();
        self.0
            .iter()
            .flat_map(|list| list.patterns.iter().map(String::as_str))
            .filter(|pattern| seen.insert(*pattern))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each rule of a pattern refuses its case, with the pattern in the reason.
    #[test]
    fn a_pattern_is_checked_by_each_rule() {
        for (bad, reason) in [
            ("", "is empty"),
            ("a\tb", "control character"),
            ("a\u{7f}", "control character"),
            ("/a", "starts with /"),
            ("a/../b", ".. part"),
            ("a/", "ends with /"),
            ("./a", ". part"),
            ("a//b", "empty part"),
        ] {
            let error = check_pattern(bad).unwrap_err();
            assert!(error.contains(reason), "{bad:?}: {error}");
        }
        assert!(check_pattern(&"a".repeat(4097)).is_err());
        assert!(check_pattern(&"a".repeat(4096)).is_ok());
        assert!(check_pattern("a b,c/'d\"").is_ok());
    }

    /// A list refuses the folder `.gossil` in any case, a repeated pattern and too many
    /// patterns, and keeps a wildcard that could match below `.gossil/`.
    #[test]
    fn a_list_refuses_the_gossil_folder_and_repeats() {
        for bad in [
            ".gossil",
            ".gossil/*",
            ".GOSSIL/x",
            ".Gossil/capture/*",
            "[.]gossil/*",
            "?gossil/*",
            "[.]GOSSIL",
            ".g*",
            "*",
            "*/x",
            ".gossi[l]/checkout.json",
        ] {
            let error = check_list(&[bad.to_owned()]).unwrap_err();
            assert!(error.contains("folder .gossil"), "{bad}: {error}");
        }
        for good in [
            "*.notes.md",
            "*.json",
            ".gossil-notes/*",
            "gossil/*",
            "[a-z]gossil/*",
        ] {
            assert!(check_list(&[good.to_owned()]).is_ok(), "{good}");
        }
        let many: Vec<String> = (0..=PATTERNS).map(|n| n.to_string()).collect();
        assert!(check_list(&many).unwrap_err().contains("65536"));
        let long: Vec<String> = (0..300)
            .map(|n| format!("{n:04}{}", "x".repeat(4000)))
            .collect();
        assert!(check_list(&long).unwrap_err().contains("bytes"));
    }

    /// The lines of a working file give their patterns, and each refusal names its line.
    #[test]
    fn lines_give_patterns_and_refusals_name_the_line() {
        assert_eq!(parse_lines("").unwrap(), Vec::<String>::new());
        assert_eq!(parse_lines("  \n#x\n").unwrap(), Vec::<String>::new());
        assert!(parse_lines("a\n b\n").unwrap_err().starts_with("line 2"));
        assert!(parse_lines("a\na\n").unwrap_err().starts_with("line 2"));
        assert!(parse_lines("/a\n").unwrap_err().starts_with("line 1"));
        assert!(parse_lines("!a\n").unwrap_err().contains("negation"));
    }

    /// The stored value round-trips, and every other form is refused.
    #[test]
    fn the_stored_value_round_trips_and_refuses_other_forms() {
        let list = vec![".claude/*".to_owned(), "é \"x\"".to_owned()];
        let text = serde_json::to_string(&to_json(&list)).unwrap();
        assert_eq!(text, r#"[".claude/*","é \"x\""]"#);
        assert_eq!(from_json(&text), Some(list));
        assert_eq!(from_json("[]"), Some(vec![]));
        for bad in [
            "[ ]",
            "[\"a\",\"a\"]",
            "[1]",
            "\"a\"",
            "null",
            "[\"/a\"]",
            "x",
        ] {
            assert_eq!(from_json(bad), None, "{bad}");
        }
    }

    /// The matcher gives the first matching pattern, and a wildcard crosses `/`.
    #[test]
    fn the_matcher_gives_the_first_match() {
        let matcher = PathMatcher::new(&["a/*".to_owned(), "*.md".to_owned()]).unwrap();
        assert!(check_list(&["a/*".to_owned(), "*.md".to_owned()]).is_ok());
        assert_eq!(matcher.first_match("a/b.md").unwrap(), Some(0));
        assert_eq!(matcher.first_match("x/y/z.md").unwrap(), Some(1));
        assert_eq!(matcher.first_match("b").unwrap(), None);
        assert!(matcher.first_match(&"a".repeat(LIST_BYTES + 1)).is_err());
    }

    /// An equal pattern and a known path that two lists match are overlaps, and a path
    /// that one list matches is not.
    #[test]
    fn overlaps_are_found_by_equal_patterns_and_by_known_paths() {
        let lists = vec![
            ("agent".to_owned(), vec![".claude/*".to_owned()]),
            ("notes".to_owned(), vec!["*.md".to_owned()]),
        ];
        assert_eq!(
            find_overlap(&lists, ["README.md", ".claude/a"]).unwrap(),
            None
        );
        let found = find_overlap(&lists, ["x", ".claude/plan.md"])
            .unwrap()
            .unwrap();
        assert_eq!(found.path.as_deref(), Some(".claude/plan.md"));
        assert_eq!(found.first, ("agent".to_owned(), ".claude/*".to_owned()));
        assert_eq!(found.second, ("notes".to_owned(), "*.md".to_owned()));
        assert!(
            found
                .to_string()
                .contains("two compartments may not claim one path")
        );
        let same = vec![
            ("a".to_owned(), vec!["x/*".to_owned()]),
            ("b".to_owned(), vec!["x/*".to_owned()]),
        ];
        let found = find_overlap(&same, []).unwrap().unwrap();
        assert_eq!(found.path, None);
        assert!(found.to_string().contains("both hold the pattern"));
        // Two patterns that differ only in case claim the same paths.
        let folded = find_overlap(
            &[
                ("a".to_owned(), vec![".claude/*".to_owned()]),
                ("b".to_owned(), vec![".CLAUDE/*".to_owned()]),
            ],
            std::iter::empty(),
        )
        .unwrap()
        .unwrap();
        assert!(
            folded.to_string().contains("differ only in letter case"),
            "{folded}"
        );
        // A known path that two patterns meet only with case folded.
        let path = find_overlap(
            &[
                ("a".to_owned(), vec!["notes/*".to_owned()]),
                ("b".to_owned(), vec!["*.MD".to_owned()]),
            ],
            ["notes/plan.md"],
        )
        .unwrap()
        .unwrap();
        assert_eq!(path.path.as_deref(), Some("notes/plan.md"));
    }

    /// A list holds no pattern that `--paths-from` would drop or refuse, so the output of
    /// `show --paths` reads back.
    #[test]
    fn a_list_holds_only_patterns_that_read_back() {
        for bad in ["#hash/*", "!bang/*", " lead/*", "trail/* "] {
            let error = check_list(&[bad.to_owned()]).unwrap_err();
            assert!(error.contains("--paths-from"), "{bad}: {error}");
        }
        let good = vec!["a#/*".to_owned(), "x !y".to_owned()];
        let text: String = good.iter().map(|pattern| format!("{pattern}\n")).collect();
        assert_eq!(parse_lines(&text).unwrap(), good);
    }

    /// A list over the ceilings of a matcher is refused by the matcher and by the search
    /// for an overlap.
    #[test]
    fn a_matcher_refuses_a_list_over_its_ceilings() {
        let many: Vec<String> = (0..=PATTERNS).map(|index| format!("p{index}")).collect();
        assert!(PathMatcher::new(&many).is_err());
        let lists = vec![("big".to_owned(), many)];
        assert!(find_overlap(&lists, ["x"]).is_err());
        let long = vec!["a".repeat(PATTERN_BYTES); LIST_BYTES / PATTERN_BYTES + 1];
        assert!(PathMatcher::new(&long).is_err());
    }

    /// A claim names the compartment of its pattern, the default patterns that no
    /// compartment holds claim their paths with no compartment, a pattern claims a path
    /// in any letter case, and a named path is claimed by a pattern of one of its folders.
    #[test]
    fn claims_name_the_compartment_and_ignore_case() {
        let claims = Claims::new(&[
            ("agent".to_owned(), vec![".claude/*".to_owned()]),
            ("empty".to_owned(), vec![]),
            (
                "notes".to_owned(),
                vec!["Notes/*".to_owned(), "*.plan.md".to_owned()],
            ),
        ])
        .unwrap();
        let owner = |path: &str| {
            claims
                .claim(path)
                .unwrap()
                .map(|claim| (claim.compartment, claim.pattern))
        };
        assert_eq!(owner(".claude/a"), Some((Some("agent"), ".claude/*")));
        assert_eq!(owner(".CLAUDE/a"), Some((Some("agent"), ".claude/*")));
        assert_eq!(owner("notes/a"), Some((Some("notes"), "Notes/*")));
        assert_eq!(owner("src/x.PLAN.md"), Some((Some("notes"), "*.plan.md")));
        assert_eq!(owner(".Agents/x"), Some((None, ".agents/*")));
        assert_eq!(owner(".jlog/x"), Some((None, ".jlog/*")));
        assert_eq!(owner("src/a.rs"), None);
        assert_eq!(owner(".claude"), None);
        assert!(claims.entry(".claude", true).unwrap().is_some());
        assert!(claims.entry(".claude", false).unwrap().is_none());
        assert!(claims.named(".Claude/deep/x", false).unwrap().is_some());
        assert!(claims.named("notes", true).unwrap().is_some());
        assert!(claims.named("src/notes", true).unwrap().is_none());
        assert_eq!(
            claims.patterns(),
            [
                ".claude/*",
                "Notes/*",
                "*.plan.md",
                ".agents/*",
                ".jlog/*",
                ".agent/*"
            ]
        );
        assert!(claims.claim(&"a".repeat(LIST_BYTES + 1)).is_err());
        let all: Vec<String> = DEFAULT_PATTERNS.iter().map(|p| (*p).to_owned()).collect();
        let held = Claims::new(&[("agent".to_owned(), all)]).unwrap();
        assert_eq!(held.patterns(), DEFAULT_PATTERNS);
        assert!(
            held.0.iter().all(|list| list.compartment.is_some()),
            "no default pattern is left without a compartment"
        );
    }
}
