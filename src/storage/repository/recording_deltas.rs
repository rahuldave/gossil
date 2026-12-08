//! Deltify the old versions that a check-in replaces, in the order of `fossil commit`.
//!
//! Fossil's `commit_cmd` stores each changed file and then calls `content_deltify` on
//! the previous version of that file. After it stores the manifest,
//! `manifest_crosslink` calls `content_deltify` on the parent manifest, then again on
//! the previous version of each changed file, in the order of the manifest, and then on
//! each merge parent. `DeltaPlan` collects the same pairs, and `deltify_check_in`
//! makes the same calls, so a Gossil commit stores the same deltas as Fossil.
//!
//! ## Recommendations
//! Keep the order of the calls of Fossil. Only the second call for the same pair
//! resolves a loop between a returning version and its successor.
use crate::storage::content::deltify::ReadyDeltas;
use crate::storage::{StorageError, WriteTransaction, content::Budget};
use std::collections::BTreeSet;

/// The pairs of one check-in that a commit deltifies, each as (old version, new
/// version) by RID.
#[derive(Default)]
pub(super) struct DeltaPlan {
    /// Each changed file whose checkout row has a version, with the key of its row,
    /// as `commit_cmd` of Fossil visits the rows of `vfile`.
    rows: Vec<(i64, i64, i64)>,
    /// Each file whose version differs from the same path of the parent, in the order
    /// of the paths, as `add_mlink` of Fossil visits the files of the manifest.
    files: Vec<(i64, i64)>,
}

impl DeltaPlan {
    /// Note one file that the commit stored.
    /// # Arguments
    /// * `row` - The key of its checkout row.
    /// * `row_rid` - The version of its checkout row, 0 for an addition.
    /// * `parent_rid` - Its version in the parent check-in, if the parent has the path.
    /// * `rid` - Its new version.
    pub(super) fn note(&mut self, row: i64, row_rid: i64, parent_rid: Option<i64>, rid: i64) {
        // Fossil checkin.c: if( nrid!=rid ){ if( rid>0 ) content_deltify(rid,&nrid,1,0); }
        if row_rid > 0 && row_rid != rid {
            self.rows.push((row, row_rid, rid));
        }
        // Fossil manifest.c add_one_mlink: if( pid && fid ) content_deltify(pid,&fid,1,0);
        if let Some(parent_rid) = parent_rid.filter(|parent| *parent != rid) {
            self.files.push((parent_rid, rid));
        }
    }
}

/// Make the deltas of one check-in, and prove each rewritten artifact.
///
/// The calls come in the order of `fossil commit`. First the old version of each
/// changed file, in the order of the checkout rows. Then the primary parent manifest,
/// then the old version of each changed file again, in the order of the paths, and
/// then the merge parent. A second call for a pair repeats a refusal that comes before
/// the loop walk of the first, so the commit skips a pair whose first answer
/// `Deltified::repeats`. It makes every other second call, as Fossil does. The last call
/// of `commit_cmd`, for the checkout version, names the primary parent again, and Fossil
/// then finds it a delta or refuses it again, so the commit leaves it out.
///
/// The public root takes no private source, so it stays full: it is the primary parent
/// of the first private check-in and the merge parent of each later one.
/// # Arguments
/// * `tx` - The transaction of the commit.
/// * `plan` - The pairs of the files.
/// * `manifest` - The RID of the new manifest.
/// * `primary` - The RID of the primary parent manifest.
/// * `merge` - The RID of the merge parent, if any.
/// * `ready` - The deltas of the files that the commit made before its transaction.
/// * `work` - The operation's content budget.
/// # Returns
/// Success after every delta is made and proven.
/// # Errors
/// Refuses unreadable or corrupt content, a loop, a failed proof, exhausted work and SQL
/// failures. The caller rolls back the whole commit.
pub(super) async fn deltify_check_in(
    tx: &mut WriteTransaction<'_>,
    mut plan: DeltaPlan,
    manifest: i64,
    primary: i64,
    merge: Option<i64>,
    ready: Option<&dyn ReadyDeltas>,
    work: &mut Budget,
) -> Result<(), StorageError> {
    let mut rewritten = BTreeSet::new();
    let mut settled = BTreeSet::new();
    plan.rows.sort_unstable();
    for (_, old, new) in plan.rows {
        let outcome = tx
            .deltify_with(old, new, work, &mut rewritten, ready)
            .await?;
        if outcome.repeats() {
            settled.insert((old, new));
        }
    }
    tx.deltify(primary, manifest, work, &mut rewritten).await?;
    for pair in plan.files {
        if !settled.contains(&pair) {
            tx.deltify_with(pair.0, pair.1, work, &mut rewritten, ready)
                .await?;
        }
    }
    if let Some(merge) = merge {
        tx.deltify(merge, manifest, work, &mut rewritten).await?;
    }
    #[cfg(test)]
    if TAMPER.with(|slot| slot.replace(false)) {
        // A source control breaks each new delta, so that the proof must refuse it.
        for rid in &rewritten {
            tx.execute_bound(
                "UPDATE blob SET content=?1 WHERE rid=?2 AND rid IN(SELECT rid FROM delta)",
                vec![
                    libsql::Value::Blob(crate::compression::pack(b"1\n1:x0;", -1).unwrap()),
                    libsql::Value::Integer(*rid),
                ],
            )
            .await?;
        }
    }
    tx.prove_rewritten(&rewritten, work).await
}

#[cfg(test)]
thread_local! {
    /// A source control sets it to break each new delta before the proof reads it.
    pub(super) static TAMPER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
