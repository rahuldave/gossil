//! Run the full proof of a catalog 25 repository, or the proof of one issue, on demand.
//!
//! [`LocalOwnerRepository::verify`] replays each check-in and each issue artifact,
//! and compares each native and typed table with that replay.
//! [`LocalOwnerRepository::verify_issue`] proves one issue from its own rows. Both
//! read in one transaction that they roll back, so they change nothing.
//!
//! ## Recommendations
//! Keep the ceilings of the proof per artifact and per row. The whole repository has
//! no fixed ceiling, so a proof runs on a repository of any size.
use super::recorded_history::{bounded_rows, scalar_i64};
use super::{AdmissionLimits, IssueTicket, LocalOwnerRepository, ParseWork, StorageError};
use crate::storage::content::{Budget, Limits};
use libsql::Value;

/// The total content ceiling of a proof, which no real repository reaches.
///
/// The CLI gives it as the two total ceilings of every command, so that the
/// ceilings of one artifact and one row bound each command.
pub(crate) const UNMETERED: u64 = 1 << 60;

/// Count the rows of the tables that the proof reads or counts.
///
/// The proof uses the sum as its ceiling on the rows of one query, in place of the
/// fixed entry ceiling of a command. The proof reads the rows of a check-in or an
/// issue by key, and most other tables in pages. It still reads a few small tables
/// whole, such as `tag`, `leaf` and `g_vfile`.
const ROWS: &str = "SELECT (SELECT count(*) FROM blob)+(SELECT count(*) FROM event)+(SELECT count(*) FROM tag)+(SELECT count(*) FROM tagxref)+(SELECT count(*) FROM rcvfrom)+(SELECT count(*) FROM ticket)+(SELECT count(*) FROM ticketchng)+(SELECT count(*) FROM filename)+(SELECT count(*) FROM plink)+(SELECT count(*) FROM mlink)+(SELECT count(*) FROM g_vfile)+(SELECT count(*) FROM g_gest_tasks)+(SELECT count(*) FROM g_gest_projects)";

/// The first artifacts that stock Fossil added above the mark of `g_admitted`, with the
/// kind, the user and the date of each one that has an event.
const ARRIVALS: &str = "SELECT CAST(b.uuid AS BLOB),coalesce(e.type,''),CAST(coalesce(e.user,'') AS BLOB),coalesce(strftime('%Y-%m-%d %H:%M:%S',e.mtime),'') FROM blob b LEFT JOIN event e ON e.objid=b.rid WHERE b.rid>(SELECT rid FROM g_admitted) AND NOT EXISTS(SELECT 1 FROM g_receive g WHERE g.rcvid=b.rcvid) ORDER BY e.objid IS NULL,b.rid LIMIT 4";

