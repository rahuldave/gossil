//! Close a checkout, and bind a moved checkout folder again.
//!
//! `fossil close` removes the checkout database of a folder and the entry `ckout:` of
//! the repository, and keeps the working files. In the same way,
//! [`LocalOwnerRepository::close_checkout`] deletes every row of one checkout in one
//! transaction. [`LocalOwnerRepository::rebind_checkout`]
//! writes the new root of a checkout whose folder moved, was restored or was made
//! again, and keeps every tracked row.
use super::checkout::{check_id, real_directory, refuse_overlap, require_checkout_count_update};
use super::recording_admission::{authenticate_registered_root, decode_registration_row};
use super::{AdmissionLimits, CheckoutView, LocalOwnerRepository};
use crate::storage::StorageError;
use crate::storage::WriteTransaction;
use libsql::Value;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The tables that hold rows of one checkout, children first, so that each delete
/// leaves no row that names a deleted checkout.
const CHECKOUT_DELETES: [&str; 18] = [
    "DELETE FROM g_vvar WHERE checkout_id=?1",
    "DELETE FROM g_vfile WHERE checkout_id=?1",
    "DELETE FROM g_vmerge WHERE checkout_id=?1",
    "DELETE FROM g_stash WHERE checkout_id=?1",
    "DELETE FROM g_stashfile WHERE checkout_id=?1",
    "DELETE FROM g_file_undo WHERE checkout_id=?1",
    "DELETE FROM g_undo_vfile WHERE checkout_id=?1",
    "DELETE FROM g_undo_vmerge WHERE checkout_id=?1",
    "DELETE FROM g_undo_stash WHERE checkout_id=?1",
    "DELETE FROM g_undo_stashfile WHERE checkout_id=?1",
    "DELETE FROM g_mergestat WHERE checkout_id=?1",
    "DELETE FROM g_journal_file WHERE checkout_id=?1",
    "DELETE FROM g_journal WHERE checkout_id=?1",
    "DELETE FROM g_checkout_project WHERE checkout_id=?1",
    "DELETE FROM g_project_binding WHERE checkout_id=?1",
    "DELETE FROM g_checkout_compartment WHERE checkout_id=?1",
    "DELETE FROM g_checkout_owner WHERE checkout_id=?1",
    "DELETE FROM g_checkout WHERE checkout_id=?1",
];

/// The way out that a refusal of a missing or moved folder names.
pub(crate) const MOVED_HINT: &str = "if the folder moved, run gos v open --repository REPO --checkout ID in its new place to bind it again; if it is gone, run gos v close --repository REPO --checkout ID --force to remove the checkout";

/// How [`LocalOwnerRepository::close_checkout`] closes a checkout.
#[derive(Clone, Copy, Debug)]
pub struct CloseRequest<'a> {
    /// The view that the caller read in the folder of the checkout, after it found
    /// no edit there. `None` closes a checkout whose folder is gone, which needs
    /// `force`.
    pub expected: Option<&'a CheckoutView>,
    /// Close with an edit, or close a checkout whose folder is gone.
    pub force: bool,
}

