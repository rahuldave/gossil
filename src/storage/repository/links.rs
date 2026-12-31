//! Resolve the wikilinks of the Markdown working files of a working copy, for `gos v links`.
//!
//! This module builds the first half of slice 2 of the wikilinks amendment of the
//! specification. It holds the resolver of WKL-02 to WKL-11. Its sources are the working
//! files of the code and of the native compartments. [`crate::wikilink::parse`] finds the links
//! of a text. This module finds the one target that each link names, or the reason that it
//! names none.
//!
//! A path target is read at one set of check-ins (WKL-05). With no version, the code is read
//! as the working copy tracks it and each compartment at the C that the working copy shows,
//! with each pending add and without each path that `gos v rm` marked. With a version, the
//! code is read at one code check-in X and each compartment at the paired C of X, also when X
//! is the head, through
//! [`AtHead::Paired`](crate::storage::repository::compartment_read::AtHead::Paired) of
//! `part_at`. The bytes of each source come from the same check-ins. A task, an artifact, a
//! change, a check-in and a point do not depend on the version (WKL-06).
//!
//! The resolver runs in the one read snapshot of a read command. It takes no write lock,
//! writes no row and writes no artifact (WKL-10). It reads only what the SQLite file holds, and
//! a target that the SQLite file lacks gives a refusal that says so, and nothing more
//! (WKL-11).
//!
//! ## Recommendations
//! Keep each rule of a target here. Reuse the rules of the other reads, such as
//! `read_version`, `part_at`, `paired_c`, `purge_time`, `point_prefix` and `unavailable_in`.
use super::compartment_branch::{ShownCompartment, captured};
use super::compartment_read::{
    AtHead, ReadParts, ReadScope, ReadWork, part_at, read_parts, read_version,
};
use super::recorded_history::{RecordedCommit, RecordedFile, bounded_rows};
use super::tracking::{TrackingLimits, capture};
use super::update::{Line, text_value};
use super::{AdmissionLimits, LocalOwnerRepository, ParseWork, StorageError};
use crate::storage::{WriteTransaction, content::Budget, policy::Principal};
use crate::wikilink::{KindWord, LinkKind, PathPart, Target, Wikilink};
use libsql::Value;
use std::collections::BTreeMap;

/// The most candidates that a refusal lists (WKL-06).
const CANDIDATES: usize = 8;

/// One request to resolve the links of the working files of a working copy.
#[derive(Clone, Copy, Debug)]
pub struct LinksRequest<'a> {
    /// The version name of `-r`, or `None` to read the working copy (WKL-05).
    pub version: Option<&'a str>,
    /// The paths of `--path`, from the root of the working copy. A folder names each
    /// Markdown working file below it, and `.` names the root. No path names each Markdown
    /// working file of the parts that the request covers.
    pub paths: &'a [String],
    /// The value of `--compartment`: `main` for the code, the name of one compartment, or
    /// `None` for the code and every compartment. It limits the sources only. A link still
    /// searches every part.
    pub compartment: Option<&'a str>,
    /// Read a working file of any name as Markdown, as `--markdown` asks (WKL-08).
    pub markdown: bool,
}

/// Whether a target is private or public (WKL-11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Privacy {
    /// The target is private, so no clone of the SQLite file holds it.
    Private,
    /// The target is public.
    Public,
}

impl Privacy {
    /// Give the word of the privacy.
    /// # Returns
    /// `private` or `public`.
    /// # Examples
    /// ```
    /// assert_eq!(gossil::storage::Privacy::Private.as_str(), "private");
    /// ```
    pub fn as_str(self) -> &'static str {
        match self {
            Privacy::Private => "private",
            Privacy::Public => "public",
        }
    }

    /// Give the privacy of a flag.
    /// # Arguments
    /// * `private` - Whether the target is private.
    /// # Returns
    /// The privacy.
    fn of(private: bool) -> Privacy {
        if private {
            Privacy::Private
        } else {
            Privacy::Public
        }
    }
}

/// What a path target names (WKL-03).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathKind {
    /// A working file.
    File,
    /// A captured path below `.gossil/capture/`.
    Captured,
    /// A folder of at least one path of the part.
    Folder,
}

impl PathKind {
    /// Give the word of the kind.
    /// # Returns
    /// `file`, `captured` or `folder`.
    /// # Examples
    /// ```
    /// assert_eq!(gossil::storage::PathKind::Folder.as_str(), "folder");
    /// ```
    pub fn as_str(self) -> &'static str {
        match self {
            PathKind::File => "file",
            PathKind::Captured => "captured",
            PathKind::Folder => "folder",
        }
    }
}

/// The one target that a link names (WKL-09).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    /// A path of the code or of a native compartment.
    Path {
        /// The part, `main` for the code or the name of a compartment.
        part: String,
        /// The path from the root of the working copy.
        path: String,
        /// A working file, a captured path or a folder.
        kind: PathKind,
        /// The check-in that the resolver read the part at, or `None` for a part that the
        /// working copy shows at no check-in.
        checkin: Option<String>,
        /// The hash of the artifact of the working file, or `None` for a folder and a
        /// pending add.
        artifact: Option<String>,
        /// True for a pending add of the working copy, which no check-in holds yet.
        pending: bool,
        /// The date of the purge when `gos v purge` removed the bytes of the working file.
        purged: Option<String>,
        /// The privacy of the check-in that the resolver read the part at.
        privacy: Privacy,
    },
    /// A Gest task.
    Task {
        /// Its full ID.
        id: String,
        /// Its title.
        title: String,
        /// Its status, such as `open`.
        status: String,
        /// Its privacy.
        privacy: Privacy,
    },
    /// A Gest artifact.
    Artifact {
        /// Its full ID.
        id: String,
        /// Its kind: `change`, `compartment`, `git source` or `artifact`.
        kind: String,
        /// Its title.
        title: String,
        /// Its privacy.
        privacy: Privacy,
    },
    /// A logical change.
    Change {
        /// Its full key.
        key: String,
        /// The title of its entity.
        title: String,
        /// Whether it has a done mark.
        done: bool,
        /// Its privacy.
        privacy: Privacy,
    },
    /// A check-in of any part.
    Checkin {
        /// Its full hash.
        hash: String,
        /// Its part, `main` for the code or the name of a compartment.
        part: String,
        /// Its branch, if it has one.
        branch: Option<String>,
        /// Each `unavailable: PATH, purged on DATE` line of `unavailable_in`.
        unavailable: Vec<String>,
        /// Its privacy, private when Fossil's table `private` holds it.
        privacy: Privacy,
    },
    /// A live point of a change.
    Point {
        /// The full payload hash of the point.
        hash: String,
        /// The key of its change.
        change: String,
        /// Its privacy.
        privacy: Privacy,
    },
}