/// Add to a refusal of the full proof the artifacts that stock Fossil added since the
/// last write of Gossil, and the recovery.
///
/// A refusal of the proof that names no artifact, such as a row of a projection that
/// differs, then still names what arrived. No write of Gossil runs beside an artifact
/// that the proof refuses. A stock command may have changed the file in place before
/// the artifacts arrived, and a backup from before them then holds that change too, so
/// the recovery names a backup that `gos v verify` accepts.
/// # Arguments
/// * `error` - The refusal of the proof.
/// * `arrived` - The rows of [`ARRIVALS`].
/// # Returns
/// The refusal, with the artifacts and the recovery when any arrived.
fn name_arrivals(mut error: StorageError, arrived: &[Vec<Value>]) -> StorageError {
    if arrived.is_empty() {
        return error;
    }
    let recovered = error.operation.contains("Do not push this file")
        || error.operation.contains("Restore the backup");
    let text = |value: Option<&Value>| match value {
        Some(Value::Blob(bytes)) => String::from_utf8_lossy(bytes).into_owned(),
        Some(Value::Text(text)) => text.clone(),
        _ => String::new(),
    };
    let names: Vec<String> = arrived
        .iter()
        .take(3)
        .map(|row| {
            let kind = match text(row.get(1)).as_str() {
                "ci" => "a check-in",
                "g" => "a control artifact",
                "w" => "a wiki page",
                "e" => "a technote",
                "f" => "a forum post",
                "t" => "a ticket change",
                _ => "a file or another artifact",
            };
            let (user, date) = (text(row.get(2)), text(row.get(3)));
            if user.is_empty() {
                format!("{} ({kind})", text(row.first()))
            } else {
                format!("{} ({kind}, by {user}, {date})", text(row.first()))
            }
        })
        .collect();
    let more = if arrived.len() > 3 { ", and more" } else { "" };
    let recovery = if recovered {
        String::new()
    } else {
        " No gos write has run since they arrived. Restore a backup that gos v verify accepts with gos v backup --repository REPO --restore BACKUP, such as the one that you made before they arrived. If verify refuses that backup too, a stock command changed the file in place before they arrived, such as fossil test-content-erase does: take an older backup, then make again each gos change that you made after it. A stock clone that sent them still holds them: remove them there with fossil purge, or make the change again with gos.".to_owned()
    };
    error.operation = format!(
        "{}. Stock Fossil added artifacts since the last write of Gossil: {}{more}.{recovery}",
        error.operation.trim_end_matches('.'),
        names.join(", ")
    );
    error
}

/// Read one text value of a row.
/// # Arguments
/// * `value` - The value, if the row has one.
/// # Returns
/// The text.
/// # Errors
/// Refuses a missing value or one that is not text, as a changed issue row.
fn text(value: Option<&Value>) -> Result<String, StorageError> {
    match value {
        Some(Value::Text(text)) => Ok(text.clone()),
        _ => Err(StorageError::state(
            "stored issue rows differ from the ticket artifact",
        )),
    }
}

/// The counts that a successful proof of the whole repository gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifySummary {
    /// The private check-ins that the proof replayed.
    pub checkins: usize,
    /// The task and project creations that the proof replayed.
    pub issues: usize,
    /// The table comparisons with replay that passed.
    pub tables: usize,
}

/// The issues whose Gest ID starts with a prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IssueMatch {
    /// No task or project ID starts with the prefix.
    None,
    /// Exactly one ID starts with the prefix. It holds the full Gest ID.
    One(String),
    /// More than one ID starts with the prefix. It holds the count.
    Many(u64),
}

/// Give the ceilings of a proof: the caller's ceilings of one artifact, and no total.
///
/// The timeline uses the same ledgers, so that a page has no parser or content
/// ceiling on the whole chain either.
/// # Arguments
/// * `limits` - The caller's ceilings.
/// # Returns
/// The content ledger and the parser ledger of the proof.
/// # Errors
/// Refuses invalid ceilings.
pub(super) fn proof_ledgers(
    limits: AdmissionLimits,
) -> Result<(Limits, Budget, ParseWork), StorageError> {
    let content = Limits {
        max_total_stored_bytes: UNMETERED,
        max_total_decoded_bytes: UNMETERED,
        ..limits.content
    };
    Ok((
        content,
        Budget::new(content)?,
        ParseWork::per_artifact(limits.parser)?,
    ))
}

