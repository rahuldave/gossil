//! Add, cancel, list and find the tags of check-ins, for `gos v tag`.
//!
//! A tag names one check-in. `tag add` and `tag cancel` write one control artifact
//! with one card `+sym-NAME HASH ?VALUE?` or `-sym-NAME HASH`, as `fossil tag` does.
//! The control artifact of a tag on a private check-in is private. A tag on a public
//! check-in is private unless the request asks for the shared scope. A cancel takes
//! the scope of the artifact that added the tag, so that a clone sees the cancel of a
//! shared tag.
//!
//! `tag list` and `tag find` read `tagxref`, as Fossil does, and change nothing.
//!
//! ## Recommendations
//! Give each write an explicit user and a date later than every check-in and control
//! artifact.
use super::private_branch::{ControlCard, new_tag_name, new_tag_value};
use super::reading::RecordedCheckin;
use super::recorded_history::bounded_rows;
use super::update::{Line, columns, ensure, integer_value, text_value};
use super::version_name::NameScope;
use super::{AdmissionLimits, CheckoutView, LocalOwnerRepository, StorageError};
use crate::storage::{WriteTransaction, content::Budget};
use libsql::Value;
use std::cmp::Ordering;

/// One request of `gos v tag add` or `tag cancel`.
#[derive(Clone, Copy, Debug)]
pub struct TagRequest<'a> {
    /// The view of the checkout that the command read before.
    pub expected: &'a CheckoutView,
    /// The name of the tag. A cancel may give it as `private:NAME` or `shared:NAME`.
    pub name: &'a str,
    /// The version name of the check-in.
    pub version: &'a str,
    /// The value of an added tag, 1 to 4096 bytes, if any.
    pub value: Option<&'a str>,
    /// True for `tag cancel`.
    pub cancel: bool,
    /// True for `tag add --scope shared`.
    pub shared: bool,
    /// The user of the control artifact.
    pub actor: &'a [u8],
    /// Its native date token. The command does not read it when `clock` is set.
    pub date: &'a [u8],
    /// Date the command by the clock in its write transaction, as
    /// [`super::ClockDate`] says, in place of `date`. `None` keeps `date`.
    pub clock: Option<super::ClockDate>,
    /// Roll the transaction back at the end.
    pub dry_run: bool,
}

/// What `gos v tag add` or `tag cancel` wrote.
#[derive(Clone, Debug)]
pub struct TagOutcome {
    /// The full hash of the check-in that the tag names.
    pub target: String,
    /// The full hash of the control artifact.
    pub hash: String,
    /// Its RID.
    pub rid: i64,
    /// Its bytes.
    pub artifact: Vec<u8>,
    /// True when the control artifact is public.
    pub shared: bool,
    /// True when `add` names the open leaf of its branch, in Gossil alone, while a native
    /// compartment exists. A later commit of notes alone at that check-in then changes the
    /// notes that the tag reaches through the paired C (CBR-03).
    pub unfixed_notes: bool,
}

/// One tag of `gos v tag list VERSION`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagEntry {
    /// The name, without `sym-` for a tag of a check-in, such as `v1`, `branch` or
    /// `closed`.
    pub name: String,
    /// Its value, if it has one.
    pub value: Option<String>,
}