/// Why a link names no target (WKL-09).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkRefusal {
    /// The reason, in the words that the command prints.
    pub reason: String,
    /// Each candidate in its prefixed form, such as `[[main:a.md]]`, up to eight for a
    /// prefix of two or more.
    pub candidates: Vec<String>,
}

/// One link of a source, with its target or its refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedLink {
    /// The number of the row of text that holds `[[`, from 1.
    pub line: usize,
    /// The column of `[[`, from 1, in Unicode scalar values.
    pub column: usize,
    /// The byte offset of `[[`.
    pub offset: usize,
    /// The link as written.
    pub written: String,
    /// A link or an embed.
    pub kind: LinkKind,
    /// The target, with its anchor.
    pub target: String,
    /// The label, or `None`.
    pub label: Option<String>,
    /// The anchor, or `None`. It is never checked in v1 (WKL-07).
    pub anchor: Option<String>,
    /// The target that the link resolves to, or the refusal of the link.
    pub result: Result<LinkTarget, LinkRefusal>,
}

/// One source of links, which is a working file of one part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkSource {
    /// The part, `main` for the code or the name of a compartment, or `None` for a
    /// `--path` that names no source.
    pub part: Option<String>,
    /// The path from the root of the working copy.
    pub path: String,
    /// The links, in the order of the text, or the reason that the source cannot be read.
    pub links: Result<Vec<ResolvedLink>, String>,
}

/// What [`LocalOwnerRepository::resolve_links`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinksReport {
    /// Each source, the code first, then each compartment in the order of its registry ID,
    /// each in path order, then each `--path` that names no source.
    pub sources: Vec<LinkSource>,
}

/// One path of a part at the version of the read.
#[derive(Clone)]
struct Entry {
    /// The recorded file, or `None` for a pending add.
    file: Option<RecordedFile>,
}

/// The paths of one part at the version of the read.
struct PartTree {
    /// The registry ID of the compartment, or `None` for the code.
    id: Option<String>,
    /// `main`, or the name of the compartment.
    name: String,
    /// The check-in that the part is read at.
    checkin: Option<String>,
    /// Whether that check-in is private.
    private: bool,
    /// Each path, in path order.
    files: BTreeMap<String, Entry>,
}

impl PartTree {
    /// Say whether a path names a folder of the part.
    /// # Arguments
    /// * `path` - The path.
    /// # Returns
    /// True when a path of the part is below it.
    fn folder(&self, path: &str) -> bool {
        let below = format!("{path}/");
        self.files
            .range::<str, _>((
                std::ops::Bound::Included(below.as_str()),
                std::ops::Bound::Unbounded,
            ))
            .next()
            .is_some_and(|(key, _)| key.starts_with(&below))
    }

    /// Say whether each path below a folder is a pending add, which no clone can hold.
    /// # Arguments
    /// * `path` - The folder.
    /// # Returns
    /// True when no path below the folder is recorded in a check-in.
    fn only_pending(&self, path: &str) -> bool {
        let below = format!("{path}/");
        self.files
            .range::<str, _>((
                std::ops::Bound::Included(below.as_str()),
                std::ops::Bound::Unbounded,
            ))
            .take_while(|(key, _)| key.starts_with(&below))
            .all(|(_, entry)| entry.file.is_none())
    }
}

/// Say whether a working file is Markdown by its name (WKL-08).
/// # Arguments
/// * `path` - The path.
/// # Returns
/// True for a name that ends in `.md` or `.markdown`, in any letter case.
fn markdown_name(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    name.ends_with(".md") || name.ends_with(".markdown")
}

/// Build a refusal with no candidate.
/// # Arguments
/// * `reason` - The reason.
/// # Returns
/// The refusal.
fn refused(reason: impl Into<String>) -> LinkRefusal {
    LinkRefusal {
        reason: reason.into(),
        candidates: Vec::new(),
    }
}

/// Say whether a body is a Gest ID or a prefix of one.
/// # Arguments
/// * `body` - The body of the target.
/// # Returns
/// True for 1 to 32 letters from `k` to `z`.
fn gest_id(body: &str) -> bool {
    (1..=32).contains(&body.len()) && body.bytes().all(|b| (b'k'..=b'z').contains(&b))
}

/// Simplify a path of a link by the rules of `src/file_path.rs` (WKL-03).
/// # Arguments
/// * `source` - The path of the source, for a relative path.
/// * `path` - The path as written.
/// * `relative` - Whether the path is relative to the folder of the source.
/// * `max` - The ceiling of one path, in bytes.
/// # Returns
/// The path from the root.
/// # Errors
/// Refuses a NUL, a path that names the root or climbs above it, and a path over the
/// ceiling.
fn simplified(source: &str, path: &str, relative: bool, max: usize) -> Result<String, LinkRefusal> {
    if path.contains('\0') {
        return Err(refused("the path holds a NUL"));
    }
    let joined = match source.rsplit_once('/') {
        Some((folder, _)) if relative => format!("{folder}/{path}"),
        _ => path.to_owned(),
    };
    if joined.len() > max.saturating_mul(2) {
        return Err(refused(format!("the path is longer than {max} bytes")));
    }
    let bounds = crate::file_path::Limits {
        max_input_bytes: joined.len(),
        max_output_bytes: joined.len(),
    };
    let simple = crate::file_path::simplify_name(joined.as_bytes(), false, bounds)
        .map_err(|_| refused("the path names the root of the working copy, and no path"))?;
    // The input is UTF-8, and simplification only drops whole parts of it.
    let simple = String::from_utf8(simple).unwrap_or_default();
    if simple.is_empty() || simple == "/" || simple == "." {
        return Err(refused(
            "the path names the root of the working copy, and no path",
        ));
    }
    if simple == ".." || simple.starts_with("../") {
        return Err(refused(
            "the path climbs above the root of the working copy",
        ));
    }
    if simple.len() > max {
        return Err(refused(format!("the path is longer than {max} bytes")));
    }
    Ok(simple)
}

