//! Persist explicit immutable scope choices for already tracked canonical paths.
//!
//! Missing rows mean unselected. Scope confers no recording or sync authority.
//!
//! ## Recommendations
//! Persist explicit choices only after tracking. Next, require complete private
//! coverage in the recording coordinator before it captures working content.
use super::tracking::{CHECKOUT_ROOT, TrackingLimits, checked_scope_path};
use super::{AdmissionLimits, CheckoutView, LocalOwnerRepository, StorageError, Value};
use crate::storage::{WriteTransaction, content::Budget};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

/// Choose an immutable scope for a path, independently of content classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathScope {
    /// Explicit shared selection; does not publish or authorize synchronization.
    Shared,
    /// Explicit private selection; does not by itself authorize recording.
    Private,
}
impl PathScope {
    /// Encode the exact persisted scope spelling.
    /// # Returns
    /// The schema's canonical lowercase token.
    pub(super) fn token(self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::Private => "private",
        }
    }

    /// Give the scope that is not this one.
    /// # Returns
    /// Private for shared, and shared for private.
    pub(super) fn other(self) -> Self {
        match self {
            Self::Shared => Self::Private,
            Self::Private => Self::Shared,
        }
    }
}

/// Select an explicit scope for one exact tracked relative pathname.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathScopeSelection {
    /// Exact canonical relative pathname already present in the tracked inventory.
    pub path: String,
    /// Immutable choice; absence of a selection never supplies this value.
    pub scope: PathScope,
}

/// Holds the result of one call of [`LocalOwnerRepository::select_scopes`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeOutcome {
    /// The checkout view after the command, unchanged when no scope was new.
    pub view: CheckoutView,
    /// The tracked paths that the command named or found below a named directory,
    /// including each path that already had the chosen scope.
    pub selected: usize,
    /// The paths that had no scope before and now have the chosen one.
    pub changed: usize,
}

