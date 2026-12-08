//! Find the default user of a checkout, and set it, as Fossil's `user_select` and
//! `fossil user default` do.
//!
//! A command that writes an artifact names its user with `--user`. Without it, the
//! command takes the first of these, in the order of Fossil's `user_select`:
//!
//! 1. The default user of the checkout, the row `default-user` of `g_vvar`. Fossil
//!    keeps it in the table `vvar` of the checkout database.
//! 2. The default user of the repository, the row `default-user` of `config`, which
//!    `fossil user default -R REPO NAME` writes.
//! 3. The first of the environment variables that the caller names, such as
//!    `GOSSIL_USER`, `FOSSIL_USER`, `USER`, `LOGNAME` and `USERNAME`, whose value is a
//!    login of the table `user`. Fossil skips a name that the table lacks, and so does
//!    Gossil.
//!
//! Fossil also requires the stored defaults to be logins of the table `user`. Gossil
//! takes them as they are, as it takes `--user`, because it has no `user new`.
//!
//! ## Recommendations
//! Read the default through [`LocalOwnerRepository::default_user`], and change it only
//! through [`LocalOwnerRepository::set_default_user`].
use super::{
    AdmissionLimits, LocalOwnerRepository, ParseWork, StorageError, Value,
    recorded_history::bounded_rows,
};
use crate::storage::content::Budget;

/// The name of the row of `g_vvar` and of `config` that holds a default user.
pub(super) const DEFAULT_USER: &str = "default-user";

/// The most bytes of a default user, the ceiling of `--user`.
const USER_BYTES: usize = 4096;

/// Where the default user came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserSource {
    /// The row `default-user` of the checkout, which `gos v user default NAME` writes.
    Checkout,
    /// The row `default-user` of `config`, which `fossil user default -R REPO NAME`
    /// writes.
    Repository,
    /// The environment variable of this name.
    Environment(String),
}

impl UserSource {
    /// Say where the user came from, in the words of `fossil user default -v`.
    /// # Returns
    /// `local check-out`, `repository` or the name of the variable.
    pub fn words(&self) -> &str {
        match self {
            Self::Checkout => "local check-out",
            Self::Repository => "repository",
            Self::Environment(name) => name,
        }
    }
}

/// Check the value of a stored default user.
/// # Arguments
/// * `row` - The one value of the row.
/// # Returns
/// The user.
/// # Errors
/// Refuses a value that is not text, that is empty, longer than [`USER_BYTES`] or
/// holds a NUL.
fn user_value(row: &[Value]) -> Result<String, StorageError> {
    match row {
        [Value::Text(name)]
            if !name.is_empty() && name.len() <= USER_BYTES && !name.contains('\0') =>
        {
            Ok(name.clone())
        }
        _ => Err(StorageError::state("default user invalid")),
    }
}

/// Take the row `default-user` out of the `name,value` rows of `g_vvar` of a checkout,
/// after it checks its value, so that admission compares the other rows by its usual rule.
/// # Arguments
/// * `vars` - The rows of the checkout, each a name and a value.
/// # Returns
/// The other rows, in their order.
/// # Errors
/// Refuses a default user whose value [`user_value`] refuses.
pub(super) fn without_default_user(
    mut vars: Vec<Vec<Value>>,
) -> Result<Vec<Vec<Value>>, StorageError> {
    let name = Value::Text(DEFAULT_USER.into());
    if let Some(index) = vars.iter().position(|row| row.first() == Some(&name)) {
        let row = vars.remove(index);
        user_value(row.get(1..).unwrap_or_default())?;
    }
    Ok(vars)
}

