//! The restore guard: while it stands, Gossil writes no public artifact.
//!
//! The problem starts when a folder that already holds working files meets a SQLite file
//! whose path patterns were not written for those working files. A restore of a backup, a
//! backup put back in place, or a `gos v open` that binds a folder to a SQLite file can
//! bring such an older list of path patterns. A working file that a newer pattern kept
//! private then looks like code, and a public commit would record its bytes.
//!
//! So each of them writes the config row [`GUARD`]. A restore and a backup write it in
//! their one write, and a registration writes it in its own transaction, through
//! `WriteTransaction::guard_new_binding`. While the row stands,
//! `WriteTransaction::refuse_restore_guard` refuses each public artifact before it is
//! stored, such as a public check-in, a shared branch, a public tag and a public control
//! artifact. Each of them goes through `recording_put_payload` of `recording.rs`, which
//! calls the refusal for a public artifact. Private writes go on.
//!
//! The user looks at the working files and clears the guard with
//! `gos v backup --repository REPO --restore-done --yes`. For that check,
//! [`LocalOwnerRepository::restore_check`] gives each working file that no pattern claims
//! and that the working copy does not track as recorded code, in each registered working
//! copy. [`LocalOwnerRepository::clear_restore_guard`] then deletes the row. It deletes it
//! only when the row still holds the value that the check read, so a restore during the
//! check keeps its guard.
//!
//! The row holds the cause, the time and 16 random bytes, and no private data, because a
//! stock clone of the SQLite file keeps every config row.
//!
//! ## Recommendations
//! Keep the one refusal in `recording_put_payload` and `make_public`, so each new public
//! write path meets it, and keep the row free of private data.
use super::tracking::TrackingLimits;
use super::{AdmissionLimits, LocalOwnerRepository, StorageError, Value};
use crate::storage::WriteTransaction;

/// The config row of the restore guard.
pub(crate) const GUARD: &str = "gossil-restore-guard";

/// Write the row [`GUARD`], with its name as `?1` and its cause as `?2`.
///
/// The value is the cause, the time and 16 random bytes in hex, so each write gives the
/// row a new value. A clear deletes the row only when it still holds the value that the
/// clear read before its check.
pub(crate) const MARK_GUARD: &str = "INSERT OR REPLACE INTO config(name,value,mtime) VALUES(?1,?2||' '||strftime('%Y-%m-%d %H:%M:%S','now')||' '||lower(hex(randomblob(16))),unixepoch())";

/// The cause of a guard that a restore wrote.
pub(crate) const RESTORE_CAUSE: &str = "restore";

/// The cause of a guard that `gos v open` wrote when it bound a working copy to a moved
/// SQLite file.
pub(crate) const OPEN_CAUSE: &str = "open";

/// The cause of a guard that `gos v backup` wrote into each copy that it makes, so that a
/// copy put back in place of the repository, by a restore or by hand, is guarded too.
pub(crate) const BACKUP_CAUSE: &str = "backup";

/// The refusal of a public artifact while the guard stands.
pub(crate) const GUARD_REFUSAL: &str = "this SQLite file holds a restore guard, so Gossil writes nothing public: no commit on trunk or a shared branch, no shared branch, no shared tag and no publish of a registry entry. A restore, a backup put back in place, or a gos v open that bound a folder holding working files to this SQLite file, may have brought an older list of path patterns, so a working file that was private may now look like code. Run gos v backup --repository REPO --restore-done, where REPO is this SQLite file, to list the working files that no pattern claims now. When each of them is right, run it again with --yes to clear the guard";

/// Give the cause of a guard from its token.
/// # Arguments
/// * `token` - A token from [`LocalOwnerRepository::restore_guard`].
/// # Returns
/// `OPEN_CAUSE` when a `gos v open` wrote the guard, `BACKUP_CAUSE` when a
/// `gos v backup` wrote it, else `RESTORE_CAUSE`, also for a value that no Gossil
/// command wrote.
pub fn guard_cause(token: &str) -> &'static str {
    // The token of a text value that starts with `open ` is `text:` and the hex of it.
    let token = token.to_ascii_lowercase();
    [OPEN_CAUSE, BACKUP_CAUSE]
        .into_iter()
        .find(|cause| {
            token.starts_with(&format!(
                "text:{}",
                crate::content_hash::hex(format!("{cause} ").as_bytes())
            ))
        })
        .unwrap_or(RESTORE_CAUSE)
}