impl LocalOwnerRepository {
    /// Atomically select immutable scopes without capturing or changing working files.
    /// Equal existing choices are checked no-ops. New choices advance the pending
    /// counter once; a conflicting choice refuses the entire batch.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `wanted` - Expected complete seven-field checkout view.
    /// * `selections` - Nonempty bounded explicit batch for already tracked paths.
    /// * `limits` - Complete native admission ceilings.
    /// * `tracking` - Complete inventory and canonical pathname ceilings.
    /// # Returns
    /// The committed view, unchanged for an entirely equal batch.
    /// # Errors
    /// Refuses a changed owner, stale expectations, invalid limits, aliases, unknown
    /// paths, conflicting choices, corrupt inventories, counter overflow and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, CheckoutView, LocalOwnerRepository,
    ///     PathScope, PathScopeSelection, StorageError, TrackingLimits};
    /// async fn select(owner: &mut LocalOwnerRepository, view: &CheckoutView,
    ///     admission: AdmissionLimits, tracking: TrackingLimits)
    ///     -> Result<CheckoutView, StorageError> {
    ///     owner.select_path_scopes(&view.checkout_id, view,
    ///         &[PathScopeSelection { path: "notes.txt".into(), scope: PathScope::Private }],
    ///         admission, tracking).await
    /// }
    /// ```
    pub async fn select_path_scopes(
        &mut self,
        checkout: &str,
        wanted: &CheckoutView,
        selections: &[PathScopeSelection],
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<CheckoutView, StorageError> {
        self.select(checkout, wanted, selections, false, limits, tracking)
            .await
            .map(|outcome| outcome.view)
    }

    /// Select one immutable scope for tracked files, and for every tracked file below
    /// a directory, in one transaction.
    ///
    /// A path that names a tracked file selects that file, as in
    /// [`LocalOwnerRepository::select_path_scopes`]. Any other path selects every
    /// tracked path below it, and [`CHECKOUT_ROOT`] selects every tracked path. The
    /// method looks only at the rows of the checkout, including a path that `rm`
    /// marked, and never at the disk. So the dot-file rule and the ignore patterns of
    /// a directory add do not apply.
    ///
    /// The rules of one named file apply to each selected path. A path that has the
    /// chosen scope already is a checked no-op. A path that has the other scope
    /// refuses the whole command before any write, and the refusal names the first
    /// such path in path order. The method also refuses a named path with no tracked
    /// path below it, and two paths that select the same tracked path. It writes new
    /// rows in path order, and the pending counter advances once.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, CheckoutView, LocalOwnerRepository,
    ///     PathScope, StorageError, TrackingLimits};
    /// async fn select(owner: &mut LocalOwnerRepository, view: &CheckoutView,
    ///     admission: AdmissionLimits, tracking: TrackingLimits)
    ///     -> Result<usize, StorageError> {
    ///     let outcome = owner.select_scopes(&view.checkout_id, view, &["notes"],
    ///         PathScope::Private, admission, tracking).await?;
    ///     Ok(outcome.selected)
    /// }
    /// ```
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `wanted` - Expected complete seven-field checkout view.
    /// * `paths` - Nonempty tracked files or directories, relative to the registered
    ///   root, or [`CHECKOUT_ROOT`].
    /// * `scope` - The one scope for every selected path.
    /// * `limits` - Complete native admission ceilings.
    /// * `tracking` - Complete inventory and canonical pathname ceilings.
    /// # Returns
    /// The committed view and the counts of selected and newly scoped paths.
    /// # Errors
    /// As for [`LocalOwnerRepository::select_path_scopes`]. The method also refuses a
    /// directory with no tracked path below it, and two paths that select one tracked
    /// path.
    pub async fn select_scopes(
        &mut self,
        checkout: &str,
        wanted: &CheckoutView,
        paths: &[&str],
        scope: PathScope,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<ScopeOutcome, StorageError> {
        // `select` refuses an empty batch and one over the path ceiling.
        let selections: Vec<PathScopeSelection> = paths
            .iter()
            .map(|path| PathScopeSelection {
                path: (*path).to_owned(),
                scope,
            })
            .collect();
        self.select(checkout, wanted, &selections, true, limits, tracking)
            .await
    }

    /// Select scopes for named paths, and with `below` for each tracked path below a
    /// named directory, in one transaction.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `wanted` - Expected complete seven-field checkout view.
    /// * `selections` - Nonempty bounded batch of paths and their scopes.
    /// * `below` - Whether a path that is not tracked selects the tracked paths below it.
    /// * `limits` - Complete native admission ceilings.
    /// * `tracking` - Complete inventory and canonical pathname ceilings.
    /// # Returns
    /// The committed view and the counts of selected and newly scoped paths.
    /// # Errors
    /// As for [`LocalOwnerRepository::select_scopes`].
    async fn select(
        &mut self,
        checkout: &str,
        wanted: &CheckoutView,
        selections: &[PathScopeSelection],
        below: bool,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<ScopeOutcome, StorageError> {
        if selections.is_empty() || selections.len() > tracking.paths {
            return Err(StorageError::state("scope batch count limit"));
        }
        // Ceilings bound each row, not the whole command.
        let (_, mut budget, _) = super::verification::proof_ledgers(limits)?;
        let mut names = BTreeSet::new();
        for selection in selections {
            if !(below && selection.path == CHECKOUT_ROOT) {
                checked_scope_path(&selection.path, tracking)?;
            }
            budget.charge_decoded(
                selection
                    .path
                    .len()
                    .checked_add(128)
                    .ok_or_else(|| StorageError::state("scope input work overflow"))?,
            )?;
            if !names.insert(selection.path.to_ascii_lowercase()) {
                return Err(StorageError::state("duplicate or aliased scope path"));
            }
        }
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget).await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut budget).await?;
            // A table that must stay empty, such as a pending remove, changes what this write means.
            tx.require_recording_empty_tables().await?;
            tx.require_ready_checkout(checkout).await?;
            let before = tx.read_checkout_view_budgeted(&self.principal, checkout, &mut budget).await?;
            if &before != wanted { return Err(StorageError::state("scope checkout changed")); }
            tx.tracking_protected_paths()?;
            let tracked = tx.read_scope_tracked_paths(checkout, tracking, &mut budget).await?;
            let existing = tx.read_path_scopes_budgeted(checkout, tracking, &mut budget).await?;
            let tracked: BTreeSet<&str> = tracked.iter().map(String::as_str).collect();
            let existing: BTreeMap<&str, PathScope> = existing.iter().map(|entry| (entry.path.as_str(), entry.scope)).collect();
            // Resolve every request to tracked paths, in path order, before the first write.
            let chosen = resolve(selections, below, &tracked, &mut budget)?;
            let mut new = Vec::new();
            new.try_reserve_exact(chosen.len()).map_err(|e| StorageError::caused("scope batch allocation", e))?;
            for (path, scope) in &chosen {
                match existing.get(path) {
                    Some(stored) if stored != scope => {
                        // A recorded file keeps the scope of its version, and a change of
                        // it, which moves the file to the other line, is not built yet.
                        let recorded = tx.query_bound("SELECT count(*) FROM g_vfile WHERE checkout_id=?1 AND pathname=?2 AND rid>0", vec![Value::Text(checkout.into()), Value::Text((*path).into())]).await?;
                        let note = if recorded == vec![vec![Value::Integer(1)]] { "; a change of the scope of a recorded file is not supported yet" } else { "" };
                        return Err(StorageError::state(format!(
                            "scope selection is immutable: {path:?} already has the {} scope{note}", stored.token()
                        )));
                    }
                    Some(_) => {},
                    None => new.push((*path, *scope)),
                }
            }
            if !new.is_empty() {
                let pending = before.pending_version.checked_add(1).and_then(|value| i64::try_from(value).ok()).ok_or_else(|| StorageError::state("scope pending counter exhausted"))?;
                let generation = i64::try_from(before.generation).map_err(|_| StorageError::state("scope generation exhausted"))?;
                let old_pending = i64::try_from(before.pending_version).map_err(|_| StorageError::state("scope pending counter exhausted"))?;
                for (path, scope) in &new {
                    budget.charge_decoded(path.len().checked_add(checkout.len()).and_then(|n|n.checked_add(256)).ok_or_else(||StorageError::state("scope SQL work overflow"))?)?;
                    let changed = tx.execute_bound("INSERT INTO g_path_scope(checkout_id,path,scope) VALUES(?1,?2,?3)", vec![Value::Text(checkout.into()), Value::Text((*path).into()), Value::Text(scope.token().into())]).await?;
                    if changed != 1 { return Err(StorageError::state("scope insert count differs")); }
                }
                require_scope_update(tx.execute_bound("UPDATE g_checkout SET pending_version=?1 WHERE checkout_id=?2 AND generation=?3 AND pending_version=?4 AND availability='ready'", vec![Value::Integer(pending), Value::Text(checkout.into()), Value::Integer(generation), Value::Integer(old_pending)]).await?)?;
            }
            let (selected, changed) = (chosen.len(), new.len());
            tx.tracking_protected_paths()?;
            tx.check_recording_state(&self.principal, limits, &mut budget).await?;
            tx.read_path_scopes_budgeted(checkout, tracking, &mut budget).await?;
            tx.tracking_protected_paths()?;
            let view = tx.read_checkout_view_budgeted(&self.principal, checkout, &mut budget).await?;
            Ok(ScopeOutcome { view, selected, changed })
        }.await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

/// Resolve each requested path to the tracked paths that it selects.
///
/// A tracked path selects itself. With `below`, [`CHECKOUT_ROOT`] selects every
/// tracked path, and any other path also selects each tracked path that begins with it
/// and a `/`. A tracked path has a tracked path below it only when `rm` marked it and
/// `add` then tracked a path below it, as `b/x` after `rm b`. Then the path selects
/// both.
/// # Arguments
/// * `selections` - The requested paths and their scopes.
/// * `below` - Whether a path that is not tracked selects the tracked paths below it.
/// * `tracked` - Every tracked path of the checkout.
/// * `budget` - Operation work ledger, charged for each selected path.
/// # Returns
/// Each selected tracked path with its scope, in path order.
/// # Errors
/// Refuses a path that selects nothing, a tracked path that two requests select and
/// exhausted work.
fn resolve<'a>(
    selections: &[PathScopeSelection],
    below: bool,
    tracked: &BTreeSet<&'a str>,
    budget: &mut Budget,
) -> Result<BTreeMap<&'a str, PathScope>, StorageError> {
    let mut chosen = BTreeMap::new();
    for selection in selections {
        let path = selection.path.as_str();
        let exact = tracked.get(path).copied();
        let found: Vec<&'a str> = if below && path == CHECKOUT_ROOT {
            tracked.iter().copied().collect()
        } else if below {
            let prefix = format!("{path}/");
            exact
                .into_iter()
                .chain(
                    tracked
                        .range::<str, _>((Bound::Included(prefix.as_str()), Bound::Unbounded))
                        .take_while(|candidate| candidate.starts_with(&prefix))
                        .copied(),
                )
                .collect()
        } else {
            exact.into_iter().collect()
        };
        if found.is_empty() {
            return Err(StorageError::state(if below {
                format!("scope path is not tracked: no tracked path is {path:?} or lies below it")
            } else {
                format!("scope path is not tracked: {path:?}")
            }));
        }
        // `found` holds at most `tracking.paths` entries, because the tracked reader
        // refuses more. So the product stays far below `usize::MAX`, and the saturation
        // only guards the arithmetic.
        budget.charge_decoded(
            found
                .len()
                .saturating_mul(std::mem::size_of::<(&str, PathScope)>().saturating_mul(4)),
        )?;
        for file in found {
            if chosen.insert(file, selection.scope).is_some() {
                return Err(StorageError::state(format!(
                    "duplicate or aliased scope path: {file:?} is selected twice"
                )));
            }
        }
    }
    Ok(chosen)
}