/// Read the rows of a query of the resolver as text.
/// # Arguments
/// * `tx` - The read transaction.
/// * `sql` - The query.
/// * `args` - Its arguments.
/// * `width` - The ceiling of one row.
/// * `work` - The operation ledger.
/// # Returns
/// Each row, each value as text, with NULL as `None`.
/// # Errors
/// Refuses SQL failures and exhausted ceilings.
async fn text_rows(
    tx: &mut WriteTransaction<'_>,
    sql: &str,
    args: Vec<Value>,
    width: usize,
    work: &mut Budget,
) -> Result<Vec<Vec<Option<String>>>, StorageError> {
    let rows = bounded_rows(tx, sql, args, CANDIDATES + 1, width, work).await?;
    rows.iter()
        .map(|row| {
            row.iter()
                .map(|value| match value {
                    Value::Null => Ok(None),
                    Value::Integer(number) => Ok(Some(number.to_string())),
                    other => text_value(other, "link row shape").map(Some),
                })
                .collect()
        })
        .collect()
}

/// Read the tasks whose ID starts with a prefix, of any status.
const TASKS: &str = "SELECT id,title,status FROM g_gest_tasks WHERE scope_key='combined' AND id GLOB ?1 ORDER BY id LIMIT 9";

/// Read the changes whose key starts with a prefix, with the title of the entity and the done
/// mark.
const CHANGES: &str = "SELECT c.change_key,coalesce((SELECT a.title FROM g_gest_artifacts a WHERE a.scope_key='combined' AND a.id=c.change_key),''),EXISTS(SELECT 1 FROM g_change_done d WHERE d.scope_key='combined' AND d.change_key=c.change_key) FROM g_change c WHERE c.scope_key='combined' AND c.change_key GLOB ?1 ORDER BY 1 LIMIT 9";

/// Read the artifacts whose ID starts with a prefix, with the title and the kind of each.
const ARTIFACTS: &str = "SELECT a.id,a.title,CASE WHEN EXISTS(SELECT 1 FROM g_change c WHERE c.scope_key='combined' AND c.change_key=a.id) THEN 'change' WHEN EXISTS(SELECT 1 FROM g_compartment g WHERE g.declaration_payload IS NOT NULL AND g.backend='native' AND (g.compartment_id=a.id OR g.registry_ticket IN (SELECT k.tkt_uuid FROM ticket k WHERE k.gest_id=json_quote(a.id)))) THEN 'compartment' WHEN EXISTS(SELECT 1 FROM g_compartment g WHERE g.declaration_payload IS NOT NULL AND g.backend='git' AND (g.compartment_id=a.id OR g.registry_ticket IN (SELECT k.tkt_uuid FROM ticket k WHERE k.gest_id=json_quote(a.id)))) THEN 'git source' ELSE 'artifact' END FROM g_gest_artifacts a WHERE a.scope_key='combined' AND a.id GLOB ?1 ORDER BY 1 LIMIT 9";

/// Say whether a public artifact creates or changes the ticket of a Gest entity, which a
/// `gos v source publish` makes. Each other entity is private.
const TICKET_PUBLIC: &str = "SELECT EXISTS(SELECT 1 FROM ticket k JOIN tag g ON g.tagname='tkt-'||k.tkt_uuid JOIN tagxref x ON x.tagid=g.tagid WHERE k.gest_id=json_quote(?1) AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=x.rid))";

/// Read the check-ins whose hash starts with a prefix, with the branch of each and whether it
/// is private. A check-in that a stock `fossil purge` removed stays as a phantom that a
/// parent link names.
const CHECKINS: &str = "SELECT b.uuid,(SELECT x.value FROM tagxref x WHERE x.rid=b.rid AND x.tagid=8 AND x.tagtype>0),EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid) FROM blob b WHERE substr(b.uuid,1,length(?1))=?1 AND (EXISTS(SELECT 1 FROM event e WHERE e.objid=b.rid AND e.type='ci') OR (b.size<0 AND EXISTS(SELECT 1 FROM plink l WHERE l.pid=b.rid OR l.cid=b.rid))) ORDER BY 1 LIMIT 9";

/// Say whether a check-in is private.
const PRIVATE: &str = "SELECT EXISTS(SELECT 1 FROM private WHERE rid=?1)";

/// Read the rows of the working files of one working copy, with the hash of each version.
const ROWS: &str = "SELECT v.pathname,coalesce((SELECT b.uuid FROM blob b WHERE b.rid=v.rid AND v.rid>0),''),v.deleted,v.compartment FROM g_vfile v WHERE v.checkout_id=?1 ORDER BY v.pathname";

/// Read the size of an artifact.
const SIZE: &str = "SELECT coalesce((SELECT size FROM blob WHERE uuid=?1),-1)";

/// The parts of the read and the facts that each link needs.
struct Resolver<'a> {
    /// The hash of the shared root, the empty check-in of `gos v init`, which has no parent.
    root: &'a str,
    /// The trees of the code and of each native compartment.
    trees: &'a [PartTree],
    /// The registry ID and the name of each native compartment, in the order of the ID.
    names: &'a [(String, String)],
    /// The patterns of the compartments, for the refusal of a missing path.
    claims: &'a crate::compartment_paths::Claims,
    /// The ceiling of one path.
    path_bytes: usize,
    /// The words that say where the resolver read the paths, such as `at -r trunk`.
    at: &'a str,
    /// The authenticated owner.
    principal: &'a Principal,
    /// The ceilings of one artifact and one row.
    limits: AdmissionLimits,
}

