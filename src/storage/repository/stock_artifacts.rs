//! Admit the wiki pages that `fossil wiki create` and `fossil wiki commit` add to a
//! Gossil repository. They are the public artifacts of stock Fossil that are neither
//! check-ins nor control artifacts.
//!
//! Gossil writes no wiki page, so each page is a public artifact of stock Fossil with
//! no receipt of publication. The proof reads each one, checks that it is public and
//! holds a wiki page, and gives the rows of `event`, `tag`, `tagxref` and `plink` that
//! Fossil's crosslink gives it. The proof refuses each other kind of artifact that stock Fossil
//! can add, such as a technote, a forum post or an attachment, and names it.
//!
//! It also holds [`LocalOwnerRepository::stock_leaves`](super::LocalOwnerRepository::stock_leaves),
//! which names the open leaves of the branch of a checkout that stock Fossil added, for
//! the `NOTE:` and `WARNING:` lines of `status`.
//!
//! ## Recommendations
//! Admit a new kind here only with the rows that Fossil's `manifest_crosslink` gives it.
use super::recorded_history::{
    FOREIGN_RECOVERY, bounded_rows, bounded_scalar, foreign_subject, parse_owned_recording_budgeted,
};
use super::update::{ensure, text_value};
use super::{AdmissionLimits, ParseWork, StorageError};
use crate::storage::{WriteTransaction, content::Budget, policy::Principal};
use libsql::Value;

/// The refusal of a row of a wiki page that differs from Fossil's crosslink.
const DIFFERS: &str = "recording native projection differs";

/// The wiki pages that [`WriteTransaction::admit_wiki`] admitted.
#[derive(Debug, Default)]
pub(super) struct WikiFacts {
    /// The RID of each page version, sorted.
    pub(super) rids: Vec<i64>,
    /// The RID and the receipt of each page version.
    pub(super) foreign: Vec<(i64, i64)>,
    /// The receipt, the RID and the tag `wiki-TITLE` of the first version of each page,
    /// which give the order of the new rows of `tag`.
    pub(super) first_use: Vec<(i64, i64, String)>,
    /// The count of the `plink` rows of the page versions, one for each P card.
    pub(super) plink: usize,
}

/// Refuse an `event` row of a kind that this build does not read, such as a technote
/// or a forum post.
///
/// `refuse_exposed`, the rule that `verify` and each write run, calls it, so a write
/// never goes on beside such an artifact.
/// # Arguments
/// * `tx` - The transaction of the operation.
/// * `work` - The operation ledger.
/// # Returns
/// Success when each event is a check-in, a control artifact, a wiki page or a ticket.
/// # Errors
/// Refuses the first other event by its hash and kind, with the recovery, and SQL
/// failures.
pub(super) async fn refuse_unread_events(
    tx: &mut WriteTransaction<'_>,
    work: &mut Budget,
) -> Result<(), StorageError> {
    let width = 4096;
    let other = bounded_rows(
            tx,
            "SELECT CAST(b.uuid AS BLOB),e.type FROM event e JOIN blob b ON b.rid=e.objid WHERE e.type NOT IN('ci','g','w','t') ORDER BY e.objid LIMIT 1",
            vec![],
            1,
            width,
            work,
        )
        .await?;
    if let Some([hash, kind]) = other.first().map(Vec::as_slice) {
        let hash = text_value(hash, DIFFERS)?;
        let kind = text_value(kind, DIFFERS)?;
        let what = [
            (
                "e",
                "a technote, which fossil wiki create --technote writes",
            ),
            ("f", "a forum post, which the forum of fossil ui writes"),
        ]
        .iter()
        .find(|(name, _)| *name == kind)
        .map_or(
            "an artifact of a kind that this build does not read",
            |(_, what)| what,
        );
        return Err(StorageError::state(format!(
            "the artifact {hash} that stock Fossil added is {what}. {FOREIGN_RECOVERY}"
        )));
    }
    Ok(())
}