impl crate::storage::WriteTransaction<'_> {
    /// Run the full proof: replay every check-in and every issue artifact, and compare
    /// every native and typed table with that replay.
    ///
    /// `verify` runs it from a read, and the first write after stock Fossil added
    /// artifacts runs it in the write, through
    /// [`WriteTransaction::admit_arrivals`](crate::storage::WriteTransaction), so both
    /// admit the same artifacts.
    /// # Arguments
    /// * `principal` - Sealed owner binding.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `content` - The content ceilings of the proof, from [`proof_ledgers`].
    /// * `budget` - The ledger of the proof.
    /// * `parse` - The parser ledger of the proof.
    /// # Returns
    /// The history that the proof replayed, when a checkout is registered.
    /// # Errors
    /// Gives the refusal of the first check that fails, and SQL failures.
    pub(super) async fn full_proof(
        &mut self,
        principal: &super::Principal,
        limits: AdmissionLimits,
        content: Limits,
        budget: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<Option<super::recorded_history::RecordedHistory>, StorageError> {
        let rows = scalar_i64(&self.query_bound(ROWS, vec![]).await?)?;
        let rows = usize::try_from(rows).map_err(|_| StorageError::state("verify row count"))?;
        let mut proof = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        proof.parser.entries = proof.parser.entries.max(rows);
        // The artifacts that stock Fossil added since the last write, read before the
        // proof, whose refusal latches the transaction.
        let arrived = bounded_rows(self, ARRIVALS, vec![], 4, 4096, budget).await?;
        let result = self
            .validate_recording_repository_history(principal, proof, budget, parse)
            .await;
        // The replay checked the row of `g_code_card` of each check-in C, in rule P1 of
        // the compartment branches. Each other row names no check-in C, so the table holds
        // exactly the cards of the C.
        let result = match result {
            Ok(history) => self.check_card_rows(budget).await.map(|()| history),
            Err(error) => Err(error),
        };
        let result = result.map_err(|error| name_arrivals(error, &arrived));
        // The transaction latched the first refusal, which each later call gives, so
        // the latch takes the named refusal.
        if let Err(error) = &result {
            self.failure = Some(error.clone());
        }
        result
    }
}

/// Find a row of `g_code_card` whose RID is no private check-in on a branch of a
/// compartment, with no card in its manifest.
const CARD_ROWS: &str = "SELECT coalesce((SELECT uuid FROM blob WHERE rid=k.rid),'') FROM g_code_card k WHERE NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=k.rid) OR NOT EXISTS(SELECT 1 FROM event e WHERE e.objid=k.rid AND e.type='ci') OR NOT EXISTS(SELECT 1 FROM tagxref x WHERE x.rid=k.rid AND x.tagid=8 AND x.tagtype>0 AND x.value GLOB 'gossil-compartment/*') OR NOT EXISTS(SELECT 1 FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE x.rid=k.rid AND x.tagtype=1 AND x.srcid=k.rid AND t.tagname=(CASE k.kind WHEN 'code' THEN 'gossil-code' ELSE 'gossil-git' END) AND x.value=k.code) LIMIT 1";

impl crate::storage::WriteTransaction<'_> {
    /// Refuse a row of `g_code_card` that names no check-in C with that card.
    /// # Arguments
    /// * `budget` - The operation ledger.
    /// # Returns
    /// Success when each row names a C.
    /// # Errors
    /// Names the artifact of the first other row, and SQL failures.
    async fn check_card_rows(&mut self, budget: &mut Budget) -> Result<(), StorageError> {
        let rows = bounded_rows(self, CARD_ROWS, vec![], 1, 256, budget).await?;
        let Some(row) = rows.first() else {
            return Ok(());
        };
        Err(StorageError::state(format!(
            "the row of g_code_card of the artifact {} names no check-in C of a compartment; restore a backup with gos v backup --repository REPO --restore BACKUP",
            super::compartment_branch::text_cell(row)?
        )))
    }
}