impl WriteTransaction<'_> {
    /// Read the complete bounded scope inventory without inferring absent choices.
    /// Callers must authenticate the complete checkout/history family separately.
    /// # Arguments
    /// * `checkout` - Exact sole admitted checkout identity.
    /// * `limits` - Complete tracked inventory and canonical pathname bounds.
    /// * `budget` - Shared operation work accounting, charged before text materialization.
    /// # Returns
    /// Explicit selections in exact pathname order, possibly empty or mixed.
    /// # Errors
    /// Refuses foreign checkout rows, unknown paths, malformed types or tokens,
    /// nulls, invalid UTF-8, aliases, allocation failure and exhausted bounds.
    pub(super) async fn read_path_scopes_budgeted(
        &mut self,
        checkout: &str,
        limits: TrackingLimits,
        budget: &mut Budget,
    ) -> Result<Vec<PathScopeSelection>, StorageError> {
        let tracked = self
            .read_scope_tracked_paths(checkout, limits, budget)
            .await?;
        let invalid = self.query_bound("SELECT EXISTS(SELECT 1 FROM g_path_scope s WHERE typeof(s.checkout_id)<>'text' OR s.checkout_id IS NOT ?1 OR typeof(s.path)<>'text' OR typeof(s.scope)<>'text' OR s.scope NOT IN('shared','private') OR NOT EXISTS(SELECT 1 FROM g_vfile v WHERE v.checkout_id=s.checkout_id AND v.pathname=s.path))", vec![Value::Text(checkout.into())]).await?;
        if invalid != vec![vec![Value::Integer(0)]] {
            return Err(StorageError::state("scope inventory invalid"));
        }
        let counts = self.query_bound("SELECT count(*),coalesce(max(length(CAST(path AS BLOB))),0),coalesce(sum(length(CAST(path AS BLOB))),0) FROM g_path_scope", vec![]).await?;
        charge_scope_rows(&counts, tracked.len(), limits, budget)?;
        let rows = self
            .query_bound(
                "SELECT CAST(path AS BLOB),scope FROM g_path_scope ORDER BY path",
                vec![],
            )
            .await?;
        scopes_from_rows(rows, &tracked, limits)
    }

    /// Read all tracked path identities, including recorded and pending entries.
    /// # Arguments
    /// * `checkout` - Exact sole admitted checkout identity.
    /// * `limits` - Finite inventory and canonical path ceilings.
    /// * `budget` - Borrowed operation budget charged before provider text retention.
    /// # Returns
    /// Exact canonical paths in pathname order, independent of content RIDs.
    /// # Errors
    /// Refuses foreign identities, invalid types, paths, aliases, allocation and bounds.
    pub(super) async fn read_scope_tracked_paths(
        &mut self,
        checkout: &str,
        limits: TrackingLimits,
        budget: &mut Budget,
    ) -> Result<Vec<String>, StorageError> {
        // Validate zero limits even when the inventory is empty.
        if limits.paths == 0
            || limits.path_bytes == 0
            || limits.components == 0
            || limits.io_buffer_bytes == 0
        {
            return Err(StorageError::state("scope limits must be nonzero"));
        }
        let invalid = self.query_bound("SELECT EXISTS(SELECT 1 FROM g_vfile WHERE typeof(checkout_id)<>'text' OR checkout_id IS NOT ?1 OR typeof(pathname)<>'text')", vec![Value::Text(checkout.into())]).await?;
        if invalid != vec![vec![Value::Integer(0)]] {
            return Err(StorageError::state("scope tracked inventory invalid"));
        }
        let counts = self.query_bound("SELECT count(*),coalesce(max(length(CAST(pathname AS BLOB))),0),coalesce(sum(length(CAST(pathname AS BLOB))),0) FROM g_vfile", vec![]).await?;
        let total = scope_tracked_bytes(&counts, limits)?;
        budget.charge_decoded(total)?;
        let rows = self
            .query_bound(
                "SELECT CAST(pathname AS BLOB),deleted FROM g_vfile ORDER BY pathname",
                vec![],
            )
            .await?;
        scope_tracked_from_rows(rows, limits)
    }
}

