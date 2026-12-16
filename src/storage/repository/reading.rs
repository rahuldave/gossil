//! Read the ancestry of the checkout, whole or one page at a time.
//!
//! The reader walks the manifests from the tip of each branch to the end of the page
//! and reads the event row of each check-in that it prints. Dates and hashes come
//! from the manifests, never from display projections or working files. `gos v
//! verify` compares the event rows with the manifests.
//!
//! ## Recommendations
//! Select an explicit existing checkout and supply the finite ceilings of one
//! artifact and one row.
use super::compartment_read::{ReadScope, compartment_of};
use super::recorded_history::{Lines, Reach, RecordedCommit, bounded_rows};
use super::{AdmissionLimits, LocalOwnerRepository, StorageError};
use crate::storage::{WriteTransaction, content::Budget};
use libsql::Value;

/// One authenticated native check-in of the ancestry of a checkout, which runs newest
/// first from the tip of each branch.
///
/// Byte fields preserve the original native date token and decoded user/comment
/// bytes. The supported admitted family requires UTF-8 metadata without NUL.
#[derive(Debug, PartialEq, Eq)]
pub struct RecordedCheckin {
    /// Full verified native content identity, without abbreviation.
    pub hash: String,
    /// Exact native D-card token, without date normalization.
    pub date: Vec<u8>,
    /// Exact decoded original native U-card bytes.
    pub actor: Vec<u8>,
    /// Exact decoded original native C-card bytes.
    pub comment: Vec<u8>,
    /// True for a private check-in, of a private branch. False for a public check-in, of `trunk` or of a shared branch, and for the immutable
    /// shared root.
    pub private: bool,
    /// The branch of the check-in, the value of its `branch` tag, or `None` when it
    /// has none.
    pub branch: Option<String>,
    /// The name of each `sym-` tag of the check-in, the branch name too, sorted by
    /// bytes, as the `tags` of Fossil's timeline lists them.
    pub tags: Vec<String>,
    /// The name of the compartment of a check-in C, on the branch of a compartment, or
    /// `None` for a check-in of the code, the compartment `main`.
    pub compartment: Option<String>,
    /// The code check-in, or the Git commit, that the code card of a check-in C names,
    /// or `None` for a check-in with no code card (CBR-02).
    pub code: Option<String>,
}

impl LocalOwnerRepository {
    /// Read the complete supported native ancestry of an explicitly selected checkout.
    ///
    /// It returns [`Self::recorded_timeline_page`] with no offset and no limit.
    /// # Arguments
    /// * `checkout` - Existing nonempty NUL-free registration ID, at most 1024 bytes and parser input bytes.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// Complete authenticated ancestry of every branch, newest first, with the shared root last,
    /// only after checked transaction completion; never a truncated or empty history.
    /// # Errors
    /// The refusals of [`Self::recorded_timeline_page`].
    /// # Examples
    /// ```no_run
    /// async fn history(owner: &mut gossil::storage::LocalOwnerRepository, limits: gossil::storage::AdmissionLimits) {
    ///     let rows = owner.recorded_timeline("work", limits).await.unwrap();
    ///     assert!(!rows.last().unwrap().private);
    /// }
    /// ```
    pub async fn recorded_timeline(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
    ) -> Result<Vec<RecordedCheckin>, StorageError> {
        self.recorded_timeline_page(checkout, 0, 0, limits).await
    }

    /// Read one page of the native ancestry of an explicitly selected checkout.
    ///
    /// The ancestry holds each check-in once, of each shared and private branch,
    /// newest first by date, and ends with the immutable shared empty root. Each branch
    /// is read from its tip by its first parents. Before the first
    /// recording, that root is the only entry. The page skips the first
    /// `offset` entries and then holds at most `limit` entries, or every remaining
    /// entry when `limit` is 0, as the `--offset` and `--limit` options of
    /// `fossil timeline` do.
    ///
    /// One transaction runs the checks of each command, then walks the manifests from
    /// the tip of each branch to the end of the page, and reads the event row of each
    /// entry of the page. Each manifest has the ceilings of one artifact, and each row
    /// the ceilings of one row. The read has no parser or content ceiling on the whole
    /// chain.
    ///
    /// Fossil stores each manifest full or as a delta of the next newer one.
    /// In that form, the cost of the read follows `offset` and `limit`, and not the
    /// length of the history. A manifest that is a delta at the end of a long chain
    /// costs one step for each link, as in Fossil.
    ///
    /// The walk drops each manifest and its parse once it has read them. It keeps only
    /// the hash of a check-in that the page skips, and keeps the hash, date, user and
    /// comment of each entry of the page. So the memory of a page follows the largest
    /// manifest and the entries that it prints, and not `offset` or the size of the
    /// older manifests. The content cache of the chain reader adds at most
    /// 256,000,000 bytes.
    ///
    /// The read refuses an event whose user or comment is not the U or C card of its
    /// manifest. It also refuses a history with more check-ins than the generation of
    /// the checkout. It reads no file content, makes
    /// no durable mutation and publishes no locator. Pending paths and working files
    /// do not change the result.
    /// # Arguments
    /// * `checkout` - Existing nonempty NUL-free registration ID, at most 1024 bytes and parser input bytes.
    /// * `offset` - The count of newest entries to skip.
    /// * `limit` - The most entries to return, or 0 for every remaining entry.
    /// * `limits` - The ceilings of one artifact and one row. The total content
    ///   ceilings are not used.
    /// # Returns
    /// The entries of the page, newest first, only after checked transaction
    /// completion. The page is empty only when `offset` passes the shared root.
    /// # Errors
    /// Refuses missing/foreign checkout, changed authority, unsupported or corrupt
    /// state, invalid limits, an artifact or row over its ceiling,
    /// allocation/provider and checked cleanup errors. Existing operation causes and
    /// separate cleanup failures are preserved.
    /// # Examples
    /// ```no_run
    /// async fn newest(owner: &mut gossil::storage::LocalOwnerRepository, limits: gossil::storage::AdmissionLimits) {
    ///     let rows = owner.recorded_timeline_page("work", 0, 20, limits).await.unwrap();
    ///     assert!(rows.len() <= 20);
    /// }
    /// ```
    pub async fn recorded_timeline_page(
        &mut self,
        checkout: &str,
        offset: usize,
        limit: usize,
        limits: AdmissionLimits,
    ) -> Result<Vec<RecordedCheckin>, StorageError> {
        self.recorded_timeline_part(checkout, None, offset, limit, limits)
            .await
    }

