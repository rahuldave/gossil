//! Make private branches, and close and reopen them, for `gos v branch new`,
//! `commit --branch`, `branch close` and `branch reopen`.
//!
//! A check-in W of a private branch holds the tracked files of both scopes as private
//! content. Its P card names the check-in that it follows and then its base S, or the
//! base S alone when it follows that S. The first W of a branch has the T cards that
//! `fossil commit --branch` writes. They are `*branch`, `*sym-NAME` and the cancel of
//! the branch that it leaves. A later W has no T card and inherits its branch.
//!
//! `branch close` and `branch reopen` write one control artifact with a card `+closed`
//! or `-closed` for each leaf. Fossil stores that artifact public, and so a clone holds
//! the hash of a private check-in. Gossil stores it private, because each target of
//! this build is a W.
//!
//! ## Recommendations
//! Check each new name through [`new_branch_name`], so that a name never reads as a
//! hash prefix, a keyword or a scope prefix.
use super::recorded_history::{
    BranchParent, Parents, RecordedCommit, Walk, bounded_rows, bounded_scalar, native_name,
    parse_owned_recording_budgeted,
};
use super::recording::{BranchCommit, NewCheckIn, PHASES, latest_checkin};
use super::recording_deltas::DeltaPlan;
use super::recording_manifest::{BranchStart, PrivateManifestSpec, PrivateParents, token};
use super::update::{Line, columns, ensure, text_value};
use super::{AdmissionLimits, CheckoutView, LocalOwnerRepository, ParseWork, StorageError};
use crate::storage::{WriteTransaction, content::Budget, policy::Principal};
use libsql::Value;
use std::collections::BTreeMap;

/// The names that select a version, which no new branch may take.
const KEYWORDS: [&str; 7] = [
    "tip", "latest", "current", "prev", "previous", "next", "ckout",
];

/// The prefixes of the names that Fossil gives to other kinds of artifact, and of the
/// private line.
const PREFIXES: [&str; 4] = ["gossil-private/", "wiki-", "tkt-", "event-"];

/// Check the name of a new private branch against the rules of decision 9 of the
/// branch and tag amendment.
/// # Arguments
/// * `name` - The name.
/// # Returns
/// Success for a name that Gossil may create.
/// # Errors
/// Refuses an empty name and one over 255 bytes, a space, a control character or a
/// colon, 4 or more hexadecimal digits, a keyword, a reserved prefix and `trunk`, and
/// names the rule.
pub(super) fn new_branch_name(name: &str) -> Result<(), StorageError> {
    super::version_name::check_length(name)?;
    let refuse = |rule: &str| {
        Err(StorageError::state(format!(
            "the branch name {name:?} {rule}; Gossil refuses such a name, so that it never reads as another kind of version name"
        )))
    };
    if name.chars().any(|c| c == ' ' || c.is_control()) {
        return refuse("holds a space or a control character");
    }
    if name.contains(':') {
        return refuse("holds a colon, which starts a prefix such as private:");
    }
    if name.len() >= 4 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
        return refuse("is 4 or more hexadecimal digits, which read as a hash prefix");
    }
    if KEYWORDS.contains(&name) {
        return refuse("is a keyword that names a version");
    }
    if let Some(prefix) = PREFIXES.iter().find(|prefix| name.starts_with(**prefix)) {
        return refuse(&format!(
            "starts with {prefix}, which another kind of name uses"
        ));
    }
    if name == "trunk" {
        return refuse("is trunk, the shared branch, which a private branch cannot take");
    }
    Ok(())
}