impl LocalOwnerRepository {
    /// Remove one checkout: every row of it, in one transaction.
    ///
    /// The working files stay, as in `fossil close`. The generation of the checkout
    /// goes into `g_storage.closed_generation`, which keeps the bound of the history.
    /// # Arguments
    /// * `checkout_id` - The checkout to close.
    /// * `request` - The view that the caller checked, and the force flag.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The registered root of the closed checkout.
    /// # Errors
    /// Refuses an unknown checkout, a view that changed since the caller read it, and
    /// every admission failure. Without `force` it refuses a checkout whose folder is
    /// gone. Without a view it refuses a checkout whose folder is still there. It also
    /// refuses the last checkout of a repository that holds a check-in other than its
    /// shared root; a task or a tag does not count.
    /// # Examples
    /// ```no_run
    /// async fn close(owner: &mut gossil::storage::LocalOwnerRepository, view: &gossil::storage::CheckoutView, limits: gossil::storage::AdmissionLimits) {
    ///     let request = gossil::storage::CloseRequest { expected: Some(view), force: false };
    ///     owner.close_checkout("work", request, limits).await.unwrap();
    /// }
    /// ```
    pub async fn close_checkout(
        &mut self,
        checkout_id: &str,
        request: CloseRequest<'_>,
        limits: AdmissionLimits,
    ) -> Result<PathBuf, StorageError> {
        check_id(checkout_id, limits)?;
        let mut budget = crate::storage::content::Budget::new(limits.content)?;
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            let (root, device, inode) = tx.registration(checkout_id).await?;
            let present = authenticate_registered_root(&root, &device, &inode).is_ok();
            match request.expected {
                Some(expected) => {
                    let now = tx
                        .read_checkout_view_budgeted(&self.principal, checkout_id, &mut budget)
                        .await?;
                    if &now != expected {
                        return Err(StorageError::state("close: the checkout changed"));
                    }
                }
                None if present => {
                    return Err(StorageError::state(format!(
                        "the folder of checkout {checkout_id} is still at {root}; run gos v close in that folder"
                    )));
                }
                None if !request.force => {
                    return Err(StorageError::state(format!(
                        "the folder of checkout {checkout_id}, {root}, is gone or moved, so its pending changes cannot be checked; run gos v close with --force to remove the checkout and its pending changes"
                    )));
                }
                None => {}
            }
            // Only a working copy that shows the newest check-in of a compartment records
            // the next one, until a commit can take in what another working copy recorded.
            // So close keeps the last working copy that shows a check-in of a compartment,
            // unless --force.
            if !request.force {
                let alone = tx
                    .query_bound(
                        "SELECT k.name FROM g_checkout_compartment c JOIN g_compartment k ON k.compartment_id=c.compartment_id WHERE c.checkout_id=?1 AND c.head IS NOT NULL AND NOT EXISTS(SELECT 1 FROM g_checkout_compartment o WHERE o.checkout_id<>?1 AND o.compartment_id=c.compartment_id AND o.head=c.head) ORDER BY k.name LIMIT 1",
                        vec![Value::Text(checkout_id.into())],
                    )
                    .await?;
                if let Some(row) = alone.first() {
                    let name = super::compartment_branch::text_cell(row)?;
                    return Err(StorageError::state(format!(
                        "close refuses checkout {checkout_id}: it is the only working copy that shows the newest check-in of the compartment {name}, and this build records the next check-in of a compartment only from such a working copy. Keep it open, or run gos v close with --force, after which no working copy can record a change of {name} until a later release takes check-ins of a compartment into a working copy"
                    )));
                }
            }
            let count = tx.checkout_inventory().await?;
            if count == 1 {
                let shared = tx.public_root().await?;
                let more = tx
                    .query_bound(
                        "SELECT EXISTS(SELECT 1 FROM event e JOIN blob b ON b.rid=e.objid WHERE e.type='ci' AND b.uuid<>?1)",
                        vec![Value::Text(shared)],
                    )
                    .await?;
                if more != vec![vec![Value::Integer(0)]] {
                    return Err(StorageError::state(
                        "cannot close the last checkout of a repository with history; open another checkout first",
                    ));
                }
            }
            // The generation of the closed checkout keeps bounding the walk of the
            // history, so it moves to `closed_generation` before its row goes.
            require_checkout_count_update(tx.execute_bound("UPDATE g_storage SET checkout_count=checkout_count-1,closed_generation=closed_generation+(SELECT generation FROM g_checkout WHERE checkout_id=?1) WHERE singleton=1 AND checkout_count=(SELECT count(*) FROM g_checkout) AND EXISTS(SELECT 1 FROM g_checkout WHERE checkout_id=?1)", vec![Value::Text(checkout_id.into())]).await?)?;
            for delete in CHECKOUT_DELETES {
                tx.execute_bound(delete, vec![Value::Text(checkout_id.into())])
                    .await?;
            }
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            Ok(PathBuf::from(root))
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }

