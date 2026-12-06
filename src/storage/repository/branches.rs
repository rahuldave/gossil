//! List the branches of a repository, and name the branch of a checkout, for
//! `gos v branch list`, `branch current` and `branch info`.
//!
//! A branch is the value of the propagating tag `branch` of Fossil, as `fossil branch`
//! reads it from `tagxref`. The list follows the query of `branch.c` of Fossil. A
//! branch is closed when its newest check-in has the tag `closed`, and private when that
//! check-in is private. When both scopes hold a name, Gossil lists the name once for
//! each scope, and Fossil lists it once.
//!
//! The branch of the checkout is the branch of the combined head when that head is a
//! check-in of a private branch, and otherwise the branch of the shared head. A check-in
//! of the private line is not on a private branch, so beside the private line the
//! branch of the checkout is the shared branch of its shared head, such as `trunk`.
//!
//! Each subcommand runs the checks that every command runs, in one read snapshot. It
//! takes no write lock and changes nothing.
//!
//! ## Recommendations
//! Read a branch name of the command line through `branch_name`, so that the prefixes
//! `private:` and `shared:` work as they do for a version name.
use super::recorded_history::bounded_rows;
use super::update::{columns, text_value};
use super::version_name::{self, NameScope};
use super::{AdmissionLimits, LocalOwnerRepository, StorageError, Value};
use crate::storage::{WriteTransaction, content::Budget};

/// Which branches a list holds, by whether they are closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchState {
    /// Open branches only, the default of `fossil branch list`.
    Open,
    /// Closed branches only, for `-c`.
    Closed,
    /// Every branch, for `-a`.
    All,
}

/// One request of `branch list`.
#[derive(Clone, Copy, Debug)]
pub struct BranchListRequest<'a> {
    /// Which branches to list.
    pub state: BranchState,
    /// List only private branches, for `-p`.
    pub private_only: bool,
    /// List the most recently changed branch first, for `-t`.
    pub by_time: bool,
    /// Reverse the order, for `-r`.
    pub reverse: bool,
    /// List only the names that match this SQL `GLOB` pattern, as Fossil does.
    pub glob: Option<&'a str>,
}

/// One branch of a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchEntry {
    /// The name of the branch.
    pub name: String,
    /// True when its newest check-in is private.
    pub private: bool,
    /// True when it is the branch of the checkout.
    pub current: bool,
}

/// What `branch info` found for one name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchInfo {
    /// The branch has an open leaf.
    Open {
        /// The date of the leaf, as `YYYY-MM-DD HH:MM:SS` in UTC.
        date: String,
        /// The full hash of the leaf.
        hash: String,
    },
    /// No open leaf of the scope has the name.
    NotOpen,
}

/// Read a branch name of the command line, with its scope prefix.
/// # Arguments
/// * `name` - The name, with `private:` or `shared:` before it, or none.
/// # Returns
/// The name without its prefix, and the scope that the prefix selects.
/// # Errors
/// Refuses with status 69 a prefix other than `private:` and `shared:`, and with status
/// 1 an empty name and a name over 255 bytes.
pub(super) fn branch_name(name: &str) -> Result<(&str, NameScope), StorageError> {
    let (name, scope) = match name.split_once(':') {
        Some(("private", rest)) => (rest, NameScope::Private),
        Some(("shared", rest)) => (rest, NameScope::Shared),
        Some((prefix, _)) => {
            return Err(StorageError::unsupported(format!(
                "gossil: the prefix {prefix}: is not supported in this build; a branch name takes the prefix private: or shared:"
            )));
        }
        None => (name, NameScope::Either),
    };
    version_name::check_length(name)?;
    Ok((name, scope))
}