/// Require one guarded scope counter update before refreshing the proof.
/// # Arguments
/// * `changed` - Provider-reported affected row count.
/// # Returns
/// Success for exactly one checkout update.
/// # Errors
/// Refuses a missing or ambiguous checkout update.
fn require_scope_update(changed: u64) -> Result<(), StorageError> {
    if changed != 1 {
        return Err(StorageError::state("scope checkout changed"));
    }
    Ok(())
}

/// Validate scope counts and charge all scope text before fetching rows.
/// # Arguments
/// * `counts` - Fixed aggregate result for the complete scope inventory.
/// * `tracked` - Already validated complete tracked path count.
/// * `limits` - Finite path and inventory ceilings.
/// * `budget` - Borrowed operation work ledger.
/// # Returns
/// Success after charging the complete path and token text.
/// # Errors
/// Refuses malformed or excessive counts, overflow and exhausted work.
fn charge_scope_rows(
    counts: &[Vec<Value>],
    tracked: usize,
    limits: TrackingLimits,
    budget: &mut Budget,
) -> Result<(), StorageError> {
    let [row] = counts else {
        return Err(StorageError::state("scope inventory text limit"));
    };
    let [Value::Integer(n), Value::Integer(max), Value::Integer(sum)] = row.as_slice() else {
        return Err(StorageError::state("scope inventory text limit"));
    };
    if *n < 0
        || *n as u64 > limits.paths as u64
        || *n as u64 > tracked as u64
        || *max < 0
        || *max as u64 > limits.path_bytes as u64
        || *sum < 0
        || *sum as u64 > (limits.paths as u64).saturating_mul(limits.path_bytes as u64)
    {
        return Err(StorageError::state("scope inventory text limit"));
    }
    let bytes = (*n as u64)
        .checked_mul(7)
        .and_then(|tokens| tokens.checked_add(*sum as u64))
        .and_then(|total| usize::try_from(total).ok())
        .ok_or_else(|| StorageError::state("scope inventory accounting overflow"))?;
    budget.charge_decoded(bytes)
}