impl Resolver<'_> {
    /// Give the name of the part of a branch.
    /// # Arguments
    /// * `branch` - The branch, if any.
    /// # Returns
    /// `main`, or the name of the compartment, or its ID when no compartment has it.
    fn part_of(&self, branch: Option<&str>) -> String {
        branch
            .and_then(super::compartment_branch::compartment_id)
            .map_or_else(
                || "main".to_owned(),
                |id| {
                    self.names
                        .iter()
                        .find(|(known, _)| known == id)
                        .map_or_else(|| id.to_owned(), |(_, name)| name.clone())
                },
            )
    }

    /// Give the refusal of a prefix that is no kind word, not `main` and no compartment
    /// (WKL-02).
    /// # Arguments
    /// * `prefix` - The prefix as written.
    /// # Returns
    /// The refusal, which lists each prefix that a link may take.
    fn unknown_prefix(&self, prefix: &str) -> LinkRefusal {
        let mut known: Vec<&str> = KindWord::ALL.iter().map(|word| word.as_str()).collect();
        known.push("main");
        known.extend(self.names.iter().map(|(_, name)| name.as_str()));
        refused(format!(
            "the prefix {prefix:?} is no kind word, not main and no compartment; a prefix is one of: {}",
            known.join(", ")
        ))
    }

    /// Resolve one link.
    /// # Arguments
    /// * `tx` - The read transaction.
    /// * `source` - The path of the source, for a relative path.
    /// * `link` - The link.
    /// * `ledgers` - The operation and parser ledgers.
    /// # Returns
    /// The target, or the refusal of the link.
    /// # Errors
    /// Refuses SQL failures, a check-in that does not parse and exhausted ceilings, but never
    /// a target.
    async fn resolve(
        &self,
        tx: &mut WriteTransaction<'_>,
        source: &str,
        link: &Wikilink<'_>,
        ledgers: (&mut Budget, &mut ParseWork),
    ) -> Result<Result<LinkTarget, LinkRefusal>, StorageError> {
        let (work, parse) = ledgers;
        // A prefix that is no kind word and not `main` must name a compartment, before the
        // refusals of the text (WKL-02).
        if let Some(prefix) = link.prefix
            && KindWord::of(prefix).is_none()
            && prefix != "main"
            && !self.names.iter().any(|(_, name)| name == prefix)
        {
            return Ok(Err(self.unknown_prefix(prefix)));
        }
        let target = match &link.parsed {
            Ok(target) => *target,
            Err(refusal) => return Ok(Err(refused(refusal.to_string()))),
        };
        match target {
            Target::Path {
                part,
                path,
                relative,
            } => self.path(tx, source, part, path, relative).await,
            Target::Entity { kind, body } => self.entity(tx, kind, body, (work, parse)).await,
        }
    }

    /// Resolve a path (WKL-03, WKL-04).
    /// # Arguments
    /// * `tx` - The read transaction.
    /// * `source` - The path of the source.
    /// * `part` - The part that the prefix names.
    /// * `path` - The path as written.
    /// * `relative` - Whether the path is relative to the folder of the source.
    /// # Returns
    /// The path, or the refusal of the link.
    /// # Errors
    /// Refuses SQL failures.
    async fn path(
        &self,
        tx: &mut WriteTransaction<'_>,
        source: &str,
        part: PathPart<'_>,
        path: &str,
        relative: bool,
    ) -> Result<Result<LinkTarget, LinkRefusal>, StorageError> {
        let path = match simplified(source, path, relative, self.path_bytes) {
            Ok(path) => path,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let searched: Vec<&PartTree> = self
            .trees
            .iter()
            .filter(|tree| match part {
                PathPart::Any => true,
                PathPart::Main => tree.id.is_none(),
                PathPart::Named(name) => tree.id.is_some() && tree.name == name,
            })
            .collect();
        let mut hits = Vec::new();
        for tree in &searched {
            if let Some(entry) = tree.files.get(&path) {
                hits.push((*tree, Some(entry)));
            } else if tree.folder(&path) {
                hits.push((*tree, None));
            }
        }
        let form = |tree: &PartTree, path: &str| format!("[[{}:{path}]]", tree.name);
        match hits.as_slice() {
            [] => {
                let candidates: Vec<String> = searched
                    .iter()
                    .flat_map(|tree| {
                        tree.files
                            .keys()
                            .filter(|known| known.eq_ignore_ascii_case(&path))
                            .map(|known| form(tree, known))
                    })
                    .take(CANDIDATES)
                    .collect();
                let place = match part {
                    PathPart::Any => "no part holds".to_owned(),
                    PathPart::Main => "the code holds no".to_owned(),
                    PathPart::Named(name) => format!("the compartment {name} holds no"),
                };
                let mut reason = format!("{place} path {path} {}", self.at);
                if let Some(claim) = self.claims.claim(&path).map_err(StorageError::state)?
                    && let Some(name) = claim.compartment
                {
                    reason.push_str(&format!(
                        "; the pattern {} of the compartment {name} claims it",
                        claim.pattern
                    ));
                }
                Ok(Err(LinkRefusal { reason, candidates }))
            }
            [(tree, entry)] => {
                let file = entry.and_then(|entry| entry.file.as_ref());
                let purged = match file {
                    Some(file) => tx.purge_time(file).await?,
                    None => None,
                };
                // A pending add, or a folder of pending adds alone, is in no check-in, so no
                // clone holds it (WKL-11).
                let private = tree.private
                    || (entry.is_some() && file.is_none())
                    || (entry.is_none() && tree.only_pending(&path));
                let kind = if entry.is_none() {
                    PathKind::Folder
                } else if captured(&path) {
                    PathKind::Captured
                } else {
                    PathKind::File
                };
                Ok(Ok(LinkTarget::Path {
                    part: tree.name.clone(),
                    path,
                    kind,
                    // A pending add is in no check-in yet.
                    checkin: if entry.is_some() && file.is_none() {
                        None
                    } else {
                        tree.checkin.clone()
                    },
                    artifact: file.map(|file| file.hash.clone()),
                    pending: entry.is_some() && file.is_none(),
                    purged,
                    privacy: Privacy::of(private),
                }))
            }
            several => Ok(Err(LinkRefusal {
                reason: format!(
                    "{} parts hold the path {path} {}; name one part with its prefix",
                    several.len(),
                    self.at
                ),
                candidates: several.iter().map(|(tree, _)| form(tree, &path)).collect(),
            })),
        }
    }

    /// Resolve a target of a kind word (WKL-06).
    /// # Arguments
    /// * `tx` - The read transaction.
    /// * `kind` - The kind word.
    /// * `body` - The body.
    /// * `ledgers` - The operation and parser ledgers.
    /// # Returns
    /// The target, or the refusal of the link.
    /// # Errors
    /// Refuses SQL failures, a check-in that does not parse and exhausted ceilings.
    async fn entity(
        &self,
        tx: &mut WriteTransaction<'_>,
        kind: KindWord,
        body: &str,
        ledgers: (&mut Budget, &mut ParseWork),
    ) -> Result<Result<LinkTarget, LinkRefusal>, StorageError> {
        let (work, parse) = ledgers;
        let width = self.limits.parser.input_bytes;
        let many = |word: &str, rows: &[Vec<Option<String>>]| LinkRefusal {
            reason: format!(
                "{word}:{body} names two or more; give more of the ID, and a link of stored text should give it whole"
            ),
            candidates: rows
                .iter()
                .take(CANDIDATES)
                .map(|row| format!("[[{word}:{}]]", cell(row, 0)))
                .collect(),
        };
        match kind {
            KindWord::Git => Ok(Err(refused(
                "a link to a Git commit is not in v1 of wikilinks; Git commits come in a later amendment",
            ))),
            KindWord::Task | KindWord::Artifact | KindWord::Change => {
                let word = kind.as_str();
                if kind == KindWord::Change && body.starts_with("task:") {
                    return Ok(Err(refused(
                        "change:task:ID names no one change, because a task can have several changes; [[task:ID]] names the task",
                    )));
                }
                if !gest_id(body) {
                    return Ok(Err(refused(format!(
                        "{word}:{body} is no Gest ID: an ID has up to 32 letters from k to z"
                    ))));
                }
                let pattern = vec![Value::Text(format!("{body}*"))];
                let sql = match kind {
                    KindWord::Task => TASKS,
                    KindWord::Change => CHANGES,
                    _ => ARTIFACTS,
                };
                let rows = text_rows(tx, sql, pattern.clone(), width, work).await?;
                let row = match rows.as_slice() {
                    [row] => row,
                    [] => {
                        if kind == KindWord::Change {
                            let others = text_rows(tx, ARTIFACTS, pattern, width, work).await?;
                            if !others.is_empty() {
                                return Ok(Err(LinkRefusal {
                                    reason: format!(
                                        "change:{body} names no change, and an artifact that is no change; artifact:ID names an artifact"
                                    ),
                                    candidates: others
                                        .iter()
                                        .take(CANDIDATES)
                                        .map(|row| format!("[[artifact:{}]]", cell(row, 0)))
                                        .collect(),
                                }));
                            }
                        }
                        let noun = match kind {
                            KindWord::Task => "task",
                            KindWord::Change => "change",
                            _ => "artifact",
                        };
                        return Ok(Err(refused(format!(
                            "the SQLite file holds no {noun} whose ID starts with {body}"
                        ))));
                    }
                    rows => return Ok(Err(many(word, rows))),
                };
                let id = cell(row, 0);
                let public = super::recorded_history::bounded_scalar(
                    tx,
                    TICKET_PUBLIC,
                    vec![Value::Text(id.clone())],
                    work,
                )
                .await?;
                let privacy = Privacy::of(public == 0);
                Ok(Ok(match kind {
                    KindWord::Task => LinkTarget::Task {
                        id,
                        title: cell(row, 1),
                        status: cell(row, 2),
                        privacy,
                    },
                    KindWord::Change => LinkTarget::Change {
                        key: id,
                        title: cell(row, 1),
                        done: cell(row, 2) == "1",
                        privacy,
                    },
                    _ => LinkTarget::Artifact {
                        id,
                        title: cell(row, 1),
                        kind: cell(row, 2),
                        privacy,
                    },
                }))
            }
            KindWord::Checkin => {
                if !(super::version_name::POINT_DIGITS..=64).contains(&body.len())
                    || !body.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Ok(Err(refused(format!(
                        "checkin:{body} is no prefix of a check-in: give 10 to 64 hexadecimal digits"
                    ))));
                }
                let prefix = body.to_ascii_lowercase();
                let rows =
                    text_rows(tx, CHECKINS, vec![Value::Text(prefix.clone())], width, work).await?;
                let row = match rows.as_slice() {
                    [row] => row,
                    [] => {
                        return Ok(Err(refused(format!(
                            "the SQLite file holds no check-in whose hash starts with {prefix}"
                        ))));
                    }
                    rows => return Ok(Err(many("checkin", rows))),
                };
                let hash = cell(row, 0);
                if !tx.holds_checkin(&hash, work).await? {
                    return Ok(Err(refused(format!(
                        "unavailable: the SQLite file no longer holds the check-in {hash}"
                    ))));
                }
                let branch = row.get(1).cloned().flatten();
                // A check-in that cannot be read refuses this link alone (WKL-09). The shared
                // root has no parent and holds no working file, so nothing of it is unavailable.
                let unavailable = if hash == self.root {
                    Vec::new()
                } else {
                    match tx
                        .unavailable_in(
                            self.principal,
                            &hash,
                            self.limits,
                            (&mut *work, &mut *parse),
                        )
                        .await
                    {
                        Ok(unavailable) => unavailable,
                        Err(error) => {
                            return Ok(Err(refused(format!(
                                "the check-in {hash} cannot be read: {error}"
                            ))));
                        }
                    }
                };
                Ok(Ok(LinkTarget::Checkin {
                    part: self.part_of(branch.as_deref()),
                    hash,
                    branch,
                    unavailable,
                    privacy: Privacy::of(cell(row, 2) == "1"),
                }))
            }
            KindWord::Point => {
                let prefix = match super::version_name::point_prefix(body) {
                    Ok(prefix) => prefix,
                    Err(error) => return Ok(Err(refused(error.to_string()))),
                };
                let found = tx.point_candidates(&prefix, work).await?;
                match found.as_slice() {
                    [] => Ok(Err(refused(format!(
                        "the SQLite file holds no point whose address starts with point:{prefix}"
                    )))),
                    [(_, true, _)] => Ok(Err(refused(format!(
                        "point:{prefix} is withdrawn, so it names no version"
                    )))),
                    [(hash, false, change)] => Ok(Ok(LinkTarget::Point {
                        hash: hash.clone(),
                        change: change.clone(),
                        // Gossil writes each point private in this build (WKL-11).
                        privacy: Privacy::Private,
                    })),
                    several => Ok(Err(LinkRefusal {
                        reason: format!(
                            "point:{prefix} names two or more points; give more digits, as gos v change show prints them"
                        ),
                        candidates: several
                            .iter()
                            .take(CANDIDATES)
                            .map(|(hash, _, _)| format!("[[point:{hash}]]"))
                            .collect(),
                    })),
                }
            }
        }
    }
}