/// Write text for HTML, as the `%h` conversion of Fossil's printf does.
/// # Arguments
/// * `text` - The text.
/// # Returns
/// The text with `&`, `<`, `>`, `"` and `'` written as entities.
fn htmlize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Build the bytes of a control artifact that closes or reopens leaves, as Fossil's
/// `branch_cmd_tag_finalize` writes them.
/// # Arguments
/// * `targets` - The hash of each leaf and whether the artifact closes it.
/// * `date` - The native date token.
/// * `user` - The user.
/// # Returns
/// The artifact: `D`, one `T` card for each leaf in the order of the tag and then the
/// hash, `U` and `Z`.
/// # Errors
/// Refuses a user that the token encoding refuses.
pub(super) fn control_artifact(
    targets: &[(String, bool)],
    date: &[u8],
    user: &[u8],
) -> Result<Vec<u8>, StorageError> {
    let mut cards: Vec<(&str, &str)> = targets
        .iter()
        .map(|(hash, close)| (if *close { "+closed" } else { "-closed" }, hash.as_str()))
        .collect();
    cards.sort_unstable();
    let mut out = Vec::new();
    out.extend_from_slice(b"D ");
    out.extend_from_slice(date);
    out.push(b'\n');
    for (tag, hash) in cards {
        out.extend_from_slice(format!("T {tag} {hash}\n").as_bytes());
    }
    out.extend_from_slice(b"U ");
    token(&mut out, user)?;
    out.push(b'\n');
    let digest = crate::artifact_checksum::md5(&out);
    out.extend_from_slice(b"Z ");
    out.extend_from_slice(crate::content_hash::hex(&digest).as_bytes());
    out.push(b'\n');
    Ok(out)
}

/// Give the comment of the `event` row of a control artifact, as Fossil's
/// `manifest_crosslink` writes it.
/// # Arguments
/// * `targets` - The hash of each leaf and whether the artifact closes it.
/// # Returns
/// The comment, such as `Edit [0123456789abcdef|0123456789]: Mark "Closed".`.
pub(super) fn control_comment(targets: &[(String, bool)]) -> String {
    let mut cards: Vec<(&str, &str)> = targets
        .iter()
        .map(|(hash, close)| (hash.as_str(), if *close { "+closed" } else { "-closed" }))
        .collect();
    cards.sort_unstable();
    let mut comment = String::new();
    let mut last = None;
    for (hash, tag) in cards {
        if last != Some(hash) {
            let short = |n: usize| &hash[..n.min(hash.len())];
            comment.push_str(&format!(" Edit [{}|{}]:", short(16), short(10)));
        }
        last = Some(hash);
        comment.push_str(if tag == "+closed" {
            " Mark \"Closed\"."
        } else {
            " Remove the \"Closed\" mark."
        });
    }
    comment.split_off(1.min(comment.len()))
}

/// The fields of one row of the query of control artifacts.
type ControlRow<'a> = (
    &'a i64,
    &'a Value,
    &'a i64,
    &'a Value,
    &'a Value,
    &'a Value,
    &'a [Value],
);

/// Split one row of the query of control artifacts.
/// # Arguments
/// * `row` - The row: the RID, the hash, whether it is private, the date, the user, the
///   comment, and the other columns of `event`.
/// # Returns
/// The fields, or `None` for a row of another shape.
fn control_row(row: &[Value]) -> Option<ControlRow<'_>> {
    if let [
        Value::Integer(rid),
        hash,
        Value::Integer(private),
        mtime,
        user,
        comment,
        rest @ ..,
    ] = row
    {
        return Some((rid, hash, private, mtime, user, comment, rest));
    }
    None
}

/// Read one row of `g_checkin_scope`, its path and its scope.
/// # Arguments
/// * `row` - The two columns, as blobs.
/// # Returns
/// The path and the scope, or two empty strings for a row of another shape, which
/// then differs from each row that a commit computes.
pub(super) fn scope_row(row: &[Value]) -> (String, String) {
    if let [Value::Blob(path), Value::Blob(scope)] = row {
        return (
            String::from_utf8_lossy(path).into_owned(),
            String::from_utf8_lossy(scope).into_owned(),
        );
    }
    (String::new(), String::new())
}

/// One request of `gos v branch new`.
#[derive(Clone, Copy, Debug)]
pub struct BranchNewRequest<'a> {
    /// The view of the checkout that the command read before.
    pub expected: &'a CheckoutView,
    /// The name of the new branch.
    pub name: &'a str,
    /// The version name of its basis.
    pub basis: &'a str,
    /// The user of the new check-in.
    pub actor: &'a [u8],
    /// Its native date token.
    pub date: &'a [u8],
    /// Roll the transaction back at the end.
    pub dry_run: bool,
}

/// What `gos v branch new` wrote.
#[derive(Clone, Debug)]
pub struct BranchNewOutcome {
    /// The full hash of the new check-in.
    pub hash: String,
}

