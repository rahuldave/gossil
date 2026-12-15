//! Publish the private registry entry of a Git repository, and hold the one rule of a
//! published entry (SRC-08, slice 5 of step 9 of the compartment addressing amendment).
//!
//! `gos v source publish REG_ID` calls [`LocalOwnerRepository::publish_source`]. In one
//! write transaction it makes public three artifacts of the entry. They are the creation of
//! its ticket, the payload of its declaration and the carrier of that payload.
//!
//! It does what `publish_cmd` of Fossil 2.29 does for each of them. It removes the `private`
//! row, adds the rows of `unsent` and `unclustered`, and also removes the row of the private
//! ledger. A stock push then sends them. The call writes the config row
//! `gossil-compartment:LABEL` of the entry, which only a shared compartment has (D3). It
//! writes no artifact and no receive record. The rows `ticket`, `ticketchng`, `event`,
//! `tagxref` and `attachment` stay as they are, because Fossil derives the same rows for a
//! public ticket and attachment.
//!
//! Each location and current change stays private. So does each change with its records,
//! each task and project, and each check-in of a compartment.
//!
//! The call runs the full proof of `gos v verify` in its transaction before it commits, so it
//! never publishes from a SQLite file that the proof refuses. A dry run makes the same
//! changes, runs the same proof and rolls them back.
//!
//! The rule of a published entry is in [`WriteTransaction::published_ticket_refusal`](crate::storage::WriteTransaction::published_ticket_refusal) and
//! [`WriteTransaction::attachment_privacy_refusal`](crate::storage::WriteTransaction::attachment_privacy_refusal). `refuse_exposed`, which `verify` and
//! each write run, calls both. The guard of the tables that stay empty calls the second.
//! The fixed checks of one ticket in `prove_ticket` and the full proof admit exactly the
//! state that they leave.
//!
//! ## Recommendations
//! Keep each rule of a published entry here, so the writer and the checks cannot drift
//! apart.
use super::change_store::{COMPARTMENT_KEY, text};
use super::issue_ticket::proof_row_bytes;
use super::recorded_history::{FOREIGN_RECOVERY, PUBLISHED_RECOVERY, bounded_rows};
use super::update::text_value;
use super::{AdmissionLimits, LocalOwnerRepository, StorageError};
use crate::storage::{WriteTransaction, content::Budget};
use libsql::Value;
use std::collections::BTreeSet;

/// Read the registry ID of each Git entry whose ticket is public.
const PUBLISHED_IDS: &str = "SELECT c.compartment_id FROM g_compartment c WHERE c.scope_key='combined' AND c.backend='git' AND c.declaration_payload IS NOT NULL AND EXISTS(SELECT 1 FROM tag t JOIN tagxref x ON x.tagid=t.tagid WHERE t.tagname='tkt-'||c.registry_ticket AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=x.rid)) ORDER BY c.compartment_id";

/// Find the first public artifact of a ticket of Gossil that may not be public.
///
/// Only the creation of a Git entry may be public, and then it is the one artifact of its
/// ticket. An artifact with no ticket event is left to the full proof, which refuses it as
/// no ticket. The row gives the K, the hash of the artifact, the kind of the ticket, whether
/// the ticket is a Git entry, and the count of the artifacts of the ticket.
const PUBLIC_TICKET: &str = "SELECT CAST(substr(t.tagname,5) AS BLOB),CAST(b.uuid AS BLOB),CAST(k.gossil_kind AS BLOB),CASE WHEN k.gossil_paths IS NOT NULL THEN 'native' WHEN k.gossil_declaration IS NOT NULL THEN 'git' ELSE '' END,(SELECT count(*) FROM tagxref y WHERE y.tagid=t.tagid) FROM tag t JOIN tagxref x ON x.tagid=t.tagid JOIN blob b ON b.rid=x.rid JOIN ticket k ON k.tkt_uuid=substr(t.tagname,5) WHERE t.tagname GLOB 'tkt-*' AND k.gossil_kind IN('task','project','artifact') AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=x.rid) AND EXISTS(SELECT 1 FROM event e WHERE e.objid=x.rid AND e.type='t') AND NOT (k.gossil_kind='artifact' AND k.gossil_paths IS NULL AND k.gossil_declaration IS NOT NULL AND (SELECT count(*) FROM tagxref y WHERE y.tagid=t.tagid)=1) ORDER BY x.rid LIMIT 1";