/// Give one cell of a row of [`text_rows`].
/// # Arguments
/// * `row` - The row.
/// * `index` - The column.
/// # Returns
/// The text, or empty for NULL or a missing column.
fn cell(row: &[Option<String>], index: usize) -> String {
    row.get(index).cloned().flatten().unwrap_or_default()
}

/// Turn the links of a text into resolved links.
/// # Arguments
/// * `resolver` - The parts of the read.
/// * `tx` - The read transaction.
/// * `source` - The path of the source.
/// * `text` - The Markdown text.
/// * `ledgers` - The operation and parser ledgers.
/// # Returns
/// Each link with its target or its refusal, in the order of the text.
/// # Errors
/// The failures of [`Resolver::resolve`].
async fn resolve_text(
    resolver: &Resolver<'_>,
    tx: &mut WriteTransaction<'_>,
    source: &str,
    text: &str,
    ledgers: (&mut Budget, &mut ParseWork),
) -> Result<Vec<ResolvedLink>, StorageError> {
    let (work, parse) = ledgers;
    let mut links = Vec::new();
    for link in crate::wikilink::parse(text) {
        let result = resolver
            .resolve(tx, source, &link, (&mut *work, &mut *parse))
            .await?;
        links.push(ResolvedLink {
            line: link.line,
            column: link.column,
            offset: link.offset,
            written: link.written.to_owned(),
            kind: link.kind,
            target: link.target.to_owned(),
            label: link.label.map(str::to_owned),
            anchor: link.anchor.map(str::to_owned),
            result,
        });
    }
    Ok(links)
}

