//! Make private and shared branches, and close and reopen them, for `gos v branch new`,
//! `commit --branch`, `branch close` and `branch reopen`.
//!
//! A check-in S of a shared branch other than `trunk` is public, and holds the shared
//! files only, as `fossil branch new` and `fossil commit --branch` write it. Its first
//! S has the same T cards as the first W below.
//!
//! A check-in W of a private branch holds the tracked files of both scopes as private
//! content. Its P card names the check-in that it follows and then its base S, or the
//! base S alone when it follows that S. The first W of a branch has the T cards that
//! `fossil commit --branch` writes. They are `*branch`, `*sym-NAME` and the cancel of
//! the branch that it leaves. A later W has no T card and inherits its branch.
//!
//! `branch close` and `branch reopen` write a control artifact with a card `+closed`
//! or `-closed` for each leaf. Fossil stores that artifact public, and so a clone holds
//! the hash of a private check-in. Gossil writes one artifact for each scope. The
//! public one, with a receipt, is for the leaves of shared branches, and the private
//! one is for the leaves W of private branches.
//!
//! ## Recommendations
//! Check each new name through [`new_branch_name`], so that a name never reads as a
//! hash prefix, a keyword or a scope prefix.
use super::recorded_history::{
    BranchParent, Parents, RecordedCommit, Walk, bounded_rows, bounded_scalar, native_name,
    parse_owned_recording_budgeted,
};
use super::recording::{BranchCommit, NewCheckIn, PHASES, SharedCommit, latest_checkin};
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
        return refuse("is trunk, the branch of every repository, which a new branch cannot take");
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
    /// The hash and RID of each control artifact, or none when nothing was marked.
    ///
    /// The public one of the shared leaves comes first, then the private one of the
    /// private leaves.
    pub saved: Vec<(String, i64)>,
    /// The bytes of each control artifact, in the order of `saved`.
    pub artifacts: Vec<Vec<u8>>,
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
    /// branch, the branch of the basis, a basis with another `sym-` tag, a base S on
    /// the shared branch of the name, through [`Self::refuse_base_branch`], and the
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
            .any(|tip| tip.name == name && !tip.closed && tip.private)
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
            (None, true) => self.basis_branch(walk, &first, width, work).await?,
            (None, false) => walk.branch.clone(),
        };
        if old == name {
            return Err(StorageError::state(format!(
                "the check-in {basis} is on the branch {name:?} already; give the new branch another name"
            )));
        }
        self.refuse_other_tags(basis, &old, width, work).await?;
        let base = if public {
            first.clone()
        } else {
            self.included_shared(principal, &first, &walk.shared, limits, work, parse)
                .await?
                .ok_or(StorageError::state("recording private branch shape"))?
        };
        let start = BranchCommit {
            name: name.to_owned(),
            first,
            base,
            cancel: Some(old),
        };
        self.refuse_base_branch(walk, &start, width, work).await?;
        Ok(start)
    }

    /// Refuse the first W of a private branch NAME whose base S, a second parent, is on
    /// the shared branch NAME.
    ///
    /// When Fossil decides whether a check-in is a leaf, it counts each child with the
    /// same branch value, and a merge child too. So such a W would take the S out of
    /// `leaf` in a stock rebuild, where Gossil keeps it.
    /// # Arguments
    /// * `walk` - The walk of the tips.
    /// * `start` - The first W: its first parent, its base and its name.
    /// * `width` - The parser input ceiling.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success when the W names no base S, or a base S of another branch.
    /// # Errors
    /// Refuses a base S on the shared branch of the name, and the refusals of the reads.
    pub(super) async fn refuse_base_branch(
        &mut self,
        walk: &Walk,
        start: &BranchCommit,
        width: usize,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        if start.base.hash == start.first.hash {
            return Ok(());
        }
        let base = self.basis_branch(walk, &start.base, width, work).await?;
        if base == start.name {
            return Err(StorageError::state(format!(
                "the shared check-in {} is on the shared branch {:?}, and a private branch of that name that names it as a parent would end that branch for Fossil; give the new branch another name",
                start.base.hash, start.name
            )));
        }
        Ok(())
    }

    /// Add 1 to the generation and to the pending version of the checkout, for a new
    /// branch that leaves the checkout where it is.
    /// # Arguments
    /// * `checkout` - The checkout.
    /// * `before` - Its view before the command.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success after the update of the one row.
    /// # Errors
    /// Refuses exhausted counters, a changed checkout and SQL failures.
    async fn advance_branch_counters(
        &mut self,
        checkout: &str,
        before: &CheckoutView,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let generation = i64::try_from(before.generation)
            .ok()
            .ok_or(StorageError::state("recording generation"))?;
        let pending = i64::try_from(before.pending_version)
            .ok()
            .ok_or(StorageError::state("recording pending"))?;
        let next = generation
            .checked_add(1)
            .ok_or(StorageError::state("recording generation exhausted"))?;
        let next_pending = pending
            .checked_add(1)
            .ok_or(StorageError::state("recording pending exhausted"))?
            .max(next.saturating_add(2));
        let count = self.recording_execute(
            "UPDATE g_checkout SET generation=?1,pending_version=?2 WHERE checkout_id=?3 AND generation=?4 AND pending_version=?5 AND availability='ready'",
            vec![Value::Integer(next), Value::Integer(next_pending), Value::Text(checkout.into()), Value::Integer(generation), Value::Integer(pending)],
            work,
        )
        .await?;
        ensure(count == 1, "recording checkout changed")
    }

    /// Give the branch of a public basis: `trunk` for the root, and otherwise the
    /// branch of its `branch` tag.
    /// # Arguments
    /// * `walk` - The walk of the tips.
    /// * `basis` - The public basis.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The name of the branch.
    /// # Errors
    /// Refuses a basis with no branch, and SQL failures.
    async fn basis_branch(
        &mut self,
        walk: &Walk,
        basis: &RecordedCommit,
        width: usize,
        work: &mut Budget,
    ) -> Result<String, StorageError> {
        if basis.hash == walk.shared.hash {
            return Ok("trunk".to_owned());
        }
        self.checkin_branch(basis.rid, width, work)
            .await?
            .ok_or(StorageError::state("recording shared branch shape"))
    }

    /// Give what the first S of a new shared branch builds on, for
    /// `commit --scope shared --branch` and `branch new --scope shared`.
    ///
    /// The S follows the basis, which must be public: the root or an S of any shared
    /// branch, a leaf or not. Its T card cancels the branch of the basis.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `walk` - The walk of the tips.
    /// * `basis` - The hash of the basis.
    /// * `name` - The name of the new branch.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The parent and the cancel of the new S.
    /// # Errors
    /// Refuses a name that [`new_branch_name`] refuses, the name of an open shared
    /// branch, a private basis, the branch of the basis, a basis with another `sym-`
    /// tag, and the refusals of the reads.
    #[allow(
        clippy::too_many_arguments,
        reason = "one start of a branch takes its basis, its name and the ledgers"
    )]
    pub(super) async fn shared_branch_start(
        &mut self,
        principal: &Principal,
        walk: &Walk,
        basis: &str,
        name: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<SharedCommit, StorageError> {
        new_branch_name(name)?;
        if walk
            .branch_tips
            .iter()
            .any(|tip| tip.name == name && !tip.closed && !tip.private)
        {
            return Err(StorageError::state(format!(
                "an open branch named \"{name}\" already exists"
            )));
        }
        if basis != walk.shared.hash && self.artifact_is_private(basis, work).await? {
            return Err(StorageError::state(format!(
                "a private check-in cannot carry a public name: {basis} is private, so a shared branch from it would publish its hash. Give a shared version as the basis, such as trunk"
            )));
        }
        let width = limits.parser.input_bytes;
        let parent = if basis == walk.shared.hash {
            walk.shared.clone()
        } else if let Some(tip) = walk.commits.iter().find(|tip| tip.commit.hash == basis) {
            tip.commit.clone()
        } else {
            self.recorded_version(principal, basis, limits, work, parse)
                .await?
        };
        let old = self.basis_branch(walk, &parent, width, work).await?;
        if old == name {
            return Err(StorageError::state(format!(
                "the check-in {basis} is on the branch {name:?} already; give the new branch another name"
            )));
        }
        self.refuse_other_tags(basis, &old, width, work).await?;
        Ok(SharedCommit {
            name: name.to_owned(),
            parent,
            cancel: Some(old),
        })
    }

    /// Refuse a basis with a `sym-` tag other than that of its branch, which a new
    /// branch would cancel. Fossil cancels each such tag. This build reads no tag other
    /// than the branch, so it refuses the basis before any write.
    /// # Arguments
    /// * `basis` - The hash of the basis.
    /// * `old` - The branch of the basis.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success when the basis has no other `sym-` tag.
    /// # Errors
    /// Refuses another tag as unsupported, and SQL failures.
    async fn refuse_other_tags(
        &mut self,
        basis: &str,
        old: &str,
        width: usize,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let tagged = bounded_rows(
            self,
            "SELECT CAST(t.tagname AS BLOB) FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN blob b ON b.rid=x.rid WHERE b.uuid=?1 AND x.tagtype>0 AND t.tagname GLOB 'sym-*' AND t.tagname<>'sym-'||?2 ORDER BY t.tagname LIMIT 1",
            vec![Value::Text(basis.into()), Value::Text(old.into())],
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
        Ok(())
    }

    /// Find the leaf of the line of a branch that a check-in is on.
    ///
    /// Two lines of one name may stand side by side when one is closed. The leaf of
    /// the line of the check-in is the one whose `branch` row names the same first
    /// check-in of the branch as the row of the check-in.
    /// # Arguments
    /// * `walk` - The walk of the tips.
    /// * `at` - The hash of the check-in.
    /// * `name` - The name of its branch.
    /// * `private` - True for a private branch, false for a shared one.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The leaf. Each line of a branch has one, closed or not.
    /// # Errors
    /// Refuses SQL failures, and a line with no leaf, which the walk has proved absent.
    pub(super) async fn own_leaf(
        &mut self,
        walk: &Walk,
        at: &str,
        name: &str,
        private: bool,
        width: usize,
        work: &mut Budget,
    ) -> Result<super::recorded_history::BranchTip, StorageError> {
        const ORIGIN: &str = "SELECT x.origid FROM tagxref x JOIN blob b ON b.rid=x.rid WHERE b.uuid=?1 AND x.tagid=8";
        let origin =
            |rows: Vec<Vec<Value>>| rows.concat().first().and_then(|v| v.as_integer().copied());
        let own =
            origin(bounded_rows(self, ORIGIN, vec![Value::Text(at.into())], 1, width, work).await?);
        let mut found = None;
        for tip in walk
            .branch_tips
            .iter()
            .filter(|tip| tip.name == name && tip.private == private)
        {
            let leaf = origin(
                bounded_rows(
                    self,
                    ORIGIN,
                    vec![Value::Text(tip.hash.clone())],
                    1,
                    width,
                    work,
                )
                .await?,
            );
            if leaf.is_some() && leaf == own {
                found = Some(tip.clone());
            }
        }
        found.ok_or(StorageError::state("recording branch shape"))
    }

    /// Admit every control artifact that the repository holds, with the rows it gives.
    ///
    /// Each one is the control artifact of a `branch close` or `branch reopen` of this
    /// build: canonical bytes, cards `+closed` or `-closed`, and its `event` row of type
    /// `g`. A private one names only W. A public one names only S of shared branches
    /// other than `trunk`, and the proof of the tables checks its publication. A public
    /// control artifact that names a private check-in would give its hash to a clone, so
    /// the method refuses it (rule 6 of the branch and tag amendment). The method also
    /// refuses a control artifact with any other card, such as the tag that
    /// `fossil tag add` writes, and names its tag.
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
                // A private control artifact names only W, and a public one only S of
                // shared branches other than `trunk`.
                let named = if *private == 1 {
                    self.names_w(&target, private_line, work).await?
                } else {
                    self.names_shared_branch(&target, work).await?
                };
                ensure(named, DIFFERS)?;
                targets.push((target, close));
            }
            ensure(!targets.is_empty(), DIFFERS)?;
            if *private != 1 {
                facts.public.push(*rid);
            }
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
        facts.targeted = newest.keys().copied().collect();
        facts.rids.sort_unstable();
        facts.public.sort_unstable();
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
    /// The RID of each public control artifact, sorted.
    pub(super) public: Vec<i64>,
    /// The RID of each check-in that a control artifact names.
    pub(super) targeted: std::collections::BTreeSet<i64>,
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
    /// name, and the name of the shared branch of the base S of the new W. Also refuses
    /// a basis that names no version, a date that does not follow every check-in, and
    /// the refusals of the proof of the checkout.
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
                        close: false,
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
                    line_cancel: "trunk", branch: Some(BranchParent {
                        name: request.name,
                        cancel,
                        start: true,
                        rescoped: false,
                        origin: (0, 0.0),
                        close: false,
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
            tx.advance_branch_counters(checkout, &before, &mut work).await?;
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

    /// Make a shared branch whose first check-in S holds the tree of a public basis, as
    /// `fossil branch new NAME BASIS` does.
    ///
    /// The basis is the root or an S of any shared branch. The new S is public, with a
    /// receipt of publication, and its basis manifest becomes a delta of it. The
    /// checkout does not move. The command adds 1 to the generation and to the pending
    /// version of the checkout, and keeps its heads and its native keys.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `request` - The name, the basis, the user, the date and the dry run.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The hash of the new S.
    /// # Errors
    /// Refuses a name that the branch name rules refuse, and an open shared branch of
    /// that name. Refuses a private basis, a basis that names no version, and a date that
    /// does not follow every check-in. Also gives the refusals of the proof of the checkout.
    pub async fn new_shared_branch(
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
            let start = tx.shared_branch_start(&self.principal, walk, &basis, request.name, limits, &mut work, &mut parse).await?;
            let comment = format!("Create new branch named \"{}\"", htmlize(request.name));
            let cancel = start.cancel.as_deref();
            let latest = latest_checkin(&mut tx, &mut work).await?;
            let after = latest.max(start.parent.julian);
            let began = super::recording::recording_clock(&mut tx, &mut work).await?;
            let receipt = tx.recording_receipt(began, &mut work).await?;
            let commit = NewCheckIn {
                spec: PrivateManifestSpec {
                    parents: PrivateParents::Shared {
                        parent: manifest_parent(&start.parent),
                        start: Some(BranchStart { cancel }),
                        close: false,
                    },
                    files: &[],
                    actor: request.actor,
                    comment: comment.as_bytes(),
                    date: request.date,
                    branch: request.name,
                },
                files: &start.parent.files,
                parents: Parents {
                    root: &walk.shared,
                    primary: &start.parent,
                    included: None,
                    private: false,
                    line_cancel: "trunk", branch: Some(BranchParent {
                        name: request.name,
                        cancel,
                        start: true,
                        rescoped: false,
                        origin: (0, 0.0),
                        close: false,
                    }),
                },
                after,
                receipt,
            };
            let mut published = Vec::new();
            let (_, hash, _) = tx
                .write_check_in(&self.principal, commit, Some(&mut published), DeltaPlan::default(), limits, &mut work, &mut parse, PHASES)
                .await?;
            // The new S gets one receipt of publication, which names itself.
            for name in &published {
                tx.recording_execute(
                    "INSERT INTO g_public_receipt(native_hash,validation_class,supporting_root) VALUES(?1,'local-explicit-publication',?2)",
                    vec![Value::Text(name.clone()), Value::Text(hash.clone())],
                    &mut work,
                )
                .await?;
            }
            tx.advance_branch_counters(checkout, &before, &mut work).await?;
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

    /// Close or reopen the leaves of branches, as `fossil branch close` and
    /// `branch reopen` do.
    ///
    /// Each name resolves as a version name. A check-in that is not a leaf is skipped
    /// with Fossil's warning, and so is a closed leaf for a close and an open leaf for a
    /// reopen. The leaves of shared branches get one public control artifact, and those
    /// of private branches one private control artifact. The checkout does not change.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `request` - The names, the user, the date, close or reopen, and the dry run.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The marked leaves, the warnings, and each control artifact that was saved.
    /// # Errors
    /// Refuses a name that resolves to no check-in, `trunk` and the private line, a date
    /// that does not follow every check-in and control artifact, and the refusals of the
    /// proof of the checkout.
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
            // Each leaf, whether the artifact closes it, and whether it is private.
            let mut targets: Vec<(String, bool, bool)> = Vec::new();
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
                    if tx.names_w(&hash, &line.walk.branch, &mut work).await?
                        || tx.names_shared_branch(&hash, &mut work).await?
                    {
                        outcome.warnings.push(format!("Skipping non-leaf [{name}] {hash}"));
                        continue;
                    }
                    let line = if hash == line.walk.shared.hash || !tx.artifact_is_private(&hash, &mut work).await? {
                        "trunk, because the name trunk selects its tip"
                    } else {
                        "the private line, because the name tip selects its tip"
                    };
                    return Err(StorageError::state(format!(
                        "Gossil refuses to close or reopen {name:?}, the check-in {hash} of {line}"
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
                        && other.private == tip.private
                        && other.hash != hash
                        && (!other.closed || targets.iter().any(|(target, _, _)| *target == other.hash))
                };
                if !request.close && line.walk.branch_tips.iter().any(|other| reopened(&other)) {
                    return Err(StorageError::state(format!(
                        "an open branch named {:?} already exists",
                        tip.name
                    )));
                }
                if !targets.iter().any(|(target, _, _)| *target == hash) {
                    targets.push((hash.clone(), request.close, tip.private));
                }
                outcome.marked.push(((*name).to_owned(), hash));
            }
            if targets.is_empty() {
                return Ok(outcome);
            }
            // One control artifact for each scope, in one transaction: a public one for
            // the leaves of shared branches, and a private one for those of private
            // branches, so that no public artifact names a private check-in.
            let mut groups: Vec<(bool, Vec<(String, bool)>)> = Vec::new();
            for private in [false, true] {
                let group: Vec<(String, bool)> = targets.iter().filter(|target| target.2 == private).map(|(hash, close, _)| (hash.clone(), *close)).collect();
                if !group.is_empty() {
                    groups.push((private, group));
                }
            }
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
            let user = String::from_utf8(request.actor.to_vec()).map_err(|e| StorageError::caused("control artifact user UTF-8", e))?;
            for (private, group) in groups {
                let artifact = control_artifact(&group, request.date, request.actor)?;
                let parsed = parse_owned_recording_budgeted(&mut tx, artifact.clone(), &mut parse, &mut work).await?;
                let julian = parsed.date().ok_or(StorageError::state("control artifact date"))?;
                drop(parsed);
                if julian <= latest {
                    return Err(StorageError::state(
                        "the date of the control artifact must follow every check-in and control artifact; give a later --date-override",
                    ));
                }
                let name = native_name(&artifact, &mut work)?;
                let began = super::recording::recording_clock(&mut tx, &mut work).await?;
                let receipt = tx.recording_receipt(began, &mut work).await?;
                // A public control artifact enters `unclustered` and gets a receipt of
                // publication, as a shared check-in does.
                let mut published = Vec::new();
                let rid = tx.recording_put(&self.principal, &name, &artifact, receipt, (!private).then_some(&mut published), limits, &mut work).await?;
                for hash in &published {
                    tx.recording_execute(
                        "INSERT INTO g_public_receipt(native_hash,validation_class,supporting_root) VALUES(?1,'local-explicit-publication',?1)",
                        vec![Value::Text(hash.clone())],
                        &mut work,
                    )
                    .await?;
                }
                tx.recording_execute(
                    "INSERT INTO event(type,mtime,objid,user,comment) VALUES('g',?1,?2,?3,?4)",
                    vec![super::native_stored_date(julian), Value::Integer(rid), Value::Text(user.clone()), Value::Text(control_comment(&group))],
                    &mut work,
                )
                .await?;
                for (target, close) in &group {
                    tx.recording_execute(
                        "REPLACE INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) SELECT 9,?1,?2,b.rid,NULL,?3,b.rid FROM blob b WHERE b.uuid=?4",
                        vec![Value::Integer(i64::from(*close)), Value::Integer(rid), super::native_stored_date(julian), Value::Text(target.clone())],
                        &mut work,
                    )
                    .await?;
                }
                outcome.saved.push((name, rid));
                outcome.artifacts.push(artifact);
            }
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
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