    /// Read one page of the native ancestry of a checkout, of the part that
    /// `compartment` names, as [`Self::recorded_timeline_page`] reads every part.
    ///
    /// `main` reads the code, which is every branch but the branch of each compartment,
    /// with the shared root last. The name of a native compartment reads its branch only, with no
    /// shared root. `None` reads every branch. Each entry names its compartment (D1 of
    /// the compartment addressing amendment).
    /// # Arguments
    /// * `checkout` - Existing nonempty NUL-free registration ID.
    /// * `compartment` - The value of `--compartment`, or `None` for every part.
    /// * `offset` - The count of newest entries to skip.
    /// * `limit` - The most entries to return, or 0 for every remaining entry.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The entries of the page, newest first.
    /// # Errors
    /// The refusals of [`Self::recorded_timeline_page`], and an unknown compartment.
    /// # Examples
    /// ```no_run
    /// async fn agent(owner: &mut gossil::storage::LocalOwnerRepository, limits: gossil::storage::AdmissionLimits) {
    ///     let rows = owner.recorded_timeline_part("work", Some("agent"), 0, 20, limits).await.unwrap();
    ///     assert!(rows.iter().all(|row| row.compartment.as_deref() == Some("agent")));
    /// }
    /// ```
    pub async fn recorded_timeline_part(
        &mut self,
        checkout: &str,
        compartment: Option<&str>,
        offset: usize,
        limit: usize,
        limits: AdmissionLimits,
    ) -> Result<Vec<RecordedCheckin>, StorageError> {
        self.recorded_timeline_at(checkout, compartment, None, offset, limit, limits)
            .await
    }

    /// Read one page of the native ancestry of a checkout, as
    /// [`Self::recorded_timeline_part`] does, from a version.
    ///
    /// In Gossil alone, `timeline --compartment K` lists the chain of commits of K, by
    /// first parents, that ends at the paired C of the head, or of `version` (CBR-03).
    /// A version needs a compartment.
    /// # Arguments
    /// * `checkout` - Existing nonempty NUL-free registration ID.
    /// * `compartment` - The value of `--compartment`, or `None` for every part.
    /// * `version` - The value of `-r`, or `None` for the head.
    /// * `offset` - The count of newest entries to skip.
    /// * `limit` - The most entries to return, or 0 for every remaining entry.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The entries of the page, newest first.
    /// # Errors
    /// The refusals of [`Self::recorded_timeline_part`], a version with no compartment or
    /// over a Git worktree, and the refusals of the version name.
    /// # Examples
    /// ```no_run
    /// async fn notes(owner: &mut gossil::storage::LocalOwnerRepository, limits: gossil::storage::AdmissionLimits) {
    ///     let rows = owner.recorded_timeline_at("work", Some("agent"), Some("trunk"), 0, 20, limits).await.unwrap();
    ///     assert!(rows.iter().all(|row| row.code.is_some()));
    /// }
    /// ```
    pub async fn recorded_timeline_at(
        &mut self,
        checkout: &str,
        compartment: Option<&str>,
        version: Option<&str>,
        offset: usize,
        limit: usize,
        limits: AdmissionLimits,
    ) -> Result<Vec<RecordedCheckin>, StorageError> {
        if checkout.is_empty()
            || checkout.contains('\0')
            || checkout.len() > 1024.min(limits.parser.input_bytes)
        {
            return Err(StorageError::state("checkout identity limit or spelling"));
        }
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        // A limit of 0 has no end, as in Fossil.
        let limit = if limit == 0 { usize::MAX } else { limit };
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work)
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            let selections = bounded_rows(
                &mut tx,
                "SELECT checkout_id FROM g_checkout WHERE checkout_id=?1",
                vec![Value::Text(checkout.into())],
                1,
                limits.parser.input_bytes,
                &mut work,
            )
            .await?;
            if selections.len() != 1 {
                return Err(StorageError::state("recorded checkout unavailable"));
            }
            let scope = tx.read_scope("timeline", compartment, &mut work).await?;
            let names: Vec<(String, String)> = tx
                .native_claims(&mut work)
                .await?
                .into_iter()
                .map(|(id, name, _)| (id, name))
                .collect();
            let alone = tx.checkout_targets(checkout, &mut work).await?
                == super::compartment_branch::Targets::Alone;
            if let ReadScope::One { id, .. } = &scope
                && alone
            {
                let start = chain_start(&mut tx, &self.principal, checkout, id, version, limits, (&mut work, &mut parse)).await?;
                let mut rows = c_chain(&mut tx, &self.principal, id, start, (offset, limit), limits, (&mut work, &mut parse)).await?;
                for row in &mut rows {
                    row.compartment = compartment_of(row.branch.as_deref(), &names);
                    row.code = card_of(&mut tx, &row.hash, &mut work).await?;
                }
                return Ok(rows);
            }
            if version.is_some() {
                return Err(StorageError::unsupported(
                    "timeline takes -r VERSION only with --compartment NAME in Gossil alone, where it lists the notes of NAME along the chain of commits of VERSION",
                ));
            }
            let lines = match &scope {
                ReadScope::Every => Lines::All,
                ReadScope::Code => Lines::Code,
                ReadScope::One { id, .. } => {
                    Lines::Branch(super::compartment_branch::branch_name(id))
                }
            };
            let shared = tx.public_root().await?;
            // The page reads the manifests up to its end, and no file. It keeps the
            // facts of the check-ins after the first `offset`.
            let walk = tx
                .walk_recorded_lines(
                    &self.principal,
                    &shared,
                    limits,
                    (&mut work, &mut parse),
                    Reach::Manifests(offset, offset.saturating_add(limit)),
                    Some(checkout),
                    lines,
                )
                .await?;
            // The shared root belongs to the code.
            let root = (walk.complete && scope.covers(None)).then_some((
                walk.shared,
                false,
                walk.shared_cards,
            ));
            // The privacy of each check-in comes from the walk.
            let entries = walk
                .commits
                .into_iter()
                .rev()
                .map(|walked| (walked.commit, walked.private, (walked.user, walked.comment)));
            let page: Vec<_> = entries
                .chain(root)
                .skip(offset - walk.skipped)
                .take(limit)
                .collect();
            let mut rows = project_history(&mut tx, page, limits, &mut work).await?;
            for row in &mut rows {
                row.compartment = compartment_of(row.branch.as_deref(), &names);
                row.code = card_of(&mut tx, &row.hash, &mut work).await?;
            }
            Ok(rows)
        }
        .await;
        complete_read(tx, result).await
    }
}

/// The refusal of an event row whose user or comment is not that of its manifest.
const EVENT_CARDS: &str = "recorded event metadata differs from its manifest";

/// Charge and reserve the complete public result capacity before retaining rows.
/// # Arguments
/// * `count` - The count of entries of the page.
/// * `work` - Borrowed operation content/ownership ledger.
/// # Returns
/// Empty vector with capacity for every entry of the page.
/// # Errors
/// Refuses multiplication/isize overflow, exhausted retention or allocation failure.
fn reserve_result(count: usize, work: &mut Budget) -> Result<Vec<RecordedCheckin>, StorageError> {
    let bytes = count
        .checked_mul(std::mem::size_of::<RecordedCheckin>())
        .filter(|bytes| *bytes <= isize::MAX as usize)
        .ok_or_else(|| StorageError::state("recorded timeline result capacity overflow"))?;
    work.charge_decoded(bytes)?;
    let mut result = Vec::new();
    result
        .try_reserve_exact(count)
        .map_err(|error| StorageError::caused("recorded timeline result allocation", error))?;
    Ok(result)
}