impl LocalOwnerRepository {
    /// Find the default user of a checkout, in the order of Fossil's `user_select`.
    ///
    /// The read runs the checks of every command first, in one read transaction, and
    /// changes nothing.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `environment` - Each environment variable to try, in order, with its value.
    ///   An empty value is skipped.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The user and where it came from, or `None` when no source gives one.
    /// # Errors
    /// Gives each refusal of the admission, an invalid stored default, and SQL
    /// failures.
    pub async fn default_user(
        &mut self,
        checkout: &str,
        environment: &[(&str, String)],
        limits: AdmissionLimits,
    ) -> Result<Option<(String, UserSource)>, StorageError> {
        let mut budget = Budget::new(limits.content)?;
        ParseWork::new(limits.parser)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            tx.read_checkout_view_budgeted(&self.principal, checkout, &mut budget)
                .await?;
            let local = bounded_rows(
                &mut tx,
                "SELECT value FROM g_vvar WHERE checkout_id=?1 AND name=?2",
                vec![
                    Value::Text(checkout.into()),
                    Value::Text(DEFAULT_USER.into()),
                ],
                1,
                USER_BYTES + 64,
                &mut budget,
            )
            .await?;
            if let Some(row) = local.first() {
                return Ok(Some((user_value(row)?, UserSource::Checkout)));
            }
            // Fossil keeps any text here; a value that is not a name is skipped.
            let repository = bounded_rows(
                &mut tx,
                "SELECT CAST(value AS TEXT) FROM config WHERE name=?1",
                vec![Value::Text(DEFAULT_USER.into())],
                1,
                USER_BYTES + 64,
                &mut budget,
            )
            .await?;
            if let Some(name) = repository.first().and_then(|row| user_value(row).ok()) {
                return Ok(Some((name, UserSource::Repository)));
            }
            for (variable, value) in environment {
                if value.is_empty() || value.len() > USER_BYTES || value.contains('\0') {
                    continue;
                }
                let known = tx
                    .query_bound(
                        "SELECT EXISTS(SELECT 1 FROM user WHERE login=?1)",
                        vec![Value::Text(value.clone())],
                    )
                    .await?;
                if known == vec![vec![Value::Integer(1)]] {
                    return Ok(Some((
                        value.clone(),
                        UserSource::Environment((*variable).to_owned()),
                    )));
                }
            }
            Ok(None)
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }

    /// Set or clear the default user of a checkout, as `fossil user default NAME` does
    /// in a checkout.
    ///
    /// The change runs as a write, after the checks of every write. It writes the row
    /// `default-user` of `g_vvar` of the checkout, or drops it for `None`.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `user` - The new default user, or `None` to clear it.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// Success after the change.
    /// # Errors
    /// Refuses an empty name, a name longer than 4096 bytes or with a NUL, each
    /// refusal of a write, and SQL failures. A refusal changes nothing.
    pub async fn set_default_user(
        &mut self,
        checkout: &str,
        user: Option<&str>,
        limits: AdmissionLimits,
    ) -> Result<(), StorageError> {
        if let Some(name) = user {
            user_value(&[Value::Text(name.to_owned())]).map_err(|_| {
                StorageError::state("a default user must be 1 to 4096 bytes, with no NUL")
            })?;
        }
        let mut budget = Budget::new(limits.content)?;
        ParseWork::new(limits.parser)?;
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            tx.read_checkout_view_budgeted(&self.principal, checkout, &mut budget)
                .await?;
            tx.execute_bound(
                "DELETE FROM g_vvar WHERE checkout_id=?1 AND name=?2",
                vec![
                    Value::Text(checkout.into()),
                    Value::Text(DEFAULT_USER.into()),
                ],
            )
            .await?;
            if let Some(name) = user {
                tx.execute_bound(
                    "INSERT INTO g_vvar(checkout_id,name,value) VALUES(?1,?2,?3)",
                    vec![
                        Value::Text(checkout.into()),
                        Value::Text(DEFAULT_USER.into()),
                        Value::Text(name.to_owned()),
                    ],
                )
                .await?;
            }
            // The next write admits the row; check it now, in the same transaction.
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            Ok(())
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

    /// A stored default user is non-empty text of at most 4096 bytes, with no NUL, and
    /// admission takes its row out of the checkout keys.
    #[test]
    fn a_stored_default_user_is_checked_and_taken_out() {
        assert_eq!(user_value(&[Value::Text("ann".into())]).unwrap(), "ann");
        for bad in [
            Value::Text(String::new()),
            Value::Text("a\0b".into()),
            Value::Text("u".repeat(USER_BYTES + 1)),
            Value::Integer(1),
            Value::Null,
        ] {
            assert!(user_value(&[bad]).is_err());
        }
        assert!(user_value(&[]).is_err());
        let row = |name: &str, value: Value| vec![Value::Text(name.into()), value];
        let vars = vec![
            row("checkout", Value::Text("1".into())),
            row(DEFAULT_USER, Value::Text("ann".into())),
        ];
        assert_eq!(
            without_default_user(vars).unwrap(),
            vec![row("checkout", Value::Text("1".into()))]
        );
        assert!(without_default_user(vec![row(DEFAULT_USER, Value::Null)]).is_err());
        assert_eq!(UserSource::Checkout.words(), "local check-out");
        assert_eq!(UserSource::Repository.words(), "repository");
        assert_eq!(UserSource::Environment("USER".into()).words(), "USER");
    }
}
