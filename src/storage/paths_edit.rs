//! Change the path patterns of a native compartment with a ticket change.
//!
//! `gos v compartment edit` calls [`LocalOwnerRepository::edit_compartment_paths`]. In one
//! write transaction it proves the registry ticket of the compartment, works out the new
//! list, and writes one private ticket change, a J patch of `gossil_paths` and
//! `updated_at` (D4 of the compartment addressing amendment, and GEST-01). The rows of the
//! change come from the replay of the proof, through `WriteTransaction::store_change`
//! of `issue_ticket.rs`, so the writer and the proof of `gos v verify` hold one rule.
//!
//! The edit keeps every rule of `gos v compartment new` (point s), such as the grammar
//! of a pattern and the `.gossil` rule. No pattern may belong to two compartments. A new
//! pattern and a pattern of another compartment may not both claim a known path.
//!
//! The edit also keeps each path of a compartment with it. Such a path is one that a
//! working copy tracks or keeps for an undo, or one that a check-in C of any branch of the
//! compartment holds. Without the rule, a working file of a compartment could become code
//! and reach a code branch (points o and p, as the call of 2026-12-11 settles them and the
//! compartment branches amendment widens point p). The refusal of point p names the newest
//! C that holds the path.
//!
//! ## Recommendations
//! Keep each rule of a list in `crate::compartment_paths`, and each row of a ticket
//! change in `issue_ticket.rs`.
use super::ParseWork;
use super::recorded_history::bounded_rows;
use super::{LocalOwnerRepository, StorageError};
use crate::compartment_paths::{Claims, check_list, find_overlap};
use crate::native_date::NativeDate;
use crate::storage::{IssueLimits, content::Budget, metered_query::SqlWork};
use libsql::Value;

/// The change of a list of patterns that the command asks for.
#[derive(Clone, Copy, Debug)]
pub enum PathsChange<'a> {
    /// Replace the whole list, as `--paths-from` does.
    Replace(&'a [String]),
    /// Remove the patterns of `remove`, then add those of `add` at the end, in order.
    Patch {
        /// The patterns to add.
        add: &'a [String],
        /// The patterns to remove, each as the list holds it.
        remove: &'a [String],
    },
}

/// Ask to change the path patterns of one native compartment.
pub struct PathsEdit<'a> {
    /// The name of the compartment, exactly as the registry holds it.
    pub name: &'a str,
    /// The change.
    pub change: PathsChange<'a>,
    /// The instant of the clock. The D card takes it, or one millisecond after the newest
    /// artifact of the ticket when the clock does not pass that.
    pub date: NativeDate,
    /// The login of the U card.
    pub user: &'a str,
    /// The working files of the current working copy, as paths from its root. With the
    /// tracked paths of each working copy, they are the known paths of the overlap rule.
    pub files: &'a [String],
}

/// What an edit of the path patterns did, or why it changed nothing.
#[derive(Debug, PartialEq)]
pub enum PathsEdited {
    /// The edit wrote one ticket change.
    Written {
        /// The list before the change.
        before: Vec<String>,
        /// The list after the change.
        after: Vec<String>,
        /// Each path that a working copy tracks as code and that a new pattern of the
        /// compartment matches. It stays code (decision 4).
        code: Vec<String>,
    },
    /// The new list equals the stored list, so the edit wrote nothing.
    Unchanged(Vec<String>),
    /// The edit breaks a rule, and wrote nothing. The text says which rule.
    Refused(String),
}

/// Read the first row of a query as two texts.
/// # Arguments
/// * `rows` - The rows.
/// # Returns
/// The two texts, or `None` for no row or a row of another shape.
fn text_pair(rows: &[Vec<Value>]) -> Option<(String, String)> {
    match rows.first().map(Vec::as_slice) {
        Some([Value::Text(one), Value::Text(two)]) => Some((one.clone(), two.clone())),
        _ => None,
    }
}

/// Read the first row of a query as two integers.
/// # Arguments
/// * `rows` - The rows.
/// # Returns
/// The two integers, or `None` for no row or a row of another shape.
pub(super) fn integer_pair(rows: &[Vec<Value>]) -> Option<(i64, i64)> {
    match rows.first().map(Vec::as_slice) {
        Some([Value::Integer(one), Value::Integer(two)]) => Some((*one, *two)),
        _ => None,
    }
}

