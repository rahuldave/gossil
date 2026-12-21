//! Read the name of a version, which is a keyword, a hash prefix, or a branch or tag name.
//!
//! The order is that of the branch and tag amendment, section "Version names":
//!
//! 1. `tip` and `latest`, the newest check-in of the repository, as in Fossil.
//! 2. `trunk`, the tip of the shared branch `trunk`.
//! 3. `current`, `prev`, `previous` and `next`.
//! 4. `private:NAME` and `shared:NAME`, the newest check-in of that scope with the
//!    branch or tag NAME. `tag:NAME` selects as a plain NAME does.
//! 5. A hash, or a unique hash prefix of at least 4 hexadecimal digits.
//! 6. A branch or tag name, the newest check-in with that name. A name that both scopes
//!    hold is refused, and the message shows both prefixed forms.
//!
//! `point:PREFIX` names a point of a change by a prefix of its payload hash, of at least
//! `POINT_DIGITS` (10) hexadecimal digits. `update`, `checkout`, `cat`, `diff` and `fork` take
//! it, and they resolve it to the members of the point. `revert` refuses it through
//! `takes_no_point` before its transaction, and `select` of `update.rs` refuses it for a
//! command that reaches it with a point. Both give the words of `no_point`. `task:ID` names
//! the changes of a task, not one version. So every command refuses it as a version name, and
//! names `gos v change show --at task:ID`.
//!
//! A branch or tag NAME is the tag `sym-NAME` of Fossil, and the newest check-in is the
//! one with the latest `event.mtime`, as `most_recent_event_with_tag` of Fossil's
//! `name.c` selects it. The scope of a check-in is private when the `private` table
//! holds it. A prefix ends at the first colon, so `shared:a:b` reads the name `a:b`.
//!
//! The first cut refuses dates and the prefixes `date:`, `root:`, `start:` and
//! `merge-in:` with status 69, and every other prefix too, such as the reserved prefix of
//! origin `teammate2:`.
//!
//! ## Recommendations
//! Resolve every name of a version through `parse` and `newest_with_name`, so that
//! each command reads names the same way.
use super::recorded_history::bounded_rows;
use super::update::text_value;
use super::{StorageError, Value};
use crate::storage::{WriteTransaction, content::Budget};

/// The most bytes of a branch or tag name, as the amendment's section "Limits" gives.
pub(super) const MAX_NAME_BYTES: usize = 255;

/// The names that work, for a refusal of a name that selects no check-in.
pub(super) const NAMES: &str = "A version is a full hash, a unique prefix of at least 4 hexadecimal digits, tip, latest, trunk, current, prev, previous, next, a branch or tag name, or private:NAME, shared:NAME or tag:NAME. gos v branch list -a lists the branches.";

/// The fewest hexadecimal digits of `point:PREFIX`, the digits of the address that
/// `gos v change show` prints.
pub(crate) const POINT_DIGITS: usize = 10;

/// The prefix of the version name of a point.
pub(crate) const POINT: &str = "point:";

/// The prefixes of Fossil that the first cut does not read yet.
const LATER_PREFIXES: [&str; 4] = ["date", "root", "start", "merge-in"];

/// The scope of the check-ins that a branch or tag name selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NameScope {
    /// Either scope. A name that both scopes hold is refused.
    Either,
    /// Only public check-ins, for `shared:NAME`.
    Shared,
    /// Only private check-ins, for `private:NAME`.
    Private,
}

/// The kind of a version name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Name<'a> {
    /// `tip` or `latest`.
    Tip,
    /// `trunk`.
    Trunk,
    /// `current`.
    Current,
    /// `prev` or `previous`.
    Prev,
    /// `next`.
    Next,
    /// A hash or a hash prefix, in lower case.
    Hash(String),
    /// A plain name that starts like a date. It selects a branch or tag of that name,
    /// and [`dated`] refuses it as a date when no check-in has the name.
    Dated(&'a str),
    /// The prefix of the payload hash of a point, in lower case, for `point:PREFIX`.
    Point(String),
    /// A branch or tag name, and the scope that it selects from.
    Symbol {
        /// The name, without its prefix.
        name: &'a str,
        /// The scope of its prefix.
        scope: NameScope,
    },
}

