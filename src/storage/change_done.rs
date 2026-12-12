//! Make a change with no task, describe a change, and mark a change done.
//!
//! `gos v change new` calls [`LocalOwnerRepository::new_change`]. In one write transaction
//! it writes a private change with no task, its entity and its `logical_change` declaration,
//! and makes it the current change of the location of the command (COMP-T09, COMP-07).
//!
//! `gos v change describe` calls [`LocalOwnerRepository::describe_change`]. It writes one
//! private ticket change on the entity of the change, a J patch of its title, its body or
//! both (COMP-11). The rows of the change come from the replay of the proof, through
//! `WriteTransaction::store_change` of `issue_ticket.rs`.
//!
//! `gos v change done` calls [`LocalOwnerRepository::done_change`]. In one write transaction
//! it writes the final `change_done` of the change, which names each version of the change,
//! and an `implements` link to each task of the change when the change has a version
//! (COMP-04). It also clears each current change that names the change, so that the hook of
//! a later Git commit binds to no done change in silence. It changes no task. A person or an
//! agent closes a task with an issue command.
//!
//! The rules of each record are `check_done` and `check_implements` of `change_store.rs`,
//! which the writer and the full proof share.
//!
//! ## Recommendations
//! Keep the rules of a record in `change_store.rs`, and each row of a ticket change in
//! `issue_ticket.rs`.
use super::change_start::NewChange;
use super::change_store::{task_ticket, texts, ticket_artifacts};
use super::recorded_history::{bounded_rows, bounded_scalar};
use super::{LocalOwnerRepository, ParseWork, Principal, StorageError};
use crate::change_record::{
    ChangeDone, EntityId, EntityState, ImplementsLink, Record, RecordRef, Scope,
};
use crate::native_date::NativeDate;
use crate::storage::{
    ChangeSource, IssueLimits, PrivateRecordWrite, WriteTransaction, content::Budget,
    metered_query::SqlWork,
};
use libsql::Value;

/// Read the K of one change by its key.
const CHANGE_TICKET: &str =
    "SELECT ticket_uuid FROM g_change WHERE scope_key='combined' AND change_key=?1";

/// Read the project of the repository: the project that `gos i init` binds to working
/// copies, or, with no binding, each live project.
const PROJECT: &str = "SELECT project_id FROM g_checkout_project UNION SELECT id FROM g_gest_projects WHERE scope_key='combined' AND archived_at IS NULL AND NOT EXISTS(SELECT 1 FROM g_checkout_project) ORDER BY 1 LIMIT 2";

/// Ask to make a change with no task.
///
/// No field grants owner authority.
#[derive(Clone, Copy)]
pub struct ChangeNew<'a> {
    /// The source of the command and its location.
    pub source: &'a ChangeSource,
    /// The Gest ID of the new change.
    pub key: &'a str,
    /// The K of the new change, 40 lowercase hex characters.
    pub ticket: &'a str,
    /// The title of the change, which may be empty.
    pub title: &'a str,
    /// The description of the change, the body of its entity, which may be empty.
    pub body: &'a str,
    /// The instant of the clock, for the D card of the new change.
    pub date: NativeDate,
    /// The same instant as the JSON RFC3339 string of the Gest timestamps.
    pub stamp: &'a serde_json::Value,
    /// The login of the U cards.
    pub user: &'a str,
}

/// Ask to set the description of a change.
///
/// No field grants owner authority.
#[derive(Clone, Copy)]
pub struct ChangeDescribe<'a> {
    /// The full key of the change.
    pub change: &'a str,
    /// The new title, or `None` to keep the title.
    pub title: Option<&'a str>,
    /// The new body, or `None` to keep the body.
    pub body: Option<&'a str>,
    /// The instant of the clock, for the D card.
    pub date: NativeDate,
    /// The login of the U card.
    pub user: &'a str,
}

/// Ask to mark a change done.
///
/// No field grants owner authority.
pub struct ChangeFinish<'a> {
    /// The full key of the change.
    pub change: &'a str,
    /// The instant of the clock, for the D cards of the carriers.
    pub date: NativeDate,
    /// The login of the U cards.
    pub user: &'a str,
}

/// What `done` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeFinished {
    /// It wrote the done mark.
    Written {
        /// The number of finished versions that the done mark names.
        versions: usize,
        /// The Gest ID of each task that an `implements` link now names, in ID order.
        tasks: Vec<String>,
        /// The number of locations whose current change was the change, and now have none.
        cleared: u64,
    },
    /// The change had a done mark already, so it wrote nothing.
    Already,
}