/// Read a row as three texts.
/// # Arguments
/// * `row` - The row.
/// # Returns
/// The three texts.
/// # Errors
/// Refuses a row of another shape.
fn text_triple(row: &[Value]) -> Result<(String, String, String), StorageError> {
    match row {
        [Value::Text(one), Value::Text(two), Value::Text(three)] => {
            Ok((one.clone(), two.clone(), three.clone()))
        }
        _ => Err(StorageError::state("recording compartment row shape")),
    }
}

/// Work out the new list.
/// # Arguments
/// * `name` - The name of the compartment, for a refusal.
/// * `before` - The stored list.
/// * `change` - The change.
/// # Returns
/// The new list.
/// # Errors
/// Refuses the removal of a pattern that the list does not hold, the addition of one that
/// it holds, and a list that [`check_list`] refuses.
fn next_list(
    name: &str,
    before: &[String],
    change: PathsChange<'_>,
) -> Result<Vec<String>, String> {
    let after = match change {
        PathsChange::Replace(list) => list.to_vec(),
        PathsChange::Patch { add, remove } => {
            for pattern in remove {
                if !before.contains(pattern) {
                    return Err(format!(
                        "the compartment {name} holds no path pattern {pattern:?}; gos v compartment show {name} --paths lists its patterns"
                    ));
                }
            }
            for pattern in add {
                if before.contains(pattern) {
                    return Err(format!(
                        "the compartment {name} already holds the path pattern {pattern:?}"
                    ));
                }
            }
            before
                .iter()
                .filter(|pattern| !remove.contains(pattern))
                .chain(add.iter())
                .cloned()
                .collect()
        }
    };
    check_list(&after)?;
    Ok(after)
}