/// Find the hash of the newest artifact of one ticket, which is its change when the ticket
/// has more than one.
const NEWEST_OF_TICKET: &str = "SELECT CAST(b.uuid AS BLOB) FROM tag t JOIN tagxref x ON x.tagid=t.tagid JOIN blob b ON b.rid=x.rid WHERE t.tagname='tkt-'||?1 ORDER BY x.mtime DESC,x.rid DESC LIMIT 1";

/// Find the first attachment whose privacy breaks the rule of a published entry.
///
/// A private attachment must have a private ticket and a private payload. A public
/// attachment must be the carrier of the declaration of a published Git entry, with a public
/// payload. The row gives the hash of the attachment, its K, its payload, whether the
/// attachment, the ticket and the payload are private, and whether it is the carrier of the
/// declaration of a Git entry. An attachment of no ticket, or of a payload that the SQLite
/// file lacks, is left to the guard of the tables and to the full proof. An attachment on a
/// public ticket that is no Git entry is left to [`PUBLIC_TICKET`], which `refuse_exposed`
/// runs after the rule of the ledger, so a stock `fossil publish` is named as such.
const ATTACHMENT_PRIVACY: &str = "WITH s(rid,hash,target,src,ap,tp,pp,carrier,git) AS (SELECT a.attachid,b.uuid,a.target,a.src,EXISTS(SELECT 1 FROM private p WHERE p.rid=a.attachid),EXISTS(SELECT 1 FROM tag t JOIN tagxref x ON x.tagid=t.tagid JOIN private p ON p.rid=x.rid WHERE t.tagname='tkt-'||a.target),(SELECT EXISTS(SELECT 1 FROM private p WHERE p.rid=v.rid) FROM blob v WHERE v.uuid=a.src),EXISTS(SELECT 1 FROM ticket k WHERE k.tkt_uuid=a.target AND k.gossil_kind='artifact' AND k.gossil_paths IS NULL AND k.gossil_declaration='\"'||a.src||'\"' AND a.filename='gossil-compartment-'||a.src||'.json'),EXISTS(SELECT 1 FROM ticket k WHERE k.tkt_uuid=a.target AND k.gossil_kind='artifact' AND k.gossil_paths IS NULL AND k.gossil_declaration IS NOT NULL) FROM attachment a JOIN blob b ON b.rid=a.attachid WHERE EXISTS(SELECT 1 FROM tag t JOIN tagxref x ON x.tagid=t.tagid WHERE t.tagname='tkt-'||a.target)) SELECT CAST(hash AS BLOB),CAST(target AS BLOB),CAST(coalesce(src,'') AS BLOB),ap,tp,coalesce(pp,ap),carrier FROM s WHERE NOT (ap=1 AND tp=1 AND coalesce(pp,1)=1) AND NOT (ap=0 AND tp=0 AND coalesce(pp,0)=0 AND carrier=1) AND NOT (tp=0 AND git=0) ORDER BY rid LIMIT 1";

/// The recovery of a half-published entry, which no `gos` command writes.
const HALF_RECOVERY: &str = "No gos command writes this state, and a stock fossil publish or an edit of the SQLite file by hand does. Do not push this file. Restore the backup that you made before with gos v backup --repository REPO --restore BACKUP, and publish an entry only with gos v source publish. The restore writes the restore guard, so before a publish, check the working files with gos v backup --repository REPO --restore-done and clear the guard with --yes";

/// Read the RID and the hash of each attachment on one ticket, in RID order.
const CARRIERS_OF: &str = "SELECT a.attachid,b.uuid,a.src FROM attachment a JOIN blob b ON b.rid=a.attachid WHERE a.target=?1 ORDER BY a.attachid";

/// Read the RID of one artifact.
const ARTIFACT_OF: &str = "SELECT rid FROM blob WHERE uuid=?1";

