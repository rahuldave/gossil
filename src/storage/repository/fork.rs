//! Start a branch at a version and register a new working copy of it, for `gos v fork`.
//!
//! The fork does the work of `gos v branch new NAME VERSION` and of the registration of
//! `gos v open --root DIR`, in one write transaction. It takes only a new or empty folder,
//! so the binding rule of the restore guard writes nothing. It registers the new working
//! copy at the shared root, and writes the first check-in of the branch through the writer
//! of `branch new`. The check-in counts in the generation of the new working copy. The
//! working copy where the fork runs keeps every row.
//!
//! When the SQLite file holds exactly one live Gest project, the transaction binds the new
//! working copy to it, as `gos i init` there would. The CLI then publishes the locator,
//! and moves the new working copy to the check-in with the update of `open`, which takes
//! each compartment to the paired C.
//!
//! The fork writes no C and no new kind of artifact, so the proof of the build admits what
//! it writes without a new rule. The design is the section "`fork`" of
//! `compartment-branches-amendment.md` of the specification.
//!
//! ## Recommendations
//! Keep the writer of the first check-in shared with `branch new`, so a fork writes no
//! other bytes than `branch new` writes.
use super::checkout::{check_id, real_directory};
use super::private_branch::FirstCheckIn;
use super::recorded_history::bounded_scalar;
use super::update::{Line, ensure};
use super::version_name;
use super::{AdmissionLimits, CheckoutView, LocalOwnerRepository, StorageError};
use libsql::Value;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// One request of `gos v fork`.
#[derive(Clone, Copy, Debug)]
pub struct ForkRequest<'a> {
    /// The view of the working copy where the fork runs, which the command read before.
    pub expected: &'a CheckoutView,
    /// The version name of the start, read in that working copy, or `None` for its head.
    pub version: Option<&'a str>,
    /// The name of the new branch.
    pub name: &'a str,
    /// The ID of the new working copy.
    pub checkout_id: &'a str,
    /// True when the command line gave the ID with `--checkout`, false when it is NAME.
    pub id_given: bool,
    /// The folder of the new working copy, which must exist.
    pub root: &'a Path,
    /// True for a shared branch, whose first check-in is public.
    pub shared: bool,
    /// The user of the new check-in.
    pub actor: &'a [u8],
    /// Its native date token. The command does not read it when `clock` is set.
    pub date: &'a [u8],
    /// Date the check-in by the clock in the write transaction, in place of `date`.
    pub clock: Option<super::ClockDate>,
    /// The path ceilings of one working copy, which the version must meet.
    pub tracking: super::TrackingLimits,
}

/// What `gos v fork` wrote in its one transaction.
#[derive(Clone, Debug)]
pub struct ForkOutcome {
    /// The full hash of the first check-in of the new branch.
    pub hash: String,
    /// The new working copy, registered at the shared root.
    pub view: CheckoutView,
    /// The notes of a point whose member C differs from the paired C of its code member.
    pub notes: Vec<String>,
    /// The Gest ID of the project that the new working copy shares, or `None` when the
    /// SQLite file holds no live project, or more than one.
    pub project: Option<String>,
}

/// Refuse a folder that holds an entry.
///
/// The refusal names the entry that the check by descriptor found. With no name, it says
/// that an entry appeared after that check, which the rule of the guard found.
/// # Arguments
/// * `root` - The folder.
/// * `name` - The entry that the check found, if any.
/// # Returns
/// The refusal.
fn refuse_entry(root: &Path, name: Option<&[u8]>) -> StorageError {
    StorageError::state(match name {
        Some(name) => format!(
            "fork refuses --root {}: the folder holds {:?}, and a fork takes only a new or empty folder; nothing was changed",
            root.display(),
            String::from_utf8_lossy(name)
        ),
        None => format!(
            "fork refuses --root {}: an entry appeared in the folder, and a fork takes only a new or empty folder; nothing was changed",
            root.display()
        ),
    })
}