/// Give the order of a list, as `branch_prepare_list_query` of Fossil gives it.
/// # Arguments
/// * `request` - The request.
/// # Returns
/// The `ORDER BY` clause.
fn order(request: &BranchListRequest<'_>) -> &'static str {
    match (request.by_time, request.reverse) {
        (false, false) => " ORDER BY name COLLATE nocase,isprivate",
        (false, true) => " ORDER BY name COLLATE nocase DESC,isprivate DESC",
        // Fossil groups its rows by name, so two branches of the same time stay in the
        // order of their names, with or without -r.
        (true, false) => " ORDER BY -mtime,name,isprivate",
        (true, true) => " ORDER BY -mtime DESC,name,isprivate",
    }
}

/// The branches of each check-in, one row for each name and scope, as the temporary
/// table `tmp_brlist` of Fossil's `branch.c` holds them.
const BRANCHES: &str = "WITH brlist AS (SELECT tagxref.value AS name,max(event.mtime) AS mtime,EXISTS(SELECT 1 FROM tagxref AS tx WHERE tx.rid=tagxref.rid AND tx.tagid=(SELECT tagid FROM tag WHERE tagname='closed') AND tx.tagtype>0) AS isclosed,EXISTS(SELECT 1 FROM private WHERE rid=tagxref.rid) AS isprivate FROM tagxref,tag,event WHERE tagxref.tagid=tag.tagid AND tagxref.tagtype>0 AND tag.tagname='branch' AND event.objid=tagxref.rid GROUP BY 1,EXISTS(SELECT 1 FROM private WHERE rid=tagxref.rid)) SELECT CAST(name AS BLOB),isprivate FROM brlist WHERE ";

/// Read the branch of one check-in, from its `branch` tag.
/// # Arguments
/// * `tx` - The transaction.
/// * `hash` - The full hash of the check-in.
/// * `width` - The ceiling of one value.
/// * `work` - The operation ledger.
/// # Returns
/// The branch name and whether the check-in is private.
/// # Errors
/// Refuses a check-in with no branch, SQL failures and exhausted work.
async fn branch_of(
    tx: &mut WriteTransaction<'_>,
    hash: &str,
    width: usize,
    work: &mut Budget,
) -> Result<(String, bool), StorageError> {
    const SHAPE: &str = "checkout branch shape";
    let rows = bounded_rows(
        tx,
        "SELECT CAST(x.value AS BLOB),EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid) FROM blob b JOIN tagxref x ON x.rid=b.rid AND x.tagtype>0 JOIN tag t ON t.tagid=x.tagid AND t.tagname='branch' WHERE b.uuid=?1",
        vec![Value::Text(hash.into())],
        1,
        width,
        work,
    )
    .await?;
    let no_branch = || StorageError::state(format!("the checkout version {hash} has no branch"));
    let [name, flag] = columns(rows.first().ok_or_else(no_branch)?, SHAPE)?;
    Ok((text_value(name, SHAPE)?, *flag == Value::Integer(1)))
}

impl WriteTransaction<'_> {
    /// Give the branch of the checkout.
    ///
    /// The branch is that of the combined head when the head is a check-in of a private
    /// branch, and otherwise the branch of the shared head.
    /// # Arguments
    /// * `view` - The checkout.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The branch name, and whether it is the private scope of that name.
    /// # Errors
    /// Refuses a head with no branch, SQL failures and exhausted work.
    async fn checkout_branch(
        &mut self,
        view: &super::CheckoutView,
        width: usize,
        work: &mut Budget,
    ) -> Result<(String, bool), StorageError> {
        if let Some(combined) = &view.combined_head {
            let (name, private) = branch_of(self, combined, width, work).await?;
            // A check-in of the private line names its private line, which is not a
            // branch that a person works on.
            if private && !name.starts_with("gossil-private/") {
                return Ok((name, private));
            }
        }
        branch_of(self, &view.shared_head, width, work).await
    }
}

impl LocalOwnerRepository {
    /// Run one read of the branch commands in one snapshot, after the checks of each
    /// command and the admission of the checkout.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `read` - The read, which takes the transaction, the checkout and the ledger.
    /// # Returns
    /// What the read gives.
    /// # Errors
    /// The refusals of the checks and of the read.
    async fn branch_read<T>(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
        read: impl AsyncFnOnce(
            &mut WriteTransaction<'_>,
            super::CheckoutView,
            &mut Budget,
        ) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let (content, mut work, _) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            let view = tx
                .read_checkout_view_budgeted(&self.principal, checkout, &mut work)
                .await?;
            read(&mut tx, view, &mut work).await
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }

    /// List the branches of the repository, as `fossil branch list` does.
    /// # Arguments
    /// * `checkout` - The admitted checkout, whose branch the list marks.
    /// * `request` - Which branches, in which order.
    /// * `limits` - The ceilings of one row, and of the count of branches.
    /// # Returns
    /// The branches, in the order of the request.
    /// # Errors
    /// Refuses more branches than the ceiling of entries, a head with no branch, the
    /// checks of each command, SQL failures and exhausted work.
    /// # Examples
    /// ```no_run
    /// async fn open(owner: &mut gossil::storage::LocalOwnerRepository, limits: gossil::storage::AdmissionLimits) {
    ///     let request = gossil::storage::BranchListRequest {
    ///         state: gossil::storage::BranchState::Open,
    ///         private_only: false, by_time: false, reverse: false, glob: None,
    ///     };
    ///     let branches = owner.branch_list("work", request, limits).await.unwrap();
    ///     assert!(branches.iter().any(|branch| branch.name == "trunk"));
    /// }
    /// ```
    pub async fn branch_list(
        &mut self,
        checkout: &str,
        request: BranchListRequest<'_>,
        limits: AdmissionLimits,
    ) -> Result<Vec<BranchEntry>, StorageError> {
        const SHAPE: &str = "branch list shape";
        let width = limits.parser.input_bytes;
        let count = limits.parser.entries.max(1);
        self.branch_read(checkout, limits, async |tx, view, work| {
            let current = tx.checkout_branch(&view, width, work).await?;
            let mut sql = String::from(BRANCHES);
            sql.push_str(match request.state {
                BranchState::Open => "NOT isclosed",
                BranchState::Closed => "isclosed",
                BranchState::All => "1",
            });
            if request.private_only {
                sql.push_str(" AND isprivate");
            }
            let mut args = Vec::new();
            if let Some(glob) = request.glob {
                sql.push_str(" AND (name GLOB ?1)");
                args.push(Value::Text(glob.into()));
            }
            sql.push_str(order(&request));
            let rows = bounded_rows(tx, &sql, args, count, width, work).await?;
            rows.iter()
                .map(|row| {
                    let [name, flag] = columns(row, SHAPE)?;
                    let name = text_value(name, SHAPE)?;
                    let private = *flag == Value::Integer(1);
                    Ok(BranchEntry {
                        current: name == current.0 && private == current.1,
                        name,
                        private,
                    })
                })
                .collect()
        })
        .await
    }

    /// Name the branch of the checkout, as `fossil branch current` does.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `limits` - The ceilings of one row.
    /// # Returns
    /// The branch of the checkout.
    /// # Errors
    /// Refuses a head with no branch and the checks of each command.
    /// # Examples
    /// ```no_run
    /// async fn current(owner: &mut gossil::storage::LocalOwnerRepository, limits: gossil::storage::AdmissionLimits) {
    ///     assert_eq!(owner.branch_current("work", limits).await.unwrap(), "trunk");
    /// }
    /// ```
    pub async fn branch_current(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
    ) -> Result<String, StorageError> {
        let width = limits.parser.input_bytes;
        self.branch_read(checkout, limits, async |tx, view, work| {
            Ok(tx.checkout_branch(&view, width, work).await?.0)
        })
        .await
    }

    /// Say for each name whether it is an open branch, and give its open leaf, as
    /// `fossil branch info` does.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `names` - The names, each with `private:` or `shared:` before it, or none.
    /// * `limits` - The ceilings of one row.
    /// # Returns
    /// What each name selects, in order.
    /// # Errors
    /// Refuses a prefix other than `private:` and `shared:` with status 69, a plain name
    /// with an open leaf in both scopes, a name over 255 bytes, and the checks of each
    /// command.
    /// # Examples
    /// ```no_run
    /// async fn info(owner: &mut gossil::storage::LocalOwnerRepository, limits: gossil::storage::AdmissionLimits) {
    ///     let names = vec!["trunk".to_owned()];
    ///     let found = owner.branch_info("work", &names, limits).await.unwrap();
    ///     assert!(matches!(found[0], gossil::storage::BranchInfo::Open { .. }));
    /// }
    /// ```
    pub async fn branch_info(
        &mut self,
        checkout: &str,
        names: &[String],
        limits: AdmissionLimits,
    ) -> Result<Vec<BranchInfo>, StorageError> {
        let parsed = names
            .iter()
            .map(|name| branch_name(name))
            .collect::<Result<Vec<_>, _>>()?;
        let width = limits.parser.input_bytes;
        self.branch_read(checkout, limits, async |tx, _, work| {
            let mut found = Vec::with_capacity(parsed.len());
            for (name, scope) in &parsed {
                found.push(open_leaf(tx, name, *scope, width, work).await?);
            }
            Ok(found)
        })
        .await
    }
}