impl LocalOwnerRepository {
    /// Run the full proof of the repository and count what it checked.
    ///
    /// The proof first makes the checks of open, and checks the shared root, the
    /// tables that stay empty and the checkout registration. Then it runs the SQLite
    /// integrity check, to check that each index matches its table. It then replays
    /// every check-in and every issue artifact, and compares every native and typed
    /// table with that replay. `limits` bound each artifact and each row. The proof
    /// has no ceiling on the whole repository. It changes nothing.
    /// # Arguments
    /// * `limits` - The ceilings of one artifact and one row. The total content
    ///   ceilings are not used.
    /// # Returns
    /// The counts of check-ins, issues and table comparisons.
    /// # Errors
    /// Gives the fixed refusal of the first check that fails, the refusals of an
    /// artifact or row over its ceiling, and SQL failures. A failed integrity check
    /// gives `repository index integrity failure`.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, LocalOwnerRepository, StorageError, VerifySummary};
    /// async fn check(owner: &mut LocalOwnerRepository, limits: AdmissionLimits)
    ///     -> Result<VerifySummary, StorageError> {
    ///     owner.verify(limits).await
    /// }
    /// ```
    pub async fn verify(&mut self, limits: AdmissionLimits) -> Result<VerifySummary, StorageError> {
        let (content, mut budget, mut parse) = proof_ledgers(limits)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            let history = tx
                .full_proof(&self.principal, limits, content, &mut budget, &mut parse)
                .await?;
            // An artifact entity of the source registry is no issue.
            let tags =
                "SELECT (SELECT count(*) FROM g_gest_tasks)+(SELECT count(*) FROM g_gest_projects)";
            let issues = scalar_i64(&tx.query_bound(tags, vec![]).await?)?;
            Ok(VerifySummary {
                checkins: history.map_or(0, |history| history.checkins),
                issues: usize::try_from(issues)
                    .map_err(|_| StorageError::state("verify issue count"))?,
                tables: budget.compared(),
            })
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }

    /// Find the tasks and projects whose Gest ID starts with a prefix.
    ///
    /// It first checks the identity, the schema and the policy. The search then reads
    /// only the rows of the `combined` scope of the typed tables, by their primary key.
    /// It changes nothing.
    /// # Arguments
    /// * `prefix` - A valid Gest ID prefix, from 1 to 32 letters from `k` to `z`.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// No match, the one full Gest ID, or the count of matches.
    /// # Errors
    /// Refuses an invalid prefix, a failed check and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, IssueMatch, LocalOwnerRepository, StorageError};
    /// async fn find(owner: &mut LocalOwnerRepository, limits: AdmissionLimits)
    ///     -> Result<IssueMatch, StorageError> {
    ///     owner.find_issue("kk", limits).await
    /// }
    /// ```
    pub async fn find_issue(
        &mut self,
        prefix: &str,
        limits: AdmissionLimits,
    ) -> Result<IssueMatch, StorageError> {
        if prefix.is_empty()
            || prefix.len() > 32
            || !prefix.bytes().all(|b| (b'k'..=b'z').contains(&b))
        {
            return Err(StorageError::state("invalid issue ID prefix"));
        }
        let (_, mut budget, _) = proof_ledgers(limits)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            let pattern = Value::Text(format!("{prefix}*"));
            let count = scalar_i64(&tx.query_bound("SELECT (SELECT count(*) FROM g_gest_tasks WHERE scope_key='combined' AND id GLOB ?1)+(SELECT count(*) FROM g_gest_projects WHERE scope_key='combined' AND id GLOB ?1)", vec![pattern.clone()]).await?)?;
            Ok(match count {
                0 => IssueMatch::None,
                1 => {
                    let rows = bounded_rows(&mut tx, "SELECT id FROM g_gest_tasks WHERE scope_key='combined' AND id GLOB ?1 UNION ALL SELECT id FROM g_gest_projects WHERE scope_key='combined' AND id GLOB ?1", vec![pattern], 1, 128, &mut budget).await?;
                    IssueMatch::One(text(rows.first().and_then(|row| row.first()))?)
                }
                many => IssueMatch::Many(u64::try_from(many).unwrap_or(u64::MAX)),
            })
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }

    /// Prove one task or project from its own rows.
    ///
    /// The ticket whose `gest_id` names the ID must be the only one. The proof then
    /// replays its one artifact and compares its `event`, `tagxref`, `ticket`,
    /// `ticketchng` and `combined` typed rows with that replay. It refuses a row of
    /// the `unsent`, `unclustered`, `leaf`, `phantom`, `orphan`, `backlink`,
    /// `attachment`, `mlink` or `plink` table that names the artifact or the ticket.
    ///
    /// It replays no other artifact. For a task it checks only that a `combined`
    /// project row with its project ID exists. When none does, it refuses with `a
    /// stored task names a project that the repository does not hold`, although the
    /// full proof admits such a task. It changes nothing.
    ///
    /// The one lookup of the ticket by its Gest ID scans the `ticket` table. The other
    /// reads use an index or a primary key. The proof checks that each table that the
    /// full proof keeps empty in every repository has no row, with one fixed query per
    /// table.
    ///
    /// The proof does not see a row that no index of the issue reaches, or a typed row
    /// in another scope.
    /// # Arguments
    /// * `id` - The full Gest ID of the task or project.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The ticket ID, native name and record of the issue.
    /// # Errors
    /// Refuses an ID that no ticket or more than one ticket holds, and a row in a table
    /// that the full proof keeps empty in every repository. Also refuses every
    /// difference from the replay, the refusals of the checks of each command,
    /// exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, IssueTicket, LocalOwnerRepository, StorageError};
    /// async fn prove(owner: &mut LocalOwnerRepository, id: &str, limits: AdmissionLimits)
    ///     -> Result<IssueTicket, StorageError> {
    ///     owner.verify_issue(id, limits).await
    /// }
    /// ```
    pub async fn verify_issue(
        &mut self,
        id: &str,
        limits: AdmissionLimits,
    ) -> Result<IssueTicket, StorageError> {
        let (_, mut budget, mut parse) = proof_ledgers(limits)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            let json = serde_json::to_string(id)
                .map_err(|error| StorageError::caused("issue ID", error))?;
            let rows = bounded_rows(
                &mut tx,
                "SELECT tkt_uuid FROM ticket WHERE gest_id=?1",
                vec![Value::Text(json)],
                2,
                128,
                &mut budget,
            )
            .await?;
            let [row] = rows.as_slice() else {
                return Err(StorageError::state(
                    "stored issue rows differ from the ticket artifact",
                ));
            };
            let ticket_id = text(row.first())?;
            tx.prove_issue(&self.principal, &ticket_id, limits, &mut budget, &mut parse)
                .await
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    /// `text` reads a text value, and refuses a missing value or a value of another type.
    fn only_a_text_value_is_read() {
        assert_eq!(text(Some(&Value::Text("k".into()))).unwrap(), "k");
        let differs = "stored issue rows differ from the ticket artifact";
        assert_eq!(text(None).unwrap_err().to_string(), differs);
        assert_eq!(
            text(Some(&Value::Integer(1))).unwrap_err().to_string(),
            differs
        );
    }

    #[test]
    /// `name_arrivals` names a ticket change by its kind, and a row with no user or a
    /// value of another type with an empty name.
    fn a_ticket_change_and_a_missing_value_are_named() {
        let row = |hash: Value, kind: &str, user: Value| {
            vec![
                hash,
                Value::Blob(kind.as_bytes().to_vec()),
                user,
                Value::Null,
            ]
        };
        let arrived = [
            row(Value::Blob(b"abc".to_vec()), "t", Value::Null),
            row(Value::Integer(7), "x", Value::Null),
        ];
        let error = name_arrivals(StorageError::state("refused"), &arrived);
        assert_eq!(
            error.operation,
            "refused. Stock Fossil added artifacts since the last write of Gossil: abc (a ticket change),  (a file or another artifact). No gos write has run since they arrived. Restore a backup that gos v verify accepts with gos v backup --repository REPO --restore BACKUP, such as the one that you made before they arrived. If verify refuses that backup too, a stock command changed the file in place before they arrived, such as fossil test-content-erase does: take an older backup, then make again each gos change that you made after it. A stock clone that sent them still holds them: remove them there with fossil purge, or make the change again with gos."
        );
    }
}