/// One request of `gos v branch close` or `branch reopen`.
#[derive(Clone, Copy, Debug)]
pub struct BranchMarkRequest<'a> {
    /// The view of the checkout that the command read before.
    pub expected: &'a CheckoutView,
    /// The names of the branches or check-ins.
    pub names: &'a [&'a str],
    /// True to close, false to reopen.
    pub close: bool,
    /// The user of the control artifact.
    pub actor: &'a [u8],
    /// Its native date token.
    pub date: &'a [u8],
    /// Roll the transaction back at the end.
    pub dry_run: bool,
}

/// What `gos v branch close` or `branch reopen` did.
#[derive(Clone, Debug, Default)]
pub struct BranchMarkOutcome {
    /// Each name that resolved to a leaf it marks, with the hash of that leaf.
    pub marked: Vec<(String, String)>,
    /// Each warning of Fossil, such as `Skipping non-leaf [NAME] HASH`.
    pub warnings: Vec<String>,
    /// The hash and RID of the control artifact, or `None` when nothing was marked.
    pub saved: Option<(String, i64)>,
    /// The bytes of the control artifact.
    pub artifact: Vec<u8>,
}

impl WriteTransaction<'_> {
    /// Give what the first W of a new private branch builds on.
    ///
    /// The W follows the basis, which may be any check-in: an S, an L or a W. Its base S
    /// is the basis when it is public, and otherwise the base S of the basis. Its T card
    /// cancels the branch of the basis.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `walk` - The walk of the tips.
    /// * `basis` - The hash of the basis.
    /// * `name` - The name of the new branch.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The first parent, the base S and the cancel of the new W.
    /// # Errors
    /// Refuses a name that [`new_branch_name`] refuses, the name of an open private
    /// branch, the branch of the basis, a basis with another `sym-` tag, and the
    /// refusals of the reads.
    #[allow(
        clippy::too_many_arguments,
        reason = "one start of a branch takes its basis, its name and the ledgers"
    )]
    pub(super) async fn branch_start(
        &mut self,
        principal: &Principal,
        walk: &Walk,
        basis: &str,
        name: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<BranchCommit, StorageError> {
        new_branch_name(name)?;
        if walk
            .branch_tips
            .iter()
            .any(|tip| tip.name == name && !tip.closed)
        {
            return Err(StorageError::state(format!(
                "an open branch named \"{name}\" already exists"
            )));
        }
        let width = limits.parser.input_bytes;
        let w_branch = if self.names_w(basis, &walk.branch, work).await? {
            let rid = bounded_scalar(
                self,
                "SELECT rid FROM blob WHERE uuid=?1",
                vec![Value::Text(basis.into())],
                work,
            )
            .await?;
            self.checkin_branch(rid, width, work).await?
        } else {
            None
        };
        let first = if let Some(branch) = &w_branch {
            self.branch_checkin(principal, walk, basis, branch, limits, work, parse)
                .await?
        } else if basis == walk.shared.hash {
            walk.shared.clone()
        } else if let Some(tip) = walk.commits.iter().find(|tip| tip.commit.hash == basis) {
            tip.commit.clone()
        } else {
            self.recorded_version(principal, basis, limits, work, parse)
                .await?
        };
        let public =
            first.hash == walk.shared.hash || !self.artifact_is_private(&first.hash, work).await?;
        let old = match (&w_branch, public) {
            (Some(branch), _) => branch.clone(),
            (None, true) => "trunk".to_owned(),
            (None, false) => walk.branch.clone(),
        };
        if old == name {
            return Err(StorageError::state(format!(
                "the check-in {basis} is on the branch {name:?} already; give the new branch another name"
            )));
        }
        // Fossil cancels each `sym-` tag of the basis. This build reads no tag other
        // than the branch, so it refuses a basis with another one before any write.
        let tagged = bounded_rows(
            self,
            "SELECT CAST(t.tagname AS BLOB) FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN blob b ON b.rid=x.rid WHERE b.uuid=?1 AND x.tagtype>0 AND t.tagname GLOB 'sym-*' AND t.tagname<>'sym-'||?2 ORDER BY t.tagname LIMIT 1",
            vec![Value::Text(basis.into()), Value::Text(old.clone())],
            1,
            width,
            work,
        )
        .await?;
        if let Some(row) = tagged.first() {
            let [tag] = columns(row, "private branch tag shape")?;
            let tag = text_value(tag, "private branch tag shape")?;
            return Err(StorageError::unsupported(format!(
                "gossil: the check-in {basis} carries the tag {tag:?}, which a new branch would cancel; this build reads no such tag"
            )));
        }
        let base = if public {
            first.clone()
        } else {
            self.included_shared(principal, &first, &walk.shared, limits, work, parse)
                .await?
                .ok_or(StorageError::state("recording private branch shape"))?
        };
        Ok(BranchCommit {
            name: name.to_owned(),
            first,
            base,
            cancel: Some(old),
        })
    }

    /// Admit every control artifact that the repository holds, with the rows it gives.
    ///
    /// Each one is the private control artifact of a `branch close` or `branch reopen`
    /// of this build: canonical bytes, cards `+closed` or `-closed` that each name a W,
    /// its `event` row of type `g`, and no publication. A public control artifact that
    /// names a private check-in would give its hash to a clone, so the method refuses it
    /// (rule 6 of the branch and tag amendment). The method also refuses a control
    /// artifact with any other card, such as the tag that `fossil tag add` writes, and
    /// names its tag.
    ///
    /// Each target has the `tagxref` row of tag `closed` of its newest control artifact,
    /// as Fossil's `tag_insert` keeps it.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `private_line` - The name of the private line.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The RID and the receipt of each control artifact, and the count of its targets.
    /// # Errors
    /// Refuses each artifact and row that differs, and SQL failures.
    pub(super) async fn admit_controls(
        &mut self,
        principal: &Principal,
        private_line: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<ControlFacts, StorageError> {
        const DIFFERS: &str = "recording native projection differs";
        let width = limits.parser.input_bytes;
        let rows = bounded_rows(
            self,
            "SELECT e.objid,CAST(b.uuid AS BLOB),EXISTS(SELECT 1 FROM private p WHERE p.rid=e.objid),e.mtime,CAST(e.user AS BLOB),CAST(e.comment AS BLOB),e.tagid,e.uid,e.bgcolor,e.euser,e.ecomment,e.brief,e.omtime FROM event e JOIN blob b ON b.rid=e.objid WHERE e.type='g' ORDER BY e.objid",
            vec![],
            limits.parser.entries.saturating_add(1),
            width,
            work,
        )
        .await?;
        let mut facts = ControlFacts::default();
        // The newest control artifact of each target, with its RID, its tag and date.
        let mut newest: BTreeMap<i64, (i64, bool, f64)> = BTreeMap::new();
        for row in &rows {
            const SHAPE: &str = "recording control artifact shape";
            let (rid, hash, private, mtime, user, comment, rest) =
                control_row(row).ok_or(StorageError::state(SHAPE))?;
            let hash = text_value(hash, SHAPE)?;
            let (stored_rid, receipt, bytes) =
                self.recorded_content(principal, &hash, work).await?;
            ensure(stored_rid == *rid, SHAPE)?;
            let length = bytes.len();
            let artifact = parse_owned_recording_budgeted(self, bytes, parse, work).await?;
            if artifact.artifact_type() != crate::artifact::ArtifactType::Control {
                return Err(StorageError::state(DIFFERS));
            }
            let mut targets = Vec::new();
            for tag in artifact.tags() {
                let name = String::from_utf8_lossy(&tag.name().bytes).into_owned();
                let close = match name.as_str() {
                    "+closed" => true,
                    "-closed" => false,
                    _ => {
                        return Err(StorageError::state(format!(
                            "the control artifact {hash} sets the tag {:?}, which this build does not read; stock fossil tag add writes such an artifact, and Gossil reads tags in a later release",
                            name.trim_start_matches(['+', '-', '*'])
                                .trim_start_matches("sym-")
                        )));
                    }
                };
                let target = tag
                    .target()
                    .map(|target| String::from_utf8_lossy(target).into_owned())
                    .ok_or(StorageError::state(DIFFERS))?;
                if *private != 1 && self.artifact_is_private(&target, work).await? {
                    return Err(StorageError::state(format!(
                        "the public control artifact {hash} names the private check-in {target}, so a clone would hold that hash; stock fossil branch close writes such an artifact. Restore the repository from a backup"
                    )));
                }
                ensure(self.names_w(&target, private_line, work).await?, DIFFERS)?;
                targets.push((target, close));
            }
            // This build writes only private control artifacts.
            ensure(*private == 1 && !targets.is_empty(), DIFFERS)?;
            let date = artifact
                .date_token()
                .ok_or(StorageError::state(DIFFERS))?
                .to_vec();
            let julian = artifact.date().ok_or(StorageError::state(DIFFERS))?;
            let actor = artifact
                .user()
                .map(|user| user.bytes.clone())
                .ok_or(StorageError::state(DIFFERS))?;
            let canonical = control_artifact(&targets, &date, &actor)?;
            ensure(
                canonical.len() == length && native_name(&canonical, work)? == hash,
                DIFFERS,
            )?;
            let expected_comment = control_comment(&targets);
            let event = matches!(
                (mtime, user, comment, rest),
                (date_value, Value::Blob(user), Value::Blob(comment), [Value::Null, Value::Null, Value::Null, Value::Null, Value::Null, Value::Null, Value::Null])
                    if *date_value == super::native_stored_date(julian)
                        && *user == actor
                        && comment.as_slice() == expected_comment.as_bytes()
            );
            ensure(event, DIFFERS)?;
            for (target, close) in &targets {
                let target_rid = bounded_scalar(
                    self,
                    "SELECT rid FROM blob WHERE uuid=?1",
                    vec![Value::Text(target.clone())],
                    work,
                )
                .await?;
                match newest.get(&target_rid) {
                    Some((_, _, date)) if *date == julian => {
                        return Err(StorageError::state(DIFFERS));
                    }
                    Some((_, _, date)) if *date > julian => (),
                    _ => {
                        newest.insert(target_rid, (*rid, *close, julian));
                    }
                }
            }
            facts.rids.push(*rid);
            facts.receipts.push(receipt);
        }
        for (target, (control, close, julian)) in &newest {
            let held = bounded_rows(
                self,
                "SELECT tagid,tagtype,srcid,origid,value,mtime,rid FROM tagxref WHERE rid=?1 AND tagid=9",
                vec![Value::Integer(*target)],
                2,
                width,
                work,
            )
            .await?;
            let expected = vec![vec![
                Value::Integer(9),
                Value::Integer(i64::from(*close)),
                Value::Integer(*control),
                Value::Integer(*target),
                Value::Null,
                super::native_stored_date(*julian),
                Value::Integer(*target),
            ]];
            ensure(held == expected, DIFFERS)?;
        }
        facts.targets = newest.len();
        facts.rids.sort_unstable();
        Ok(facts)
    }
}

/// The control artifacts that [`WriteTransaction::admit_controls`] admitted.
#[derive(Debug, Default)]
pub(super) struct ControlFacts {
    /// The RID of each control artifact, sorted.
    pub(super) rids: Vec<i64>,
    /// The receipt of each one.
    pub(super) receipts: Vec<i64>,
    /// The count of check-ins that have a row of the tag `closed`.
    pub(super) targets: usize,
}

impl LocalOwnerRepository {
    /// Make a private branch whose first check-in W holds the tree of a basis, as
    /// `fossil branch new NAME BASIS --private` does.
    ///
    /// The checkout does not move. The command adds 1 to the generation and to the
    /// pending version of the checkout, and keeps its heads and its native keys.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `request` - The name, the basis, the user, the date and the dry run.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The hash of the new W.
    /// # Errors
    /// Refuses a name that the branch name rules refuse, an open private branch of that
    /// name, a basis that names no version, a date that does not follow every check-in,
    /// and the refusals of the proof of the checkout.
    pub async fn new_private_branch(
        &mut self,
        checkout: &str,
        request: BranchNewRequest<'_>,
        limits: AdmissionLimits,
    ) -> Result<BranchNewOutcome, StorageError> {
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work).await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
            let before = tx.read_checkout_view_budgeted(&self.principal, checkout, &mut work).await?;
            ensure(&before == request.expected, "branch checkout changed")?;
            tx.require_recording_empty_tables().await?;
            tx.require_ready_checkout(checkout).await?;
            let line = Line::read(&mut tx, &self.principal, limits, &mut work, &mut parse).await?;
            let index = line.select(&mut tx, Some(request.basis), limits.parser.input_bytes, &mut work).await?;
            let basis = line.versions[index].hash.clone();
            let walk = &line.walk;
            let start = tx.branch_start(&self.principal, walk, &basis, request.name, limits, &mut work, &mut parse).await?;
            let comment = format!("Create new branch named \"{}\"", htmlize(request.name));
            let two = start.base.hash != start.first.hash;
            let cancel = start.cancel.as_deref();
            let latest = latest_checkin(&mut tx, &mut work).await?;
            let after = latest.max(start.first.julian).max(start.base.julian);
            let began = super::recording::recording_clock(&mut tx, &mut work).await?;
            let receipt = tx.recording_receipt(began, &mut work).await?;
            let commit = NewCheckIn {
                spec: PrivateManifestSpec {
                    parents: PrivateParents::Branch {
                        first: manifest_parent(&start.first),
                        base: two.then(|| manifest_parent(&start.base)),
                        start: Some(BranchStart { cancel }),
                    },
                    files: &[],
                    actor: request.actor,
                    comment: comment.as_bytes(),
                    date: request.date,
                    branch: request.name,
                },
                files: &start.first.files,
                parents: Parents {
                    root: &walk.shared,
                    primary: &start.first,
                    included: two.then_some(&start.base),
                    private: true,
                    branch: Some(BranchParent {
                        name: request.name,
                        cancel,
                        start: true,
                        rescoped: false,
                        origin: (0, 0.0),
                    }),
                },
                after,
                receipt,
            };
            let (_, hash, _) = tx
                .write_check_in(&self.principal, commit, None, DeltaPlan::default(), limits, &mut work, &mut parse, PHASES)
                .await?;
            // A W of the basis keeps the scope rows of the basis, since both have the
            // same base S.
            tx.recording_execute(
                "INSERT INTO g_checkin_scope(checkin,path,scope) SELECT ?1,path,scope FROM g_checkin_scope WHERE checkin=?2",
                vec![Value::Text(hash.clone()), Value::Text(start.first.hash.clone())],
                &mut work,
            )
            .await?;
            let generation = i64::try_from(before.generation).map_err(|_| StorageError::state("recording generation"))?;
            let pending = i64::try_from(before.pending_version).map_err(|_| StorageError::state("recording pending"))?;
            let next = generation.checked_add(1).ok_or(StorageError::state("recording generation exhausted"))?;
            let next_pending = pending.checked_add(1).ok_or(StorageError::state("recording pending exhausted"))?.max(next.saturating_add(2));
            let count = tx.recording_execute(
                "UPDATE g_checkout SET generation=?1,pending_version=?2 WHERE checkout_id=?3 AND generation=?4 AND pending_version=?5 AND availability='ready'",
                vec![Value::Integer(next), Value::Integer(next_pending), Value::Text(checkout.into()), Value::Integer(generation), Value::Integer(pending)],
                &mut work,
            )
            .await?;
            ensure(count == 1, "recording checkout changed")?;
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
            Ok(BranchNewOutcome { hash })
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

    /// Close or reopen the leaves of private branches with one private control
    /// artifact, as `fossil branch close` and `branch reopen` do.
    ///
    /// Each name resolves as a version name. A check-in that is not a leaf is skipped
    /// with Fossil's warning, and so is a closed leaf for a close and an open leaf for a
    /// reopen. The checkout does not change.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `request` - The names, the user, the date, close or reopen, and the dry run.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The marked leaves, the warnings, and the control artifact when one was saved.
    /// # Errors
    /// Refuses a name that resolves to no check-in, `trunk` and the private line, a
    /// public branch, a date that does not follow every check-in and control artifact,
    /// and the refusals of the proof of the checkout.
    pub async fn mark_branches(
        &mut self,
        checkout: &str,
        request: BranchMarkRequest<'_>,
        limits: AdmissionLimits,
    ) -> Result<BranchMarkOutcome, StorageError> {
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work).await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
            let before = tx.read_checkout_view_budgeted(&self.principal, checkout, &mut work).await?;
            ensure(&before == request.expected, "branch checkout changed")?;
            tx.require_recording_empty_tables().await?;
            tx.require_ready_checkout(checkout).await?;
            let line = Line::read(&mut tx, &self.principal, limits, &mut work, &mut parse).await?;
            let width = limits.parser.input_bytes;
            let mut outcome = BranchMarkOutcome::default();
            let mut targets: Vec<(String, bool)> = Vec::new();
            for name in request.names {
                let bare = name.strip_prefix("private:").or_else(|| name.strip_prefix("shared:")).unwrap_or(name);
                if bare == "trunk" || *bare == *line.walk.branch {
                    return Err(StorageError::state(format!(
                        "Gossil refuses to close or reopen {bare:?}, because trunk and the private line each keep one tip that the names trunk and tip select"
                    )));
                }
                let index = line.select(&mut tx, Some(name), width, &mut work).await?;
                let hash = line.versions[index].hash.clone();
                let Some(tip) = line.walk.branch_tips.iter().find(|tip| tip.hash == hash) else {
                    if tx.names_w(&hash, &line.walk.branch, &mut work).await? {
                        outcome.warnings.push(format!("Skipping non-leaf [{name}] {hash}"));
                        continue;
                    }
                    if !tx.artifact_is_private(&hash, &mut work).await? {
                        return Err(StorageError::unsupported(format!(
                            "gossil: {name:?} names the shared check-in {hash}; closing a shared branch is not supported in this build"
                        )));
                    }
                    return Err(StorageError::state(format!(
                        "Gossil refuses to close or reopen {name:?}, the check-in {hash} of the private line, because the name tip selects its tip"
                    )));
                };
                if request.close && tip.closed {
                    outcome.warnings.push(format!("Skipping closed leaf [{name}] {hash}"));
                    continue;
                }
                if !request.close && !tip.closed {
                    outcome.warnings.push(format!("Skipping non-closed leaf [{name}] {hash}"));
                    continue;
                }
                // A branch has at most one open leaf, so a reopen refuses a leaf whose
                // name another open leaf, or another leaf of this call, holds.
                let reopened = |other: &&super::recorded_history::BranchTip| {
                    other.name == tip.name
                        && other.hash != hash
                        && (!other.closed || targets.iter().any(|(target, _)| *target == other.hash))
                };
                if !request.close && line.walk.branch_tips.iter().any(|other| reopened(&other)) {
                    return Err(StorageError::state(format!(
                        "an open branch named {:?} already exists",
                        tip.name
                    )));
                }
                if !targets.iter().any(|(target, _)| *target == hash) {
                    targets.push((hash.clone(), request.close));
                }
                outcome.marked.push(((*name).to_owned(), hash));
            }
            if targets.is_empty() {
                return Ok(outcome);
            }
            let artifact = control_artifact(&targets, request.date, request.actor)?;
            let parsed = parse_owned_recording_budgeted(&mut tx, artifact.clone(), &mut parse, &mut work).await?;
            let julian = parsed.date().ok_or(StorageError::state("control artifact date"))?;
            drop(parsed);
            // A control artifact follows every check-in and every control artifact, so
            // the newest one of each leaf is the one with the latest receipt.
            let latest = bounded_rows(
                &mut tx,
                "SELECT max(mtime) FROM event WHERE type IN('ci','g')",
                vec![],
                1,
                64,
                &mut work,
            )
            .await?;
            let latest = super::recording::first_date(&latest);
            if julian <= latest {
                return Err(StorageError::state(
                    "the date of the control artifact must follow every check-in and control artifact; give a later --date-override",
                ));
            }
            let name = native_name(&artifact, &mut work)?;
            let began = super::recording::recording_clock(&mut tx, &mut work).await?;
            let receipt = tx.recording_receipt(began, &mut work).await?;
            let rid = tx.recording_put(&self.principal, &name, &artifact, receipt, None, limits, &mut work).await?;
            let user = String::from_utf8(request.actor.to_vec()).map_err(|e| StorageError::caused("control artifact user UTF-8", e))?;
            tx.recording_execute(
                "INSERT INTO event(type,mtime,objid,user,comment) VALUES('g',?1,?2,?3,?4)",
                vec![super::native_stored_date(julian), Value::Integer(rid), Value::Text(user), Value::Text(control_comment(&targets))],
                &mut work,
            )
            .await?;
            for (target, close) in &targets {
                tx.recording_execute(
                    "REPLACE INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) SELECT 9,?1,?2,b.rid,NULL,?3,b.rid FROM blob b WHERE b.uuid=?4",
                    vec![Value::Integer(i64::from(*close)), Value::Integer(rid), super::native_stored_date(julian), Value::Text(target.clone())],
                    &mut work,
                )
                .await?;
            }
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
            outcome.saved = Some((name, rid));
            outcome.artifact = artifact;
            Ok(outcome)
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
}

/// Name a check-in as a parent of a new manifest.
/// # Arguments
/// * `commit` - The check-in.
/// # Returns
/// Its hash and date.
fn manifest_parent(commit: &RecordedCommit) -> super::recording_manifest::ManifestParent<'_> {
    super::recording_manifest::ManifestParent {
        hash: &commit.hash,
        date: &commit.date,
    }
}