    /// Bind a checkout whose folder moved, was restored or was made again to its new
    /// folder.
    ///
    /// It writes the new root, device and inode, and keeps every tracked row, so it
    /// loses nothing. The next status reads each file once, because the inodes and the
    /// times changed.
    /// # Arguments
    /// * `checkout_id` - The checkout that the locator in the folder names.
    /// * `root` - The folder that holds that locator.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The view of the checkout at its new root.
    /// # Errors
    /// Refuses a checkout whose registered folder is still there, because `root` is then
    /// a copy. Also refuses a root inside another checkout or holding one, and every
    /// admission failure.
    /// # Examples
    /// ```no_run
    /// async fn rebind(owner: &mut gossil::storage::LocalOwnerRepository, root: &std::path::Path, limits: gossil::storage::AdmissionLimits) {
    ///     let view = owner.rebind_checkout("work", root, limits).await.unwrap();
    ///     assert_eq!(view.checkout_id, "work");
    /// }
    /// ```
    pub async fn rebind_checkout(
        &mut self,
        checkout_id: &str,
        root: &Path,
        limits: AdmissionLimits,
    ) -> Result<CheckoutView, StorageError> {
        check_id(checkout_id, limits)?;
        let mut budget = crate::storage::content::Budget::new(limits.content)?;
        let (root, metadata) = real_directory(root, limits)?;
        // `real_directory` refuses a root that is not UTF-8, so this keeps every byte.
        let text = root.to_string_lossy().into_owned();
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            let (old, device, inode) = tx.registration(checkout_id).await?;
            if authenticate_registered_root(&old, &device, &inode).is_ok() {
                return Err(StorageError::state(format!(
                    "checkout {checkout_id} is still at {old}, so this folder is a copy; remove its .gossil folder and run gos v open --root . --checkout NEW to open it as a new checkout"
                )));
            }
            let others = tx
                .query_bound(
                    "SELECT CAST(c.checkout_id AS BLOB),CAST(c.root AS BLOB),CAST(o.root_device AS BLOB),CAST(o.root_inode AS BLOB) FROM g_checkout c JOIN g_checkout_owner o ON o.checkout_id=c.checkout_id WHERE c.checkout_id<>?1 ORDER BY c.checkout_id",
                    vec![Value::Text(checkout_id.into())],
                )
                .await?;
            for row in &others {
                let (id, other, _, _) = decode_registration_row(row)?;
                refuse_overlap(checkout_id, &root, &id, Path::new(&other))?;
            }
            // `registration` read both rows of the checkout in this transaction, so
            // each update changes one row.
            let id = || Value::Text(checkout_id.into());
            tx.execute_bound(
                "UPDATE g_checkout SET root=?1 WHERE checkout_id=?2",
                vec![Value::Text(text.clone()), id()],
            )
            .await?;
            tx.execute_bound(
                "UPDATE g_checkout_owner SET root_device=?1,root_inode=?2 WHERE checkout_id=?3",
                vec![
                    Value::Text(metadata.dev().to_string()),
                    Value::Text(metadata.ino().to_string()),
                    id(),
                ],
            )
            .await?;
            tx.execute_bound(
                "UPDATE g_project_binding SET root=?1 WHERE checkout_id=?2",
                vec![Value::Text(text.clone()), id()],
            )
            .await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            tx.read_checkout_view_budgeted(&self.principal, checkout_id, &mut budget)
                .await
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

impl LocalOwnerRepository {
    /// Say whether the repository holds a check-in other than its shared root.
    /// # Arguments
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// True when it holds one.
    /// # Errors
    /// Every admission failure.
    pub async fn has_history(&mut self, limits: AdmissionLimits) -> Result<bool, StorageError> {
        let mut budget = crate::storage::content::Budget::new(limits.content)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            let shared = tx.public_root().await?;
            let rows = tx
                .query_bound(
                    "SELECT EXISTS(SELECT 1 FROM event e JOIN blob b ON b.rid=e.objid WHERE e.type='ci' AND b.uuid<>?1)",
                    vec![Value::Text(shared)],
                )
                .await?;
            Ok(rows == vec![vec![Value::Integer(1)]])
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

impl WriteTransaction<'_> {
    /// Read the root, device and inode of one registration.
    /// # Arguments
    /// * `checkout_id` - The checkout.
    /// # Returns
    /// The registered root, device and inode.
    /// # Errors
    /// Refuses an unknown checkout, malformed rows and SQL failures.
    pub(super) async fn registration(
        &mut self,
        checkout_id: &str,
    ) -> Result<(String, String, String), StorageError> {
        let rows = self.query_bound("SELECT CAST(c.checkout_id AS BLOB),CAST(c.root AS BLOB),CAST(o.root_device AS BLOB),CAST(o.root_inode AS BLOB) FROM g_checkout c JOIN g_checkout_owner o ON o.checkout_id=c.checkout_id WHERE c.checkout_id=?1", vec![Value::Text(checkout_id.into())]).await?;
        let [row] = rows.as_slice() else {
            return Err(StorageError::state(format!(
                "checkout {checkout_id} is not registered in this repository"
            )));
        };
        let (_, root, device, inode) = decode_registration_row(row)?;
        Ok((root, device, inode))
    }
}