/// Decode the bounded complete scope result after ownership was charged.
/// # Arguments
/// * `rows` - Owned raw path and token rows from the fixed query.
/// * `tracked` - Complete validated tracked identities.
/// * `limits` - Canonical pathname limits.
/// # Returns
/// Exact validated scope choices in query order.
/// # Errors
/// Refuses malformed rows/text, unknown or duplicate paths and unsupported tokens.
fn scopes_from_rows(
    rows: Vec<Vec<Value>>,
    tracked: &[String],
    limits: TrackingLimits,
) -> Result<Vec<PathScopeSelection>, StorageError> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(rows.len())
        .map_err(|e| StorageError::caused("scope inventory allocation", e))?;
    let mut names = BTreeSet::new();
    let tracked: BTreeSet<&str> = tracked.iter().map(String::as_str).collect();
    for row in rows {
        let [Value::Blob(bytes), Value::Text(token)] = row.as_slice() else {
            return Err(StorageError::state("scope inventory invalid"));
        };
        let path = std::str::from_utf8(bytes)
            .map_err(|e| StorageError::caused("scope pathname is not UTF-8", e))?;
        checked_scope_path(path, limits)?;
        // The tracked paths are checked for aliases already. A path that rm marked
        // and its case alias each keep a scope, so the scopes are unique by exact path.
        if !tracked.contains(path) || !names.insert(path.to_owned()) {
            return Err(StorageError::state("scope inventory path differs"));
        }
        let scope = match token.as_str() {
            "shared" => PathScope::Shared,
            "private" => PathScope::Private,
            _ => return Err(StorageError::state("scope inventory invalid")),
        };
        result.push(PathScopeSelection {
            path: path.into(),
            scope,
        });
    }
    Ok(result)
}

/// Decode the scalar tracked inventory bounds before retaining its paths.
/// # Arguments
/// * `counts` - Complete fixed aggregate query result.
/// * `limits` - Finite inventory and pathname ceilings.
/// # Returns
/// Total retained path bytes to charge to the caller's ledger.
/// # Errors
/// Refuses malformed or excessive counts and byte conversion overflow.
fn scope_tracked_bytes(
    counts: &[Vec<Value>],
    limits: TrackingLimits,
) -> Result<usize, StorageError> {
    match counts {
        [row] => match row.as_slice() {
            [Value::Integer(n), Value::Integer(max), Value::Integer(sum)]
                if *n >= 0
                    && *n as u64 <= limits.paths as u64
                    && *max >= 0
                    && *max as u64 <= limits.path_bytes as u64
                    && *sum >= 0
                    && *sum as u64
                        <= (limits.paths as u64).saturating_mul(limits.path_bytes as u64) =>
            {
                usize::try_from(*sum)
                    .map_err(|e| StorageError::caused("scope tracked accounting overflow", e))
            }
            _ => Err(StorageError::state("scope tracked text limit")),
        },
        _ => Err(StorageError::state("scope tracked inventory invalid")),
    }
}