/// The refusal of an `attachment` row other than a private attachment that carries a record
/// on a Gest artifact, which is the only attachment that Gossil writes, in `gos v source add`.
///
/// An attachment that stock Fossil adds to a private task or project, through its web
/// pages, is a public artifact whose A card holds the private ticket ID, so a push from
/// the file would send that ID. That refusal names the attachment and starts its
/// recovery with `Do not push this file`, as rule 6 of the public artifacts does. Each
/// other such attachment gets the refusal `unsupported nonempty table: attachment`.
/// # Arguments
/// * `tx` - The transaction.
/// # Returns
/// The refusal to return.
/// # Errors
/// A failed query.
pub(super) async fn attachment_refusal(
    tx: &mut WriteTransaction<'_>,
) -> Result<StorageError, StorageError> {
    let rows = tx
        .query_bound(
            "SELECT CAST(b.uuid AS BLOB),CAST(a.target AS BLOB) FROM attachment a JOIN blob b ON b.rid=a.attachid WHERE a.attachid NOT IN(SELECT rid FROM private) AND EXISTS(SELECT 1 FROM tag t JOIN tagxref y ON y.tagid=t.tagid WHERE t.tagname='tkt-'||a.target AND y.rid IN(SELECT rid FROM private)) ORDER BY a.attachid LIMIT 1",
            vec![],
        )
        .await?;
    Ok(match rows.first().map(Vec::as_slice) {
        Some([hash, ticket]) => {
            let hash = text_value(hash, DIFFERS)?;
            let ticket = text_value(ticket, DIFFERS)?;
            StorageError::state(format!(
                "the public attachment {hash} that stock Fossil added names the ticket {ticket} of a private task or project, so a push from this file would send its ticket ID to a clone; an attachment that the web pages of stock Fossil add to a private task writes such an artifact. Do not push this file. Restore the backup that you made before you ran stock Fossil on it with gos v backup --repository REPO --restore BACKUP, run fossil purge artifacts with its hash in each stock clone that holds it, and change tasks only with gos i"
            ))
        }
        _ => StorageError::state("unsupported nonempty table: attachment"),
    })
}