/// Move metadata and identity into page order without cloning fields.
/// # Arguments
/// * `tx` - Same reserved transaction that completed all admission guards.
/// * `page` - Each authenticated entry of the page, newest first, whether it is
///   private, and the U and C cards of its manifest.
/// * `limits` - Finite bound for each admitted metadata row.
/// * `work` - Same ledger used by authentication and history parsing.
/// # Returns
/// The rows of the page, in its order.
/// # Errors
/// Refuses an event whose user or comment is not the U or C card of its manifest,
/// and capacity, metadata shape/cardinality, provider or work failure.
async fn project_history(
    tx: &mut WriteTransaction<'_>,
    page: Vec<(RecordedCommit, bool, Cards)>,
    limits: AdmissionLimits,
    work: &mut Budget,
) -> Result<Vec<RecordedCheckin>, StorageError> {
    let mut result = reserve_result(page.len(), work)?;
    // Each entry drops its cards after the check, so the page holds each comment
    // about once.
    for (commit, private, (user, comment)) in page {
        let row = project_commit(tx, commit, private, limits, work).await?;
        // Each printed user and comment must be the U and C card of its manifest.
        if user.as_deref() != Some(row.actor.as_slice())
            || comment.as_deref() != Some(row.comment.as_slice())
        {
            return Err(StorageError::state(EVENT_CARDS));
        }
        result.push(row);
    }
    Ok(result)
}

/// The U and C cards of one manifest, when it has them.
type Cards = (Option<Vec<u8>>, Option<Vec<u8>>);

/// Read original metadata for exactly one authenticated RID and move its ownership.
/// # Arguments
/// * `tx` - Fully validated same-transaction native owner.
/// * `commit` - Existing authenticated RID/hash/date ownership.
/// * `private` - Visibility established by its position in authenticated history.
/// * `limits` - Caller metadata width ceiling, at least the complete native manifest width.
/// * `work` - Borrowed operation ledger; `bounded_rows` reserves and charges provider result ownership.
/// # Returns
/// One public row with all four variable-size fields moved rather than copied.
/// # Errors
/// Refuses missing/duplicate/non-text metadata, SQL, width or cumulative allocation bounds.
pub(super) async fn project_commit(
    tx: &mut WriteTransaction<'_>,
    commit: RecordedCommit,
    private: bool,
    limits: AdmissionLimits,
    work: &mut Budget,
) -> Result<RecordedCheckin, StorageError> {
    // Charge the fixed argument vector before its allocation; bounded_rows also
    // retains its existing binding/clone/result charges on this same ledger.
    work.charge_decoded(std::mem::size_of::<Value>())?;
    let rows = bounded_rows(
        tx,
        "SELECT user,comment FROM event WHERE objid=?1",
        vec![Value::Integer(commit.rid)],
        1,
        limits.parser.input_bytes,
        work,
    )
    .await?;
    let (actor, comment) = take_metadata(rows)?;
    let (branch, tags) = branch_and_tags(tx, commit.rid, limits, work).await?;
    Ok(RecordedCheckin {
        hash: commit.hash,
        date: commit.date,
        actor,
        comment,
        private,
        branch,
        tags,
        compartment: None,
        code: None,
    })
}

/// Give the value of the code card of a check-in, by its hash (CBR-02).
/// # Arguments
/// * `tx` - The read transaction.
/// * `hash` - The full hash.
/// * `work` - The operation ledger.
/// # Returns
/// The code check-in or Git commit that the card names, or `None`.
/// # Errors
/// Refuses SQL failures.
async fn card_of(
    tx: &mut WriteTransaction<'_>,
    hash: &str,
    work: &mut Budget,
) -> Result<Option<String>, StorageError> {
    let rows = bounded_rows(
        tx,
        "SELECT k.code FROM g_code_card k JOIN blob b ON b.rid=k.rid WHERE b.uuid=?1",
        vec![Value::Text(hash.into())],
        1,
        256,
        work,
    )
    .await?;
    Ok(match rows.first().map(Vec::as_slice) {
        Some([Value::Text(code)]) => Some(code.clone()),
        _ => None,
    })
}

/// Find the C where `timeline --compartment K` starts in Gossil alone: the paired C of
/// the head, or of a version. A C of K is its own start, and a C of another compartment
/// gives the paired C of the code check-in that it names.
/// # Arguments
/// * `tx` - The read transaction.
/// * `principal` - The authenticated owner.
/// * `checkout` - The working copy.
/// * `id` - The registry ID of K.
/// * `version` - The value of `-r`, or `None`.
/// * `limits` - The ceilings.
/// * `ledgers` - The operation and parser ledgers.
/// # Returns
/// The RID and the hash of the start, or `None` when the version has no paired C.
/// # Errors
/// The refusals of the version name, and SQL failures.
#[allow(
    clippy::too_many_arguments,
    reason = "a read takes its transaction, its names and its ledgers"
)]
async fn chain_start(
    tx: &mut WriteTransaction<'_>,
    principal: &crate::storage::policy::Principal,
    checkout: &str,
    id: &str,
    version: Option<&str>,
    limits: AdmissionLimits,
    ledgers: (&mut Budget, &mut super::ParseWork),
) -> Result<Option<(i64, String)>, StorageError> {
    let (work, parse) = ledgers;
    let (rid, hash) = match version {
        None => {
            let rows = bounded_rows(
                tx,
                "SELECT b.rid,b.uuid FROM g_checkout c JOIN blob b ON b.uuid=c.head WHERE c.checkout_id=?1",
                vec![Value::Text(checkout.into())],
                1,
                limits.parser.input_bytes,
                work,
            )
            .await?;
            super::compartment_branch::rid_and_hash(rows.first())?
                .ok_or(StorageError::state("timeline head shape"))?
        }
        Some(name) => {
            let line =
                super::update::Line::read(tx, principal, checkout, limits, work, parse).await?;
            let mut read = super::compartment_read::ReadWork {
                principal,
                limits,
                work,
                parse,
            };
            let named = super::compartment_read::read_version(tx, &line, name, &mut read).await?;
            let commit = match &named.point {
                Some(point) => match &point.code {
                    Some(code) => code.clone().map_err(StorageError::state)?,
                    None => named.commit.clone(),
                },
                None => named.commit.clone(),
            };
            (commit.rid, commit.hash)
        }
    };
    match tx.code_card(rid, work).await? {
        Some((owner, _, _)) if owner == id => Ok(Some((rid, hash))),
        Some((_, _, code)) => {
            let code_rid = tx.checkin_rid(&code, work).await?;
            tx.paired_c(id, (code_rid, &code), i64::MAX, work).await
        }
        None => tx.paired_c(id, (rid, &hash), i64::MAX, work).await,
    }
}