/// Decode all bounded tracked paths independently of their content RIDs.
/// # Arguments
/// * `rows` - Precharged raw pathname rows, each with its removal mark, in query order.
/// * `limits` - Canonical path and component ceilings.
/// # Returns
/// Exact validated path identities, the paths that `rm` marked included.
/// # Errors
/// Refuses malformed rows/text, invalid paths, and case or ancestor aliases among
/// the paths that stay tracked. A path that `rm` marked may alias another, as in
/// Fossil, because it leaves at the next commit.
fn scope_tracked_from_rows(
    rows: Vec<Vec<Value>>,
    limits: TrackingLimits,
) -> Result<Vec<String>, StorageError> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(rows.len())
        .map_err(|e| StorageError::caused("scope tracked allocation", e))?;
    let mut names = BTreeSet::new();
    for row in rows {
        let [Value::Blob(bytes), Value::Integer(deleted)] = row.as_slice() else {
            return Err(StorageError::state("scope tracked inventory invalid"));
        };
        let path = std::str::from_utf8(bytes)
            .map_err(|e| StorageError::caused("scope tracked pathname is not UTF-8", e))?;
        checked_scope_path(path, limits)?;
        if *deleted == 0 {
            let folded = path.to_ascii_lowercase();
            if super::tracking::folded_alias(&names, &folded) {
                return Err(StorageError::state("scope tracked aliases"));
            }
            names.insert(folded);
        }
        result.push(path.to_owned());
    }
    Ok(result)
}

#[cfg(test)]
/// Check cumulative scope accounting and exact batch bounds.
mod budget_controls {
    use super::*;
    use crate::storage::{Limits, LocalStore};
    use std::path::Path;

    /// Supply finite content ceilings with a precise aggregate decoded boundary.
    /// # Arguments
    /// * `decoded` - Shared retained-work allowance in bytes.
    /// # Returns
    /// Complete nonzero finite content limits.
    fn budget_limits(decoded: u64) -> Limits {
        Limits {
            max_stored_bytes: 128,
            max_output_bytes: 128,
            max_total_stored_bytes: 256,
            max_total_decoded_bytes: decoded,
        }
    }