impl LocalOwnerRepository {
    /// Change the path patterns of one native compartment in one write transaction.
    ///
    /// The call runs the checks of each command and proves the registry ticket of the
    /// compartment. It then refuses, and writes nothing, when the new list breaks a rule
    /// of a list, or when one of these holds:
    /// - two compartments would hold one pattern, in any letter case;
    /// - a tracked path of a working copy would match a new pattern of the compartment and
    ///   a pattern of another compartment;
    /// - a compartment would no longer claim a path that a working copy tracks for it, or
    ///   saved for an undo, or that a check-in C of any branch of the compartment holds.
    ///   The refusal then names the newest such C.
    ///
    /// With a new list equal to the stored one it writes nothing. Otherwise it writes a
    /// receive record and one private ticket change, with the rows that the proof replays,
    /// and runs the checks of each command again before the commit.
    /// # Arguments
    /// * `request` - The compartment, the change, the clock and the user.
    /// * `limits` - Finite content, parser and SQL ceilings for the whole call.
    /// # Returns
    /// What the call did, or the refusal of a rule.
    /// # Errors
    /// Gives the refusals of the checks of each command, a compartment that is not native,
    /// a ticket that its proof refuses, exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{IssueLimits, LocalOwnerRepository, PathsChange, PathsEdit,
    ///     PathsEdited, StorageError};
    /// use gossil::native_date::NativeDate;
    /// async fn edit(owner: &mut LocalOwnerRepository, limits: IssueLimits, date: NativeDate)
    ///     -> Result<PathsEdited, StorageError> {
    ///     let add = ["notes/*".to_owned()];
    ///     let change = PathsChange::Patch { add: &add, remove: &[] };
    ///     owner.edit_compartment_paths(PathsEdit { name: "agent", change, date, user: "me",
    ///         files: &[] },
    ///         limits).await
    /// }
    /// ```
    pub async fn edit_compartment_paths(
        &mut self,
        request: PathsEdit<'_>,
        limits: IssueLimits,
    ) -> Result<PathsEdited, StorageError> {
        let mut budget = Budget::new(limits.admission.content)?;
        let mut parse = ParseWork::new(limits.admission.parser)?;
        let mut sql = SqlWork {
            rows: limits.sql_rows,
            bytes: limits.sql_bytes,
        };
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget).await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget).await?;
            tx.require_recording_empty_tables().await?;
            let width = limits.admission.parser.input_bytes;
            let found = bounded_rows(&mut tx, "SELECT compartment_id,registry_ticket FROM g_compartment WHERE backend='native' AND declaration_payload IS NOT NULL AND CAST(name AS BLOB)=CAST(?1 AS BLOB)", vec![Value::Text(request.name.into())], 1, width, &mut budget).await?;
            let (id, ticket) = text_pair(&found).ok_or_else(|| StorageError::state(format!("no native compartment is named {}", request.name)))?;
            let (mut creation, _) = tx.prove_ticket(&self.principal, &ticket, limits.admission, &mut budget, &mut parse).await?;
            let before = creation.paths().ok_or_else(|| StorageError::state(format!("the compartment {} has no list of path patterns", request.name)))?;
            let after = match next_list(request.name, &before, request.change) {
                Ok(after) => after,
                Err(why) => return Ok(PathsEdited::Refused(why)),
            };
            if after == before {
                return Ok(PathsEdited::Unchanged(after));
            }
            let natives = tx.native_claims(&mut budget).await?;
            let edited: Vec<(String, String, Vec<String>)> = natives
                .iter()
                .map(|(other, name, list)| (other.clone(), name.clone(), if *other == id { after.clone() } else { list.clone() }))
                .collect();
            if let Some(why) = tx.refusal(&self.principal, &id, request.name, &natives, &edited, &before, &after, request.files, limits, &mut budget, &mut parse).await? {
                return Ok(PathsEdited::Refused(why));
            }
            let code = tx.claimed_code(&id, &natives, &edited, &mut budget).await?;
            // The receive record of the change, as each write of Gossil has its own.
            tx.execute_bound("INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,julianday('now'),NULL,NULL)", vec![]).await?;
            tx.execute_bound(super::GOSSIL_RECEIVE, vec![]).await?;
            let origin = bounded_rows(&mut tx, "SELECT x.rid,t.tagid FROM tag t JOIN tagxref x ON x.tagid=t.tagid WHERE t.tagname=?1 ORDER BY x.mtime,x.rid LIMIT 1", vec![Value::Text(format!("tkt-{ticket}"))], 1, 256, &mut budget).await?;
            let origin = integer_pair(&origin).ok_or_else(|| StorageError::state("issue ticket not found"))?;
            // GEST-03: a local change takes a D strictly after the newest D of its ticket.
            // One millisecond keeps the native dates apart too, so Fossil replays the
            // ticket in the same order.
            let newest = creation.latest_date();
            let next = NativeDate::from_epoch_nanos(newest.epoch_nanos() + 1_000_000).map_err(|_| StorageError::state("the date of the ticket change is out of range"))?;
            let date = request.date.max(next);
            let artifact = creation.artifact().ok_or_else(|| StorageError::state("the registry ticket is not a Gest artifact"))?;
            let mut inputs = crate::gest_artifact_values::artifact_to_values(artifact);
            inputs.updated_at = serde_json::json!(format!("{date}Z"));
            let next = crate::gest_artifact_values::artifact_from_values(inputs).map_err(|why| StorageError::state(why.to_string()))?;
            let bytes = crate::gest_ticket::compartment_paths_change_bytes(&next, &after, ticket.as_bytes(), request.user.as_bytes(), date, width).map_err(|why| StorageError::state(why.to_string()))?;
            tx.store_change(&self.principal, &mut creation, origin, &bytes, &mut budget, &mut sql, &mut parse).await?;
            // The checks of a new compartment, on the stored rows.
            let rows = bounded_rows(&mut tx, super::change_store::ALL_COMPARTMENTS, vec![], usize::MAX, super::issue_ticket::proof_row_bytes(limits.admission), &mut budget).await?;
            let published = tx.published_registry().await?;
            tx.check_compartment_config(&rows, &published, &mut budget).await?;
            tx.refuse_equal_patterns(&mut budget).await?;
            tx.refuse_foreign_claims(&mut budget).await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget).await?;
            Ok(PathsEdited::Written { before, after, code })
        }
        .await;
        let result = tx.record(result);
        match result {
            Ok(edited @ PathsEdited::Written { .. }) => tx.commit().await.map(|()| edited),
            other => {
                tx.rollback().await?;
                other
            }
        }
    }
}