impl WriteTransaction<'_> {
    /// Refuse a public artifact while the restore guard stands.
    /// # Returns
    /// Success when the SQLite file holds no row [`GUARD`].
    /// # Errors
    /// Gives [`GUARD_REFUSAL`] while the row stands, and SQL failures.
    pub(in crate::storage) async fn refuse_restore_guard(&mut self) -> Result<(), StorageError> {
        let rows = self
            .query_bound(
                "SELECT 1 FROM config WHERE name=?1",
                vec![Value::Text(GUARD.into())],
            )
            .await?;
        if rows.is_empty() {
            Ok(())
        } else {
            Err(StorageError::state(GUARD_REFUSAL))
        }
    }

    /// Write the restore guard when a registration binds a folder to this SQLite file,
    /// the folder already holds something, and the SQLite file is not fresh.
    ///
    /// The problem starts when a folder that holds working files meets a SQLite file
    /// whose path patterns were not written for those working files. A folder holds
    /// something when its root has an entry other than `.gossil`, or when its root cannot
    /// be read. The walk reads no deeper. A Git worktree is no exception, because its
    /// `.git` can leave the folder after the bind. A SQLite file is fresh when it holds no
    /// check-in other than the shared root, no native compartment and no ticket. So the first
    /// import, a new SQLite file that meets a full folder, writes no guard, and neither
    /// does a second working copy in an empty folder. Each path that registers a
    /// folder, or registers it again, calls this function in its own transaction.
    /// # Arguments
    /// * `root` - The folder that the registration binds.
    /// # Returns
    /// Whether it wrote the guard.
    /// # Errors
    /// Gives SQL failures.
    pub(in crate::storage) async fn guard_new_binding(
        &mut self,
        root: &std::path::Path,
    ) -> Result<bool, StorageError> {
        let holds = std::fs::read_dir(root).map_or(true, |mut entries| {
            entries.any(|entry| entry.map_or(true, |entry| entry.file_name() != ".gossil"))
        });
        if !holds {
            return Ok(false);
        }
        let shared = self.public_root().await?;
        let rows = self
            .query_bound(
                "SELECT EXISTS(SELECT 1 FROM event e JOIN blob b ON b.rid=e.objid WHERE e.type='ci' AND b.uuid<>?1) OR EXISTS(SELECT 1 FROM g_compartment WHERE role NOT IN ('code','issues')) OR EXISTS(SELECT 1 FROM ticket)",
                vec![Value::Text(shared)],
            )
            .await?;
        // Any answer other than a plain no counts as a SQLite file that is not fresh.
        let fresh = matches!(
            rows.first().and_then(|row| row.first()),
            Some(Value::Integer(0))
        );
        if !fresh {
            self.execute_bound(
                MARK_GUARD,
                vec![Value::Text(GUARD.into()), Value::Text(OPEN_CAUSE.into())],
            )
            .await?;
        }
        Ok(!fresh)
    }
}

/// What kind of working file the check of a restore found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnclaimedKind {
    /// The working copy does not track it.
    Untracked,
    /// The working copy tracks it as a pending add of the code.
    PendingAdd,
    /// `gos v rm` marked its row of the code for removal.
    Removed,
}

/// One working file that no pattern claims and that the working copy does not track as
/// recorded code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnclaimedFile {
    /// The path from the root of the working copy.
    pub path: String,
    /// How the working copy tracks it.
    pub kind: UnclaimedKind,
}

/// What the check found in one working copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkingCopyFiles {
    /// Gossil could not read the folder, for the reason given.
    Unreachable(String),
    /// The root holds `.git`, so Git holds the code, add refuses each path that no
    /// compartment claims and commit refuses a change of the code.
    GitWorktree,
    /// The working files to check, in path order.
    Files(Vec<UnclaimedFile>),
}

/// One registered working copy and what the check found there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkingCopyCheck {
    /// The ID of the checkout.
    pub checkout_id: String,
    /// The registered root folder.
    pub root: String,
    /// What the check found.
    pub files: WorkingCopyFiles,
}

/// What `gos v backup --restore-done` read before it clears the guard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreCheck {
    /// The token of the row `GUARD` from [`LocalOwnerRepository::restore_guard`], or
    /// `None` when no guard stands.
    pub guard: Option<String>,
    /// The name of each native compartment, by name.
    pub compartments: Vec<String>,
    /// Each registered working copy, by checkout ID.
    pub working_copies: Vec<WorkingCopyCheck>,
}

impl LocalOwnerRepository {
    /// Read the restore guard.
    /// # Returns
    /// A token of the value of the row `GUARD`, its type and its bytes in hex, or `None`
    /// when no guard stands. Its cause is [`guard_cause`] of the token.
    /// # Errors
    /// Refuses SQL failures.
    pub async fn restore_guard(&mut self) -> Result<Option<String>, StorageError> {
        let mut tx = self.store.begin_read().await?;
        let result = tx
            .query_bound(
                "SELECT typeof(value)||':'||hex(value) FROM config WHERE name=?1",
                vec![Value::Text(GUARD.into())],
            )
            .await;
        let result = tx.record(result);
        tx.rollback().await?;
        // A value of another type still counts as a guard.
        Ok(result?.into_iter().next().map(|row| {
            row.first()
                .and_then(Value::as_text)
                .cloned()
                .unwrap_or_default()
        }))
    }

    /// Write the restore guard for a working copy that `gos v open` bound to another
    /// SQLite file. Gossil cannot tell a moved SQLite file from an older copy of it, such
    /// as a backup, so the bind guards as a restore does.
    /// # Arguments
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// Success after the row is written.
    /// # Errors
    /// Refuses the checks of each write and SQL failures.
    pub async fn guard_moved_repository(
        &mut self,
        limits: AdmissionLimits,
    ) -> Result<(), StorageError> {
        let mut budget = crate::storage::content::Budget::new(limits.content)?;
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            tx.execute_bound(
                MARK_GUARD,
                vec![Value::Text(GUARD.into()), Value::Text(OPEN_CAUSE.into())],
            )
            .await?;
            Ok(())
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }

    /// List, for each registered working copy, each working file that no pattern claims
    /// now and that the working copy does not track as recorded code, for
    /// `gos v backup --restore-done`.
    ///
    /// The check walks the root of each working copy as `gos v add .` does, with the
    /// patterns `ignore-glob` and `clean-glob` and with each name that begins with `.`.
    /// It reads no byte of a working file. A working copy whose folder it cannot read is named
    /// with the reason. It writes nothing.
    /// # Arguments
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `tracking` - The path ceilings.
    /// # Returns
    /// The guard, the compartments and what the check found in each working copy.
    /// # Errors
    /// Refuses the checks of each command and SQL failures.
    pub async fn restore_check(
        &mut self,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<RestoreCheck, StorageError> {
        let guard = self.restore_guard().await?;
        let (_, mut budget, _) = super::verification::proof_ledgers(limits)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.require_native_checkout().await?;
            let mut compartments: Vec<String> = tx
                .native_claims(&mut budget)
                .await?
                .into_iter()
                .map(|(_, name, _)| name)
                .collect();
            compartments.sort();
            let rows = tx
                .query_bound(
                    "SELECT CAST(checkout_id AS BLOB),CAST(root AS BLOB) FROM g_checkout ORDER BY checkout_id",
                    Vec::new(),
                )
                .await?;
            let mut working_copies = Vec::new();
            for row in rows {
                let text = |value: Option<&Value>| {
                    String::from_utf8_lossy(value.and_then(Value::as_blob).map_or(&[], |b| b))
                        .into_owned()
                };
                let (checkout_id, root) = (text(row.first()), text(row.get(1)));
                let files = tx
                    .unclaimed_working_files(
                        &checkout_id,
                        std::path::Path::new(&root),
                        tracking,
                        &mut budget,
                    )
                    .await?;
                working_copies.push(WorkingCopyCheck {
                    checkout_id,
                    root,
                    files,
                });
            }
            Ok(RestoreCheck {
                guard,
                compartments,
                working_copies,
            })
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }

    /// Clear the restore guard that a check read.
    /// # Arguments
    /// * `value` - The token of the row that the check read, from [`Self::restore_guard`].
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// True when no guard stands after the clear. False when the row holds another value,
    /// because a restore wrote it again during the check.
    /// # Errors
    /// Refuses the checks of each write and SQL failures.
    pub async fn clear_restore_guard(
        &mut self,
        value: &str,
        limits: AdmissionLimits,
    ) -> Result<bool, StorageError> {
        let mut budget = crate::storage::content::Budget::new(limits.content)?;
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            tx.execute_bound(
                "DELETE FROM config WHERE name=?1 AND typeof(value)||':'||hex(value)=?2",
                vec![Value::Text(GUARD.into()), Value::Text(value.into())],
            )
            .await?;
            // Another clear may have deleted the same row first. A row that stands holds
            // the value of a restore during the check.
            let standing = tx
                .query_bound(
                    "SELECT 1 FROM config WHERE name=?1",
                    vec![Value::Text(GUARD.into())],
                )
                .await?;
            Ok(standing.is_empty())
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

#[cfg(test)]
mod tests {
    /// Each function of the storage code that registers a folder, or registers it again,
    /// calls [`super::WriteTransaction::guard_new_binding`], so a new registration path
    /// cannot skip the guard. The one exception makes a new SQLite file, which is fresh.
    /// # Panics
    /// Panics if a function that writes a registration does not call the rule.
    #[test]
    fn each_registration_calls_the_binding_rule() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![root.clone()];
        let mut found = Vec::new();
        while let Some(path) = files.pop() {
            if path.is_dir() {
                files.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            // Each statement is split, so that this test does not find itself.
            for statement in [
                "INSERT INTO g_|checkout(",
                "INSERT INTO g_|checkout VALUES",
                "UPDATE g_|checkout SET root",
            ] {
                let statement = statement.replace('|', "");
                for (at, _) in text.match_indices(&statement) {
                    let start = text[..at].rfind(" fn ").unwrap();
                    let name: String = text[start + 4..]
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect();
                    let end = text[at..]
                        .find("\n    pub ")
                        .map_or(text.len(), |offset| at + offset);
                    found.push(name.clone());
                    // `create_configured` makes a new SQLite file, which holds no
                    // check-in, compartment or ticket, so the rule writes nothing there.
                    if name != "create_configured" {
                        assert!(
                            text[start..end].contains(".guard_new_binding("),
                            "{} {name} registers a folder without the binding rule",
                            path.display()
                        );
                    }
                }
            }
        }
        found.sort();
        assert_eq!(
            found,
            [
                "create_configured",
                "insert_registration",
                "rebind_checkout"
            ]
        );
    }
}