/// Read the `g_compartment` row of one registry ID.
const ENTRY_ROW: &str = "SELECT name,registry_ticket,declaration_payload FROM g_compartment WHERE scope_key='combined' AND compartment_id=?1 AND backend='git' AND declaration_payload IS NOT NULL";

/// One artifact that a publish makes public, with its lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishedArtifact {
    /// The native hash of the artifact.
    pub hash: String,
    /// What the artifact is, such as `the creation of the ticket K`.
    pub role: String,
    /// The text of the artifact, one card or one JSON line on each line, without the Z card,
    /// which holds only a checksum.
    pub lines: Vec<String>,
}

/// What [`LocalOwnerRepository::publish_source`] did, or would do in a dry run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourcePublished {
    /// The registry ID of the entry.
    pub registry_id: String,
    /// The label of the entry.
    pub label: String,
    /// Whether the entry was public before the call, which then wrote nothing.
    pub already: bool,
    /// Each artifact that became public, or would become public: the creation of the ticket,
    /// the payload of the declaration and each carrier, in that order. Empty when the entry
    /// was public before.
    pub artifacts: Vec<PublishedArtifact>,
    /// The key and the value of the config row of the entry.
    pub config: (String, String),
}

/// Give the lines of the text of an artifact, without its Z card.
/// # Arguments
/// * `bytes` - The artifact.
/// # Returns
/// Each line, with each invalid byte sequence replaced.
fn artifact_lines(bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter(|line| !line.starts_with("Z "))
        .map(str::to_owned)
        .collect()
}

/// Read one field of a row that a query cast to a blob.
/// # Arguments
/// * `row` - The row.
/// * `at` - The column.
/// # Returns
/// The text.
/// # Errors
/// Refuses another type.
fn field(row: &[Value], at: usize) -> Result<String, StorageError> {
    text_value(
        row.get(at).unwrap_or(&Value::Null),
        "published entry rows differ",
    )
}