/// Build the tree of one part from its commit.
/// # Arguments
/// * `tx` - The read transaction.
/// * `part` - The compartment, or `None` for the code.
/// * `commit` - The commit of the part, or `None`.
/// * `work` - The operation ledger.
/// # Returns
/// The tree.
/// # Errors
/// Refuses SQL failures.
async fn tree_of(
    tx: &mut WriteTransaction<'_>,
    part: Option<&ShownCompartment>,
    commit: Option<RecordedCommit>,
    work: &mut Budget,
) -> Result<PartTree, StorageError> {
    let private = match &commit {
        Some(commit) => {
            super::recorded_history::bounded_scalar(
                tx,
                PRIVATE,
                vec![Value::Integer(commit.rid)],
                work,
            )
            .await?
                == 1
        }
        None => part.is_some(),
    };
    Ok(PartTree {
        id: part.map(|c| c.id.clone()),
        name: part.map_or_else(|| "main".to_owned(), |c| c.name.clone()),
        checkin: commit.as_ref().map(|commit| commit.hash.clone()),
        // Each native compartment is private.
        private: private || part.is_some(),
        files: commit
            .map(|commit| commit.files)
            .unwrap_or_default()
            .into_iter()
            .map(|file| (file.path.clone(), Entry { file: Some(file) }))
            .collect(),
    })
}

/// The bytes of one source, or the reason that it cannot be read.
type SourceText = Result<String, String>;

/// Turn the bytes of a source into text.
/// # Arguments
/// * `bytes` - The bytes.
/// # Returns
/// The text, or the reason that it is not UTF-8.
fn utf8(bytes: Vec<u8>) -> SourceText {
    String::from_utf8(bytes).map_err(|_| "the working file is not UTF-8 text".to_owned())
}

/// Read a Markdown working file of the working copy by descriptor.
/// # Arguments
/// * `pass` - The descriptor pass over the root of the working copy.
/// * `path` - The path of the working file.
/// * `tracking` - The tracking limits.
/// * `ceiling` - The ceiling of one artifact, in bytes.
/// * `work` - The operation ledger.
/// # Returns
/// The text, or the reason that the source cannot be read.
/// # Errors
/// Gives each failure of the disk, which the caller turns into the refusal of the source.
fn working_text(
    pass: &capture::Pass,
    path: &str,
    tracking: TrackingLimits,
    ceiling: u64,
    work: &mut Budget,
) -> Result<SourceText, StorageError> {
    if !pass.present(path, tracking)? {
        return Ok(Err("the working file is missing".to_owned()));
    }
    if !pass.regular_leaf(path)? {
        return Ok(Err("the working file is not a regular file".to_owned()));
    }
    let (_, read) =
        pass.observe_and_read(path, tracking, ceiling, work, |stat| stat.size <= ceiling)?;
    Ok(match read {
        capture::Read::Bytes(bytes) => utf8(bytes),
        capture::Read::Skipped => Err(format!(
            "the working file is larger than the ceiling of one artifact, {ceiling} bytes"
        )),
        capture::Read::Denied => Err("the working file cannot be opened".to_owned()),
    })
}