/// Compare two names as Fossil's collation `uintnocase` does. Letters compare without
/// case, and each run of digits as an unsigned number. Each other byte compares as a
/// signed `char`, as in Fossil's C, so a byte above 0x7F sorts before every ASCII byte.
/// # Arguments
/// * `a` - The first name.
/// * `b` - The second name.
/// # Returns
/// Their order.
pub(super) fn uintnocase(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            while i < a.len() && a[i] == b'0' {
                i += 1;
            }
            while j < b.len() && b[j] == b'0' {
                j += 1;
            }
            let mut k = 0;
            while i + k < a.len()
                && a[i + k].is_ascii_digit()
                && j + k < b.len()
                && b[j + k].is_ascii_digit()
            {
                k += 1;
            }
            if i + k < a.len() && a[i + k].is_ascii_digit() {
                return Ordering::Greater;
            }
            if j + k < b.len() && b[j + k].is_ascii_digit() {
                return Ordering::Less;
            }
            match a[i..i + k].cmp(&b[j..j + k]) {
                Ordering::Equal => {
                    i += k;
                    j += k;
                }
                order => return order,
            }
        } else if a[i] != b[j] && !a[i].eq_ignore_ascii_case(&b[j]) {
            let signed = |byte: u8| i8::from_ne_bytes([byte.to_ascii_lowercase()]);
            return signed(a[i]).cmp(&signed(b[j]));
        } else {
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

/// Read the row of one tag on one check-in, with its type, whether its source is
/// private, and whether the check-in itself wrote it with a card of its own.
const ROW: &str = "SELECT x.tagtype,x.srcid=x.rid,EXISTS(SELECT 1 FROM private p WHERE p.rid=coalesce(nullif(x.srcid,0),x.origid)) FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN blob b ON b.rid=x.rid WHERE b.uuid=?1 AND t.tagname='sym-'||?2";

/// The row of one tag on one check-in.
struct TagRow {
    /// 0 for a cancel, 1 for a tag, 2 for a propagating tag such as a branch.
    tagtype: i64,
    /// True when the check-in wrote the row with a card of its own.
    own: bool,
    /// True when the source of the row is private.
    private: bool,
}

impl TagRow {
    /// Say whether the row belongs to the branch of the check-in, as a propagating tag
    /// or as the cancel of a branch in the check-in's own card.
    /// # Returns
    /// True for such a row.
    fn of_branch(&self) -> bool {
        self.tagtype == 2 || (self.tagtype == 0 && self.own)
    }
}

/// Read the row of one tag on one check-in.
/// # Arguments
/// * `tx` - The transaction.
/// * `target` - The hash of the check-in.
/// * `name` - The name of the tag, without `sym-`.
/// * `work` - The operation ledger.
/// # Returns
/// The row, or `None` when the check-in has no row of the tag.
/// # Errors
/// Refuses a row of another shape and SQL failures.
async fn tag_row(
    tx: &mut WriteTransaction<'_>,
    target: &str,
    name: &str,
    work: &mut Budget,
) -> Result<Option<TagRow>, StorageError> {
    const SHAPE: &str = "tag row shape";
    let rows = bounded_rows(
        tx,
        ROW,
        vec![Value::Text(target.into()), Value::Text(name.into())],
        1,
        64,
        work,
    )
    .await?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let [tagtype, own, private] = columns(row, SHAPE)?;
    let tagtype = integer_value(tagtype, SHAPE)?;
    Ok(Some(TagRow {
        tagtype,
        own: *own == Value::Integer(1),
        private: *private == Value::Integer(1),
    }))
}

/// Give the word of a scope.
/// # Arguments
/// * `private` - True for the private scope.
/// # Returns
/// `private` or `shared`.
fn scope_word(private: bool) -> &'static str {
    if private { "private" } else { "shared" }
}

/// What one `tag add` or `tag cancel` asks for.
#[derive(Clone, Copy, Debug)]
struct Wish<'a> {
    /// The name of the tag, with a scope prefix for a cancel.
    name: &'a str,
    /// The value of an added tag.
    value: Option<&'a str>,
    /// True for a cancel.
    cancel: bool,
    /// True for `--scope shared`.
    shared: bool,
}