    #[tokio::test]
    /// Verify exact reader charges and refusal with a partially consumed budget.
    /// # Panics
    /// Panics if either reader resets borrowed work or omits retained-byte charges.
    async fn readers_consume_the_same_borrowed_budget() {
        let mut store = LocalStore::open_inner(Path::new(":memory:"), false)
            .await
            .unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.execute(
            "CREATE TABLE g_vfile(checkout_id TEXT,pathname TEXT,deleted INTEGER DEFAULT 0)",
        )
        .await
        .unwrap();
        tx.execute("CREATE TABLE g_path_scope(checkout_id TEXT,path TEXT,scope TEXT)")
            .await
            .unwrap();
        tx.execute(
            "INSERT INTO g_vfile(checkout_id,pathname) VALUES('work','alpha'),('work','beta')",
        )
        .await
        .unwrap();
        tx.execute("INSERT INTO g_path_scope VALUES('work','alpha','private')")
            .await
            .unwrap();
        let bounds = TrackingLimits {
            paths: 2,
            path_bytes: 16,
            components: 2,
            retained_bytes: 128,
            io_buffer_bytes: 16,
        };
        // All-tracked retention is 9 bytes; scope retention adds 5+7 bytes.
        let mut exact = Budget::new(budget_limits(21)).unwrap();
        assert_eq!(
            tx.read_path_scopes_budgeted("work", bounds, &mut exact)
                .await
                .unwrap(),
            vec![PathScopeSelection {
                path: "alpha".into(),
                scope: PathScope::Private
            }]
        );
        assert!(exact.charge_decoded(1).is_err());
        let mut consumed = Budget::new(budget_limits(21)).unwrap();
        consumed.charge_decoded(1).unwrap();
        assert!(
            tx.read_path_scopes_budgeted("work", bounds, &mut consumed)
                .await
                .is_err()
        );
        let mut cumulative = Budget::new(budget_limits(17)).unwrap();
        assert_eq!(
            tx.read_scope_tracked_paths("work", bounds, &mut cumulative)
                .await
                .unwrap(),
            vec!["alpha", "beta"]
        );
        assert!(
            tx.read_scope_tracked_paths("work", bounds, &mut cumulative)
                .await
                .is_err()
        );
        tx.rollback().await.unwrap();
    }
    /// Scalar and raw decoders retain exact scope membership and alias checks.
    #[test]
    fn scope_decoders_reject_malformed_counts_rows_and_aliases() {
        let bounds = TrackingLimits {
            paths: 2,
            path_bytes: 16,
            components: 2,
            retained_bytes: 128,
            io_buffer_bytes: 16,
        };
        assert!(require_scope_update(1).is_ok());
        for changed in [0, 2] {
            assert_eq!(
                require_scope_update(changed).unwrap_err().operation,
                "scope checkout changed"
            );
        }
        for rows in [
            vec![],
            vec![vec![]],
            vec![vec![
                Value::Integer(3),
                Value::Integer(1),
                Value::Integer(3),
            ]],
            vec![vec![
                Value::Integer(1),
                Value::Integer(17),
                Value::Integer(17),
            ]],
        ] {
            assert_eq!(
                charge_scope_rows(
                    &rows,
                    2,
                    bounds,
                    &mut Budget::new(budget_limits(128)).unwrap()
                )
                .unwrap_err()
                .operation,
                "scope inventory text limit"
            );
        }
        for (n, max, sum, tracked) in [
            (-1, 0, 0, 2),
            (1, -1, 0, 2),
            (1, 1, -1, 2),
            (1, 1, 33, 2),
            (2, 1, 2, 1),
        ] {
            let rows = vec![vec![
                Value::Integer(n),
                Value::Integer(max),
                Value::Integer(sum),
            ]];
            assert_eq!(
                charge_scope_rows(
                    &rows,
                    tracked,
                    bounds,
                    &mut Budget::new(budget_limits(128)).unwrap()
                )
                .unwrap_err()
                .operation,
                "scope inventory text limit"
            );
        }
        let mut exact = Budget::new(budget_limits(12)).unwrap();
        charge_scope_rows(
            &[vec![
                Value::Integer(1),
                Value::Integer(5),
                Value::Integer(5),
            ]],
            1,
            bounds,
            &mut exact,
        )
        .unwrap();
        assert_eq!(
            exact.charge_decoded(1).unwrap_err().operation,
            "total decoded content limit"
        );
        assert_eq!(
            scope_tracked_bytes(&[], bounds).unwrap_err().operation,
            "scope tracked inventory invalid"
        );
        assert_eq!(
            scope_tracked_bytes(&[vec![Value::Null]], bounds)
                .unwrap_err()
                .operation,
            "scope tracked text limit"
        );
        let tracked = vec!["alpha".into(), "beta".into()];
        let row = |path: &str, scope: &str| {
            vec![
                Value::Blob(path.as_bytes().to_vec()),
                Value::Text(scope.into()),
            ]
        };
        assert_eq!(
            scopes_from_rows(
                vec![row("alpha", "private"), row("beta", "shared")],
                &tracked,
                bounds
            )
            .unwrap()
            .len(),
            2
        );
        for rows in [vec![vec![Value::Null]], vec![row("alpha", "unknown")]] {
            assert_eq!(
                scopes_from_rows(rows, &tracked, bounds)
                    .unwrap_err()
                    .operation,
                "scope inventory invalid"
            );
        }
        for rows in [
            vec![row("other", "private")],
            vec![row("alpha", "private"), row("alpha", "private")],
        ] {
            assert_eq!(
                scopes_from_rows(rows, &tracked, bounds)
                    .unwrap_err()
                    .operation,
                "scope inventory path differs"
            );
        }
        assert_eq!(
            scope_tracked_from_rows(vec![vec![Value::Null]], bounds)
                .unwrap_err()
                .operation,
            "scope tracked inventory invalid"
        );
        for paths in [
            ["alpha", "ALPHA"],
            ["alpha", "alpha/child"],
            ["alpha/child", "alpha"],
        ] {
            let rows = |marked: i64| {
                paths
                    .into_iter()
                    .enumerate()
                    .map(|(n, path)| {
                        vec![
                            Value::Blob(path.as_bytes().to_vec()),
                            Value::Integer(if n == 0 { marked } else { 0 }),
                        ]
                    })
                    .collect()
            };
            assert_eq!(
                scope_tracked_from_rows(rows(0), bounds)
                    .unwrap_err()
                    .operation,
                "scope tracked aliases"
            );
            // A path that `rm` marked may alias a path that stays tracked.
            assert_eq!(
                scope_tracked_from_rows(rows(1), bounds).unwrap(),
                paths.map(str::to_owned)
            );
        }
    }