impl WriteTransaction<'_> {
    /// Admit each wiki page of the repository, and refuse each other kind of artifact
    /// that only stock Fossil writes.
    ///
    /// A page version is public and has no receipt of publication. Its `event` row has
    /// the type `w` and the date and user of its cards. Its comment is the one of Fossil,
    /// which is `+` and the title for a new page, `:` for a later version, and `-` for an
    /// empty one. Its
    /// row of `tagxref` names the tag `wiki-TITLE`, with the length of the text after
    /// its leading white space as its value. A later version has one `plink` row for
    /// each P card, which names that version with no base, as Fossil's
    /// `manifest_add_fwt_plink` writes.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The pages.
    /// # Errors
    /// Refuses a private page, a page with a receipt, a row that differs, an `event`
    /// row of a kind that Gossil does not read, and SQL failures.
    pub(super) async fn admit_wiki(
        &mut self,
        principal: &Principal,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<WikiFacts, StorageError> {
        let width = limits.parser.input_bytes;
        // `refuse_exposed` refused an event of a kind that this build does not read.
        let rows = bounded_rows(
            self,
            "SELECT e.objid,CAST(b.uuid AS BLOB),EXISTS(SELECT 1 FROM private p WHERE p.rid=e.objid),e.mtime,CAST(e.user AS BLOB),CAST(e.comment AS BLOB),b.rcvid,EXISTS(SELECT 1 FROM g_public_receipt r WHERE r.native_hash=b.uuid),e.tagid IS NULL AND e.uid IS NULL AND e.bgcolor IS NULL AND e.euser IS NULL AND e.ecomment IS NULL AND e.brief IS NULL AND e.omtime IS NULL FROM event e JOIN blob b ON b.rid=e.objid WHERE e.type='w' ORDER BY e.objid",
            vec![],
            limits.parser.entries.saturating_add(1),
            width,
            work,
        )
        .await?;
        let mut facts = WikiFacts::default();
        // The title of each version, and each P card with the title and the subject of
        // its page, which must name an earlier version of the same page.
        let mut titles: std::collections::BTreeMap<String, String> =
            std::collections::BTreeMap::new();
        let mut cards: Vec<(String, String, String)> = Vec::new();
        for row in &rows {
            let [
                Value::Integer(rid),
                hash,
                Value::Integer(private),
                mtime,
                user,
                comment,
                Value::Integer(receipt),
                Value::Integer(published),
                Value::Integer(plain),
            ] = row.as_slice()
            else {
                return Err(StorageError::state(DIFFERS));
            };
            let hash = text_value(hash, DIFFERS)?;
            let bytes = self
                .read_recording_content_budget(principal, &hash, work)
                .await?;
            let artifact = parse_owned_recording_budgeted(self, bytes, parse, work).await?;
            ensure(
                artifact.artifact_type() == crate::artifact::ArtifactType::Wiki,
                DIFFERS,
            )?;
            if *private != 0 || *published != 0 {
                return Err(StorageError::state(format!(
                    "{} is a wiki page that is private or has a receipt of publication, which Gossil never writes. {FOREIGN_RECOVERY}",
                    foreign_subject(&artifact, &hash)
                )));
            }
            let title = artifact
                .wiki_title()
                .map(|title| String::from_utf8_lossy(&title.bytes).into_owned())
                .ok_or(StorageError::state(DIFFERS))?;
            let text = artifact.body().unwrap_or_default();
            let start = text
                .iter()
                .position(|b| !b.is_ascii_whitespace())
                .unwrap_or(text.len());
            // Fossil's `strlen` stops at the first NUL of the text.
            let length = text[start..]
                .iter()
                .position(|b| *b == 0)
                .unwrap_or(text.len() - start);
            let prefix = if length == 0 {
                '-'
            } else if artifact.parents().is_empty() {
                '+'
            } else {
                ':'
            };
            let julian = artifact.date().ok_or(StorageError::state(DIFFERS))?;
            let date = super::native_stored_date(julian);
            let actor = artifact
                .user()
                .map(|user| user.bytes.clone())
                .ok_or(StorageError::state(DIFFERS))?;
            // Fossil's sums of the Julian day can differ from Gossil's in the last bits.
            let near =
                |value: &Value| value == &date || super::recorded_history::near_date(value, julian);
            let event = near(mtime)
                && matches!(user, Value::Blob(user) if *user == actor)
                && matches!(comment, Value::Blob(text) if *text == format!("{prefix}{title}").into_bytes())
                && *plain == 1;
            ensure(event, DIFFERS)?;
            let tag = format!("wiki-{title}");
            let xref = bounded_rows(
                self,
                "SELECT x.tagtype,x.srcid,x.origid,CAST(x.value AS TEXT),x.mtime FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE x.rid=?1",
                vec![Value::Integer(*rid)],
                2,
                width,
                work,
            )
            .await?;
            let held = matches!(
                xref.as_slice(),
                [row] if matches!(row.as_slice(),
                    [Value::Integer(1), Value::Integer(src), Value::Integer(orig), Value::Text(value), stamp]
                        if src == rid && orig == rid && *value == length.to_string() && near(stamp))
            );
            let named = bounded_scalar(
                self,
                "SELECT count(*) FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE x.rid=?1 AND t.tagname=?2",
                vec![Value::Integer(*rid), Value::Text(tag.clone())],
                work,
            )
            .await?;
            ensure(held && named == 1, DIFFERS)?;
            let links = bounded_rows(
                self,
                "SELECT CAST(b.uuid AS BLOB),p.isprim,p.mtime,p.baseid FROM plink p JOIN blob b ON b.rid=p.pid WHERE p.cid=?1 ORDER BY p.isprim DESC,p.pid",
                vec![Value::Integer(*rid)],
                artifact.parents().len().saturating_add(1),
                width,
                work,
            )
            .await?;
            let expected = artifact.parents();
            let linked = links.len() == expected.len()
                && links
                    .iter()
                    .zip(expected)
                    .enumerate()
                    .all(|(index, (row, parent))| {
                        matches!(row.as_slice(),
                        [Value::Blob(hash), Value::Integer(primary), stamp, Value::Null]
                            if hash == parent && *primary == i64::from(index == 0) && near(stamp))
                    });
            ensure(linked, DIFFERS)?;
            facts.plink += links.len();
            let subject = foreign_subject(&artifact, &hash);
            cards.extend(expected.iter().map(|parent| {
                (
                    String::from_utf8_lossy(parent).into_owned(),
                    title.clone(),
                    subject.clone(),
                )
            }));
            titles.insert(hash.clone(), title.clone());
            facts.rids.push(*rid);
            facts.foreign.push((*rid, *receipt));
            // A later version of a page uses the tag of its first version.
            if facts.first_use.iter().all(|(_, _, known)| *known != tag) {
                facts.first_use.push((*receipt, *rid, tag));
            }
        }
        // Stock `fossil wiki commit` names the version that it replaces. A P card that
        // names any other artifact, such as a private file, would send its hash.
        for (parent, title, subject) in &cards {
            if titles.get(parent) != Some(title) {
                return Err(StorageError::state(format!(
                    "{subject} is a version of the wiki page {title} whose P card names {parent}, which is not a version of that page; stock fossil wiki commit never writes such a card, and a push would send that hash. Do not push this file. {FOREIGN_RECOVERY}"
                )));
            }
        }
        facts.rids.sort_unstable();
        Ok(facts)
    }
}

/// The query that tells whether the check-in `?1` follows the check-in `?2`. The walk
/// goes back through the parents no older than `?2`, so its cost grows only with the
/// check-ins after it.
const FOLLOWS: &str = "WITH RECURSIVE head(rid,mtime) AS (SELECT e.objid,e.mtime FROM blob b JOIN event e ON e.objid=b.rid WHERE b.uuid=?2), up(rid) AS (SELECT b.rid FROM blob b WHERE b.uuid=?1 UNION SELECT p.pid FROM plink p JOIN up ON p.cid=up.rid JOIN event e ON e.objid=p.pid, head WHERE e.mtime>=head.mtime) SELECT EXISTS(SELECT 1 FROM up,head WHERE up.rid=head.rid)";