/// Say whether a name starts like a date, as `fossil_isdate` of Fossil's `name.c` reads
/// it.
///
/// A date starts with four digits, a hyphen, two digits, a hyphen and two digits.
/// # Arguments
/// * `name` - The name.
/// # Returns
/// True when the name reads as a date.
pub(super) fn is_date(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() >= 10
        && bytes[..10].iter().enumerate().all(|(index, byte)| {
            if index == 4 || index == 7 {
                *byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
}

/// Check the length of a branch or tag name that a command reads.
/// # Arguments
/// * `name` - The name, without its prefix.
/// # Returns
/// Success for a name of 1 to [`MAX_NAME_BYTES`] bytes.
/// # Errors
/// Refuses an empty name and a longer one, and names the rule.
pub(super) fn check_length(name: &str) -> Result<(), StorageError> {
    if name.is_empty() {
        return Err(StorageError::state(
            "a branch or tag name has 1 to 255 bytes, and this one is empty",
        ));
    }
    if name.len() > MAX_NAME_BYTES {
        return Err(StorageError::state(format!(
            "a branch or tag name has 1 to 255 bytes, and this one has {}",
            name.len()
        )));
    }
    Ok(())
}

/// Read what kind of version a name is.
/// # Arguments
/// * `name` - The name of the command line.
/// # Returns
/// The kind of the name.
/// # Errors
/// Refuses with status 69 a date, a name with a date, a prefix that the first cut lacks
/// and every other prefix. Refuses with status 1 an empty name, a name over 255 bytes,
/// `task:ID`, and a point prefix that is not 10 to 64 hexadecimal digits.
pub(super) fn parse(name: &str) -> Result<Name<'_>, StorageError> {
    match name {
        "tip" | "latest" => return Ok(Name::Tip),
        "trunk" => return Ok(Name::Trunk),
        "current" => return Ok(Name::Current),
        "prev" | "previous" => return Ok(Name::Prev),
        "next" => return Ok(Name::Next),
        _ => (),
    }
    // A plain name that starts like a date may be a tag that stock Fossil made, such
    // as `2026-12-01-rc`. The caller looks it up as a tag, and refuses it as a date
    // only when no check-in has that name.
    if is_date(name) {
        if name.contains(':') {
            // A time of day holds a colon, which no tag of this form needs.
            return Err(dated(name));
        }
        check_length(name)?;
        return Ok(Name::Dated(name));
    }
    if let Some(prefix) = name.strip_prefix(POINT) {
        return point_prefix(prefix).map(Name::Point);
    }
    not_a_task(name)?;
    if let Some((prefix, rest)) = name.split_once(':') {
        let scope = match prefix {
            "private" => NameScope::Private,
            "shared" => NameScope::Shared,
            "tag" => NameScope::Either,
            _ if LATER_PREFIXES.contains(&prefix) => {
                return Err(StorageError::unsupported(format!(
                    "gossil: the prefix {prefix}: is not supported in this build"
                )));
            }
            _ if is_date(rest) => {
                return Err(StorageError::unsupported(format!(
                    "gossil: a version named by a branch and a date, such as {name:?}, is not supported in this build"
                )));
            }
            _ => {
                return Err(StorageError::unsupported(format!(
                    "gossil: the prefix {prefix}: is not supported in this build; a version name takes the prefix private:, shared: or tag:"
                )));
            }
        };
        check_length(rest)?;
        return Ok(Name::Symbol { name: rest, scope });
    }
    if (4..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(Name::Hash(name.to_ascii_lowercase()));
    }
    check_length(name)?;
    Ok(Name::Symbol {
        name,
        scope: NameScope::Either,
    })
}

/// Refuse `task:ID` as a version name.
///
/// A task can have several changes, and each change several points, so `task:ID` names
/// not one version.
/// # Arguments
/// * `name` - The name of the command line.
/// # Returns
/// Success for each name that does not start with `task:`.
/// # Errors
/// Refuses `task:ID` with status 1, and names `gos v change show --at task:ID`.
pub(super) fn not_a_task(name: &str) -> Result<(), StorageError> {
    if name.starts_with("task:") {
        return Err(StorageError::state(format!(
            "{name:?} names the changes of a task, and no one version; gos v change show --at {name} lists the points of the task, and point:PREFIX names one of them"
        )));
    }
    Ok(())
}

/// Refuse `point:PREFIX` as the version of a command that takes no point.
///
/// `revert` refuses a point through it, with the words of [`no_point`].
/// # Arguments
/// * `name` - The name of the command line.
/// # Returns
/// Success for each name that does not start with `point:`.
/// # Errors
/// Refuses `point:PREFIX` with status 1, also a PREFIX that is no address of a point.
pub(super) fn takes_no_point(name: &str) -> Result<(), StorageError> {
    if name.starts_with(POINT) {
        return Err(no_point(name));
    }
    Ok(())
}

/// Build the refusal of a point by a command that takes no point.
/// # Arguments
/// * `name` - The name of the command line.
/// # Returns
/// The refusal, of status 1.
pub(super) fn no_point(name: &str) -> StorageError {
    StorageError::state(format!(
        "{name:?} names a point, which only update, checkout, cat, diff and fork take as a version"
    ))
}

/// Check the prefix of `point:PREFIX`.
/// # Arguments
/// * `prefix` - The text after `point:`.
/// # Returns
/// The prefix in lower case.
/// # Errors
/// Refuses a prefix that is not [`POINT_DIGITS`] to 64 hexadecimal digits.
pub(crate) fn point_prefix(prefix: &str) -> Result<String, StorageError> {
    if (POINT_DIGITS..=64).contains(&prefix.len()) && prefix.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Ok(prefix.to_ascii_lowercase());
    }
    Err(StorageError::state(format!(
        "point:{prefix} is no address of a point: an address has {POINT_DIGITS} to 64 hexadecimal digits after point:, as gos v change show prints it"
    )))
}

/// Find the newest check-in of one scope that carries the tag `sym-NAME`.
///
/// The scope of a name is the scope of the artifact that set it. That artifact is the
/// check-in that started a branch, the check-in with the card of `commit --tag`, or
/// the control artifact of `tag add`. So a private tag on a public check-in is a private name.
/// # Arguments
/// * `tx` - The transaction.
/// * `name` - The branch or tag name.
/// * `private` - True for the private scope.
/// * `width` - The ceiling of one value.
/// * `work` - The operation ledger.
/// # Returns
/// The hash of the check-in, or `None` when no check-in of the scope has the name.
/// # Errors
/// Refuses SQL failures and exhausted work.
async fn newest_of_scope(
    tx: &mut WriteTransaction<'_>,
    name: &str,
    private: bool,
    width: usize,
    work: &mut Budget,
) -> Result<Option<String>, StorageError> {
    let rows = bounded_rows(
        tx,
        "SELECT CAST(b.uuid AS BLOB) FROM tag t JOIN tagxref x ON x.tagid=t.tagid AND x.tagtype>0 JOIN event e ON e.objid=x.rid AND e.type='ci' JOIN blob b ON b.rid=x.rid WHERE t.tagname='sym-'||?1 AND EXISTS(SELECT 1 FROM private v WHERE v.rid=coalesce(nullif(x.srcid,0),x.origid))=?2 ORDER BY e.mtime DESC,x.rid DESC LIMIT 1",
        vec![Value::Text(name.into()), Value::Integer(i64::from(private))],
        1,
        width,
        work,
    )
    .await?;
    rows.first()
        .and_then(|row| row.first())
        .map(|hash| text_value(hash, "version name hash"))
        .transpose()
}

/// Find the check-in that a branch or tag name selects.
/// # Arguments
/// * `tx` - The transaction.
/// * `name` - The name, without its prefix.
/// * `scope` - The scope of its prefix.
/// * `width` - The ceiling of one value.
/// * `work` - The operation ledger.
/// # Returns
/// The hash of the newest check-in with the name, in the scope, or `None` when no
/// check-in of the scope has the name.
/// # Errors
/// Refuses a plain name that both scopes hold, and shows both prefixed forms.
pub(super) async fn newest_with_name(
    tx: &mut WriteTransaction<'_>,
    name: &str,
    scope: NameScope,
    width: usize,
    work: &mut Budget,
) -> Result<Option<String>, StorageError> {
    let shared = if scope == NameScope::Private {
        None
    } else {
        newest_of_scope(tx, name, false, width, work).await?
    };
    let private = if scope == NameScope::Shared {
        None
    } else {
        newest_of_scope(tx, name, true, width, work).await?
    };
    match (shared, private) {
        (Some(_), Some(_)) => Err(StorageError::state(format!(
            "the name {name:?} is a private name and a shared name; give private:{name} or shared:{name}"
        ))),
        (Some(hash), None) | (None, Some(hash)) => Ok(Some(hash)),
        (None, None) => Ok(None),
    }
}

/// Refuse a plain name that starts like a date and that no check-in has as a name.
/// # Arguments
/// * `name` - The name.
/// # Returns
/// The refusal with status 69, since this build reads no version by its date.
pub(super) fn dated(name: &str) -> StorageError {
    StorageError::unsupported(format!(
        "gossil: a version named by a date, such as {name:?}, is not supported in this build"
    ))
}

/// Refuse a branch or tag name that no check-in of its scope has.
/// # Arguments
/// * `name` - The name, without its prefix.
/// * `scope` - The scope of its prefix.
/// # Returns
/// The refusal, which lists the names that work.
pub(super) fn unknown_name(name: &str, scope: NameScope) -> StorageError {
    let what = match scope {
        NameScope::Either => "no check-in",
        NameScope::Shared => "no shared check-in",
        NameScope::Private => "no private check-in",
    };
    StorageError::state(format!(
        "{what} has the branch or tag name {name:?}. {NAMES}"
    ))
}

#[cfg(test)]
mod tests {
    //! Check each kind of name and each refusal of the parser.
    use super::*;

    /// The keywords come first, then the prefixes, then a hash, then a plain name.
    #[test]
    fn names_read_in_the_order_of_the_amendment() {
        assert_eq!(parse("tip").unwrap(), Name::Tip);
        assert_eq!(parse("latest").unwrap(), Name::Tip);
        assert_eq!(parse("trunk").unwrap(), Name::Trunk);
        assert_eq!(parse("current").unwrap(), Name::Current);
        assert_eq!(parse("prev").unwrap(), Name::Prev);
        assert_eq!(parse("previous").unwrap(), Name::Prev);
        assert_eq!(parse("next").unwrap(), Name::Next);
        assert_eq!(parse("ABCD").unwrap(), Name::Hash("abcd".into()));
        assert_eq!(
            parse("abc").unwrap(),
            Name::Symbol {
                name: "abc",
                scope: NameScope::Either
            }
        );
        assert_eq!(
            parse(&"a".repeat(65)).unwrap(),
            Name::Symbol {
                name: &"a".repeat(65),
                scope: NameScope::Either
            }
        );
        assert_eq!(
            parse("release-1").unwrap(),
            Name::Symbol {
                name: "release-1",
                scope: NameScope::Either
            }
        );
        assert_eq!(
            parse("private:wip").unwrap(),
            Name::Symbol {
                name: "wip",
                scope: NameScope::Private
            }
        );
        assert_eq!(
            parse("shared:abcd").unwrap(),
            Name::Symbol {
                name: "abcd",
                scope: NameScope::Shared
            }
        );
        assert_eq!(
            parse("shared:a:b").unwrap(),
            Name::Symbol {
                name: "a:b",
                scope: NameScope::Shared
            }
        );
        assert_eq!(
            parse("tag:tip").unwrap(),
            Name::Symbol {
                name: "tip",
                scope: NameScope::Either
            }
        );
    }

    /// Dates and the prefixes that the first cut lacks exit 69 and name what is refused.
    #[test]
    fn dates_and_other_prefixes_are_unsupported() {
        // A plain name that starts like a date may be a tag of stock Fossil, so the
        // caller looks it up before it refuses the date.
        for name in ["2026-12-01", "2026-12-01-rc", "2026-12-01T09"] {
            assert_eq!(parse(name).unwrap(), Name::Dated(name));
            let error = dated(name);
            assert!(crate::storage::unsupported(&error), "{name}");
            assert!(error.to_string().contains("by a date"), "{name}: {error}");
        }
        assert!(parse(&format!("2026-12-01{}", "x".repeat(250))).is_err());
        for (name, words) in [
            ("2026-12-01T09:00", "by a date"),
            ("trunk:2026-12-01", "a branch and a date"),
            ("date:2026-12-01", "the prefix date:"),
            ("root:trunk", "the prefix root:"),
            ("start:trunk", "the prefix start:"),
            ("merge-in:trunk", "the prefix merge-in:"),
            ("teammate2:fix", "the prefix teammate2:"),
            (":fix", "the prefix :"),
        ] {
            let error = parse(name).unwrap_err();
            assert!(crate::storage::unsupported(&error), "{name}");
            assert!(error.to_string().contains(words), "{name}: {error}");
        }
        assert!(!is_date("2026-12-0"));
        assert!(!is_date("2026_12_01"));
        assert!(!is_date("20261201xx"));
    }

    /// `point:PREFIX` takes 10 to 64 hexadecimal digits, and `task:ID` is no version name.
    /// Both refusals exit 1.
    #[test]
    fn points_and_tasks() {
        assert_eq!(
            parse("point:ABCDEF0123").unwrap(),
            Name::Point("abcdef0123".into())
        );
        assert_eq!(
            parse(&format!("point:{}", "a".repeat(64))).unwrap(),
            Name::Point("a".repeat(64))
        );
        for name in [
            "point:abcdef012".to_owned(),
            "point:".to_owned(),
            "point:abcdefghij".to_owned(),
            format!("point:{}", "a".repeat(65)),
        ] {
            let error = parse(&name).unwrap_err();
            assert!(!crate::storage::unsupported(&error), "{name}");
            assert!(
                error.to_string().contains("is no address of a point"),
                "{name}"
            );
        }
        for name in ["task:kkk", "task:"] {
            let error = parse(name).unwrap_err();
            assert!(!crate::storage::unsupported(&error), "{name}");
            assert!(
                error
                    .to_string()
                    .contains(&format!("gos v change show --at {name} lists")),
                "{error}"
            );
        }
        assert!(not_a_task("trunk").is_ok());
    }

    /// A name of 0 or more than 255 bytes is refused with status 1, and names the rule.
    #[test]
    fn names_outside_the_limits_are_refused() {
        for name in ["private:", "shared:", "tag:"] {
            let error = parse(name).unwrap_err();
            assert!(!crate::storage::unsupported(&error));
            assert!(error.to_string().contains("this one is empty"), "{name}");
        }
        let long = "x".repeat(256);
        for name in [long.clone(), format!("private:{long}")] {
            let error = parse(&name).unwrap_err();
            assert!(!crate::storage::unsupported(&error));
            assert!(error.to_string().contains("this one has 256"));
        }
        assert!(parse(&"x".repeat(255)).is_ok());
        assert_eq!(
            check_length("").unwrap_err().to_string(),
            "a branch or tag name has 1 to 255 bytes, and this one is empty"
        );
    }

    /// A command that takes no point refuses each name that starts with `point:`, a
    /// prefix of no address included, and takes every other name.
    #[test]
    fn a_command_that_takes_no_point_refuses_each_point() {
        for name in ["point:abcdef0123", "point:ABCDEF0123", "point:zz", "point:"] {
            let error = takes_no_point(name).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!(
                    "{name:?} names a point, which only update, checkout, cat, diff and fork take as a version"
                )
            );
        }
        for name in ["trunk", "abcdef0123", "tag:point", "Point:abcdef0123"] {
            takes_no_point(name).unwrap();
        }
    }
}
