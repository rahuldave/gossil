//! Read the paths that the compartments claim, for `gos v add`, `gos v commit` and
//! `gos v source add`.
//!
//! Each native compartment owns an ordered list of Fossil glob patterns, in the J field
//! `gossil_paths` of its private registry ticket (point t of the compartment addressing
//! amendment). A pattern of [`crate::compartment_paths::DEFAULT_PATTERNS`] that no
//! compartment holds claims its paths too, until a compartment holds it (point u).
//! [`crate::compartment_paths::Claims`] gives the claim of a path.
//!
//! No code branch may record a claimed path. Add tracks a new path that a native
//! compartment claims for that compartment, and commit records it on the private branch
//! `gossil-compartment/ID` of the compartment. Add leaves out a new path that only a
//! default pattern claims, and commit refuses a pending add of a code path that a pattern
//! claims. A path that a check-in already records stays on its branch when a later
//! pattern claims it (decision 4).
//!
//! The config row `gossil-agentic-glob` of Gossil 0.62.0 and before is gone. `gos v init`
//! no longer writes it, and each command refuses it, as the call of 2026-12-10 on open
//! question w of the amendment says. Catalog 15 keeps 0.62.0 away from a SQLite file of
//! this build.
//!
//! ## Recommendations
//! Read the claims only through [`WriteTransaction::path_claims`], so that add and commit
//! hold one rule.
use super::{AdmissionLimits, LocalOwnerRepository, StorageError, Value};
use crate::compartment_paths::{Claim, Claims};
use crate::storage::{WriteTransaction, content::Budget};

/// The pending adds of the code of one working copy: rows of no compartment that no
/// check-in records yet and that `rm`
/// did not mark.
const PENDING_ADDS: &str = "SELECT CAST(pathname AS BLOB) FROM g_vfile WHERE checkout_id=?1 AND rid=0 AND deleted=0 AND compartment IS NULL ORDER BY pathname";

/// Give the words that name the owner of a claim.
/// # Arguments
/// * `claim` - The claim.
/// # Returns
/// `the compartment NAME claims it with the pattern P`, or the words for a default
/// pattern that no compartment holds.
pub(crate) fn owner_words(claim: Claim<'_>) -> String {
    match claim.compartment {
        Some(name) => format!(
            "the compartment {name} claims it with the pattern {:?}",
            claim.pattern
        ),
        None => format!(
            "it matches the agent pattern {:?}, which no compartment holds yet",
            claim.pattern
        ),
    }
}

/// Give the words that say what to do about a claimed path in this build.
/// # Arguments
/// * `claim` - The claim.
/// # Returns
/// The words for a compartment, or for a default pattern that no compartment holds.
pub(crate) fn next_words(claim: Claim<'_>) -> &'static str {
    match claim.compartment {
        Some(_) => {
            "Gossil records the working files of a compartment on the private branch of that compartment, so add such a path with gos v add, which tracks it for that compartment"
        }
        None => {
            "Gossil keeps such working files out of every branch until a compartment holds the pattern: gos i init makes the compartment agent with the four agent patterns, and gos v compartment new NAME --path PATTERN makes another"
        }
    }
}

impl WriteTransaction<'_> {
    /// Read the paths that the compartments claim.
    /// # Arguments
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The claims of each native compartment, then the default patterns that no
    /// compartment holds.
    /// # Errors
    /// Refuses a native compartment whose ticket row holds no valid list, exhausted
    /// ceilings and SQL failures. A refusal stops the command, so Gossil never takes the
    /// paths of a compartment that it cannot read as code paths.
    pub(super) async fn path_claims(&mut self, work: &mut Budget) -> Result<Claims, StorageError> {
        let lists = self.native_claims(work).await?;
        Claims::with_ids(&lists).map_err(StorageError::state)
    }

    /// Refuse a pending add of a path that a compartment claims.
    ///
    /// A pending add has no check-in yet, so decision 4 does not keep it on the code
    /// branch, and a commit of it on `trunk` would make it public. An add made before a
    /// compartment took the pattern leaves one.
    /// # Arguments
    /// * `checkout` - The working copy.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Success when no pending add is claimed.
    /// # Errors
    /// Refuses the first claimed pending add by its path, with `gos v rm`, and the
    /// refusals of [`Self::path_claims`].
    pub(super) async fn refuse_claimed_adds(
        &mut self,
        checkout: &str,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let rows = self
            .query_bound(PENDING_ADDS, vec![Value::Text(checkout.into())])
            .await?;
        if rows.is_empty() {
            return Ok(());
        }
        let claims = self.path_claims(work).await?;
        // The query casts each path to a blob, and `pathname` is never NULL.
        for bytes in rows.iter().flatten().filter_map(Value::as_blob) {
            work.charge_decoded(bytes.len())?;
            let path = String::from_utf8_lossy(bytes);
            // The rule of add: a pattern claims the path, or one of its folders.
            if let Some(claim) = claims.named(&path, false).map_err(StorageError::state)? {
                return Err(StorageError::state(format!(
                    "commit refuses the pending add {path:?}: {}. A commit would record it on the code branch of this working copy, where a push makes it public. {}. Run gos v rm --path {path:?} to drop the add, which keeps the working file",
                    owner_words(claim),
                    next_words(claim)
                )));
            }
        }
        Ok(())
    }
}

impl LocalOwnerRepository {
    /// Give every pattern that claims a path, each once. The patterns of each native
    /// compartment come first, then the default patterns that no compartment holds.
    ///
    /// The read runs the checks of every command first, in one read transaction, and
    /// changes nothing. `gos v source add` and `gos v change hooks install` print the
    /// patterns as lines of `.git/info/exclude`.
    /// # Arguments
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The patterns of each native compartment in the order of the names, then each
    /// default pattern that no compartment holds. The IDs of the compartments are random,
    /// so the order of the names keeps the output the same in each run.
    /// # Errors
    /// Gives each refusal of the admission and of `WriteTransaction::path_claims`.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, LocalOwnerRepository, StorageError};
    /// async fn lines(owner: &mut LocalOwnerRepository, limits: AdmissionLimits)
    ///     -> Result<Vec<String>, StorageError> {
    ///     owner.claimed_patterns(limits).await
    /// }
    /// ```
    pub async fn claimed_patterns(
        &mut self,
        limits: AdmissionLimits,
    ) -> Result<Vec<String>, StorageError> {
        let mut budget = Budget::new(limits.content)?;
        super::ParseWork::new(limits.parser)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            let mut lists = tx.native_claims(&mut budget).await?;
            lists.sort_by(|a, b| a.1.cmp(&b.1));
            let claims = Claims::with_ids(&lists).map_err(StorageError::state)?;
            Ok(claims.patterns().into_iter().map(str::to_owned).collect())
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

    /// The words of a claim name the compartment and the pattern, and for a default
    /// pattern that no compartment holds, the commands that make one.
    #[test]
    fn the_words_name_the_owner_and_the_way_on() {
        let held = Claim {
            compartment: Some("agent"),
            id: None,
            pattern: ".claude/*",
        };
        assert_eq!(
            owner_words(held),
            "the compartment agent claims it with the pattern \".claude/*\""
        );
        assert!(next_words(held).contains("tracks it for that compartment"));
        let free = Claim {
            compartment: None,
            id: None,
            pattern: ".jlog/*",
        };
        assert!(owner_words(free).contains("which no compartment holds yet"));
        assert!(next_words(free).contains("gos i init"));
    }
}