impl crate::storage::WriteTransaction<'_> {
    /// Give the refusal of an edit of a list, by the rules of point s and of the call of
    /// 2026-12-11 on points o and p.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `id` - The registry ID of the edited compartment.
    /// * `name` - Its name.
    /// * `natives` - The ID, the name and the list of each native compartment, as stored.
    /// * `edited` - The same, with the new list of the edited compartment.
    /// * `before` - The stored list of the edited compartment.
    /// * `after` - Its new list.
    /// * `files` - The working files of the current working copy.
    /// * `limits` - The ceilings of the call.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The refusal, or `None` when the new list keeps every rule.
    /// # Errors
    /// Refuses a list over the ceilings of a matcher, exhausted ceilings and SQL failures.
    #[allow(
        clippy::too_many_arguments,
        reason = "the check reads both lists, the tracked paths and every C of the compartment"
    )]
    async fn refusal(
        &mut self,
        principal: &super::Principal,
        id: &str,
        name: &str,
        natives: &[(String, String, Vec<String>)],
        edited: &[(String, String, Vec<String>)],
        before: &[String],
        after: &[String],
        files: &[String],
        limits: IssueLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<Option<String>, StorageError> {
        // Two compartments that hold one pattern, in any letter case.
        let lists: Vec<(String, Vec<String>)> = edited
            .iter()
            .map(|(_, name, list)| (name.clone(), list.clone()))
            .collect();
        if let Some(overlap) =
            find_overlap(&lists, std::iter::empty()).map_err(StorageError::state)?
        {
            return Ok(Some(overlap.to_string()));
        }
        // A tracked path that a new pattern and a pattern of another compartment claim.
        let added: Vec<String> = after
            .iter()
            .filter(|pattern| !before.contains(pattern))
            .cloned()
            .collect();
        let tracked = self.tracked_paths(work).await?;
        for (_, other, list) in natives.iter().filter(|(other, _, _)| other != id) {
            let pair = [
                (other.clone(), list.clone()),
                (name.to_owned(), added.clone()),
            ];
            let known = tracked.iter().chain(files).map(String::as_str);
            if let Some(overlap) = find_overlap(&pair, known).map_err(StorageError::state)? {
                return Ok(Some(overlap.to_string()));
            }
        }
        // A path of a compartment that the edit would take from it.
        let old = Claims::with_ids(natives).map_err(StorageError::state)?;
        let new = Claims::with_ids(edited).map_err(StorageError::state)?;
        let owned = bounded_rows(self, "SELECT DISTINCT pathname,compartment,'a working copy tracks' FROM g_vfile WHERE compartment IS NOT NULL UNION SELECT pathname,compartment,'a working copy can undo to' FROM g_undo_vfile WHERE compartment IS NOT NULL ORDER BY 1,2,3", vec![], usize::MAX, limits.admission.parser.input_bytes, work).await?;
        let mut held: Vec<(String, String, String)> = Vec::new();
        // The time of the purge of each path whose newest C holds no bytes of it.
        let mut purged = std::collections::BTreeMap::new();
        // The check-ins come first, because no step of a working copy frees their paths.
        // Each C of every branch of a compartment counts, so the refusal names one.
        for (owner, owner_name, _) in natives {
            for (path, (hash, at)) in self
                .branch_paths(principal, owner, limits.admission, work, parse)
                .await?
            {
                if let Some(at) = at {
                    purged.insert((path.clone(), owner.clone()), at);
                }
                held.push((
                    path,
                    owner.clone(),
                    format!("the check-in {hash} of a branch of {owner_name} holds"),
                ));
            }
        }
        for row in &owned {
            held.push(text_triple(row)?);
        }
        for (path, owner, how) in &held {
            let claimed = |claims: &Claims| -> Result<Option<String>, StorageError> {
                Ok(claims
                    .named(path, false)
                    .map_err(StorageError::state)?
                    .and_then(|claim| claim.id.map(str::to_owned)))
            };
            let (was, will) = (claimed(&old)?, claimed(&new)?);
            if was.as_deref() != Some(owner.as_str()) || will.as_deref() == Some(owner.as_str()) {
                continue;
            }
            let owner_name = natives
                .iter()
                .find(|(other, _, _)| other == owner)
                .map_or(owner.as_str(), |(_, name, _)| name.as_str());
            // The time of the purge when the newest C that holds the path holds no bytes
            // of it (the rule of `purge_time` of `purge.rs`).
            let purged_at = how
                .starts_with("the check-in")
                .then(|| purged.get(&(path.clone(), owner.clone())))
                .flatten();
            let why = match will.and_then(|will| {
                natives
                    .iter()
                    .find(|(other, _, _)| *other == will)
                    .map(|(_, name, _)| name.clone())
            }) {
                Some(taker) => format!(
                    "the new list would give {path:?} to the compartment {taker}, but {how} it for the compartment {owner_name}{}; a path stays with the compartment that holds it",
                    purged_at.map_or_else(String::new, |at| format!(
                        ", also after gos v purge removed its bytes there on {at}"
                    ))
                ),
                None => {
                    let way = if let Some(at) = purged_at {
                        format!(
                            "because a path that a check-in of any branch of the compartment holds stays with it, also after gos v purge removed its bytes there on {at}"
                        )
                    } else if how.starts_with("the check-in") {
                        "because a path that a check-in of any branch of the compartment holds stays with it, since gos v update to an older version could write it again".to_owned()
                    } else if how.contains("undo") {
                        "or first clear the saved state with a commit or a gos v checkout in that working copy".to_owned()
                    } else {
                        format!(
                            "or, while it is a pending add, first drop it with gos v rm --path {path} in each working copy that tracks it"
                        )
                    };
                    format!(
                        "no pattern of the new list claims {path:?}, but {how} it for the compartment {owner_name}, and it would become a code path that a commit could make public; keep a pattern that matches it {way}"
                    )
                }
            };
            return Ok(Some(why));
        }
        Ok(None)
    }

    /// Give each path that a working copy tracks as code and that the edited compartment
    /// claims after the edit and not before.
    /// # Arguments
    /// * `id` - The registry ID of the edited compartment.
    /// * `natives` - The ID, the name and the list of each native compartment, as stored.
    /// * `edited` - The same, with the new list.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The paths, in byte order.
    /// # Errors
    /// Refuses a list over the ceilings of a matcher, exhausted ceilings and SQL failures.
    async fn claimed_code(
        &mut self,
        id: &str,
        natives: &[(String, String, Vec<String>)],
        edited: &[(String, String, Vec<String>)],
        work: &mut Budget,
    ) -> Result<Vec<String>, StorageError> {
        let old = Claims::with_ids(natives).map_err(StorageError::state)?;
        let new = Claims::with_ids(edited).map_err(StorageError::state)?;
        let rows = bounded_rows(
            self,
            "SELECT DISTINCT pathname FROM g_vfile WHERE compartment IS NULL ORDER BY 1",
            vec![],
            usize::MAX,
            1 << 16,
            work,
        )
        .await?;
        let mut code = Vec::new();
        for row in &rows {
            let path = &super::compartment_branch::text_cell(row)?;
            let id_of = |claims: &Claims| -> Result<Option<String>, StorageError> {
                Ok(claims
                    .named(path, false)
                    .map_err(StorageError::state)?
                    .and_then(|claim| claim.id.map(str::to_owned)))
            };
            if id_of(&new)?.as_deref() == Some(id) && id_of(&old)?.as_deref() != Some(id) {
                code.push(path.clone());
            }
        }
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A patch removes, then adds at the end; a replacement takes the list as given. Each
    /// refuses a removal of a pattern that the list lacks, an addition of one that it
    /// holds, and a list that the rules of a list refuse.
    #[test]
    fn next_list_patches_and_replaces() {
        let before = vec!["a/*".to_owned(), "b/*".to_owned()];
        let add = ["c/*".to_owned()];
        let remove = ["a/*".to_owned()];
        assert_eq!(
            next_list(
                "n",
                &before,
                PathsChange::Patch {
                    add: &add,
                    remove: &remove
                }
            )
            .unwrap(),
            ["b/*", "c/*"]
        );
        let list = ["z".to_owned()];
        assert_eq!(
            next_list("n", &before, PathsChange::Replace(&list)).unwrap(),
            ["z"]
        );
        assert_eq!(
            next_list("n", &before, PathsChange::Replace(&[])).unwrap(),
            Vec::<String>::new()
        );
        let missing = ["x".to_owned()];
        assert!(
            next_list(
                "n",
                &before,
                PathsChange::Patch {
                    add: &[],
                    remove: &missing
                }
            )
            .unwrap_err()
            .contains("holds no path pattern")
        );
        let held = ["b/*".to_owned()];
        assert!(
            next_list(
                "n",
                &before,
                PathsChange::Patch {
                    add: &held,
                    remove: &[]
                }
            )
            .unwrap_err()
            .contains("already holds")
        );
        let bad = [".gossil/*".to_owned()];
        assert!(next_list("n", &before, PathsChange::Replace(&bad)).is_err());
    }

    /// The readers of a row give its values, and `None` for no row or another shape.
    #[test]
    fn the_row_readers_take_one_shape() {
        let text = |value: &str| Value::Text(value.into());
        assert_eq!(
            text_pair(&[vec![text("a"), text("b")]]),
            Some(("a".into(), "b".into()))
        );
        assert_eq!(text_pair(&[]), None);
        assert_eq!(text_pair(&[vec![text("a")]]), None);
        assert_eq!(
            integer_pair(&[vec![Value::Integer(1), Value::Integer(2)]]),
            Some((1, 2))
        );
        assert_eq!(integer_pair(&[vec![text("a"), Value::Integer(2)]]), None);
        assert_eq!(
            text_triple(&[text("a"), text("b"), text("c")]).unwrap(),
            ("a".into(), "b".into(), "c".into())
        );
        assert!(text_triple(&[Value::Null]).is_err());
    }
}