impl WriteTransaction<'_> {
    /// Read the K of a change by its key.
    /// # Arguments
    /// * `key` - The full key of the change.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The K.
    /// # Errors
    /// Refuses a key that names no change, exhausted ceilings and SQL failures.
    async fn change_ticket(
        &mut self,
        key: &str,
        work: &mut Budget,
    ) -> Result<String, StorageError> {
        let rows = bounded_rows(
            self,
            CHANGE_TICKET,
            vec![Value::Text(key.into())],
            1,
            256,
            work,
        )
        .await?;
        // The checks of each command prove that each ticket of `g_change` is text.
        rows.first()
            .and_then(|row| row.first())
            .and_then(Value::as_text)
            .cloned()
            .ok_or_else(|| StorageError::state(format!("no change has the key {key}")))
    }

    /// Build the done mark and the `implements` links of a change, and write them.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `request` - The request.
    /// * `ticket` - The K of the change.
    /// * `limits` - The ceilings of the call.
    /// * `ledgers` - The content, parser and SQL ledgers of the call.
    /// # Returns
    /// The number of finished versions and the task of each link.
    /// # Errors
    /// Gives the refusals of the proofs of the tasks and of the record store.
    async fn write_done(
        &mut self,
        principal: &Principal,
        request: &ChangeFinish<'_>,
        ticket: &str,
        limits: IssueLimits,
        ledgers: (&mut Budget, &mut ParseWork, &mut SqlWork),
    ) -> Result<(usize, Vec<String>), StorageError> {
        let (work, parse, sql) = ledgers;
        let host = principal.repository.clone();
        let change_id = EntityId {
            key: request.change.to_owned(),
            repository_id: host.clone(),
            ticket_uuid: ticket.to_owned(),
        };
        let versions: Vec<RecordRef> = self.stored_versions(ticket, work).await?;
        let mut records = vec![Record::ChangeDone(ChangeDone {
            change_id: change_id.clone(),
            versions: versions.clone(),
        })];
        let linked = bounded_rows(
            self,
            super::change_store::LINKED_TO,
            vec![Value::Text(request.change.into())],
            usize::MAX,
            256,
            work,
        )
        .await?;
        let mut tasks = Vec::new();
        // A done mark with no version gets no `implements` link (COMP-04, COMP-T21).
        if !versions.is_empty() {
            for task in texts(&linked)? {
                // A link names only a task of the repository, as the proof of each write
                // shows.
                let task_k = task_ticket(self, &task, work).await?.unwrap_or_default();
                self.prove_task(principal, &task_k, limits.admission, work, parse)
                    .await?;
                let mut artifacts: Vec<String> = ticket_artifacts(self, &task_k, work)
                    .await?
                    .into_iter()
                    .map(|(_, hash)| hash)
                    .collect();
                artifacts.sort();
                records.push(Record::Implements(ImplementsLink {
                    change_id: change_id.clone(),
                    relation_id: crate::gest_model::primitives::Id::new().to_string(),
                    issue: EntityId {
                        key: task.clone(),
                        repository_id: host.clone(),
                        ticket_uuid: task_k.clone(),
                    },
                    issue_state: EntityState {
                        repository_id: host.clone(),
                        key: task.clone(),
                        ticket_uuid: task_k,
                        alias_groups: artifacts.iter().map(|name| vec![name.clone()]).collect(),
                        contributor_ids: artifacts,
                        scope: Scope::Combined,
                    },
                    versions: versions.clone(),
                    active: true,
                    supersedes: Vec::new(),
                }));
                tasks.push(task);
            }
        }
        self.store_private_records(
            principal,
            &PrivateRecordWrite {
                entities: &[],
                records: &records,
                date: request.date,
                user: request.user,
                locations: &[],
                defaults: &[],
            },
            limits.admission,
            work,
            parse,
            sql,
        )
        .await?;
        Ok((versions.len(), tasks))
    }
}