impl WriteTransaction<'_> {
    /// Give the registry ID of each Git entry whose ticket is public.
    /// # Returns
    /// The IDs.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn published_registry(&mut self) -> Result<BTreeSet<String>, StorageError> {
        let rows = self.query_bound(PUBLISHED_IDS, vec![]).await?;
        rows.iter().map(|row| text(row.first())).collect()
    }

    /// Refuse a public artifact of a ticket of Gossil that only the creation of a published
    /// Git entry may be.
    ///
    /// A task, a project, a native compartment or a change is never public. A published Git
    /// entry has one artifact on its ticket, so a second one, such as the change that a
    /// stock `fossil ticket change` writes, is refused by its hash.
    /// # Returns
    /// The refusal of the first such artifact, or `None`.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn published_ticket_refusal(
        &mut self,
    ) -> Result<Option<StorageError>, StorageError> {
        let rows = self.query_bound(PUBLIC_TICKET, vec![]).await?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let (k, hash, kind, store) = (
            field(row, 0)?,
            field(row, 1)?,
            field(row, 2)?,
            field(row, 3)?,
        );
        let count = row.get(4).and_then(Value::as_integer).copied().unwrap_or(0);
        if kind == "artifact" && store == "git" && count > 1 {
            let newest = self
                .query_bound(NEWEST_OF_TICKET, vec![Value::Text(k.clone())])
                .await?;
            let newest = newest
                .first()
                .map_or(Ok(hash.clone()), |row| field(row, 0))?;
            return Ok(Some(StorageError::state(format!(
                "the ticket {k} of a published registry entry has a second artifact {newest}, such as the change that stock fossil ticket change writes, which this build does not read. Do not push this file. {FOREIGN_RECOVERY}"
            ))));
        }
        let what = match (kind.as_str(), store.as_str()) {
            ("task", _) => "a task",
            ("project", _) => "a project",
            (_, "native") => "a native compartment",
            // A Git entry is left out unless its ticket has a second artifact, above.
            _ => "a change",
        };
        Ok(Some(StorageError::state(format!(
            "the artifact {hash} of the ticket {k} of {what} is public, and only the ticket of a Git registry entry that gos v source publish published may be; a stock fossil publish writes such a state. {PUBLISHED_RECOVERY}"
        ))))
    }

    /// Refuse an attachment whose privacy breaks the rule of a published entry.
    ///
    /// A private carrier needs a private ticket and a private payload. A public attachment
    /// must be the carrier of the declaration of a published Git entry, with a public
    /// payload. So the rule refuses a half-published entry, an attachment that stock Fossil
    /// added to a private ticket, and one that it added to a published entry.
    /// # Returns
    /// The refusal of the first such attachment, or `None`.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn attachment_privacy_refusal(
        &mut self,
    ) -> Result<Option<StorageError>, StorageError> {
        let rows = self.query_bound(ATTACHMENT_PRIVACY, vec![]).await?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let (hash, ticket, payload) = (field(row, 0)?, field(row, 1)?, field(row, 2)?);
        let flag = |at: usize| row.get(at) == Some(&Value::Integer(1));
        let (attachment, private_ticket, private_payload, carrier) =
            (flag(3), flag(4), flag(5), flag(6));
        let words = |private: bool| if private { "private" } else { "public" };
        Ok(Some(StorageError::state(
            match (attachment, private_ticket) {
                (false, true) if !carrier => format!(
                    "the public attachment {hash} that stock Fossil added names the ticket {ticket} of a private task or project, so a push from this file would send its ticket ID to a clone; an attachment that the web pages of stock Fossil add to a private task writes such an artifact. Do not push this file. Restore the backup that you made before you ran stock Fossil on it with gos v backup --repository REPO --restore BACKUP, run fossil purge artifacts with its hash in each stock clone that holds it, and change tasks only with gos i"
                ),
                (false, false) if !carrier => format!(
                    "the public attachment {hash} on the ticket {ticket} of a published registry entry is not the carrier of its declaration; stock fossil attachment add writes such an artifact, which this build does not read. Do not push this file. {FOREIGN_RECOVERY}"
                ),
                (attachment, private_ticket) if attachment != private_ticket => format!(
                    "the registry entry on the ticket {ticket} is half published: its ticket is {}, and the carrier {hash} of its declaration is {}. {HALF_RECOVERY}",
                    words(private_ticket),
                    words(attachment)
                ),
                _ => format!(
                    "the registry entry on the ticket {ticket} is half published: the carrier {hash} of its declaration is {}, and its payload {payload} is {}. {HALF_RECOVERY}",
                    words(attachment),
                    words(private_payload)
                ),
            },
        )))
    }

    /// Make one private artifact public, as `publish_cmd` of Fossil does.
    /// # Arguments
    /// * `rid` - The artifact.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Success when the artifact is public, in `unsent` and in `unclustered`, and has no row
    /// of the private ledger.
    /// # Errors
    /// Gives the refusals of `make_public`, such as the restore guard, and SQL failures.
    async fn publish_artifact(&mut self, rid: i64, work: &mut Budget) -> Result<(), StorageError> {
        self.make_public(rid, work).await?;
        self.execute_bound(
            "INSERT OR IGNORE INTO unsent(rid) VALUES(?1)",
            vec![Value::Integer(rid)],
        )
        .await?;
        Ok(())
    }
}

