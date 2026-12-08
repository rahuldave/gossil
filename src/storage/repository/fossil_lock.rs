//! Read, add and drop the lock against stock Fossil, for `info`, `lock` and `unlock`.
//!
//! The lock is the one trigger of [`crate::storage::schema`] that makes stock Fossil
//! refuse the file as `not a valid repository`. A repository is unlocked when
//! `gos v init` makes it. The catalog admits the file with the trigger and without
//! it, and refuses every other trigger.
//!
//! ## Recommendations
//! Change the lock only through [`LocalOwnerRepository::set_fossil_lock`], which runs
//! the checks of every write before and the catalog check after the change.
use super::{AdmissionLimits, LocalOwnerRepository, ParseWork, StorageError, Value};
use crate::storage::{
    content::Budget,
    schema::{FOSSIL_LOCK, FOSSIL_LOCKED, FOSSIL_UNLOCK},
};

/// Whether the repository file holds the lock against stock Fossil.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FossilLock {
    /// Stock Fossil refuses each command that opens the file as a repository.
    Locked,
    /// Stock Fossil opens the file. `gos v init` makes a file in this state.
    Unlocked,
}

impl FossilLock {
    /// Give the word of the state, as `info` prints it.
    /// # Returns
    /// `locked` or `unlocked`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Locked => "locked",
            Self::Unlocked => "unlocked",
        }
    }
}

/// Map the count of triggers named `user` to the state of the lock.
/// # Arguments
/// * `rows` - The rows of [`FOSSIL_LOCKED`].
/// # Returns
/// The state for the count 0 or 1.
/// # Errors
/// Refuses each other result. The catalog check admits no other count, so only a
/// change of the file between the two reads gives one.
fn lock_state(rows: &[Vec<Value>]) -> Result<FossilLock, StorageError> {
    match rows {
        [row] if row.as_slice() == [Value::Integer(1)] => Ok(FossilLock::Locked),
        [row] if row.as_slice() == [Value::Integer(0)] => Ok(FossilLock::Unlocked),
        _ => Err(StorageError::state("corrupt lock against stock Fossil")),
    }
}

impl LocalOwnerRepository {
    /// Read whether the repository holds the lock against stock Fossil.
    ///
    /// The read runs the checks of every command first, in one read transaction, and
    /// changes nothing.
    /// # Arguments
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The state of the lock.
    /// # Errors
    /// Gives each refusal of the admission, and SQL failures.
    pub async fn fossil_lock(
        &mut self,
        limits: AdmissionLimits,
    ) -> Result<FossilLock, StorageError> {
        let mut budget = Budget::new(limits.content)?;
        ParseWork::new(limits.parser)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            lock_state(&tx.query_bound(FOSSIL_LOCKED, vec![]).await?)
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }

    /// Add or drop the lock against stock Fossil.
    ///
    /// The change runs as a write. It first runs the checks of every write, which
    /// admit what stock Fossil added since the last write of Gossil, or refuse it.
    /// It then adds or drops the one trigger, and checks the catalog again, in the
    /// same transaction. A repository that is already in `state` is left as it is.
    /// The change writes no artifact and no receive record, so it moves no mark of
    /// what stock Fossil added.
    /// # Arguments
    /// * `state` - The state that the repository must have after the call.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// True when the call changed the state, and false when the repository was already
    /// in `state`.
    /// # Errors
    /// Gives each refusal of a write, a catalog that the change leaves unadmitted, and
    /// SQL failures. A refusal changes nothing.
    pub async fn set_fossil_lock(
        &mut self,
        state: FossilLock,
        limits: AdmissionLimits,
    ) -> Result<bool, StorageError> {
        let mut budget = Budget::new(limits.content)?;
        ParseWork::new(limits.parser)?;
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            if lock_state(&tx.query_bound(FOSSIL_LOCKED, vec![]).await?)? == state {
                return Ok(false);
            }
            let change = match state {
                FossilLock::Locked => FOSSIL_LOCK,
                FossilLock::Unlocked => FOSSIL_UNLOCK,
            };
            tx.execute_bound(change, vec![]).await?;
            tx.validate_catalog().await?;
            let changed = lock_state(&tx.query_bound(FOSSIL_LOCKED, vec![]).await?)? == state;
            changed.then_some(true).ok_or(StorageError::state(
                "the lock against stock Fossil did not change",
            ))
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the counts 0 and 1 name a state.
    #[test]
    fn the_count_of_the_trigger_names_the_state() {
        assert_eq!(
            lock_state(&[vec![Value::Integer(1)]]).unwrap(),
            FossilLock::Locked
        );
        assert_eq!(
            lock_state(&[vec![Value::Integer(0)]]).unwrap(),
            FossilLock::Unlocked
        );
        for rows in [
            vec![],
            vec![vec![Value::Integer(2)]],
            vec![vec![Value::Text("1".into())]],
            vec![vec![Value::Integer(1)], vec![Value::Integer(1)]],
        ] {
            assert!(lock_state(&rows).is_err());
        }
        assert_eq!(FossilLock::Locked.word(), "locked");
        assert_eq!(FossilLock::Unlocked.word(), "unlocked");
    }
}
