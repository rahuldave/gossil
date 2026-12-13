//! Add, replace and forget a location of a registered Git repository (SRC-09 to SRC-11).
//!
//! `gos v source locate` calls [`LocalOwnerRepository::locate_source`]. In one write
//! transaction it adds a row of `g_source_location` for an entry that exists, or rewrites
//! the row of a location in place, so the current change of that location stays. It sets
//! the default location of the entry in `g_git_checkout` when asked. A default that names
//! the replaced root follows the new root, or is removed when the new root is not UTF-8.
//!
//! `gos v source forget` calls [`LocalOwnerRepository::forget_location`]. In one write
//! transaction it removes one row of `g_source_location`, the current change of that
//! location and the default when it names that root. The entry and every record stay.
//!
//! The command line reads the Git repository and checks its facts before either call. Each
//! call checks again, in its transaction, the rows that it changes, then runs the checks of
//! the local rows of the registry that the full proof runs, `admit_git_locations`.
//!
//! ## Recommendations
//! Keep the rules of a location in `admit_locations` of `change_store.rs`, which the full
//! proof and each write of a location share.
use super::change_store::{SourceLocation, from_hex, text};
use super::issue_ticket::proof_row_bytes;
use super::recorded_history::bounded_rows;
use super::{AdmissionLimits, LocalOwnerRepository, StorageError};
use crate::storage::content::Budget;
use libsql::Value;

/// Read the location that holds one root of the owner.
const BY_ROOT: &str = "SELECT location_id,registry_id,common_dir_hex,device,inode FROM g_source_location WHERE owner_id=?1 AND root_path_hex=?2";

/// Read the root of one location of one entry of the owner.
const BY_ID: &str = "SELECT root_path_hex,common_dir_hex,device,inode FROM g_source_location WHERE owner_id=?1 AND location_id=?2 AND registry_id=?3";

/// Read the default location of one entry of the owner.
const DEFAULT_OF: &str = "SELECT path FROM g_git_checkout WHERE owner_id=?1 AND git_registry_id=?2";

/// Ask to add or replace a location of a registry entry.
///
/// No field grants owner authority.
#[derive(Clone, Copy)]
pub struct SourceLocate<'a> {
    /// The facts of the location, which the command line read from the Git repository.
    /// Its `location_id` is the ID of a new row, or the row that `replace` rewrites.
    pub location: &'a SourceLocation,
    /// Rewrite the row of `location.location_id` in place, so its current change stays.
    pub replace: bool,
    /// Make the location the default of the entry, with this UTF-8 root.
    pub default: Option<&'a str>,
}

/// What [`LocalOwnerRepository::locate_source`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceLocated {
    /// The ID of the location.
    pub location_id: String,
    /// Whether the call wrote the row of the location. A row that already holds the same
    /// facts is not written.
    pub written: bool,
    /// Whether the call made the root the default location, which it was not before.
    pub default_set: bool,
    /// The default that a replaced root held: `Some(true)` when it now names the new root,
    /// `Some(false)` when it was removed, because the new root is not UTF-8, and `None` when the
    /// replaced root was not the default.
    pub default_moved: Option<bool>,
}

/// What [`LocalOwnerRepository::forget_location`] removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceForgotten {
    /// The key of the current change of the location, which is no longer current there.
    pub current: Option<String>,
    /// Whether the location was the default of the entry, which now has none.
    pub was_default: bool,
}

/// Give the first text field of the first row, if any.
/// # Arguments
/// * `rows` - The rows.
/// # Returns
/// The field.
/// # Errors
/// Refuses a field that is not text.
fn first_text(rows: &[Vec<Value>]) -> Result<Option<String>, StorageError> {
    rows.first().map(|row| text(row.first())).transpose()
}