impl LocalOwnerRepository {
    /// Publish the private registry entry of a Git repository in one transaction.
    ///
    /// The call runs the checks of each command and refuses a restore guard. It proves the
    /// ticket of the entry, then makes public the creation of the ticket, the payload of the
    /// declaration and each carrier, and writes the config row of the entry. It runs the
    /// full proof of `gos v verify`, then commits, or rolls back for a dry run. An entry that
    /// is public already gets no write.
    /// # Arguments
    /// * `registry_id` - The registry ID of a Git entry.
    /// * `dry_run` - Roll the changes back after the proof.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// What the call made public, or would make public.
    /// # Errors
    /// Refuses an ID that names no Git entry and a restore guard. Gives the refusals of the
    /// checks of each command and of the full proof, exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, LocalOwnerRepository, SourcePublished,
    ///     StorageError};
    /// async fn publish(owner: &mut LocalOwnerRepository, entry: &str,
    ///     limits: AdmissionLimits) -> Result<SourcePublished, StorageError> {
    ///     owner.publish_source(entry, true, limits).await
    /// }
    /// ```
    pub async fn publish_source(
        &mut self,
        registry_id: &str,
        dry_run: bool,
        limits: AdmissionLimits,
    ) -> Result<SourcePublished, StorageError> {
        let (content, mut budget, mut parse) = super::verification::proof_ledgers(limits)?;
        let row_bytes = proof_row_bytes(limits);
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            tx.require_recording_empty_tables().await?;
            let found = bounded_rows(
                &mut tx,
                ENTRY_ROW,
                vec![Value::Text(registry_id.into())],
                1,
                row_bytes,
                &mut budget,
            )
            .await?;
            let Some(row) = found.first() else {
                return Err(StorageError::state(format!(
                    "no registry entry of a Git repository has the ID {registry_id}"
                )));
            };
            let (label, ticket, payload) =
                (text(row.first())?, text(row.get(1))?, text(row.get(2))?);
            let config = (
                format!("{COMPARTMENT_KEY}{label}"),
                format!(
                    "{{\"id\":{},\"privacy\":\"shared\",\"role\":\"code\",\"store\":\"git\"}}",
                    serde_json::Value::String(registry_id.into())
                ),
            );
            if tx.published_registry().await?.contains(registry_id) {
                return Ok(SourcePublished {
                    registry_id: registry_id.into(),
                    label,
                    already: true,
                    artifacts: Vec::new(),
                    config,
                });
            }
            tx.refuse_restore_guard().await?;
            // The checks of each write proved the entry private and whole, with one carrier of
            // its payload. The full proof below refuses each other state before the commit.
            let (issue, _) = tx
                .prove_creation(&self.principal, &ticket, limits, &mut budget, &mut parse)
                .await?;
            let mut artifacts = Vec::new();
            let mut rids = Vec::new();
            for (hash, role) in [
                (
                    issue.native_name.clone(),
                    format!("the creation of the ticket {ticket}"),
                ),
                (payload.clone(), "the payload of the declaration".to_owned()),
            ] {
                let held = bounded_rows(
                    &mut tx,
                    ARTIFACT_OF,
                    vec![Value::Text(hash.clone())],
                    1,
                    64,
                    &mut budget,
                )
                .await?;
                rids.extend(
                    held.first()
                        .and_then(|row| row.first())
                        .and_then(Value::as_integer),
                );
                artifacts.push(PublishedArtifact {
                    hash,
                    role,
                    lines: Vec::new(),
                });
            }
            let carriers = bounded_rows(
                &mut tx,
                CARRIERS_OF,
                vec![Value::Text(ticket.clone())],
                usize::MAX,
                row_bytes,
                &mut budget,
            )
            .await?;
            for carrier in &carriers {
                rids.extend(carrier.first().and_then(Value::as_integer));
                artifacts.push(PublishedArtifact {
                    hash: text(carrier.get(1))?,
                    role: format!(
                        "the carrier of the declaration, an attachment on the ticket {ticket}"
                    ),
                    lines: Vec::new(),
                });
            }
            for artifact in &mut artifacts {
                let (_, _, bytes) = tx
                    .recorded_content(&self.principal, &artifact.hash, &mut budget)
                    .await?;
                artifact.lines = artifact_lines(&bytes);
            }
            for rid in rids {
                tx.publish_artifact(rid, &mut budget).await?;
            }
            // A stale row of the same name, which no command writes, gets the value of the entry.
            tx.execute_bound(
                "INSERT OR REPLACE INTO config(name,value,mtime) VALUES(?1,?2,unixepoch())",
                vec![Value::Text(config.0.clone()), Value::Text(config.1.clone())],
            )
            .await?;
            // The proof of `verify` admits the new state, or the call writes nothing.
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            tx.full_proof(&self.principal, limits, content, &mut budget, &mut parse)
                .await?;
            Ok(SourcePublished {
                registry_id: registry_id.into(),
                label,
                already: false,
                artifacts,
                config,
            })
        }
        .await;
        let result = tx.record(result);
        match result {
            Ok(done) if !done.already && !dry_run => tx.commit().await.map(|()| done),
            other => {
                tx.rollback().await?;
                other
            }
        }
    }
}