/// Read the chain of commits of one compartment from a C back by first parents, while
/// each parent is a C of the compartment, newest first.
/// # Arguments
/// * `tx` - The read transaction.
/// * `principal` - The authenticated owner.
/// * `id` - The registry ID of the compartment.
/// * `start` - The C where the chain starts, or `None` for an empty chain.
/// * `page` - The count of entries to skip, and the most entries to return.
/// * `limits` - The ceilings.
/// * `ledgers` - The operation and parser ledgers.
/// # Returns
/// The entries of the page.
/// # Errors
/// Refuses a chain longer than the check-ins C of the SQLite file, and the refusals of
/// the reads.
async fn c_chain(
    tx: &mut WriteTransaction<'_>,
    principal: &crate::storage::policy::Principal,
    id: &str,
    start: Option<(i64, String)>,
    page: (usize, usize),
    limits: AdmissionLimits,
    ledgers: (&mut Budget, &mut super::ParseWork),
) -> Result<Vec<RecordedCheckin>, StorageError> {
    let (work, parse) = ledgers;
    let (offset, limit) = page;
    let bound = super::recorded_history::bounded_scalar(
        tx,
        "SELECT count(*) FROM g_code_card",
        Vec::new(),
        work,
    )
    .await?;
    let mut rows = Vec::new();
    let mut next = start;
    let mut index = 0usize;
    let mut steps = 0i64;
    while let Some((rid, hash)) = next {
        if rows.len() >= limit {
            break;
        }
        steps += 1;
        super::update::ensure(
            steps <= bound.saturating_add(1),
            "timeline chain of a compartment loops",
        )?;
        if index >= offset {
            let commit = tx
                .recorded_version(principal, &hash, limits, work, parse)
                .await?;
            rows.push(project_commit(tx, commit, true, limits, work).await?);
        }
        index += 1;
        let parents = bounded_rows(
            tx,
            "SELECT p.pid,b.uuid FROM plink p JOIN blob b ON b.rid=p.pid WHERE p.cid=?1 AND p.isprim=1",
            vec![Value::Integer(rid)],
            1,
            limits.parser.input_bytes,
            work,
        )
        .await?;
        // Each C has a parent, a C of its compartment or the root.
        let (parent, parent_hash) = super::compartment_branch::rid_and_hash(parents.first())?
            .ok_or(StorageError::state(
                "timeline chain of a compartment has no parent",
            ))?;
        let owned = tx.code_card(parent, work).await?;
        next = owned
            .filter(|(owner, _, _)| owner == id)
            .map(|_| (parent, parent_hash));
    }
    Ok(rows)
}

/// Read the branch of one check-in, which is the value of its active `branch` tag.
const BRANCH_SQL: &str = "SELECT CAST(x.value AS BLOB) FROM tagxref x JOIN tag t ON t.tagid=x.tagid AND t.tagname='branch' WHERE x.rid=?1 AND x.tagtype>0";

/// Read the branch and tag names of one check-in, which are its active `sym-` tags,
/// in byte order.
const TAGS_SQL: &str = "SELECT CAST(substr(t.tagname,5) AS BLOB) FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE x.rid=?1 AND x.tagtype>0 AND t.tagname GLOB 'sym-*' ORDER BY CAST(t.tagname AS BLOB)";

/// Read the branch and the `sym-` tags of one check-in, as Fossil's timeline reads
/// them from `tagxref`.
/// # Arguments
/// * `tx` - The transaction of the read.
/// * `rid` - The RID of the check-in.
/// * `limits` - The ceilings of one row and of the count of tags.
/// * `work` - The operation ledger.
/// # Returns
/// The value of the `branch` tag, or `None`, and each tag name without `sym-`, sorted.
/// # Errors
/// Refuses more tags than the ceiling of entries, a value that is not text, two
/// branch rows, SQL failures and exhausted work.
pub(super) async fn branch_and_tags(
    tx: &mut WriteTransaction<'_>,
    rid: i64,
    limits: AdmissionLimits,
    work: &mut Budget,
) -> Result<(Option<String>, Vec<String>), StorageError> {
    const SHAPE: &str = "recorded tag shape";
    let width = limits.parser.input_bytes;
    let branch = bounded_rows(tx, BRANCH_SQL, vec![Value::Integer(rid)], 1, width, work).await?;
    let branch = branch.first().map(|row| tag_text(row, SHAPE)).transpose()?;
    let rows = bounded_rows(
        tx,
        TAGS_SQL,
        vec![Value::Integer(rid)],
        limits.parser.entries.max(1),
        width,
        work,
    )
    .await?;
    let tags = rows.iter().map(|row| tag_text(row, SHAPE));
    tags.collect::<Result<_, _>>().map(|tags| (branch, tags))
}

/// Read the one text column of a row of a tag query.
/// # Arguments
/// * `row` - The row.
/// * `shape` - The refusal of a malformed row.
/// # Returns
/// The text.
/// # Errors
/// Refuses a row of another width, or a value that is not UTF-8 text.
fn tag_text(row: &[Value], shape: &str) -> Result<String, StorageError> {
    let [value] = super::update::columns(row, shape)?;
    super::update::text_value(value, shape)
}

/// Consume exactly one original event row, preserving owned string allocations.
/// # Arguments
/// * `rows` - Bounded original event metadata for one authenticated RID.
/// # Returns
/// Exact user and comment bytes moved from provider-owned strings.
/// # Errors
/// Refuses missing/duplicate rows and any shape or storage class other than two Text cells.
fn take_metadata(rows: Vec<Vec<Value>>) -> Result<(Vec<u8>, Vec<u8>), StorageError> {
    let mut rows = rows.into_iter();
    let row = rows
        .next()
        .ok_or_else(|| StorageError::state("recorded event metadata unavailable"))?;
    if rows.next().is_some() || row.len() != 2 {
        return Err(StorageError::state("recorded event metadata shape"));
    }
    let mut cells = row.into_iter();
    match (cells.next(), cells.next()) {
        (Some(Value::Text(actor)), Some(Value::Text(comment))) => {
            Ok((actor.into_bytes(), comment.into_bytes()))
        }
        _ => Err(StorageError::state(
            "recorded event metadata must be original text",
        )),
    }
}

/// Withhold every public row until the recorded operation and checked commit succeed.
/// # Arguments
/// * `tx` - Reserved transaction whose existing latch owns first-error precedence.
/// * `result` - Complete projection or original operation failure.
/// # Returns
/// Complete projection after checked commit and idle restoration.
/// # Errors
/// Preserves the first operation cause and separate cleanup error, or commit failure.
async fn complete_read(
    mut tx: WriteTransaction<'_>,
    result: Result<Vec<RecordedCheckin>, StorageError>,
) -> Result<Vec<RecordedCheckin>, StorageError> {
    let result = tx.record(result);
    tx.commit().await?;
    result
}