impl LocalOwnerRepository {
    /// Make a change with no task in one transaction (COMP-T09).
    ///
    /// The call runs the checks of each command, and checks that the location of the
    /// source is still registered. It writes the change through the record store, a private
    /// artifact entity of the project of the repository with its `logical_change`
    /// declaration, and makes it the current change of the location. It then runs the
    /// checks of each command again and commits.
    /// # Arguments
    /// * `request` - The source, the values of the change, the date and the user.
    /// * `limits` - Finite content, parser and SQL ceilings for the whole call.
    /// # Returns
    /// Success after the write.
    /// # Errors
    /// Refuses a repository with no project or with two, and a location that the
    /// repository no longer registers. Gives the refusals of the checks of each command
    /// and of the record store, exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{ChangeNew, IssueLimits, LocalOwnerRepository, StorageError};
    /// async fn new(owner: &mut LocalOwnerRepository, request: ChangeNew<'_>,
    ///     limits: IssueLimits) -> Result<(), StorageError> {
    ///     owner.new_change(request, limits).await
    /// }
    /// ```
    pub async fn new_change(
        &mut self,
        request: ChangeNew<'_>,
        limits: IssueLimits,
    ) -> Result<(), StorageError> {
        let mut budget = Budget::new(limits.admission.content)?;
        let mut parse = ParseWork::new(limits.admission.parser)?;
        let mut sql = SqlWork {
            rows: limits.sql_rows,
            bytes: limits.sql_bytes,
        };
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget).await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget).await?;
            tx.require_recording_empty_tables().await?;
            let location = tx.location_of(&self.principal, request.source, &mut budget).await?;
            let projects = bounded_rows(&mut tx, PROJECT, vec![], 2, 256, &mut budget).await?;
            let project = match texts(&projects)?.as_slice() {
                [one] => one.clone(),
                _ => {
                    return Err(StorageError::state(
                        "this repository has no one project for a change to belong to; gos i init makes one",
                    ));
                }
            };
            let entity = NewChange {
                key: request.key,
                ticket: request.ticket,
                project: &project,
                title: request.title,
                body: request.body,
                source: request.source,
                date: request.date,
                stamp: request.stamp,
                user: request.user,
            };
            tx.write_change_entity(&self.principal, &entity, None, limits, (&mut budget, &mut parse, &mut sql)).await?;
            tx.execute_bound("INSERT OR REPLACE INTO g_current_change(owner_id,location_id,change_key,change_ticket) VALUES(?1,?2,?3,?4)", vec![Value::Text(self.principal.owner.clone()), Value::Text(location), Value::Text(request.key.into()), Value::Text(request.ticket.into())]).await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget).await
        }
        .await;
        let result = tx.record(result);
        tx.commit().await.and(result)
    }

    /// Set the description of a change in one transaction (COMP-11).
    ///
    /// The call runs the checks of each command and proves the ticket of the change. When
    /// the title and the body already hold the asked values, it writes nothing. Otherwise it
    /// writes one private ticket change, a J patch of the fields that change and of
    /// `updated_at`, whose D card follows the newest artifact of the K. The key, the
    /// versions, the points and a done mark of the change stay as they are (COMP-T19). The
    /// call then runs the checks of each command again and commits.
    /// # Arguments
    /// * `request` - The change, the new title and body, the date and the user.
    /// * `limits` - Finite content, parser and SQL ceilings for the whole call.
    /// # Returns
    /// Whether the call wrote the change.
    /// # Errors
    /// Refuses a key that names no change and a description that the emitter refuses.
    /// Gives the refusals of the checks of each command and of the proof of the ticket,
    /// exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{ChangeDescribe, IssueLimits, LocalOwnerRepository, StorageError};
    /// async fn describe(owner: &mut LocalOwnerRepository, request: ChangeDescribe<'_>,
    ///     limits: IssueLimits) -> Result<bool, StorageError> {
    ///     owner.describe_change(request, limits).await
    /// }
    /// ```
    pub async fn describe_change(
        &mut self,
        request: ChangeDescribe<'_>,
        limits: IssueLimits,
    ) -> Result<bool, StorageError> {
        let mut budget = Budget::new(limits.admission.content)?;
        let mut parse = ParseWork::new(limits.admission.parser)?;
        let mut sql = SqlWork {
            rows: limits.sql_rows,
            bytes: limits.sql_bytes,
        };
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget).await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget).await?;
            tx.require_recording_empty_tables().await?;
            let ticket = tx.change_ticket(request.change, &mut budget).await?;
            let (mut creation, _) = tx.prove_ticket(&self.principal, &ticket, limits.admission, &mut budget, &mut parse).await?;
            let artifact = creation.artifact().ok_or_else(|| StorageError::state("the entity of a change is not a Gest artifact"))?;
            let title = request.title.filter(|title| *title != artifact.title);
            let body = request.body.filter(|body| *body != artifact.body);
            if title.is_none() && body.is_none() {
                return Ok(false);
            }
            let mut inputs = crate::gest_artifact_values::artifact_to_values(artifact);
            // GEST-03: a local change takes a D strictly after the newest D of its K, its
            // carriers included (ENC-07). One millisecond keeps the native dates apart too,
            // so Fossil replays the ticket in the same order.
            let newest = tx.newest_on(&self.principal, &ticket, limits.admission, &mut budget, &mut parse).await?;
            let next = NativeDate::from_epoch_nanos(newest.epoch_nanos() + 1_000_000).map_err(|_| StorageError::state("the date of the ticket change is out of range"))?;
            let date = request.date.max(next);
            inputs.updated_at = serde_json::json!(format!("{date}Z"));
            if let Some(title) = title {
                inputs.title = serde_json::json!(title);
            }
            if let Some(body) = body {
                inputs.body = serde_json::json!(body);
            }
            let next = crate::gest_artifact_values::artifact_from_values(inputs).map_err(|why| StorageError::state(why.to_string()))?;
            let fields = crate::gest_ticket::DescriptionFields { title: title.is_some(), body: body.is_some() };
            let width = limits.admission.parser.input_bytes;
            let bytes = crate::gest_ticket::change_description_bytes(&next, fields, ticket.as_bytes(), request.user.as_bytes(), date, width).map_err(|why| StorageError::state(format!("the description of the change {}: {why}", request.change)))?;
            // The receive record of the change, as each write of Gossil has its own.
            tx.execute_bound("INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,julianday('now'),NULL,NULL)", vec![]).await?;
            tx.execute_bound(super::GOSSIL_RECEIVE, vec![]).await?;
            let origin = bounded_rows(&mut tx, "SELECT x.rid,t.tagid FROM tag t JOIN tagxref x ON x.tagid=t.tagid WHERE t.tagname=?1 ORDER BY x.mtime,x.rid LIMIT 1", vec![Value::Text(format!("tkt-{ticket}"))], 1, 256, &mut budget).await?;
            let origin = super::paths_edit::integer_pair(&origin).ok_or(StorageError::state("issue ticket not found"))?;
            tx.store_change(&self.principal, &mut creation, origin, &bytes, &mut budget, &mut sql, &mut parse).await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget).await?;
            Ok(true)
        }
        .await;
        let result = tx.record(result);
        match result {
            Ok(true) => tx.commit().await.map(|()| true),
            other => {
                tx.rollback().await?;
                other
            }
        }
    }

    /// Mark a change done in one transaction (COMP-04).
    ///
    /// The call runs the checks of each command. When the change has a done mark, it writes
    /// nothing, since a done mark is final. Otherwise it writes the `change_done` of the
    /// change, which names each version of the change. When the change has a version, it
    /// also writes an `implements` link with the exact state of each task of the change. It deletes each
    /// row of `g_current_change` that names the change, runs the checks of each command
    /// again and commits. It changes no task.
    /// # Arguments
    /// * `request` - The change, the date and the user.
    /// * `limits` - Finite content, parser and SQL ceilings for the whole call.
    /// # Returns
    /// What the call did.
    /// # Errors
    /// Refuses a key that names no change. Gives the refusals of the checks of each command,
    /// of the proofs of the tasks and of the record store, exhausted ceilings and SQL
    /// failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{ChangeFinish, ChangeFinished, IssueLimits, LocalOwnerRepository,
    ///     StorageError};
    /// async fn done(owner: &mut LocalOwnerRepository, request: ChangeFinish<'_>,
    ///     limits: IssueLimits) -> Result<ChangeFinished, StorageError> {
    ///     owner.done_change(request, limits).await
    /// }
    /// ```
    pub async fn done_change(
        &mut self,
        request: ChangeFinish<'_>,
        limits: IssueLimits,
    ) -> Result<ChangeFinished, StorageError> {
        let mut budget = Budget::new(limits.admission.content)?;
        let mut parse = ParseWork::new(limits.admission.parser)?;
        let mut sql = SqlWork {
            rows: limits.sql_rows,
            bytes: limits.sql_bytes,
        };
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget)
                .await?;
            tx.require_recording_empty_tables().await?;
            let ticket = tx.change_ticket(request.change, &mut budget).await?;
            if tx
                .stored_done(&self.principal, &ticket, &mut budget)
                .await?
                .is_some()
            {
                return Ok(ChangeFinished::Already);
            }
            let (versions, tasks) = tx
                .write_done(
                    &self.principal,
                    &request,
                    &ticket,
                    limits,
                    (&mut budget, &mut parse, &mut sql),
                )
                .await?;
            let cleared = bounded_scalar(
                &mut tx,
                "SELECT count(*) FROM g_current_change WHERE change_key=?1",
                vec![Value::Text(request.change.into())],
                &mut budget,
            )
            .await?;
            tx.execute_bound(
                "DELETE FROM g_current_change WHERE change_key=?1",
                vec![Value::Text(request.change.into())],
            )
            .await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget)
                .await?;
            Ok(ChangeFinished::Written {
                versions,
                tasks,
                cleared: u64::try_from(cleared).unwrap_or(0),
            })
        }
        .await;
        let result = tx.record(result);
        match result {
            Ok(written @ ChangeFinished::Written { .. }) => tx.commit().await.map(|()| written),
            other => {
                tx.rollback().await?;
                other
            }
        }
    }
}