/// Decide the card and the scope of one `tag add` or `tag cancel`.
/// # Arguments
/// * `request` - What the command asks for.
/// * `target` - The hash of the check-in, and whether it is private.
/// * `row` - The row of the tag on the check-in, if any.
/// # Returns
/// The card, and true for a private control artifact.
/// # Errors
/// Refuses each case that the rules of the module forbid. They are a shared tag on a
/// private check-in, a name of the branch of the check-in and a tag of the other
/// scope. They are also a cancel of no tag, a cancel of a branch as unsupported, and
/// a prefix of the other scope.
fn plan_card(
    request: Wish<'_>,
    target: (&str, bool),
    row: Option<&TagRow>,
) -> Result<(ControlCard, bool), StorageError> {
    let (hash, target_private) = target;
    if request.cancel {
        let (name, scope) = super::branches::branch_name(request.name)?;
        let row = match row {
            Some(row) if row.tagtype == 2 => {
                return Err(StorageError::unsupported(format!(
                    "gossil: {name:?} is the branch of the check-in {hash}; a cancel of a branch propagates to the check-ins after it, and this build writes no propagating tag"
                )));
            }
            Some(row) if row.tagtype == 1 => row,
            _ => {
                return Err(StorageError::state(format!(
                    "the check-in {hash} carries no tag {name:?}; gos v tag list {hash} lists its tags"
                )));
            }
        };
        let wrong = match scope {
            NameScope::Either => false,
            NameScope::Private => !row.private,
            NameScope::Shared => row.private,
        };
        if wrong {
            return Err(StorageError::state(format!(
                "the tag {name:?} of the check-in {hash} is {}; give {}:{name}",
                scope_word(row.private),
                scope_word(row.private)
            )));
        }
        let card = ControlCard {
            tag: format!("-sym-{name}"),
            target: hash.to_owned(),
            value: None,
        };
        return Ok((card, row.private));
    }
    let name = request.name;
    new_tag_name(name)?;
    if let Some(value) = request.value {
        new_tag_value(value)?;
    }
    if request.shared && target_private {
        return Err(StorageError::state(format!(
            "a private check-in cannot carry a public name: {hash} is private, so a shared tag on it would publish its hash. Tag a shared version, or leave out --scope shared"
        )));
    }
    let private = target_private || !request.shared;
    match row {
        Some(row) if row.of_branch() => {
            return Err(StorageError::state(format!(
                "the check-in {hash} carries {name:?} as its branch, or its own card cancels that branch, so a tag of that name would replace the branch tag; give the tag another name"
            )));
        }
        Some(row) if row.tagtype == 1 && row.private != private => {
            return Err(StorageError::state(format!(
                "the check-in {hash} carries the {} tag {name:?}, and a check-in holds one tag of a name; cancel it first with gos v tag cancel {name} {hash}",
                scope_word(row.private)
            )));
        }
        _ => (),
    }
    let card = ControlCard {
        tag: format!("+sym-{name}"),
        target: hash.to_owned(),
        value: request.value.map(str::to_owned),
    };
    Ok((card, private))
}

/// Tell whether a tag on a check-in leaves the notes that it reaches open to change.
///
/// The notes are open to change when the check-in is the open leaf of its branch, the
/// working copy is in Gossil alone, and a native compartment exists (CBR-03). Beside Git a read takes the tip of the one branch
/// of a compartment, so a tag reaches no notes there (CBR-09).
/// # Arguments
/// * `tx` - The write transaction.
/// * `checkout` - The working copy of the command.
/// * `target` - The full hash of the tagged check-in.
/// * `work` - The operation ledger.
/// # Returns
/// True when a later commit of notes alone at the check-in changes what the tag gives.
/// # Errors
/// Refuses SQL failures and exhausted work.
async fn unfixed_notes(
    tx: &mut WriteTransaction<'_>,
    checkout: &str,
    target: &str,
    work: &mut Budget,
) -> Result<bool, StorageError> {
    let native = super::recorded_history::bounded_scalar(
        tx,
        "SELECT EXISTS(SELECT 1 FROM g_compartment WHERE backend='native' AND declaration_payload IS NOT NULL)",
        vec![],
        work,
    )
    .await?;
    if native != 1
        || tx.checkout_targets(checkout, work).await? != super::compartment_branch::Targets::Alone
    {
        return Ok(false);
    }
    let rid = tx.checkin_rid(target, work).await?;
    tx.is_open_leaf(rid, work).await
}

