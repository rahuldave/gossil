//! List the branches of a repository, and name the branch of a checkout, for
//! `gos v branch list`, `branch current` and `branch info`.
//!
//! A branch is the value of the propagating tag `branch` of Fossil, as `fossil branch`
//! reads it from `tagxref`. The list follows the query of `branch.c` of Fossil. A
//! branch is closed when its newest check-in has the tag `closed`, and private when that
//! check-in is private. When both scopes hold a leaf of a name, Gossil lists the name
//! once for each scope, and Fossil lists it once. A scope that holds check-ins of a
//! name and no leaf of it, as after a stock `fossil publish` of a private leaf, gives
//! no row.
//!
//! The branch of the checkout is the branch of its one head, a check-in of a shared or
//! a private branch, or `trunk` at the shared root.
//!
//! Each subcommand runs the checks that every command runs, in one read snapshot. It
//! takes no write lock and changes nothing.
//!
//! The module also holds the config rows `gossil-branch:NAME`, which record that a
//! branch other than `trunk` is shared. A commit writes one through
//! `record_shared_branch`, and the rule of the public artifacts checks them through
//! `refuse_branch_rows`, in `verify` and in each write.
//!
//! ## Recommendations
//! Read a branch name of the command line through `branch_name`, so that the prefixes
//! `private:` and `shared:` work as they do for a version name.
use super::recorded_history::{bounded_rows, charge_retained_text, validate_retained_rows};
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
///
/// A scope of a name gives a row only when it holds a leaf of that name. After a stock
/// `fossil publish` of the leaf of a private branch, the private check-ins before it
/// hold no leaf, so the branch is listed once, as Fossil lists it.
const BRANCHES: &str = "WITH brlist AS (SELECT tagxref.value AS name,max(event.mtime) AS mtime,EXISTS(SELECT 1 FROM tagxref AS tx WHERE tx.rid=tagxref.rid AND tx.tagid=(SELECT tagid FROM tag WHERE tagname='closed') AND tx.tagtype>0) AS isclosed,EXISTS(SELECT 1 FROM private WHERE rid=tagxref.rid) AS isprivate FROM tagxref,tag,event WHERE tagxref.tagid=tag.tagid AND tagxref.tagtype>0 AND tag.tagname='branch' AND event.objid=tagxref.rid GROUP BY 1,EXISTS(SELECT 1 FROM private WHERE rid=tagxref.rid)) SELECT CAST(name AS BLOB),isprivate FROM brlist WHERE EXISTS(SELECT 1 FROM leaf l JOIN tagxref lx ON lx.rid=l.rid AND lx.tagtype>0 AND lx.tagid=(SELECT tagid FROM tag WHERE tagname='branch') WHERE lx.value=brlist.name AND EXISTS(SELECT 1 FROM private p WHERE p.rid=l.rid)=brlist.isprivate) AND ";

/// The start of the key of the config row that records a shared branch other than
/// `trunk`, as `gossil-branch:NAME`.
pub(super) const BRANCH_ROW: &str = "gossil-branch:";

/// The rows `gossil-branch:NAME`, each with its name and whether its value is the text
/// `shared`, in the order of their keys.
const BRANCH_ROWS: &str = "SELECT CAST(substr(name,15) AS BLOB),typeof(value)='text' AND value='shared' FROM config WHERE name GLOB 'gossil-branch:*' ORDER BY name";

/// The first row whose branch holds a private check-in, by name, with the hash of the
/// first such check-in.
const BRANCH_CONFLICT: &str = "SELECT CAST(x.value AS BLOB),CAST(b.uuid AS BLOB) FROM tagxref x JOIN private p ON p.rid=x.rid JOIN blob b ON b.rid=x.rid WHERE x.tagid=(SELECT tagid FROM tag WHERE tagname='branch') AND x.tagtype>0 AND x.value IN (SELECT substr(name,15) FROM config WHERE name GLOB 'gossil-branch:*') ORDER BY x.value,x.rid LIMIT 1";

/// The recovery of a refusal of a row that Gossil never writes.
const ROW_RECOVERY: &str = "Only an edit by hand or a stock command writes such a row. Restore the backup that you made before with gos v backup --repository REPO --restore BACKUP";

/// Record that a branch other than `trunk` is shared, in the config row
/// `gossil-branch:NAME`, as Fossil's `db_set` writes a setting.
///
/// The caller writes the first public check-in of the branch in the same transaction.
/// # Arguments
/// * `tx` - The write transaction.
/// * `name` - The name of the branch.
/// * `work` - The operation ledger.
/// # Returns
/// Success after the row is written.
/// # Errors
/// Refuses an exhausted ledger and SQL failures.
pub(super) async fn record_shared_branch(
    tx: &mut WriteTransaction<'_>,
    name: &str,
    work: &mut Budget,
) -> Result<(), StorageError> {
    let key = format!("{BRANCH_ROW}{name}");
    work.charge_decoded(key.len().saturating_add(128))?;
    tx.execute_bound(
        "REPLACE INTO config(name,value,mtime) VALUES(?1,'shared',unixepoch())",
        vec![Value::Text(key)],
    )
    .await?;
    Ok(())
}