#[cfg(test)]
/// Exercise ownership, independent accounting and checked transaction completion.
mod tests {
    /// A tag row holds one text value, and any other row is refused.
    #[test]
    fn a_tag_row_holds_one_text_value() {
        use super::{Value, tag_text};
        assert_eq!(tag_text(&[Value::Text("v1".into())], "s").unwrap(), "v1");
        for row in [vec![], vec![Value::Null], vec![Value::Text("a".into()); 2]] {
            assert!(tag_text(&row, "s").is_err());
        }
    }

    use super::super::ParseWork;
    use super::*;
    use crate::artifact::{ParseLimits, ParseUsage};
    use crate::storage::{
        CommitOptions, InitializeOptions, Limits, LocalStore, PrivateRecordingOutcome,
        PrivateRecordingRequest, TrackingLimits,
    };

    /// Supply generous finite native and aggregate parser bounds for independent fixtures.
    /// # Returns
    /// Explicit limits without unbounded fallback.
    fn bounds() -> AdmissionLimits {
        AdmissionLimits {
            content: Limits {
                max_stored_bytes: 1 << 20,
                max_output_bytes: 1 << 20,
                max_total_stored_bytes: 64 << 20,
                max_total_decoded_bytes: 256 << 20,
            },
            parser: ParseLimits {
                input_bytes: 4 << 20,
                cards: 65536,
                owned_bytes: 16 << 20,
                entries: 8192,
            },
        }
    }

    /// Build accepted S-only or repeated-private history with known non-ASCII metadata.
    /// # Arguments
    /// * `commits` - Zero through two strictly later private recordings.
    /// # Returns
    /// Disposable directory owner and admitted repository retained for the test.
    /// # Panics
    /// Panics on accepted producer or filesystem failure.
    async fn fixture(commits: usize) -> (tempfile::TempDir, LocalOwnerRepository) {
        fixture_on(commits, None).await
    }