impl LocalOwnerRepository {
    /// Start the branch NAME at a version and register a new working copy at DIR, in one
    /// write transaction.
    ///
    /// The transaction checks that DIR holds no entry other than `.gossil`, registers the
    /// new working copy at the shared root, and writes the first check-in of NAME as
    /// `branch new` does. For that check-in it adds 1 to the generation of the new working
    /// copy, as `branch new` adds 1 to the generation of its working copy. When the SQLite
    /// file holds exactly one live Gest project, it binds the new working copy to it, as
    /// `gos i init` there would. The working copy where the fork runs keeps every row. Each
    /// refusal rolls the whole transaction back.
    /// # Arguments
    /// * `checkout` - The admitted working copy where the fork runs.
    /// * `request` - The version, the name, the new ID, the folder, the scope, the user
    ///   and the date.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The hash of the first check-in, the new working copy at the shared root, the notes
    /// of a point, and the project that the new working copy shares.
    /// # Errors
    /// Refuses an ID that is not valid or that a registration holds, naming `--checkout`
    /// when the ID is NAME. Refuses a folder that holds an entry other than `.gossil` or
    /// overlaps a registered working copy. Refuses a version that names no version of the
    /// code or that `update` refuses, a point with no one check-in of the code, and the
    /// refusals of `branch new`. A shared fork also refuses while the restore guard stands.
    pub async fn fork_checkout(
        &mut self,
        checkout: &str,
        request: ForkRequest<'_>,
        limits: AdmissionLimits,
    ) -> Result<ForkOutcome, StorageError> {
        let refuse_id = |why: &str| {
            StorageError::state(if request.id_given {
                format!(
                    "fork refuses the checkout ID {:?}: {why}; nothing was changed",
                    request.checkout_id
                )
            } else {
                format!(
                    "fork names the new working copy {:?} after the branch, and {why}; give another ID with --checkout ID; nothing was changed",
                    request.checkout_id
                )
            })
        };
        check_id(request.checkout_id, limits)
            .map_err(|_| refuse_id("an ID has 1 to 1024 bytes and no NUL"))?;
        let (root, metadata) = real_directory(request.root, limits)?;
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let width = limits.parser.input_bytes;
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            let before = tx
                .read_checkout_view_budgeted(&self.principal, checkout, &mut work)
                .await?;
            ensure(&before == request.expected, "fork checkout changed")?;
            tx.require_recording_empty_tables().await?;
            tx.require_ready_checkout(checkout).await?;
            let line = Line::read(&mut tx, &self.principal, checkout, limits, &mut work, &mut parse)
                .await?;
            // `point:PREFIX` names the code member of the point, as `update point:PREFIX`
            // moves the code there in Gossil alone.
            let mut point = None;
            let name = match request.version {
                None => None,
                Some(given) => match given.strip_prefix(version_name::POINT) {
                    Some(prefix) => {
                        let found = tx
                            .point_version(&version_name::point_prefix(prefix)?, &mut work)
                            .await?;
                        let [hash] = found.code.as_slice() else {
                            return Err(StorageError::state(format!(
                                "fork {}: the point names no one check-in of the code, so the fork has no version of the code to start from. To look at its notes, run gos v cat -r {} --compartment NAME --path PATH; nothing was changed",
                                found.address, found.address
                            )));
                        };
                        let hash = hash.clone();
                        point = Some(found);
                        Some(hash)
                    }
                    None => Some(given.to_owned()),
                },
            };
            let index = match &name {
                None => line.current,
                Some(name) => line.select(&mut tx, Some(name), width, &mut work).await?,
            };
            let basis = line.versions[index].hash.clone();
            // The fork refuses a version that no working copy can show, by the rule of
            // `update`, before it writes a branch that no update could open.
            let version = line
                .version(&mut tx, &self.principal, index, limits, &mut work, &mut parse)
                .await?;
            tx.refuse_unshowable("fork", &version, Some(request.tracking))
                .await?;
            // A shared fork refuses while the guard stands, as each public write does.
            if request.shared {
                tx.refuse_restore_guard().await?;
            }
            let taken = bounded_scalar(
                &mut tx,
                "SELECT count(*) FROM g_checkout WHERE checkout_id=?1",
                vec![Value::Text(request.checkout_id.into())],
                &mut work,
            )
            .await?;
            if taken != 0 {
                return Err(refuse_id("another working copy has that ID"));
            }
            // A fork takes only a new or empty folder, so it never writes the restore guard
            // and the update of `open` meets nothing in the folder. The CLI checked the
            // folder before it made `.gossil`; the transaction checks it again by
            // descriptor, so an entry that appeared since then refuses here.
            let opened = super::tracking::capture::open_root(&root, metadata.dev(), metadata.ino())?;
            if let Some(name) = super::tracking::capture::first_entry(&opened, &[b".gossil"])? {
                return Err(refuse_entry(&root, Some(&name)));
            }
            let guarded = tx
                .insert_registration(&self.principal, request.checkout_id, &root, &metadata, width)
                .await?;
            // The rule of the guard reads the folder once more; an entry that appeared
            // after the check above refuses the same way.
            (!guarded).then_some(()).ok_or(refuse_entry(&root, None))?;
            // The new working copy shares the one live project, as `gos i init` there
            // would bind it, so its issue commands work at once. A refusal below rolls the
            // binding back with the registration.
            let project = tx
                .bind_one_live_project(request.checkout_id, &mut work)
                .await?;
            let hash = tx
                .write_branch_first(
                    &self.principal,
                    &line.walk,
                    &basis,
                    FirstCheckIn {
                        name: request.name,
                        actor: request.actor,
                        date: request.date,
                        clock: request.clock,
                        shared: request.shared,
                    },
                    limits,
                    &mut work,
                    &mut parse,
                )
                .await?;
            // The check-in counts in the generation of the new working copy.
            let fresh = tx
                .read_checkout_view_budgeted(&self.principal, request.checkout_id, &mut work)
                .await?;
            tx.advance_branch_counters(request.checkout_id, &fresh, &mut work)
                .await?;
            let mut notes = Vec::new();
            if let Some(point) = &point {
                let rid = bounded_scalar(
                    &mut tx,
                    "SELECT rid FROM blob WHERE uuid=?1",
                    vec![Value::Text(basis.clone())],
                    &mut work,
                )
                .await?;
                for member in &point.checkins {
                    let paired = tx
                        .paired_c(&member.compartment, (rid, &basis), i64::MAX, &mut work)
                        .await?;
                    if paired.as_ref().map(|(_, hash)| hash) != Some(&member.hash) {
                        notes.push(format!(
                            "the point {} names the check-in {} of the compartment {}, and its code member has other notes, which the new working copy shows. To look at the notes of the point, run gos v cat -r {} --compartment {} --path PATH; to bring them onto the new branch, run gos v revert -r {} --compartment {} in the new working copy",
                            point.address, member.hash, member.name, point.address, member.name, point.address, member.name
                        ));
                    }
                }
            }
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            let view = tx
                .read_checkout_view_budgeted(&self.principal, request.checkout_id, &mut work)
                .await?;
            Ok(ForkOutcome {
                hash,
                view,
                notes,
                project,
            })
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::MetadataExt;

    /// The check of the transaction reads the folder by its descriptor, skips `.gossil`,
    /// and names the first other entry.
    #[test]
    fn the_check_of_the_folder_skips_only_gossil() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let first = |root: &std::path::Path| {
            let meta = std::fs::metadata(root).unwrap();
            let opened =
                super::super::tracking::capture::open_root(root, meta.dev(), meta.ino()).unwrap();
            super::super::tracking::capture::first_entry(&opened, &[b".gossil"]).unwrap()
        };
        assert_eq!(first(&root), None);
        std::fs::create_dir(root.join(".gossil")).unwrap();
        assert_eq!(first(&root), None);
        std::fs::write(root.join("late"), "x").unwrap();
        assert_eq!(first(&root), Some(b"late".to_vec()));
    }

    /// The refusal names the entry that the check found, or an entry that appeared after it.
    #[test]
    fn the_refusal_of_an_entry_names_it() {
        let root = std::path::Path::new("/d");
        assert_eq!(
            super::refuse_entry(root, Some(b"late")).to_string(),
            "fork refuses --root /d: the folder holds \"late\", and a fork takes only a new or empty folder; nothing was changed"
        );
        assert!(
            super::refuse_entry(root, None)
                .to_string()
                .contains("an entry appeared in the folder")
        );
    }
}