/// Refuse a config row `gossil-branch:NAME` that Gossil never writes, and a row whose
/// branch holds a private check-in.
///
/// `trunk` is shared, and every other branch is private unless the row
/// `gossil-branch:NAME` holds `shared`. A branch of public check-ins with no row, as a
/// pull or a stock `fossil branch new` brings, is not refused here. A stock `fossil
/// publish` of a private check-in leaves a row of the private ledger whose artifact is
/// public, and the rule of the public artifacts refuses that row before it calls this
/// check. The rule runs in `verify` and in each write.
/// # Arguments
/// * `tx` - The transaction.
/// * `work` - The operation ledger.
/// # Returns
/// Success when each row is valid and no row names a branch with a private check-in.
/// # Errors
/// Refuses a row with a value other than `shared`, a row whose name is not a valid
/// name of a new branch, and a row whose branch holds a private check-in. Each refusal
/// names the branch.
pub(super) async fn refuse_branch_rows(
    tx: &mut WriteTransaction<'_>,
    work: &mut Budget,
) -> Result<(), StorageError> {
    const SHAPE: &str = "branch row shape";
    for row in bounded_rows(tx, BRANCH_ROWS, vec![], usize::MAX, usize::MAX, work).await? {
        let [name, shared] = columns(&row, SHAPE)?;
        let name = text_value(name, SHAPE)?;
        let invalid = |problem: String| {
            StorageError::state(format!(
                "the config row {BRANCH_ROW}{name} {problem}. Gossil writes such a row only with the value shared, for a branch other than trunk that it makes shared. {ROW_RECOVERY}"
            ))
        };
        if let Err(error) = super::private_branch::new_branch_name(&name) {
            return Err(invalid(format!("names no valid branch, because {error}")));
        }
        if *shared != Value::Integer(1) {
            return Err(invalid("has a value other than shared".to_owned()));
        }
    }
    work.charge_decoded(BRANCH_CONFLICT.len().saturating_add(640))?;
    let rows = tx.query_bound(BRANCH_CONFLICT, vec![]).await?;
    validate_retained_rows(&rows, rows.len(), usize::MAX)?;
    charge_retained_text(&rows, work)?;
    let Some(row) = rows.first() else {
        return Ok(());
    };
    let [name, hidden] = columns(row, SHAPE)?;
    let (name, hidden) = (text_value(name, SHAPE)?, text_value(hidden, SHAPE)?);
    Err(StorageError::state(format!(
        "the config row {BRANCH_ROW}{name} says that the branch {name:?} is shared, and the private check-in {hidden} is on that branch. A gos command that makes a branch with this name rolls back on this refusal and writes nothing, so give the new branch another name. Otherwise a private commit on the branch came after the row, as a commit of Gossil 0.59.0 writes it. Nothing private is public. To keep the private branch, delete the row with {}; a public branch with no row stays shared",
        row_repair(&name)
    )))
}

/// Give the shell command that deletes the row `gossil-branch:NAME`.
///
/// The command runs `sqlite3`, and not `fossil sql`, because stock Fossil refuses a
/// SQLite file that `gos v lock` locked. The SQL doubles each `'` of the name, and the
/// shell takes the statement as one single-quoted word, so it expands no character of
/// the name.
/// # Arguments
/// * `name` - The name of the branch.
/// # Returns
/// The command, with `REPO` in place of the path of the SQLite file.
fn row_repair(name: &str) -> String {
    let statement = format!(
        "DELETE FROM config WHERE name='{BRANCH_ROW}{}'",
        name.replace('\'', "''")
    );
    format!("sqlite3 REPO '{}'", statement.replace('\'', "'\\''"))
}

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
    /// Give the branch of the checkout, which is the branch of its one head.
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
        branch_of(self, &view.head, width, work).await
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
            // A branch of a compartment carries the notes of a branch of the code, and is
            // no branch that a user names (CBR-01).
            sql.push_str(" AND name NOT GLOB 'gossil-compartment/*'");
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

    /// The shell gives `sqlite3` the repair SQL of the name as one argument, and the SQL
    /// names the row of the name, whatever quote, dollar or backtick the name holds.
    #[test]
    fn the_row_repair_quotes_the_name_for_the_shell_and_for_sql() {
        assert_eq!(
            row_repair("rel"),
            r"sqlite3 REPO 'DELETE FROM config WHERE name='\''gossil-branch:rel'\'''"
        );
        for name in [
            "rel", "it's", "''", "$HOME", "`id`", "$(id)", "a\"b", r"x\y", "!!",
        ] {
            assert!(
                super::super::private_branch::new_branch_name(name).is_ok(),
                "{name}"
            );
            // Run the command with printf in place of sqlite3, which prints the argument
            // that sqlite3 would get.
            let script = row_repair(name).replacen("sqlite3 REPO", "printf %s", 1);
            let output = std::process::Command::new("sh")
                .args(["-c", &script])
                .output()
                .unwrap();
            assert!(output.status.success(), "{name}");
            let literal = format!("'{BRANCH_ROW}{}'", name.replace('\'', "''"));
            assert_eq!(
                String::from_utf8(output.stdout).unwrap(),
                format!("DELETE FROM config WHERE name={literal}"),
                "{name}"
            );
        }
    }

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