    /// A tracked path selects itself. With `below`, a directory selects each tracked
    /// path under it, and `.` selects every path. The resolver refuses a name that is
    /// only a prefix, a path with no tracked path below it, and one path that two
    /// requests select.
    /// # Panics
    /// Panics if a request selects the wrong paths or a refused request passes.
    #[test]
    fn resolve_selects_files_directories_and_the_root() {
        let tracked: BTreeSet<&str> = ["a.txt", "src/sub/y.rs", "src/x.rs", "srcfoo/z.rs"].into();
        let ask = |paths: &[(&str, PathScope)], below: bool| {
            let selections: Vec<PathScopeSelection> = paths
                .iter()
                .map(|(path, scope)| PathScopeSelection {
                    path: (*path).into(),
                    scope: *scope,
                })
                .collect();
            resolve(
                &selections,
                below,
                &tracked,
                &mut Budget::new(budget_limits(4096)).unwrap(),
            )
            .map(|chosen| chosen.into_iter().collect::<Vec<_>>())
            .map_err(|error| error.operation)
        };
        let private = PathScope::Private;
        let shared = PathScope::Shared;
        assert_eq!(
            ask(&[("src", private)], true).unwrap(),
            [("src/sub/y.rs", private), ("src/x.rs", private)]
        );
        assert_eq!(
            ask(&[(CHECKOUT_ROOT, shared)], true).unwrap(),
            tracked
                .iter()
                .map(|path| (*path, shared))
                .collect::<Vec<_>>()
        );
        // A file keeps its own scope beside a directory, and the result is in path order.
        assert_eq!(
            ask(&[("srcfoo", shared), ("a.txt", private)], true).unwrap(),
            [("a.txt", private), ("srcfoo/z.rs", shared)]
        );
        assert_eq!(
            ask(&[("src/x.rs", private)], false).unwrap(),
            [("src/x.rs", private)]
        );
        for (path, below, refusal) in [
            ("src", false, "scope path is not tracked: \"src\""),
            (CHECKOUT_ROOT, false, "scope path is not tracked: \".\""),
            (
                "sr",
                true,
                "scope path is not tracked: no tracked path is \"sr\" or lies below it",
            ),
            (
                "SRC",
                true,
                "scope path is not tracked: no tracked path is \"SRC\" or lies below it",
            ),
            (
                "src/x.rs/more",
                true,
                "scope path is not tracked: no tracked path is \"src/x.rs/more\" or lies below it",
            ),
        ] {
            assert_eq!(ask(&[(path, private)], below).unwrap_err(), refusal);
        }
        for paths in [
            [("src", private), ("src/x.rs", private)],
            [(CHECKOUT_ROOT, private), ("a.txt", private)],
        ] {
            assert!(
                ask(&paths, true)
                    .unwrap_err()
                    .starts_with("duplicate or aliased scope path: ")
            );
        }
        // Each selected path is charged to the ledger of the command.
        let selections = [PathScopeSelection {
            path: CHECKOUT_ROOT.into(),
            scope: private,
        }];
        assert_eq!(
            resolve(
                &selections,
                true,
                &tracked,
                &mut Budget::new(budget_limits(16)).unwrap()
            )
            .unwrap_err()
            .operation,
            "total decoded content limit"
        );
    }

    /// The tracked reader refuses zero limits before SQL and foreign ownership before decoding.
    #[tokio::test]
    async fn scope_tracked_reader_checks_limits_and_complete_ownership() {
        let mut store = LocalStore::open_inner(":memory:", false).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        let bounds = TrackingLimits {
            paths: 2,
            path_bytes: 16,
            components: 2,
            retained_bytes: 128,
            io_buffer_bytes: 16,
        };
        for index in 0..4 {
            let mut invalid = bounds;
            match index {
                0 => invalid.paths = 0,
                1 => invalid.path_bytes = 0,
                2 => invalid.components = 0,
                _ => invalid.io_buffer_bytes = 0,
            }
            assert_eq!(
                tx.read_scope_tracked_paths(
                    "work",
                    invalid,
                    &mut Budget::new(budget_limits(128)).unwrap()
                )
                .await
                .unwrap_err()
                .operation,
                "scope limits must be nonzero"
            );
        }
        tx.execute(
            "CREATE TABLE g_vfile(checkout_id TEXT,pathname TEXT,deleted INTEGER DEFAULT 0)",
        )
        .await
        .unwrap();
        tx.execute("INSERT INTO g_vfile(checkout_id,pathname) VALUES('foreign','alpha')")
            .await
            .unwrap();
        assert_eq!(
            tx.read_scope_tracked_paths(
                "work",
                bounds,
                &mut Budget::new(budget_limits(128)).unwrap()
            )
            .await
            .unwrap_err()
            .operation,
            "scope tracked inventory invalid"
        );
        tx.rollback().await.unwrap();
    }
}