impl LocalOwnerRepository {
    /// Resolve the wikilinks of the Markdown working files of a working copy, and change
    /// nothing.
    ///
    /// In one read snapshot, the method makes the checks of each read command, reads the parts
    /// at the version of the request, reads each source and resolves each of its links (WKL-02
    /// to WKL-11). A source that cannot be read gives its reason, and the read goes on with the
    /// next source.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `request` - The version, the paths, the part and `--markdown`.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `tracking` - The path ceilings.
    /// # Returns
    /// Each source with its links.
    /// # Errors
    /// Refuses an invalid path, an unknown or ambiguous version name, a version that names no
    /// one version of a part, an unknown compartment, and the checks of each command.
    /// # Examples
    /// ```no_run
    /// async fn links(owner: &mut gossil::storage::LocalOwnerRepository,
    ///     limits: gossil::storage::AdmissionLimits, tracking: gossil::storage::TrackingLimits) {
    ///     let request = gossil::storage::LinksRequest {
    ///         version: None, paths: &[], compartment: None, markdown: false,
    ///     };
    ///     let report = owner.resolve_links("work", request, limits, tracking).await.unwrap();
    ///     for source in &report.sources {
    ///         println!("{} {}", source.path, source.links.is_ok());
    ///     }
    /// }
    /// ```
    pub async fn resolve_links(
        &mut self,
        checkout: &str,
        request: LinksRequest<'_>,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<LinksReport, StorageError> {
        // Each name is simplified as `diff` and Fossil's `file_tree_name` simplify it, so
        // `./d` is `d` and `d/` is `d`.
        let bounds = crate::file_path::Limits {
            max_input_bytes: tracking.path_bytes,
            max_output_bytes: tracking.path_bytes,
        };
        let mut named = Vec::with_capacity(request.paths.len());
        for path in request.paths {
            let simple = crate::file_path::simplify_name(path.as_bytes(), false, bounds)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .ok_or(StorageError::state("invalid tracking path"))?;
            if simple != "." && simple != super::compartment_branch::CAPTURED.trim_end_matches('/')
            {
                capture::checked_name(&simple, tracking)?;
            }
            named.push(simple);
        }
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let ceiling = tracking
            .retained_bytes
            .min(u64::from(content.max_output_bytes));
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            let view = tx
                .read_checkout_view_budgeted(&self.principal, checkout, &mut work)
                .await?;
            let scope = tx
                .read_scope("links", request.compartment, &mut work)
                .await?;
            // A link searches every part, whatever part the sources come from.
            let ReadParts { shown, note, .. } = read_parts(
                &mut tx,
                &self.principal,
                checkout,
                ReadScope::Every,
                limits,
                (&mut work, &mut parse),
            )
            .await?;
            // A read that leaves the compartments out would answer for one working copy alone,
            // so the command refuses it (WKL-05).
            if let Some(note) = &note {
                let cause = note.split_once("compartments: ").map_or(note.as_str(), |(_, cause)| cause);
                return Err(StorageError::state(format!(
                    "links cannot read the compartments of this working copy, and reads nothing, because gos v verify refuses their state: {cause}"
                )));
            }
            let line = Line::read(
                &mut tx,
                &self.principal,
                checkout,
                limits,
                &mut work,
                &mut parse,
            )
            .await?;
            let mut commits = Vec::new();
            {
                let mut read = ReadWork {
                    principal: &self.principal,
                    limits,
                    work: &mut work,
                    parse: &mut parse,
                };
                let version = match request.version {
                    Some(name) => Some(read_version(&mut tx, &line, name, &mut read).await?),
                    None => None,
                };
                if let Some(version) = &version {
                    // A point refuses the scopes that `cat` refuses with it.
                    super::compartment_read::point_parts("links", &scope, None, &[Some(version)])?;
                    // A C of a working copy over Git names no code check-in, so a read at it
                    // would depend on the head of this working copy (WKL-05, WKL-13).
                    if version.point.is_none() && version.owner.is_some() {
                        let card = tx.code_card(version.commit.rid, read.work).await?;
                        if card.map(|(_, kind, _)| kind)
                            != Some(super::recording_manifest::CardKind::Code)
                        {
                            return Err(StorageError::unsupported(format!(
                                "{} is a check-in C that names no check-in of the code, as a working copy over Git writes it; gos v links reads no version over a Git worktree yet (WKL-13 of the wikilinks amendment)",
                                version.commit.hash
                            )));
                        }
                    }
                }
                for part in std::iter::once(None).chain(shown.iter().map(Some)) {
                    commits.push(match (&version, part) {
                        // The paired C, also at the head (WKL-05).
                        (Some(version), _) => {
                            part_at(&mut tx, &line, part, Some(version), &mut read, AtHead::Paired)
                                .await?
                        }
                        (None, None) => {
                            part_at(&mut tx, &line, None, None, &mut read, AtHead::Shown).await?
                        }
                        (None, Some(compartment)) => compartment.whole(),
                    });
                }
            }
            let mut trees = Vec::new();
            for (part, commit) in std::iter::once(None)
                .chain(shown.iter().map(Some))
                .zip(commits)
            {
                trees.push(tree_of(&mut tx, part, commit, &mut work).await?);
            }
            if request.version.is_none() {
                // The working copy: each pending add counts, and each path that `gos v rm`
                // marked does not (WKL-05).
                let rows = bounded_rows(
                    &mut tx,
                    ROWS,
                    vec![Value::Text(checkout.into())],
                    tracking.paths.saturating_add(1),
                    tracking.path_bytes.saturating_add(256),
                    &mut work,
                )
                .await?;
                for row in &rows {
                    let [path, hash, deleted, owner] =
                        super::update::columns(row, "link working file shape")?;
                    let path = text_value(path, "link working file shape")?;
                    let pending = text_value(hash, "link working file shape")?.is_empty();
                    let owner = match owner {
                        Value::Null => None,
                        other => Some(text_value(other, "link working file shape")?),
                    };
                    // A row of a part that the command does not read changes no tree.
                    for tree in trees.iter_mut().filter(|tree| tree.id == owner) {
                        if *deleted == Value::Integer(1) {
                            tree.files.remove(&path);
                        } else if pending {
                            // A pending add, also over a working file that a purge removed
                            // from the C that the working copy shows.
                            tree.files.insert(path.clone(), Entry { file: None });
                        } else {
                            tree.files
                                .entry(path.clone())
                                .or_insert(Entry { file: None });
                        }
                    }
                }
            }
            let natives = tx.native_claims(&mut work).await?;
            let claims = crate::compartment_paths::Claims::with_ids(&natives)
                .map_err(StorageError::state)?;
            let names: Vec<(String, String)> = natives
                .iter()
                .map(|(id, name, _)| (id.clone(), name.clone()))
                .collect();
            let at = match request.version {
                Some(name) => format!("at -r {name}"),
                None => "in the working copy".to_owned(),
            };
            let resolver = Resolver {
                root: &line.walk.shared.hash,
                trees: &trees,
                names: &names,
                claims: &claims,
                path_bytes: tracking.path_bytes,
                at: &at,
                principal: &self.principal,
                limits,
            };
            // The sources: each path of a part that the request covers, less each captured
            // path and each purged working file of the working copy, which are no working
            // files.
            let mut chosen: Vec<(usize, String)> = Vec::new();
            let mut used = vec![false; request.paths.len()];
            let mut refusals: Vec<LinkSource> = Vec::new();
            for (index, tree) in trees.iter().enumerate() {
                if !scope.covers(tree.id.as_deref()) {
                    continue;
                }
                for (path, entry) in &tree.files {
                    if request.version.is_none()
                        && (captured(path) || entry.file.as_ref().is_some_and(|f| f.rid == 0))
                    {
                        continue;
                    }
                    let take = if named.is_empty() {
                        markdown_name(path)
                    } else {
                        let mut take = false;
                        for (named, used) in named.iter().zip(used.iter_mut()) {
                            let exact = named == path;
                            let below = named == "." || path.starts_with(&format!("{named}/"));
                            if (exact || below) && (request.markdown || markdown_name(path)) {
                                *used = true;
                                take = true;
                            } else if exact {
                                *used = true;
                                refusals.push(LinkSource {
                                    part: Some(tree.name.clone()),
                                    path: path.clone(),
                                    links: Err(
                                        "the working file is not Markdown: gos v links reads a name that ends in .md or .markdown, and another name with --markdown".to_owned(),
                                    ),
                                });
                            }
                        }
                        take
                    };
                    if take {
                        chosen.push((index, path.clone()));
                    }
                }
            }
            for (named, used) in request.paths.iter().zip(&used) {
                if !used {
                    refusals.push(LinkSource {
                        part: None,
                        path: named.clone(),
                        links: Err(if request.markdown {
                            format!(
                                "no working file of the parts that the command reads is at or below {named} {at}"
                            )
                        } else {
                            format!(
                                "no Markdown working file of the parts that the command reads is at or below {named} {at}; --markdown reads every working file"
                            )
                        }),
                    });
                }
            }
            let mut sources = Vec::new();
            let opened = if request.version.is_none() && !chosen.is_empty() {
                let root = tx
                    .open_tracking_root(checkout, &view.registered_root, &mut work)
                    .await?;
                let protected = tx.tracking_protected_paths()?;
                let guard = tx.tracking_guard(&root)?;
                Some((root, protected, guard))
            } else {
                None
            };
            let pass = match &opened {
                Some((root, protected, guard)) => {
                    let protected: Vec<&std::path::Path> =
                        protected.iter().map(|p| p.as_path()).collect();
                    Some(capture::Pass::guarded(root, &protected, guard)?)
                }
                None => None,
            };
            for (index, path) in chosen {
                let tree = &trees[index];
                let text: SourceText = match &pass {
                    // A working file that cannot be read gives the refusal of its source, and
                    // the command goes on with the next source (WKL-08).
                    Some(pass) => working_text(pass, &path, tracking, ceiling, &mut work)
                        .unwrap_or_else(|error| Err(error.to_string())),
                    None => {
                        // At a version each path of a tree names its recorded file.
                        let file = tree
                            .files
                            .get(&path)
                            .and_then(|entry| entry.file.clone())
                            .ok_or(StorageError::state("a source of a version names no file"))?;
                        match tx.purge_time(&file).await? {
                            Some(at) => Err(super::purge::purged_line(&path, &at)),
                            None => {
                                let size = super::recorded_history::bounded_scalar(
                                    &mut tx,
                                    SIZE,
                                    vec![Value::Text(file.hash.clone())],
                                    &mut work,
                                )
                                .await?;
                                // The read of the version stops first at a phantom of
                                // one of its working files, as it does for `cat`.
                                if u64::try_from(size).is_ok_and(|size| size > ceiling) {
                                    Err(format!(
                                        "the working file is larger than the ceiling of one artifact, {ceiling} bytes"
                                    ))
                                } else {
                                    utf8(
                                        tx.read_recording_content_budget(
                                            &self.principal,
                                            &file.hash,
                                            &mut work,
                                        )
                                        .await?,
                                    )
                                }
                            }
                        }
                    }
                };
                let links = match text {
                    Ok(text) => Ok(resolve_text(
                        &resolver,
                        &mut tx,
                        &path,
                        &text,
                        (&mut work, &mut parse),
                    )
                    .await?),
                    Err(reason) => Err(reason),
                };
                sources.push(LinkSource {
                    part: Some(tree.name.clone()),
                    path,
                    links,
                });
            }
            if let Some(pass) = pass {
                pass.finish()?;
            }
            sources.extend(refusals);
            Ok(LinksReport { sources })
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

#[cfg(test)]
mod tests {
    //! Check the rules that need no repository.
    use super::*;

    /// A path simplifies from the folder of its source, and a path that names the root,
    /// climbs above it or passes the ceiling is refused.
    #[test]
    fn paths_simplify_or_are_refused() {
        assert_eq!(
            simplified("docs/design.md", "./notes.md", true, 64).unwrap(),
            "docs/notes.md"
        );
        assert_eq!(
            simplified("docs/design.md", "notes.md", false, 64).unwrap(),
            "notes.md"
        );
        assert_eq!(
            simplified("design.md", "./a/../b.md", true, 64).unwrap(),
            "b.md"
        );
        assert_eq!(
            simplified("docs/a.md", "docs//x/", false, 64).unwrap(),
            "docs/x"
        );
        for (source, path, words) in [
            ("docs/design.md", "../../x.md", "climbs above"),
            ("design.md", "./", "names the root"),
            ("design.md", "a/..", "names the root"),
            ("design.md", "a\0b", "NUL"),
        ] {
            let relative = path.starts_with('.');
            let error = simplified(source, path, relative, 64).unwrap_err();
            assert!(error.reason.contains(words), "{path}: {}", error.reason);
        }
        let long = "a".repeat(65);
        assert!(
            simplified("x.md", &long, false, 64)
                .unwrap_err()
                .reason
                .contains("longer")
        );
        // A path over twice the ceiling is refused before it is simplified.
        let longer = "a/".repeat(65);
        assert_eq!(
            simplified("x.md", &longer, false, 64).unwrap_err().reason,
            "the path is longer than 64 bytes"
        );
    }

    /// A name is Markdown when it ends in `.md` or `.markdown`, in any letter case.
    #[test]
    fn markdown_names_end_in_md_or_markdown() {
        for name in ["a.md", "d/A.MD", "x.Markdown"] {
            assert!(markdown_name(name), "{name}");
        }
        for name in ["a.txt", "md", "a.md/b", "a.mdx"] {
            assert!(!markdown_name(name), "{name}");
        }
    }

    /// A Gest ID is 1 to 32 letters from k to z.
    #[test]
    fn gest_ids_are_letters_from_k_to_z() {
        assert!(gest_id("lpsw"));
        assert!(gest_id(&"k".repeat(32)));
        for bad in ["", "abc", "LPSW", &"k".repeat(33), "lp:sw"] {
            assert!(!gest_id(bad), "{bad}");
        }
    }

    /// A tree finds a folder of its paths, and not a path that only shares a start.
    #[test]
    fn a_folder_holds_a_path_below_it() {
        let tree = PartTree {
            id: None,
            name: "main".into(),
            checkin: None,
            private: false,
            files: [("docs-x/a.md", ()), ("docs/b/c.md", ())]
                .into_iter()
                .map(|(path, ())| (path.to_owned(), Entry { file: None }))
                .collect(),
        };
        assert!(tree.folder("docs"));
        assert!(tree.folder("docs/b"));
        assert!(!tree.folder("doc"));
        assert!(!tree.folder("docs/b/c.md"));
    }
}