    /// Build the fixture of [`fixture`], with its first commit on a new private branch
    /// when `branch` names one, so that each of its check-ins is private.
    /// # Arguments
    /// * `commits` - The number of commits, at most 2.
    /// * `branch` - The name of the private branch of the first commit, if any.
    /// # Returns
    /// The temporary folder and the owner.
    /// # Panics
    /// Panics when a step of the fixture fails.
    async fn fixture_on(
        commits: usize,
        branch: Option<&str>,
    ) -> (tempfile::TempDir, LocalOwnerRepository) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let limits = bounds();
        let mut owner = LocalOwnerRepository::initialize(
            temp.path().join("repo"),
            InitializeOptions {
                repository_id: "0123456789abcdef0123456789abcdef01234567",
                owner_id: "owner",
                date: "2026-11-20T00:00:00",
                user: "Róot 雪".as_bytes(),
                password: "secret",
                sha1: false,
                content_limits: limits.content,
                parse_limits: limits.parser,
            },
        )
        .await
        .unwrap();
        let mut view = owner
            .register_checkout("work", &root, limits)
            .await
            .unwrap();
        let tracking = TrackingLimits {
            paths: 16,
            path_bytes: 4096,
            components: 16,
            retained_bytes: 1 << 20,
            io_buffer_bytes: 1024,
        };
        if commits > 0 {
            std::fs::write(root.join("a"), b"first").unwrap();
            view = owner
                .add_files("work", &["a"], &view, limits, tracking)
                .await
                .unwrap();
        }
        for (index, date) in [
            b"2026-11-20T00:00:01".as_slice(),
            b"2026-11-20T00:00:02".as_slice(),
        ]
        .into_iter()
        .take(commits)
        .enumerate()
        {
            std::fs::write(root.join("a"), format!("recorded {index}")).unwrap();
            let options = CommitOptions {
                branch: branch.filter(|_| index == 0),
                ..CommitOptions::default()
            };
            view = require_recorded(
                owner
                    .commit_with_options(
                        "work",
                        PrivateRecordingRequest {
                            clock: None,
                            hash_every_file: false,
                            expected: &view,
                            paths: &["a"],
                            actor: "User 雪".as_bytes(),
                            comment: "quote \" \\ newline\n".as_bytes(),
                            date,
                        },
                        options,
                        limits,
                        tracking,
                    )
                    .await
                    .unwrap(),
            );
        }
        (temp, owner)
    }

    /// Require the fixture producer to create a real changed recording.
    /// # Arguments
    /// * `outcome` - Actual accepted producer outcome.
    /// # Returns
    /// Refreshed view only for a changed native recording.
    /// # Panics
    /// Panics on NoChange, which cannot establish the expected fixture ancestry.
    fn require_recorded(outcome: PrivateRecordingOutcome) -> crate::storage::CheckoutView {
        match outcome {
            PrivateRecordingOutcome::Recorded { view, .. } => view,
            PrivateRecordingOutcome::NoChange { .. }
            | PrivateRecordingOutcome::Compartments { .. } => panic!("changed recording required"),
        }
    }

    /// Decode one exact nullable native byte-cast result for the accounting oracle.
    /// # Arguments
    /// * `row` - Provider-owned singleton CAST(... AS BLOB) row.
    /// # Returns
    /// Byte length, or zero for SQL NULL.
    /// # Panics
    /// Panics on any unexpected cardinality or non-BLOB/non-NULL storage class.
    fn native_byte_length(row: &[Value]) -> usize {
        match row {
            [Value::Blob(bytes)] => bytes.len(),
            [Value::Null] => 0,
            _ => panic!("native byte cast required"),
        }
    }

    /// Decode the exact native content name and integer RID used by the parser oracle.
    /// # Arguments
    /// * `row` - Native identity query result with two exact storage classes.
    /// # Returns
    /// Borrowed full name and integer RID without coercion.
    /// # Panics
    /// Panics on missing/extra columns or any unexpected storage class.
    fn native_identity(row: &[Value]) -> (&str, i64) {
        match row {
            [Value::Text(hash), Value::Integer(rid)] => (hash, *rid),
            _ => panic!("fixture identity shape"),
        }
    }

    #[tokio::test]
    #[should_panic(expected = "changed recording required")]
    /// Reject a real accepted NoChange producer outcome as a changed-history fixture.
    /// # Panics
    /// The expected panic proves the fixture oracle refuses an unchanged recording.
    async fn fixture_oracle_refuses_real_nochange() {
        let (temp, mut owner) = fixture(1).await;
        let view = owner.checkout_view("work", bounds()).await.unwrap();
        assert_eq!(
            std::fs::read(temp.path().join("root/a")).unwrap(),
            b"recorded 0"
        );
        let outcome = owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &view,
                    paths: &["a"],
                    actor: b"Owner",
                    comment: b"unchanged",
                    date: b"2026-11-20T00:00:02",
                },
                bounds(),
                TrackingLimits {
                    paths: 16,
                    path_bytes: 4096,
                    components: 16,
                    retained_bytes: 1 << 20,
                    io_buffer_bytes: 1024,
                },
            )
            .await
            .unwrap();
        require_recorded(outcome);
    }

    #[test]
    /// Refuse malformed byte-cast and identity rows instead of undercounting oracle work.
    /// # Panics
    /// Panics if a wrong storage class/cardinality is accepted or the intended cause changes.
    fn fixture_oracles_refuse_unexpected_storage_classes_and_row_shapes() {
        for row in [
            vec![],
            vec![Value::Integer(3)],
            vec![Value::Text("bytes".into())],
            vec![Value::Null, Value::Null],
        ] {
            let cause = std::panic::catch_unwind(|| native_byte_length(&row)).unwrap_err();
            assert_eq!(
                cause.downcast_ref::<&str>().copied(),
                Some("native byte cast required")
            );
        }
        for row in [
            vec![],
            vec![Value::Text("hash".into())],
            vec![Value::Blob(vec![1]), Value::Integer(1)],
            vec![Value::Text("hash".into()), Value::Text("1".into())],
            vec![Value::Text("hash".into()), Value::Integer(1), Value::Null],
        ] {
            let cause = std::panic::catch_unwind(|| native_identity(&row)).unwrap_err();
            assert_eq!(
                cause.downcast_ref::<&str>().copied(),
                Some("fixture identity shape")
            );
        }
    }

    #[test]
    /// Charge exact result slots cumulatively and reject a one-under or overflowing reserve.
    /// # Panics
    /// Panics if ownership capacity can be reserved without its full prior debit.
    fn result_capacity_exact_one_under_overflow_and_zero() {
        let slot = std::mem::size_of::<RecordedCheckin>();
        for count in [1, 3] {
            let mut limits = bounds().content;
            limits.max_total_decoded_bytes = (17 + count * slot) as u64;
            let mut exact = Budget::new(limits).unwrap();
            exact.charge_decoded(17).unwrap();
            let rows = reserve_result(count, &mut exact).unwrap();
            assert!(rows.capacity() >= count);
            assert!(rows.is_empty());
            assert!(exact.charge_decoded(1).is_err());
            limits.max_total_decoded_bytes -= 1;
            let mut short = Budget::new(limits).unwrap();
            short.charge_decoded(17).unwrap();
            assert!(reserve_result(count, &mut short).is_err());
        }
        let mut work = Budget::new(bounds().content).unwrap();
        assert_eq!(reserve_result(0, &mut work).unwrap().capacity(), 0);
        assert!(reserve_result(usize::MAX, &mut work).is_err());
        assert!(reserve_result(isize::MAX as usize / slot + 1, &mut work).is_err());
    }

    #[test]
    /// Move exact metadata allocations while refusing missing/duplicate/wrong-class cells.
    /// # Panics
    /// Panics on cloning, byte changes or permissive shape/type conversion.
    fn metadata_ownership_and_shape_are_exact() {
        let actor = String::from("User 雪\n");
        let comment = String::from("quote \" \\ \t");
        let actor_pointer = actor.as_ptr();
        let comment_pointer = comment.as_ptr();
        let (actor, comment) =
            take_metadata(vec![vec![Value::Text(actor), Value::Text(comment)]]).unwrap();
        assert_eq!(actor.as_ptr(), actor_pointer);
        assert_eq!(comment.as_ptr(), comment_pointer);
        assert_eq!(actor, "User 雪\n".as_bytes());
        assert_eq!(comment, b"quote \" \\ \t");
        for rows in [
            vec![],
            vec![vec![]],
            vec![vec![Value::Null, Value::Text("c".into())]],
            vec![vec![Value::Text("u".into()), Value::Blob(vec![99])]],
            vec![vec![
                Value::Text("u".into()),
                Value::Text("c".into()),
                Value::Null,
            ]],
            vec![vec![Value::Text("u".into()), Value::Text("c".into())]; 2],
        ] {
            assert!(take_metadata(rows).is_err());
        }
    }

    #[tokio::test]
    /// Independently derive repeated metadata ownership and result capacity exact/one-under bounds.
    /// # Panics
    /// Panics if per-RID queries reset work, undercharge ownership or reject the exact contract cost.
    async fn metadata_and_result_costs_are_cumulative_and_independent() {
        for commits in [0, 2] {
            let (_temp, mut owner) = fixture(commits).await;
            let limits = bounds();
            let mut tx = owner.store.begin_write().await.unwrap();
            // Accepted bounded_rows protocol: numeric bind slots cost 32 twice; sizing
            // SQL +64, +512 per selected row +128, and the retained user and comment
            // bytes. The reader also precharges one Value argument slot and its public
            // result slots. No charge depends on the size of the repository.
            let per_row = std::mem::size_of::<Value>()
                + 2 * 32
                + "SELECT count(*) FROM (SELECT user,comment FROM event WHERE objid=?1)".len()
                + 64
                + 512
                + 128;
            let mut retained = 0;
            for column in ["user", "comment"] {
                for row in tx
                    .query(&format!(
                        "SELECT CAST({column} AS BLOB) FROM event WHERE type='ci'"
                    ))
                    .await
                    .unwrap()
                {
                    retained += native_byte_length(&row);
                }
            }
            // Each check-in also reads its branch and its tags, each through bounded_rows.
            let tag_call =
                |sql: &str| 2 * 32 + format!("SELECT count(*) FROM ({sql})").len() + 64 + 128;
            let per_row = per_row + tag_call(BRANCH_SQL) + tag_call(TAGS_SQL);
            for sql in [
                "SELECT CAST(x.value AS BLOB) FROM tagxref x JOIN tag t ON t.tagid=x.tagid AND t.tagname='branch' JOIN event e ON e.objid=x.rid AND e.type='ci' WHERE x.tagtype>0",
                "SELECT CAST(substr(t.tagname,5) AS BLOB) FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN event e ON e.objid=x.rid AND e.type='ci' WHERE x.tagtype>0 AND t.tagname GLOB 'sym-*'",
            ] {
                for row in tx.query(sql).await.unwrap() {
                    retained += native_byte_length(&row) + 512;
                }
            }
            let count = commits + 1;
            let exact = count * (per_row + std::mem::size_of::<RecordedCheckin>()) + retained;
            for allowance in [exact, exact - 1] {
                let mut full_work = Budget::new(limits.content).unwrap();
                let mut parse = ParseWork::new(limits.parser).unwrap();
                let proven = tx
                    .validate_recording_repository_history(
                        &owner.principal,
                        limits,
                        &mut full_work,
                        &mut parse,
                    )
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(proven.checkins, commits);
                // The proof keeps only the newest check-in, so a second walk reads every one.
                let history = tx
                    .walk_recorded_history(
                        &owner.principal,
                        &proven.shared.hash,
                        limits,
                        &mut full_work,
                        &mut parse,
                        Reach::Manifests(0, usize::MAX),
                        None,
                    )
                    .await
                    .unwrap()
                    .history();
                let hash_pointer = history.shared.hash.as_ptr();
                let date_pointer = history.shared.date.as_ptr();
                let mut content = limits.content;
                content.max_total_decoded_bytes = allowance as u64;
                let mut work = Budget::new(content).unwrap();
                let mut page = Vec::new();
                let entries = history
                    .commits
                    .into_iter()
                    .rev()
                    .map(|commit| (commit, true));
                for (commit, private) in entries.chain([(history.shared, false)]) {
                    let rows = tx
                        .query_bound(
                            "SELECT CAST(user AS BLOB),CAST(comment AS BLOB) FROM event WHERE objid=?1",
                            vec![Value::Integer(commit.rid)],
                        )
                        .await
                        .unwrap();
                    let [Value::Blob(user), Value::Blob(comment)] = rows[0].as_slice() else {
                        panic!("event cards");
                    };
                    let cards = (Some(user.clone()), Some(comment.clone()));
                    page.push((commit, private, cards));
                }
                let result = project_history(&mut tx, page, limits, &mut work).await;
                if allowance == exact {
                    let result = result.unwrap();
                    assert_eq!(result.len(), count);
                    assert_eq!(result.last().unwrap().hash.as_ptr(), hash_pointer);
                    assert_eq!(result.last().unwrap().date.as_ptr(), date_pointer);
                    assert!(work.charge_decoded(1).is_err());
                } else {
                    assert!(result.is_err());
                }
            }
            tx.commit().await.unwrap();
        }
    }

    /// Sum parser-reported native usage independently of the new admission-return helper.
    /// # Arguments
    /// * `tx` - Fixture transaction owning native date validation.
    /// * `principal` - Fixture local principal for independent content reads.
    /// # Returns
    /// Exact expected root-twice plus private-once structural parser usage.
    /// # Panics
    /// Panics on native reads, parser or fixture identity failures.
    async fn expected_parse_usage(
        tx: &mut WriteTransaction<'_>,
        principal: &super::super::Principal,
    ) -> ParseUsage {
        let limits = bounds();
        let mut work = Budget::new(limits.content).unwrap();
        let mut total = ParseUsage {
            input_bytes: 0,
            cards: 0,
            owned_bytes: 0,
            entries: 0,
        };
        let names = tx.query("SELECT uuid,event.objid FROM blob JOIN event ON event.objid=blob.rid WHERE event.type='ci' ORDER BY event.objid").await.unwrap();
        for row in names {
            let (hash, rid) = native_identity(&row);
            let bytes = tx
                .read_recording_content_budget(principal, hash, &mut work)
                .await
                .unwrap();
            let (_, usage) = crate::artifact::parse_artifact_with_usage(
                &bytes,
                limits.parser,
                &super::super::OwnerDates(tx),
            )
            .await
            .unwrap();
            let repeats = if rid == 1 { 2 } else { 1 };
            total.input_bytes += usage.input_bytes * repeats;
            total.cards += usage.cards * repeats;
            total.owned_bytes += usage.owned_bytes * repeats;
            total.entries += usage.entries * repeats;
        }
        total
    }

    #[tokio::test]
    /// Preserve wrapper parser costs and debit root twice/private once on the same ledger.
    /// # Panics
    /// Panics if a helper resets parser work, changes legacy charges or accepts one-under totals.
    async fn complete_admission_parser_totals_and_wrapper_are_unchanged() {
        for commits in [0, 2] {
            let (_temp, mut owner) = fixture(commits).await;
            let mut tx = owner.store.begin_write().await.unwrap();
            let expected = expected_parse_usage(&mut tx, &owner.principal).await;
            let exact = ParseLimits {
                input_bytes: expected.input_bytes,
                cards: expected.cards,
                owned_bytes: expected.owned_bytes,
                entries: expected.entries,
            };
            for history_return in [false, true] {
                let mut work = Budget::new(bounds().content).unwrap();
                let mut parse = ParseWork::new(exact).unwrap();
                if history_return {
                    assert!(
                        tx.validate_recording_repository_history(
                            &owner.principal,
                            bounds(),
                            &mut work,
                            &mut parse
                        )
                        .await
                        .unwrap()
                        .is_some()
                    );
                } else {
                    tx.validate_recording_repository_history(
                        &owner.principal,
                        bounds(),
                        &mut work,
                        &mut parse,
                    )
                    .await
                    .unwrap();
                }
                assert_eq!(parse.remaining.input_bytes, 0);
                assert_eq!(parse.remaining.cards, 0);
                assert_eq!(parse.remaining.owned_bytes, 0);
                assert_eq!(parse.remaining.entries, 0);
            }
            tx.commit().await.unwrap();
            for axis in 0..4 {
                let mut parser = exact;
                match axis {
                    0 => parser.input_bytes -= 1,
                    1 => parser.cards -= 1,
                    2 => parser.owned_bytes -= 1,
                    _ => parser.entries -= 1,
                }
                let mut tx = owner.store.begin_write().await.unwrap();
                let mut work = Budget::new(bounds().content).unwrap();
                let mut parse = ParseWork::new(parser).unwrap();
                let result = tx
                    .validate_recording_repository_history(
                        &owner.principal,
                        bounds(),
                        &mut work,
                        &mut parse,
                    )
                    .await;
                assert!(result.is_err(), "axis {axis}");
                assert!(tx.commit().await.is_err());
            }
        }
    }

    #[tokio::test]
    /// A page walk reads only its count, and the generation bounds every walk of the
    /// private check-ins. The check-ins are on a private branch, so the walk of the
    /// parent of the shared tip reads none of them.
    ///
    /// A walk refuses as soon as it passes the generation. A chain shorter than the
    /// generation is valid, because an update adds 1 to the generation and no
    /// check-in. A page that stops before the root checks only the manifests that it
    /// reads.
    /// # Panics
    /// Panics if a walk reads past its page or admits a chain longer than the generation.
    async fn page_walks_read_their_count_and_the_generation_bounds_each_walk() {
        let (_temp, mut owner) = fixture_on(2, Some("feature")).await;
        let limits = bounds();
        let mut tx = owner.store.begin_write().await.unwrap();
        let rows = tx
            .query("SELECT uuid,0 FROM blob WHERE rid=1")
            .await
            .unwrap();
        let shared = native_identity(&rows[0]).0.to_string();
        let mismatch = "recording generation/history mismatch";
        for (generation, reach, expected) in [
            (2, Reach::Manifests(0, 1), Some((1, false))),
            (2, Reach::Manifests(0, 2), Some((2, true))),
            (2, Reach::Manifests(0, usize::MAX), Some((2, true))),
            (2, Reach::Parent, Some((0, false))),
            (2, Reach::Proof, Some((2, true))),
            (1, Reach::Manifests(0, 1), Some((1, false))),
            (1, Reach::Manifests(0, 2), None),
            (1, Reach::Parent, Some((0, false))),
            (1, Reach::Proof, None),
            (3, Reach::Manifests(0, 1), Some((1, false))),
            (3, Reach::Manifests(0, 2), Some((2, true))),
            // An update adds 1 to the generation and no check-in, so a generation
            // above the length of the chain is valid.
            (3, Reach::Manifests(0, 3), Some((2, true))),
            (3, Reach::Parent, Some((0, false))),
            (3, Reach::Proof, Some((2, true))),
        ] {
            tx.execute_bound(
                "UPDATE g_checkout SET generation=?1,pending_version=max(pending_version,?1)",
                vec![Value::Integer(generation)],
            )
            .await
            .unwrap();
            let mut work = Budget::new(limits.content).unwrap();
            let mut parse = ParseWork::per_artifact(limits.parser).unwrap();
            let walk = tx
                .walk_recorded_history(
                    &owner.principal,
                    &shared,
                    limits,
                    &mut work,
                    &mut parse,
                    reach,
                    None,
                )
                .await;
            match expected {
                Some((count, complete)) => {
                    let walk = walk.unwrap();
                    assert_eq!(
                        (walk.read, walk.complete),
                        (count, complete),
                        "{generation} {reach:?}"
                    );
                }
                None => assert_eq!(
                    walk.err().unwrap().operation,
                    mismatch,
                    "{generation} {reach:?}"
                ),
            }
        }
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    /// A page keeps no fact of a check-in that it skips, and the facts and cards of
    /// each check-in that it keeps.
    /// # Panics
    /// Panics if a page keeps a skipped check-in, loses a kept one, or miscounts.
    async fn a_page_keeps_only_the_check_ins_after_its_offset() {
        let (_temp, mut owner) = fixture(2).await;
        let limits = bounds();
        let mut tx = owner.store.begin_write().await.unwrap();
        let rows = tx
            .query("SELECT uuid,0 FROM blob WHERE rid=1")
            .await
            .unwrap();
        let shared = native_identity(&rows[0]).0.to_string();
        let mut walk = async |skip: usize, count: usize| {
            let mut work = Budget::new(limits.content).unwrap();
            let mut parse = ParseWork::per_artifact(limits.parser).unwrap();
            let walk = tx
                .walk_recorded_history(
                    &owner.principal,
                    &shared,
                    limits,
                    &mut work,
                    &mut parse,
                    Reach::Manifests(skip, count),
                    None,
                )
                .await
                .unwrap();
            for walked in &walk.commits {
                assert!(walked.commit.files.is_empty());
                // The cards are the decoded U and C cards that the fixture wrote.
                assert_eq!(walked.user.as_deref(), Some("User 雪".as_bytes()));
                assert_eq!(
                    walked.comment.as_deref(),
                    Some("quote \" \\ newline\n".as_bytes())
                );
            }
            let hashes: Vec<_> = walk
                .commits
                .iter()
                .map(|walked| walked.commit.hash.clone())
                .collect();
            (hashes, walk.skipped, walk.complete)
        };
        let (both, skipped, complete) = walk(0, 2).await;
        assert_eq!((both.len(), skipped, complete), (2, 0, true));
        // Oldest first: the page that skips the newest keeps only the oldest.
        assert_eq!(walk(1, 2).await, (vec![both[0].clone()], 1, true));
        assert_eq!(walk(1, 1).await, (vec![], 1, false));
        assert_eq!(walk(2, 2).await, (vec![], 2, true));
        // A walk cannot skip more check-ins than it reads.
        assert_eq!(walk(9, 9).await, (vec![], 2, true));
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    /// Withhold results on commit failure and preserve original causes through cleanup failure.
    /// # Panics
    /// Panics if output escapes failed completion or cleanup replaces the first failure.
    async fn checked_completion_and_failure_latch_preserve_first_cause() {
        use std::error::Error;
        let temp = tempfile::tempdir().unwrap();
        let mut store = LocalStore::open(temp.path().join("db")).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.fail_control = Some("COMMIT");
        assert!(complete_read(tx, Ok(Vec::new())).await.is_err());
        assert!(!store.is_poisoned());
        let mut tx = store.begin_write().await.unwrap();
        tx.fail_control = Some("ROLLBACK");
        let error = StorageError::caused(
            "metadata provider failed",
            std::io::Error::other("original fixture cause"),
        );
        let error = complete_read(tx, Err(error)).await.unwrap_err();
        assert_eq!(error.operation, "metadata provider failed");
        assert_eq!(
            error.source().unwrap().to_string(),
            "original fixture cause"
        );
        assert!(error.cleanup.is_some());
        assert!(store.is_poisoned());
    }

    #[tokio::test]
    /// Keep unregistered None valid for legacy admission while the public reader refuses it.
    /// # Panics
    /// Panics if the helper invents history or a missing checkout becomes an empty result.
    async fn unregistered_repository_is_valid_but_has_no_selected_timeline() {
        let temp = tempfile::tempdir().unwrap();
        let limits = bounds();
        let mut owner = LocalOwnerRepository::initialize(
            temp.path().join("repo"),
            InitializeOptions {
                repository_id: "0123456789abcdef0123456789abcdef01234567",
                owner_id: "owner",
                date: "2026-11-20T00:00:00",
                user: b"Owner",
                password: "secret",
                sha1: false,
                content_limits: limits.content,
                parse_limits: limits.parser,
            },
        )
        .await
        .unwrap();
        let mut tx = owner.store.begin_write().await.unwrap();
        let mut work = Budget::new(limits.content).unwrap();
        let mut parse = ParseWork::new(limits.parser).unwrap();
        assert!(
            tx.validate_recording_repository_history(
                &owner.principal,
                limits,
                &mut work,
                &mut parse
            )
            .await
            .unwrap()
            .is_none()
        );
        tx.commit().await.unwrap();
        assert!(owner.recorded_timeline("work", limits).await.is_err());
        assert!(!owner.store.is_poisoned());
    }

    #[tokio::test]
    /// Preserve a metadata SQL cause through a later projection failure and checked rollback.
    /// # Panics
    /// Panics if provider preparation errors lose their source or partial output escapes.
    async fn metadata_provider_failure_latches_before_projection_completion() {
        use std::error::Error;
        let temp = tempfile::tempdir().unwrap();
        let mut store = LocalStore::open(temp.path().join("db")).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        let mut work = Budget::new(bounds().content).unwrap();
        let commit = RecordedCommit {
            rid: 1,
            hash: "0".repeat(64),
            date: b"2026-11-20T00:00:00".to_vec(),
            julian: 0.0,
            receipt: 1,
            files: vec![],
            parents: vec![],
        };
        let first = project_commit(&mut tx, commit, false, bounds(), &mut work)
            .await
            .unwrap_err();
        assert!(first.source().is_some());
        let later = StorageError::state("later projection failure");
        let error = complete_read(tx, Err(later)).await.unwrap_err();
        assert_eq!(error.operation, first.operation);
        assert_eq!(
            error.source().unwrap().to_string(),
            first.source().unwrap().to_string()
        );
        assert!(!store.is_poisoned());
    }
}