impl LocalOwnerRepository {
    /// Add or cancel a tag of one check-in, as `fossil tag add` and `fossil tag cancel`
    /// do, with one control artifact.
    ///
    /// The control artifact is private for a tag on a private check-in, and for a tag
    /// on a public check-in without `shared`. A cancel takes the scope of the artifact
    /// that added the tag. The date must be a native date that follows every check-in
    /// and control artifact.
    /// The checkout does not change.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `request` - The name, the version, the value, the scope, the user, the date
    ///   and the dry run.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The check-in and the control artifact, and whether `add` named an open leaf whose
    /// notes a later commit can still change ([`TagOutcome::unfixed_notes`]).
    /// # Errors
    /// Refuses a name that the rules of a new tag refuse, and a value outside 1 to 4096
    /// bytes. Refuses a version that names no check-in or names the empty root, and the
    /// refusals of the card. Refuses a date that is not a native date or does not follow
    /// every check-in and control artifact, and the refusals of the checks of each command.
    /// # Examples
    /// ```no_run
    /// async fn tag(owner: &mut gossil::storage::LocalOwnerRepository, view: &gossil::storage::CheckoutView, limits: gossil::storage::AdmissionLimits) {
    ///     let request = gossil::storage::TagRequest {
    ///         expected: view, name: "v1", version: "trunk", value: None, cancel: false,
    ///         shared: true, actor: b"alice", date: b"2026-12-06T10:00:00", clock: None,
    ///         dry_run: false,
    ///     };
    ///     let outcome = owner.tag_checkin("work", request, limits).await.unwrap();
    ///     assert!(outcome.shared);
    /// }
    /// ```
    pub async fn tag_checkin(
        &mut self,
        checkout: &str,
        request: TagRequest<'_>,
        limits: AdmissionLimits,
    ) -> Result<TagOutcome, StorageError> {
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            let before = tx
                .read_checkout_view_budgeted(&self.principal, checkout, &mut work)
                .await?;
            ensure(&before == request.expected, "tag checkout changed")?;
            tx.require_recording_empty_tables().await?;
            tx.require_ready_checkout(checkout).await?;
            let line = Line::read(&mut tx, &self.principal, checkout, limits, &mut work, &mut parse).await?;
            let width = limits.parser.input_bytes;
            let index = line
                .select(&mut tx, Some(request.version), width, &mut work)
                .await?;
            let target = line.versions[index].hash.clone();
            if target == line.walk.shared.hash {
                return Err(StorageError::state(format!(
                    "the version {:?} is the empty root {target}, which carries no tag of Gossil; tag a check-in",
                    request.version
                )));
            }
            let target_private = tx.artifact_is_private(&target, &mut work).await?;
            let unfixed_notes = !request.cancel
                && unfixed_notes(&mut tx, checkout, &target, &mut work).await?;
            let bare = if request.cancel {
                super::branches::branch_name(request.name)?.0
            } else {
                request.name
            };
            let row = tag_row(&mut tx, &target, bare, &mut work).await?;
            let wish = Wish {
                name: request.name,
                value: request.value,
                cancel: request.cancel,
                shared: request.shared,
            };
            let (card, private) = plan_card(wish, (&target, target_private), row.as_ref())?;
            let latest = tx.latest_event_date(&mut work).await?;
            let chosen = super::recording::clock_date(request.clock, latest)?;
            let date = chosen.as_deref().map_or(request.date, str::as_bytes);
            let (hash, rid, artifact) = tx
                .save_control(
                    &self.principal,
                    std::slice::from_ref(&card),
                    private,
                    (date, request.actor),
                    latest,
                    limits,
                    &mut work,
                    &mut parse,
                )
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            Ok(TagOutcome {
                target,
                hash,
                rid,
                artifact,
                shared: !private,
                unfixed_notes,
            })
        }
        .await;
        let result = tx.record(result);
        if request.dry_run {
            tx.rollback().await?;
        } else {
            tx.commit().await?;
        }
        result
    }

    /// List the tag names of the repository, as `fossil tag list` does. The list holds
    /// each name of a `sym-` tag that a check-in carries, once, in the order of
    /// Fossil's `uintnocase`.
    ///
    /// A name of both scopes comes once. The list holds the branch names too, because a
    /// branch is a propagating tag. The read walks no line, so it reads no tip of a
    /// branch.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `limits` - The ceilings of one row and of the count of names.
    /// # Returns
    /// The names, without `sym-`.
    /// # Errors
    /// Refuses more names than the ceiling of entries, the checks of each command, a
    /// public check-in whose Q card names a private check-in, SQL failures and exhausted
    /// work.
    /// # Examples
    /// ```no_run
    /// async fn names(owner: &mut gossil::storage::LocalOwnerRepository, limits: gossil::storage::AdmissionLimits) {
    ///     let names = owner.tag_names("work", limits).await.unwrap();
    ///     assert!(names.iter().any(|name| name == "trunk"));
    /// }
    /// ```
    pub async fn tag_names(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
    ) -> Result<Vec<String>, StorageError> {
        const SHAPE: &str = "tag list shape";
        let width = limits.parser.input_bytes;
        let count = limits.parser.entries.max(1);
        self.tag_snapshot(checkout, limits, async |tx, _, _, work, _| {
            // The walk of a line would refuse a public check-in whose Q card names a
            // private check-in, so this read refuses it too.
            super::recorded_history::refuse_private_cherrypick(tx, work).await?;
            let rows = bounded_rows(
                tx,
                "SELECT CAST(substr(tagname,5) AS BLOB) FROM tag WHERE tagname GLOB 'sym-*' AND EXISTS(SELECT 1 FROM tagxref x WHERE x.tagid=tag.tagid AND x.tagtype>0)",
                vec![],
                count,
                width,
                work,
            )
            .await?;
            let names = rows
                .iter()
                .map(|row| {
                    let [name] = columns(row, SHAPE)?;
                    text_value(name, SHAPE)
                })
                .collect::<Result<Vec<_>, _>>();
            let mut names = names?;
            names.sort_by(|a, b| uintnocase(a, b));
            Ok(names)
        })
        .await
    }

    /// List the tags of one check-in, as `fossil tag list VERSION` does. The list holds
    /// each tag with a row whose type is above 0, in the order of `uintnocase` of its
    /// full name.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `version` - The version name of the check-in.
    /// * `limits` - The ceilings of one row and of the count of tags.
    /// # Returns
    /// Each tag, with `sym-` taken off its name, and its value.
    /// # Errors
    /// Refuses a version that names no check-in, more tags than the ceiling of
    /// entries, the checks of each command, SQL failures and exhausted work.
    /// # Examples
    /// ```no_run
    /// async fn tags(owner: &mut gossil::storage::LocalOwnerRepository, limits: gossil::storage::AdmissionLimits) {
    ///     let tags = owner.tags_of("work", "trunk", limits).await.unwrap();
    ///     assert!(tags.iter().any(|tag| tag.name == "trunk"));
    /// }
    /// ```
    pub async fn tags_of(
        &mut self,
        checkout: &str,
        version: &str,
        limits: AdmissionLimits,
    ) -> Result<Vec<TagEntry>, StorageError> {
        const SHAPE: &str = "tag list shape";
        let width = limits.parser.input_bytes;
        let count = limits.parser.entries.max(1);
        self.tag_read(checkout, limits, async |tx, line, _, _, work| {
            let index = line.select(tx, Some(version), width, work).await?;
            let rid = line.versions[index].rid;
            let rows = bounded_rows(
                tx,
                "SELECT CAST(t.tagname AS BLOB),CAST(x.value AS BLOB) FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE x.rid=?1 AND x.tagtype>0",
                vec![Value::Integer(rid)],
                count,
                width,
                work,
            )
            .await?;
            let tags = rows
                .iter()
                .map(|row| {
                    let [name, value] = columns(row, SHAPE)?;
                    let name = text_value(name, SHAPE)?;
                    let value = match value {
                        Value::Null => None,
                        value => Some(text_value(value, SHAPE)?),
                    };
                    Ok((name, value))
                })
                .collect::<Result<Vec<_>, StorageError>>();
            let mut tags = tags?;
            tags.sort_by(|a, b| uintnocase(&a.0, &b.0));
            Ok(tags
                .into_iter()
                .map(|(name, value)| TagEntry {
                    name: name.strip_prefix("sym-").map_or(name.clone(), str::to_owned),
                    value: value.filter(|value| !value.is_empty()),
                })
                .collect())
        })
        .await
    }

    /// Find the check-ins that carry a tag, newest first, as `fossil tag find -t ci`
    /// does.
    ///
    /// The name takes `private:` or `shared:` to keep the tags of one scope. That scope
    /// is the scope of the artifact that set the tag, as a version name reads it.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `name` - The name of the tag, with no `sym-`.
    /// * `limit` - The most check-ins to give.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The check-ins, newest first by date, in the form of the timeline.
    /// # Errors
    /// Refuses a prefix other than `private:` and `shared:`, the checks of each
    /// command, the reads of the manifests, SQL failures and exhausted work.
    /// # Examples
    /// ```no_run
    /// async fn find(owner: &mut gossil::storage::LocalOwnerRepository, limits: gossil::storage::AdmissionLimits) {
    ///     let found = owner.tag_find("work", "v1", 10, limits).await.unwrap();
    ///     assert!(found.len() <= 10);
    /// }
    /// ```
    pub async fn tag_find(
        &mut self,
        checkout: &str,
        name: &str,
        limit: usize,
        limits: AdmissionLimits,
    ) -> Result<Vec<RecordedCheckin>, StorageError> {
        const SHAPE: &str = "tag find shape";
        let width = limits.parser.input_bytes;
        let (bare, scope) = super::branches::branch_name(name)?;
        let count = limit.min(limits.parser.entries.max(1));
        self.tag_read(checkout, limits, async |tx, line, principal, parse, work| {
            let filter = match scope {
                NameScope::Either => "",
                NameScope::Private => " AND EXISTS(SELECT 1 FROM private p WHERE p.rid=coalesce(nullif(x.srcid,0),x.origid))",
                NameScope::Shared => " AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=coalesce(nullif(x.srcid,0),x.origid))",
            };
            let sql = format!(
                "SELECT CAST(b.uuid AS BLOB),EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid) FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN event e ON e.objid=x.rid AND e.type='ci' JOIN blob b ON b.rid=x.rid WHERE t.tagname='sym-'||?1 AND x.tagtype>0{filter} ORDER BY e.mtime DESC,x.rid DESC LIMIT {count}"
            );
            let rows = bounded_rows(tx, &sql, vec![Value::Text(bare.into())], count, width, work).await?;
            let mut found = Vec::with_capacity(rows.len());
            for row in &rows {
                let [hash, private] = columns(row, SHAPE)?;
                let hash = text_value(hash, SHAPE)?;
                // The shared root has no parent, and the walk read it.
                let commit = if hash == line.walk.shared.hash {
                    line.walk.shared.clone()
                } else {
                    tx.recorded_version(principal, &hash, limits, work, parse)
                        .await?
                };
                let private = *private == Value::Integer(1);
                found.push(super::reading::project_commit(tx, commit, private, limits, work).await?);
            }
            Ok(found)
        })
        .await
    }

    /// Run one read of the tag commands in one snapshot, after the checks of each
    /// command and the admission of the checkout, with the lines of the checkout.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `read` - The read, which takes the transaction, the lines, the parser ledger
    ///   and the operation ledger.
    /// # Returns
    /// What the read gives.
    /// # Errors
    /// The refusals of the checks, of the walk of the lines and of the read.
    async fn tag_read<T>(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
        read: impl AsyncFnOnce(
            &mut WriteTransaction<'_>,
            &Line,
            &crate::storage::policy::Principal,
            &mut super::ParseWork,
            &mut Budget,
        ) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.tag_snapshot(
            checkout,
            limits,
            async |tx, principal, parse, work, limits| {
                let line = Line::read(tx, principal, checkout, limits, work, parse).await?;
                read(tx, &line, principal, parse, work).await
            },
        )
        .await
    }

    /// Run one read of the tag commands in one snapshot, after the checks of each
    /// command and the admission of the checkout. It walks no line, so `tag list` with
    /// no version reads only the names, as `fossil tag list` does.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `read` - The read, which takes the transaction, the owner, the parser ledger,
    ///   the operation ledger and the ceilings with the content ceilings of the proof.
    /// # Returns
    /// What the read gives.
    /// # Errors
    /// The refusals of the checks and of the read.
    async fn tag_snapshot<T>(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
        read: impl AsyncFnOnce(
            &mut WriteTransaction<'_>,
            &crate::storage::policy::Principal,
            &mut super::ParseWork,
            &mut Budget,
            AdmissionLimits,
        ) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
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
            tx.read_checkout_view_budgeted(&self.principal, checkout, &mut work)
                .await?;
            read(&mut tx, &self.principal, &mut parse, &mut work, limits).await
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

#[cfg(test)]
mod tests {
    //! Check the order of names and the plan of each card.
    use super::*;

    /// Letters compare without case, and runs of digits as numbers.
    #[test]
    fn names_sort_as_fossil_sorts_them() {
        let mut names = vec![
            "v10", "V2", "b", "a", "v02", "v1", "rel-1.10", "rel-1.9", "a0", "a",
        ];
        names.sort_by(|a, b| uintnocase(a, b));
        assert_eq!(
            names,
            vec![
                "a", "a", "a0", "b", "rel-1.9", "rel-1.10", "v1", "V2", "v02", "v10"
            ]
        );
        // Leading zeros do not count, as in Fossil.
        assert_eq!(uintnocase("x007", "x7"), Ordering::Equal);
        assert_eq!(uintnocase("x10", "x9"), Ordering::Greater);
        assert_eq!(uintnocase("ab", "a"), Ordering::Greater);
        assert_eq!(uintnocase("A", "a"), Ordering::Equal);
        // A byte above 0x7F is a negative char, as `fossil tag list` sorts it.
        let mut names = vec!["trunk", "a]", "\u{e9}1", "a\\b"];
        names.sort_by(|a, b| uintnocase(a, b));
        assert_eq!(names, vec!["\u{e9}1", "a\\b", "a]", "trunk"]);
    }

    /// Build the `Wish` of one `tag add` or `tag cancel`.
    fn request(name: &str, cancel: bool, shared: bool) -> Wish<'_> {
        Wish {
            name,
            value: None,
            cancel,
            shared,
        }
    }

    /// Each refusal of the plan of a card, and each scope that it gives.
    #[test]
    fn the_plan_of_a_card_follows_the_scope_rules() {
        let hash = "a".repeat(64);
        let row = |tagtype, own, private| TagRow {
            tagtype,
            own,
            private,
        };
        // An add is private unless shared, and always private on a private check-in.
        let (card, private) = plan_card(request("v1", false, false), (&hash, false), None).unwrap();
        assert_eq!(card.tag, "+sym-v1");
        assert!(private);
        let (_, private) = plan_card(request("v1", false, true), (&hash, false), None).unwrap();
        assert!(!private);
        let (_, private) = plan_card(request("v1", false, false), (&hash, true), None).unwrap();
        assert!(private);
        let refused = |r: Wish<'_>, t, row: Option<TagRow>| {
            plan_card(r, (&hash, t), row.as_ref()).unwrap_err()
        };
        assert!(
            refused(request("v1", false, true), true, None)
                .operation
                .contains("cannot carry a public name")
        );
        assert!(
            refused(
                request("rel", false, false),
                false,
                Some(row(2, false, false))
            )
            .operation
            .contains("as its branch")
        );
        assert!(
            refused(
                request("rel", false, false),
                false,
                Some(row(0, true, false))
            )
            .operation
            .contains("as its branch")
        );
        assert!(
            refused(
                request("v1", false, false),
                false,
                Some(row(1, false, false))
            )
            .operation
            .contains("carries the shared tag")
        );
        assert!(
            refused(request("a:b", false, false), false, None)
                .operation
                .contains("colon")
        );
        let mut long = request("v1", false, false);
        let value = "x".repeat(4097);
        long.value = Some(&value);
        assert!(
            refused(long, false, None)
                .operation
                .contains("1 to 4096 bytes")
        );
        // The same scope may add the tag again, and a cancelled tag comes back.
        plan_card(
            request("v1", false, false),
            (&hash, false),
            Some(&row(1, false, true)),
        )
        .unwrap();
        plan_card(
            request("v1", false, true),
            (&hash, false),
            Some(&row(0, false, true)),
        )
        .unwrap();
        // A cancel takes the scope of the tag, and refuses a missing tag, a branch and
        // a prefix of the other scope.
        let (card, private) = plan_card(
            request("v1", true, false),
            (&hash, false),
            Some(&row(1, false, false)),
        )
        .unwrap();
        assert_eq!(card.tag, "-sym-v1");
        assert!(!private);
        let (_, private) = plan_card(
            request("private:v1", true, false),
            (&hash, false),
            Some(&row(1, true, true)),
        )
        .unwrap();
        assert!(private);
        assert!(
            refused(request("v1", true, false), false, None)
                .operation
                .contains("carries no tag")
        );
        assert!(
            refused(
                request("v1", true, false),
                false,
                Some(row(0, false, false))
            )
            .operation
            .contains("carries no tag")
        );
        assert!(
            refused(request("v1", true, false), false, Some(row(0, true, false)))
                .operation
                .contains("carries no tag")
        );
        let branch = refused(
            request("rel", true, false),
            false,
            Some(row(2, false, false)),
        );
        assert!(crate::storage::unsupported(&branch), "{branch}");
        assert!(
            refused(
                request("shared:v1", true, false),
                false,
                Some(row(1, false, true))
            )
            .operation
            .contains("give private:v1")
        );
        assert!(
            refused(
                request("private:v1", true, false),
                false,
                Some(row(1, false, false))
            )
            .operation
            .contains("give shared:v1")
        );
    }
}