/// Find the open leaf of a branch, as `branch_is_open` of Fossil's `branch.c` does.
/// # Arguments
/// * `tx` - The transaction.
/// * `name` - The branch name.
/// * `scope` - The scope of its prefix.
/// * `width` - The ceiling of one value.
/// * `work` - The operation ledger.
/// # Returns
/// The open leaf, or [`BranchInfo::NotOpen`].
/// # Errors
/// Refuses a plain name with an open leaf in both scopes, and shows both prefixed
/// forms. Refuses SQL failures and exhausted work.
async fn open_leaf(
    tx: &mut WriteTransaction<'_>,
    name: &str,
    scope: NameScope,
    width: usize,
    work: &mut Budget,
) -> Result<BranchInfo, StorageError> {
    const SHAPE: &str = "branch info shape";
    let rows = bounded_rows(
        tx,
        "SELECT CAST(b.uuid AS BLOB),datetime(e.mtime),EXISTS(SELECT 1 FROM private p WHERE p.rid=ox.rid) AS priv FROM tagxref ox JOIN blob b ON b.rid=ox.rid JOIN event e ON e.objid=ox.rid WHERE ox.tagid=(SELECT tagid FROM tag WHERE tagname='branch') AND ox.tagtype=2 AND ox.value=?1 AND ox.rid IN leaf AND NOT EXISTS(SELECT 1 FROM tagxref ix WHERE ix.tagid=(SELECT tagid FROM tag WHERE tagname='closed') AND ix.tagtype=1 AND ox.rid=ix.rid) AND (?2=0 OR priv=?2-1) ORDER BY priv,ox.rid LIMIT 4",
        vec![
            Value::Text(name.into()),
            Value::Integer(match scope {
                NameScope::Either => 0,
                NameScope::Shared => 1,
                NameScope::Private => 2,
            }),
        ],
        4,
        width,
        work,
    )
    .await?;
    let mut leaves = Vec::with_capacity(rows.len());
    for row in &rows {
        let [hash, date, flag] = columns(row, SHAPE)?;
        leaves.push((
            text_value(hash, SHAPE)?,
            text_value(date, SHAPE)?,
            *flag == Value::Integer(1),
        ));
    }
    if leaves.iter().any(|leaf| leaf.2) && leaves.iter().any(|leaf| !leaf.2) {
        return Err(StorageError::state(format!(
            "the branch {name:?} is open in both scopes; give private:{name} or shared:{name}"
        )));
    }
    Ok(match leaves.into_iter().next() {
        Some((hash, date, _)) => BranchInfo::Open { date, hash },
        None => BranchInfo::NotOpen,
    })
}

#[cfg(test)]
mod tests {
    //! Check the parts that need no repository.
    use super::*;

    /// A branch name takes `private:` or `shared:`, and any other prefix exits 69.
    #[test]
    fn branch_names_take_the_two_scope_prefixes() {
        assert_eq!(branch_name("trunk").unwrap(), ("trunk", NameScope::Either));
        assert_eq!(
            branch_name("private:wip").unwrap(),
            ("wip", NameScope::Private)
        );
        assert_eq!(
            branch_name("shared:a:b").unwrap(),
            ("a:b", NameScope::Shared)
        );
        // A hash-like name and a keyword are names here.
        assert_eq!(branch_name("abcd").unwrap(), ("abcd", NameScope::Either));
        assert_eq!(branch_name("tip").unwrap(), ("tip", NameScope::Either));
        for name in ["tag:trunk", "teammate2:fix", "date:2026-01-01"] {
            assert!(
                crate::storage::unsupported(&branch_name(name).unwrap_err()),
                "{name}"
            );
        }
        for name in ["private:", "", &"x".repeat(256)] {
            let error = branch_name(name).unwrap_err();
            assert!(!crate::storage::unsupported(&error), "{name}");
            assert!(error.to_string().contains("1 to 255 bytes"), "{name}");
        }
    }

    /// The order is by name without case, or newest first with `-t`, and `-r` reverses it.
    #[test]
    fn the_order_follows_fossil() {
        let request = |by_time, reverse| BranchListRequest {
            state: BranchState::Open,
            private_only: false,
            by_time,
            reverse,
            glob: None,
        };
        assert_eq!(
            order(&request(false, false)),
            " ORDER BY name COLLATE nocase,isprivate"
        );
        assert_eq!(
            order(&request(false, true)),
            " ORDER BY name COLLATE nocase DESC,isprivate DESC"
        );
        assert_eq!(
            order(&request(true, false)),
            " ORDER BY -mtime,name,isprivate"
        );
        assert_eq!(
            order(&request(true, true)),
            " ORDER BY -mtime DESC,name,isprivate"
        );
    }
}