/// A leaf of the shared branch of the checkout that stock Fossil added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StockLeaf {
    /// The full hash of the leaf.
    pub hash: String,
    /// The name of its branch, such as `trunk`.
    pub branch: String,
    /// The user of its U card.
    pub user: String,
    /// Its date, as `YYYY-MM-DD HH:MM:SS`.
    pub date: String,
    /// True when the leaf is a fork. It is a fork when the version that the checkout is
    /// at is also a leaf of the branch, when the leaf does not follow that version, or
    /// when an older leaf that follows it is where the branch moved. False when the
    /// branch moved to this leaf.
    pub fork: bool,
}

impl super::LocalOwnerRepository {
    /// Name each open leaf of the shared branch of the checkout that stock Fossil
    /// added, for `status`.
    ///
    /// The shared head of the checkout is on a branch, `trunk` or a shared branch. A
    /// public open leaf of that branch with no receipt of publication is one that a
    /// push, a pull or a `fossil commit` in the file added. When the shared head is a
    /// leaf too, the two leaves are a fork. Otherwise the first leaf that follows the
    /// head is where the branch moved, and each other leaf is a fork. The queries read
    /// the leaves, the head and the check-ins after the head only, so their cost does
    /// not grow with the older history.
    /// # Arguments
    /// * `checkout` - The ID of the checkout.
    /// * `limits` - Native ceilings of one artifact and one row.
    /// # Returns
    /// Each such leaf, in RID order.
    /// # Errors
    /// Refuses a changed owner, a missing checkout and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, LocalOwnerRepository, StorageError};
    /// async fn leaves(owner: &mut LocalOwnerRepository, limits: AdmissionLimits) -> Result<(), StorageError> {
    ///     for leaf in owner.stock_leaves("work", limits).await? {
    ///         println!("{} was added by {}", leaf.hash, leaf.user);
    ///     }
    ///     Ok(())
    /// }
    /// ```
    pub async fn stock_leaves(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
    ) -> Result<Vec<StockLeaf>, StorageError> {
        let (_, mut budget, _) = super::verification::proof_ledgers(limits)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            let view = tx
                .read_checkout_view_budgeted(&self.principal, checkout, &mut budget)
                .await?;
            let rows = bounded_rows(
                &mut tx,
                "WITH head AS (SELECT b.rid,coalesce((SELECT x.value FROM tagxref x WHERE x.rid=b.rid AND x.tagid=8 AND x.tagtype>0),'trunk') AS branch FROM blob b WHERE b.uuid=?1) SELECT CAST(b.uuid AS BLOB),CAST(head.branch AS BLOB),CAST(coalesce(e.user,'') AS BLOB),CAST(coalesce(datetime(e.mtime),'') AS BLOB),EXISTS(SELECT 1 FROM leaf h WHERE h.rid=head.rid) FROM head,leaf l JOIN blob b ON b.rid=l.rid JOIN event e ON e.objid=l.rid JOIN tagxref x ON x.rid=l.rid AND x.tagid=8 AND x.tagtype>0 AND x.value=head.branch WHERE l.rid<>head.rid AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=l.rid) AND NOT EXISTS(SELECT 1 FROM tagxref c WHERE c.rid=l.rid AND c.tagid=9 AND c.tagtype>0) AND NOT EXISTS(SELECT 1 FROM g_public_receipt r WHERE r.native_hash=b.uuid AND r.supporting_root=b.uuid) ORDER BY l.rid",
                vec![Value::Text(view.shared_head.clone())],
                limits.parser.entries.saturating_add(1),
                limits.parser.input_bytes,
                &mut budget,
            )
            .await?;
            let mut leaves = Vec::with_capacity(rows.len());
            // When the head is no longer a leaf, the first leaf in RID order that follows
            // it is where the branch moved, as the tip of the walk is, and each other
            // leaf is a fork.
            let mut moved = false;
            for row in &rows {
                let [hash, branch, user, date, fork] = super::update::columns(row, DIFFERS)?;
                let hash = text_value(hash, DIFFERS)?;
                let fork = matches!(fork, Value::Integer(1))
                    || moved
                    || bounded_scalar(
                        &mut tx,
                        FOLLOWS,
                        vec![Value::Text(hash.clone()), Value::Text(view.shared_head.clone())],
                        &mut budget,
                    )
                    .await?
                        == 0;
                moved |= !fork;
                leaves.push(StockLeaf {
                    hash,
                    branch: text_value(branch, DIFFERS)?,
                    user: text_value(user, DIFFERS)?,
                    date: text_value(date, DIFFERS)?,
                    fork,
                });
            }
            Ok(leaves)
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}