impl LocalOwnerRepository {
    /// Add or replace one location of a registry entry in one transaction.
    ///
    /// The call runs the checks of each command. Without `replace` it adds the row, or
    /// writes nothing when the owner already has a row of the same entry with the same root
    /// and facts. With `replace` it rewrites the row of the location ID in place. A default
    /// of the replaced root follows the new root when it is UTF-8, and is removed otherwise. With
    /// `default` it makes the root the default of the entry. It then runs the checks of the
    /// local rows of the registry and of each command again, and commits.
    /// # Arguments
    /// * `request` - The facts of the location, whether to replace, and the default.
    /// * `limits` - Finite content and parser ceilings for the whole call.
    /// # Returns
    /// What the call did.
    /// # Errors
    /// Refuses a root that another location or another entry holds, a location ID that
    /// names no location of the entry, and a second common Git directory of one entry. Gives
    /// the refusals of the checks of each command, exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, LocalOwnerRepository, SourceLocate,
    ///     SourceLocated, StorageError};
    /// async fn locate(owner: &mut LocalOwnerRepository, request: SourceLocate<'_>,
    ///     limits: AdmissionLimits) -> Result<SourceLocated, StorageError> {
    ///     owner.locate_source(request, limits).await
    /// }
    /// ```
    pub async fn locate_source(
        &mut self,
        request: SourceLocate<'_>,
        limits: AdmissionLimits,
    ) -> Result<SourceLocated, StorageError> {
        let mut budget = Budget::new(limits.content)?;
        let mut tx = self.store.begin_write().await?;
        let owner = Value::Text(self.principal.owner.clone());
        let row = request.location;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget).await?;
            tx.check_recording_state(&self.principal, limits, &mut budget).await?;
            tx.require_recording_empty_tables().await?;
            let facts = |held: &[Value]| {
                held.iter().map(|value| value.as_text().cloned().unwrap_or_default()).collect::<Vec<_>>()
                    == [row.common_dir_hex.clone(), row.device.clone(), row.inode.clone()]
            };
            let held_root = bounded_rows(&mut tx, BY_ROOT, vec![owner.clone(), Value::Text(row.root_path_hex.clone())], 1, 1 << 16, &mut budget).await?;
            let holder = held_root.first();
            let mut written = true;
            let mut default_moved = None;
            if request.replace {
                let old = bounded_rows(&mut tx, BY_ID, vec![owner.clone(), Value::Text(row.location_id.clone()), Value::Text(row.registry_id.clone())], 1, 1 << 16, &mut budget).await?;
                let Some(old) = old.first() else {
                    return Err(StorageError::state(format!("the registry entry {} has no location {}", row.registry_id, row.location_id)));
                };
                if holder.is_some_and(|held| held.first() != Some(&Value::Text(row.location_id.clone()))) {
                    return Err(StorageError::state(format!("another location already holds the root of the location {}", row.location_id)));
                }
                let old_root = text(old.first())?;
                written = old_root != row.root_path_hex || !facts(&old[1..]);
                if written {
                    tx.execute_bound("UPDATE g_source_location SET root_path_hex=?4,common_dir_hex=?5,device=?6,inode=?7 WHERE owner_id=?1 AND location_id=?2 AND registry_id=?3", vec![owner.clone(), Value::Text(row.location_id.clone()), Value::Text(row.registry_id.clone()), Value::Text(row.root_path_hex.clone()), Value::Text(row.common_dir_hex.clone()), Value::Text(row.device.clone()), Value::Text(row.inode.clone())]).await?;
                }
                let held = bounded_rows(&mut tx, DEFAULT_OF, vec![owner.clone(), Value::Text(row.registry_id.clone())], 1, 1 << 16, &mut budget).await?;
                let was_default = first_text(&held)?.is_some_and(|path| super::to_hex(path.as_bytes()) == old_root);
                if was_default && old_root != row.root_path_hex {
                    let new_root = from_hex(&row.root_path_hex).and_then(|bytes| String::from_utf8(bytes).ok());
                    default_moved = Some(new_root.is_some());
                    match new_root {
                        Some(path) => {
                            tx.execute_bound("UPDATE g_git_checkout SET path=?3 WHERE owner_id=?1 AND git_registry_id=?2", vec![owner.clone(), Value::Text(row.registry_id.clone()), Value::Text(path)]).await?;
                        }
                        None => {
                            tx.execute_bound("DELETE FROM g_git_checkout WHERE owner_id=?1 AND git_registry_id=?2", vec![owner.clone(), Value::Text(row.registry_id.clone())]).await?;
                        }
                    }
                }
            } else if let Some(held) = holder {
                if held.get(1) != Some(&Value::Text(row.registry_id.clone())) || !facts(&held[2..]) {
                    return Err(StorageError::state(format!("the location {} already holds that root", text(held.first())?)));
                }
                written = false;
            } else {
                tx.execute_bound("INSERT INTO g_source_location(owner_id,location_id,registry_id,root_path_hex,common_dir_hex,device,inode) VALUES(?1,?2,?3,?4,?5,?6,?7)", vec![owner.clone(), Value::Text(row.location_id.clone()), Value::Text(row.registry_id.clone()), Value::Text(row.root_path_hex.clone()), Value::Text(row.common_dir_hex.clone()), Value::Text(row.device.clone()), Value::Text(row.inode.clone())]).await?;
            }
            let location_id = match holder {
                Some(held) if !request.replace => text(held.first())?,
                _ => row.location_id.clone(),
            };
            let mut default_set = false;
            if let Some(path) = request.default {
                let held = bounded_rows(&mut tx, DEFAULT_OF, vec![owner.clone(), Value::Text(row.registry_id.clone())], 1, 1 << 16, &mut budget).await?;
                if first_text(&held)?.as_deref() != Some(path) {
                    tx.execute_bound("INSERT OR REPLACE INTO g_git_checkout(owner_id,git_registry_id,path) VALUES(?1,?2,?3)", vec![owner.clone(), Value::Text(row.registry_id.clone()), Value::Text(path.to_owned())]).await?;
                    default_set = true;
                }
            }
            tx.admit_git_locations(&self.principal, proof_row_bytes(limits), &mut budget).await?;
            tx.check_recording_state(&self.principal, limits, &mut budget).await?;
            tx.require_recording_empty_tables().await?;
            Ok(SourceLocated { location_id, written, default_set, default_moved })
        }
        .await;
        let result = tx.record(result);
        tx.commit().await.and(result)
    }

    /// Forget one location of a registry entry in one transaction.
    ///
    /// The call runs the checks of each command, then removes the row of the location, its
    /// current change and the default of the entry when it names that root. It writes no
    /// record, and the entry and every record stay. It then runs the checks of the local rows
    /// of the registry and of each command again, and commits.
    /// # Arguments
    /// * `registry_id` - The registry ID of the entry.
    /// * `location_id` - The ID of the location.
    /// * `limits` - Finite content and parser ceilings for the whole call.
    /// # Returns
    /// What the call removed beside the row.
    /// # Errors
    /// Refuses a location ID that names no location of the entry. Gives the refusals of the
    /// checks of each command, exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, LocalOwnerRepository, SourceForgotten,
    ///     StorageError};
    /// async fn forget(owner: &mut LocalOwnerRepository, entry: &str, location: &str,
    ///     limits: AdmissionLimits) -> Result<SourceForgotten, StorageError> {
    ///     owner.forget_location(entry, location, limits).await
    /// }
    /// ```
    pub async fn forget_location(
        &mut self,
        registry_id: &str,
        location_id: &str,
        limits: AdmissionLimits,
    ) -> Result<SourceForgotten, StorageError> {
        let mut budget = Budget::new(limits.content)?;
        let mut tx = self.store.begin_write().await?;
        let owner = Value::Text(self.principal.owner.clone());
        let (entry, location) = (
            Value::Text(registry_id.into()),
            Value::Text(location_id.into()),
        );
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget).await?;
            tx.check_recording_state(&self.principal, limits, &mut budget).await?;
            tx.require_recording_empty_tables().await?;
            let old = bounded_rows(&mut tx, BY_ID, vec![owner.clone(), location.clone(), entry.clone()], 1, 1 << 16, &mut budget).await?;
            let Some(old) = old.first() else {
                return Err(StorageError::state(format!("the registry entry {registry_id} has no location {location_id}")));
            };
            let root = text(old.first())?;
            let current = bounded_rows(&mut tx, super::change_start::CURRENT_CHANGE, vec![owner.clone(), location.clone()], 1, 1 << 10, &mut budget).await?;
            let current = first_text(&current)?;
            tx.execute_bound("DELETE FROM g_current_change WHERE owner_id=?1 AND location_id=?2", vec![owner.clone(), location.clone()]).await?;
            let held = bounded_rows(&mut tx, DEFAULT_OF, vec![owner.clone(), entry.clone()], 1, 1 << 16, &mut budget).await?;
            let was_default = first_text(&held)?.is_some_and(|path| super::to_hex(path.as_bytes()) == root);
            if was_default {
                tx.execute_bound("DELETE FROM g_git_checkout WHERE owner_id=?1 AND git_registry_id=?2", vec![owner.clone(), entry.clone()]).await?;
            }
            tx.execute_bound("DELETE FROM g_source_location WHERE owner_id=?1 AND location_id=?2 AND registry_id=?3", vec![owner.clone(), location.clone(), entry.clone()]).await?;
            tx.admit_git_locations(&self.principal, proof_row_bytes(limits), &mut budget).await?;
            tx.check_recording_state(&self.principal, limits, &mut budget).await?;
            tx.require_recording_empty_tables().await?;
            Ok(SourceForgotten { current, was_default })
        }
        .await;
        let result = tx.record(result);
        tx.commit().await.and(result)
    }
}