#[cfg(test)]
mod tests {
    //! Check the name rules and the bytes of a control artifact.
    use super::*;

    /// Each rule of decision 9 refuses its names, and an ordinary name passes.
    #[test]
    fn new_names_follow_the_rules_of_decision_nine() {
        for name in ["wip", "feature-1", "a/b", "abc", "abcg", "trunk2"] {
            new_branch_name(name).unwrap();
        }
        for (name, rule) in [
            ("", "has 1 to 255 bytes"),
            ("a b", "space"),
            ("a\tb", "control"),
            ("a:b", "colon"),
            ("abcd", "hexadecimal"),
            ("ABCDEF01", "hexadecimal"),
            ("tip", "keyword"),
            ("ckout", "keyword"),
            ("gossil-private/x", "starts with gossil-private/"),
            ("wiki-x", "starts with wiki-"),
            ("tkt-x", "starts with tkt-"),
            ("event-x", "starts with event-"),
            ("trunk", "is trunk"),
        ] {
            let error = new_branch_name(name).unwrap_err().operation;
            assert!(error.contains(rule), "{name:?}: {error}");
        }
        assert!(new_branch_name(&"g".repeat(256)).is_err());
        new_branch_name(&"g".repeat(255)).unwrap();
    }

    /// The artifact orders its cards by tag and hash, and the comment by hash.
    #[test]
    fn a_control_artifact_has_the_cards_of_fossil() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let targets = [(b.clone(), true), (a.clone(), true)];
        let bytes = control_artifact(&targets, b"2026-12-06T00:00:00", b"alice bob").unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        let body = format!("D 2026-12-06T00:00:00\nT +closed {a}\nT +closed {b}\nU alice\\sbob\n");
        assert!(text.starts_with(&body), "{text}");
        let digest = crate::content_hash::hex(&crate::artifact_checksum::md5(body.as_bytes()));
        assert_eq!(text, format!("{body}Z {digest}\n"));
        assert_eq!(
            control_comment(&targets),
            format!(
                "Edit [{}|{}]: Mark \"Closed\". Edit [{}|{}]: Mark \"Closed\".",
                &a[..16],
                &a[..10],
                &b[..16],
                &b[..10]
            )
        );
        assert_eq!(
            control_comment(&[(a.clone(), false)]),
            format!(
                "Edit [{}|{}]: Remove the \"Closed\" mark.",
                &a[..16],
                &a[..10]
            )
        );
        assert_eq!(htmlize("a&<>\"'b"), "a&amp;&lt;&gt;&quot;&#39;b");
    }

    /// A control artifact with both cards of one check-in names it once in its comment,
    /// as Fossil's `manifest_crosslink` does.
    #[test]
    fn two_cards_of_one_check_in_share_one_edit() {
        let a = "a".repeat(64);
        assert_eq!(
            control_comment(&[(a.clone(), true), (a.clone(), false)]),
            format!(
                "Edit [{}|{}]: Mark \"Closed\". Remove the \"Closed\" mark.",
                &a[..16],
                &a[..10]
            )
        );
    }

    /// A row of another shape is not a control row, and a date query with no date
    /// gives 0.
    #[test]
    fn rows_of_another_shape_give_nothing() {
        let row = vec![
            Value::Integer(1),
            Value::Text("h".into()),
            Value::Integer(1),
            Value::Real(1.0),
            Value::Null,
            Value::Null,
        ];
        assert!(control_row(&row).is_some());
        assert!(control_row(&row[..5]).is_none());
        let mut text = row.clone();
        text[0] = Value::Text("1".into());
        assert!(control_row(&text).is_none());
        use super::super::recording::first_date;
        assert_eq!(first_date(&[vec![Value::Real(2.5)]]), 2.5);
        assert_eq!(first_date(&[vec![Value::Integer(3)]]), 3.0);
        assert_eq!(first_date(&[vec![Value::Null]]), 0.0);
        assert_eq!(first_date(&[]), 0.0);
        assert_eq!(
            scope_row(&[Value::Blob(b"a".to_vec()), Value::Blob(b"shared".to_vec())]),
            ("a".to_owned(), "shared".to_owned())
        );
        assert_eq!(scope_row(&[Value::Null]), (String::new(), String::new()));
    }
}
