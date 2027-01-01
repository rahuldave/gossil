//! Land a private branch on `trunk`, for `gos v land BRANCH`.
//!
//! A land writes the tree of the tip of a private branch into one new public check-in L
//! on `trunk`, in one write transaction. L has the tip of `trunk` as its one parent and
//! names no private check-in, so it is the check-in that `gos v commit` would write at
//! the tip of `trunk` with the working files of that tree. The history of the branch
//! stays private. Each working file that L adds or changes on `trunk` becomes public
//! through the put of a commit, which makes a private version of a working file public and
//! deletes its row of the private ledger.
//!
//! The land also brings the notes. When the notes of a native compartment differ between
//! the tip of the branch and the tip of `trunk`, it writes one private check-in C in the
//! same transaction. The C names L by its code card, and holds the tree of the paired C of
//! the tip of the branch. It follows the paired C of the tip of `trunk`, on the branch
//! `gossil-compartment/ID/trunk`. A land that would drop a change of the notes of `trunk`
//! refuses with status 1 and names the commands that copy each change to the branch. No
//! working copy moves.
//!
//! A land refuses each top-level name of the tree of the branch that the tip of `trunk`
//! does not hold. The rule is that of the walk of `gos v add .` on `trunk`, so a land makes
//! public no name that the walk holds back (owner decision of 2026-12-31).
//!
//! A new path is a path of the tree of the branch that the tip of `trunk` does not hold.
//! The land also refuses each new path that the same walk leaves out because of the setting
//! `dotfiles`, `ignore-glob` or `clean-glob`. So a land makes public no working file that
//! add would skip (owner decision of 2026-12-31).
//!
//! The design is the section "Land" of `compartment-branches-amendment.md` of the
//! specification, with the calls of its section "Calls of the developer for slice 5, the
//! land of the code".
//!
//! ## Recommendations
//! Keep each refusal inside the transaction, before the first put, and keep the writer of
//! L the one writer of a public check-in.
use super::compartment_branch::text_cell;
use super::recorded_history::{Parents, Reach, RecordedCommit, RecordedFile, bounded_rows};
use super::recording::{
    CompartmentCheckIn, NewC, NewCheckIn, PHASES, latest_checkin, manifest_parent,
};
use super::recording_deltas::DeltaPlan;
use super::recording_manifest::{CardKind, CodeCard};
use super::recording_manifest::{PrivateManifestSpec, PrivateParents};
use super::tracking::capture::Left;
use super::update::ensure;
use super::{AdmissionLimits, CheckoutView, LocalOwnerRepository, ParseWork, StorageError};
use crate::storage::WriteTransaction;
use crate::storage::content::Budget;
use crate::storage::policy::Principal;
use libsql::Value;

/// One request of `gos v land`.
#[derive(Clone, Copy, Debug)]
pub struct LandRequest<'a> {
    /// The view of the working copy where the land runs, which the command read before.
    pub expected: &'a CheckoutView,
    /// The name of the private branch.
    pub branch: &'a str,
    /// The user of L.
    pub actor: &'a [u8],
    /// The comment of L.
    pub comment: &'a [u8],
    /// Its native date token. The command does not read it when `clock` is set.
    pub date: &'a [u8],
    /// Date L by the clock in the write transaction, as [`super::ClockDate`] says, in
    /// place of `date`. `None` keeps `date`.
    pub clock: Option<super::ClockDate>,
    /// Roll the transaction back at the end.
    pub dry_run: bool,
    /// The path ceiling of `gos v add`, by which the land tries each added path against
    /// the dot-file rule and the patterns of the walk of add.
    pub tracking: super::TrackingLimits,
}

/// What `gos v land` wrote, or what a dry run would write.
#[derive(Clone, Debug)]
pub struct LandOutcome {
    /// The full hash of L.
    pub hash: String,
    /// The full hash of the tip of the branch, whose tree L holds.
    pub tip: String,
    /// The full hash of the tip of `trunk` before the land, the one parent of L.
    pub parent: String,
    /// The paths that L adds or changes on `trunk`, in path order. These are the working
    /// files whose bytes the land makes public, as the `PUBLISH` lines of a commit name
    /// them.
    pub published: Vec<String>,
    /// The check-in C of each compartment whose notes the land brought to `trunk`, in the
    /// order of the registry ID. Each names L and is private.
    pub compartments: Vec<CompartmentCheckIn>,
}

/// The refusal of a land over a Git worktree.
const GIT_LAND: &str = "land refuses here: the root of this working copy holds .git, so Git holds the code of this working copy, and Gossil records no code here (decision 9). Run gos v land in a working copy with no .git at its root; nothing was changed";

/// The first parent of the first check-in of the chain of commits of a branch tip, which
/// is the check-in where the branch starts.
const START: &str = "SELECT b.uuid FROM tagxref x JOIN plink p ON p.cid=x.origid AND p.isprim=1 JOIN blob b ON b.rid=p.pid WHERE x.rid=?1 AND x.tagid=8 AND x.tagtype>0";

/// The ID and the name of each native compartment, in the order of the ID.
const NATIVE: &str = "SELECT compartment_id,name FROM g_compartment WHERE backend='native' AND declaration_payload IS NOT NULL ORDER BY compartment_id";

/// The one parent of a check-in, in the table `plink`.
const PARENT: &str = "SELECT coalesce((SELECT pid FROM plink WHERE cid=?1 AND isprim=1),0)";

/// The check-in C of one compartment that a land writes.
struct LandC {
    /// The registry ID of the compartment.
    id: String,
    /// The name of the compartment.
    name: String,
    /// The paired C of the tip of `trunk` whole, or the shared root, which the C follows.
    parent: RecordedCommit,
    /// When the code of the branch is the code of `trunk`, the commands that bring each
    /// change of these notes since the base to `trunk`, or `None` when there is none.
    bring: Option<String>,
    /// The tree of the paired C of the tip of the branch, captured and purged paths
    /// included. The writer of a C leaves out the purged ones.
    tree: Vec<RecordedFile>,
}

/// Give the files of a C that hold bytes, by path, each with its hash and its mode, less
/// each version that a purge removed.
/// # Arguments
/// * `files` - The files of the C.
/// # Returns
/// The map.
fn kept(files: &[RecordedFile]) -> std::collections::BTreeMap<&str, (&str, i64)> {
    files
        .iter()
        .filter(|file| file.rid != 0)
        .map(|file| (file.path.as_str(), (file.hash.as_str(), file.mode)))
        .collect()
}

/// The files of a C by path, from [`kept`].
type Kept<'a> = std::collections::BTreeMap<&'a str, (&'a str, i64)>;

/// Where a copy of notes comes from, for the commands of a refusal.
struct CopyFrom<'a> {
    /// The version name that `revert -r` and `cat -r` take, quoted for a shell.
    version: &'a str,
    /// The words that name it, such as `trunk` or `the branch`.
    words: &'a str,
    /// The words that name the other side, whose change a copy can replace.
    replaced: &'a str,
    /// Its files.
    files: &'a Kept<'a>,
}

/// Give the commands that copy the notes of some paths of one compartment from one C to
/// the working copy that shows another, one clause for each path.
///
/// A path that both hold takes `revert -r`, which writes its bytes and its mode. Revert
/// refuses a path that the working copy does not track, so a path that only the source
/// holds takes `cat -r` into a working file, with its folder and its mode, and `add`. A path
/// that the source lacks takes `rm`. Revert does not write a captured path, so each
/// captured path of one capture takes `cat -r` into a new folder, and one `capture --from`
/// of that folder. A capture keeps each of its files that the folder lacks, so the copy
/// changes only the paths named. A capture never removes a file, so a captured path that
/// the source lacks gets no clause.
/// # Arguments
/// * `compartment` - The name of the compartment.
/// * `from` - The source of the copy.
/// * `to` - The files of the C that the working copy shows.
/// * `base` - The files of the base, when the refusal says which copy replaces a change of
///   the working copy.
/// * `paths` - The paths, in path order.
/// # Returns
/// One sentence.
fn copy_words(
    compartment: &str,
    from: &CopyFrom<'_>,
    to: &Kept<'_>,
    base: Option<&Kept<'_>>,
    paths: &[&str],
) -> String {
    let quote = crate::vcs_tracking::shell_quote;
    let option = format!("--compartment {}", quote(compartment));
    let version = from.version;
    let mut steps = Vec::new();
    let mut captures: std::collections::BTreeMap<&str, Vec<(&str, i64, bool)>> =
        std::collections::BTreeMap::new();
    for path in paths {
        let q = quote(path);
        // A copy over a change of the working copy replaces that change.
        let replaces = base.is_some_and(|base| to.get(path) != base.get(path));
        let step = if super::compartment_branch::captured(path) {
            if let Some((_, mode)) = from.files.get(path) {
                let rest = &path[super::compartment_branch::CAPTURED.len()..];
                let capture = rest.split('/').next().unwrap_or(rest);
                captures
                    .entry(capture)
                    .or_default()
                    .push((path, *mode, replaces));
            }
            continue;
        } else if let Some((_, mode)) = from.files.get(path) {
            if to.contains_key(path) {
                format!("for {path} run gos v revert -r {version} {option} --path {q}")
            } else {
                let folder = path.rsplit_once('/').map_or(String::new(), |(folder, _)| {
                    format!("mkdir -p {} && ", quote(folder))
                });
                let exec = if *mode == 0 {
                    String::new()
                } else {
                    format!(" && chmod +x {q}")
                };
                // `test ! -e` keeps an untracked working file at the path.
                format!(
                    "for {path}, which the working copy lacks, run test ! -e {q} && {folder}gos v cat -r {version} {option} --path {q} > {q}{exec} and gos v add --path {q}"
                )
            }
        } else {
            format!(
                "for {path}, which {} removed, run gos v rm --path {q}",
                from.words
            )
        };
        steps.push(if replaces {
            format!("{step}, which replaces the change of {}", from.replaced)
        } else {
            step
        });
    }
    for (capture, files) in captures {
        let prefix = format!("{}{capture}/", super::compartment_branch::CAPTURED);
        let mut run = vec!["mkdir DIR".to_owned()];
        for (path, mode, _) in &files {
            let rel = &path[prefix.len()..];
            if let Some((folder, _)) = rel.rsplit_once('/') {
                run.push(format!("mkdir -p DIR/{}", quote(folder)));
            }
            run.push(format!(
                "gos v cat -r {version} {option} --path {} > DIR/{}",
                quote(path),
                quote(rel)
            ));
            if *mode != 0 {
                run.push(format!("chmod +x DIR/{}", quote(rel)));
            }
        }
        run.push(format!(
            "gos v capture --from DIR --as {} {option}",
            quote(capture)
        ));
        let named: Vec<&str> = files.iter().map(|(path, _, _)| *path).collect();
        let replaced: Vec<&str> = files
            .iter()
            .filter(|(_, _, replaces)| *replaces)
            .map(|(path, _, _)| *path)
            .collect();
        let step = format!(
            "for the capture {capture}, which holds {}, with DIR a new folder outside the working copy, run {}",
            named.join(" and "),
            run.join(" && ")
        );
        steps.push(if replaced.is_empty() {
            step
        } else {
            format!(
                "{step}, which replaces the change of {} to {}",
                from.replaced,
                replaced.join(" and ")
            )
        });
    }
    format!("In the compartment {compartment}: {}.", steps.join("; "))
}

/// Find the tip of the private branch that a land takes.
/// # Arguments
/// * `walk` - The walk of the tips.
/// * `name` - The name of the branch.
/// # Returns
/// The tip of its open chain of commits.
/// # Errors
/// Refuses `trunk`, the name of a branch of a compartment, a name that no branch
/// holds, a shared branch (as unsupported) and a branch with no open leaf.
fn land_tip<'w>(
    walk: &'w super::recorded_history::Walk,
    name: &str,
) -> Result<&'w super::recorded_history::BranchTip, StorageError> {
    if name == "trunk" {
        return Err(StorageError::state(
            "land refuses trunk: land copies the tree of a private branch onto trunk. Give the name of a private branch; nothing was changed",
        ));
    }
    if super::compartment_branch::reserved(name) {
        return Err(StorageError::state(format!(
            "land refuses {name:?}: it is a branch of a compartment, which holds notes and never lands on trunk. Give the name of a private branch of the code; nothing was changed"
        )));
    }
    let tips: Vec<&super::recorded_history::BranchTip> = walk
        .branch_tips
        .iter()
        .filter(|tip| tip.name == name)
        .collect();
    if tips.is_empty() {
        return Err(StorageError::state(format!(
            "land refuses {name:?}: no branch has that name. Run gos v branch list -a to see the branches; nothing was changed"
        )));
    }
    if tips.iter().any(|tip| !tip.private) {
        return Err(StorageError::unsupported(format!(
            "land refuses {name:?}: it is a shared branch, whose check-ins are public already, and land copies only a private branch. This build has no merge of a shared branch into trunk; nothing was changed"
        )));
    }
    tips.into_iter().find(|tip| !tip.closed).ok_or_else(|| {
        StorageError::state(format!(
            "land refuses {name:?}: the branch is closed. Run gos v branch reopen {name} first if its work should land; nothing was changed"
        ))
    })
}
/// Refuse a land whose tree holds a new top-level name, by the rule of add on `trunk`.
///
/// The walk of `.` of `gos v add` on `trunk` holds back each new top-level folder and
/// working file, by [`super::tracking::held_top`], so a land must not make such a name
/// public. The tracked folders are those of the tip of `trunk`, because a land has no row
/// of a working copy on `trunk`. Add takes every new working file of a first import, so a
/// land onto a tip of `trunk` that holds no working file goes on.
/// # Arguments
/// * `name` - The name of the branch.
/// * `trunk` - The working files of the tip of `trunk`.
/// * `added` - The paths of the tree that the tip of `trunk` does not hold.
/// * `work` - The operation ledger.
/// # Returns
/// Success when the tip of `trunk` holds each top-level name of the added paths.
/// # Errors
/// Refuses with each new top-level name, and the walk that shares it.
fn refuse_new_tops(
    name: &str,
    trunk: &[RecordedFile],
    added: &[&str],
    work: &mut Budget,
) -> Result<(), StorageError> {
    if trunk.is_empty() {
        return Ok(());
    }
    let folders: std::collections::BTreeSet<&str> = trunk
        .iter()
        .filter_map(|file| super::tracking::top_folder(&file.path))
        .collect();
    let mut held = std::collections::BTreeMap::new();
    for path in added {
        work.charge_decoded(path.len())?;
        if let Some((top, folder)) = super::tracking::held_top(path, &folders) {
            held.insert(top, folder);
        }
    }
    if held.is_empty() {
        return Ok(());
    }
    let words: Vec<String> = held
        .iter()
        .map(|(top, folder)| {
            let kind = if *folder { "folder" } else { "working file" };
            format!("the new top-level {kind} {top:?}")
        })
        .collect();
    // The names go into a command that the user may paste, so each is quoted for a POSIX
    // shell, as the held-back line of add quotes it.
    let adds: String = held
        .keys()
        .map(|top| format!(" --path {}", crate::vcs_tracking::shell_quote(top)))
        .collect();
    Err(StorageError::state(format!(
        "land refuses {name:?}: its tip holds {}, which the tip of trunk does not hold. The walk of gos v add on trunk holds such a name back, so a land may not make it public. To share it, land the branch without it and then add it on trunk: on the branch run gos v rm --path PATH for each working file of the name and gos v commit -m COMMENT, which keep the working files, then gos v land {} -m COMMENT, unless the name was the only change of the branch; then run gos v update trunk, gos v add{adds} at the root of the working copy, and gos v commit -m COMMENT. To keep it private, leave it out of the land in the same way; nothing was changed",
        join_words(&words),
        crate::vcs_tracking::shell_quote(name)
    )))
}

/// Say why the walk of add leaves out one added path of a land.
/// # Arguments
/// * `path` - The added path.
/// * `part` - The folder of the path, or the path, that the walk leaves out.
/// * `rule` - The rule that leaves it out.
/// # Returns
/// The path, then the reason in parentheses.
fn skip_words(path: &str, part: &str, rule: Left) -> String {
    let what = if part == path {
        "its name".to_owned()
    } else {
        format!("the folder {part:?}")
    };
    let why = match rule {
        Left::Dot => format!("{what} begins with a dot and the setting dotfiles is off"),
        Left::Ignore => format!("a pattern of the setting ignore-glob matches {what}"),
        Left::Clean => format!("a pattern of the setting clean-glob matches {what}"),
        Left::Reserved => "Fossil reserves its name for its checkout database".to_owned(),
        Left::Gossil => format!("{what} is a folder .gossil, which Gossil never tracks"),
        Left::Backup => {
            "its name is that of a copy of gos v backup, which holds all private data".to_owned()
        }
    };
    format!("{path:?} ({why})")
}

/// Join phrases as a list in English: `a`, `a and b`, or `a, b and c`.
/// # Arguments
/// * `words` - The phrases, at least one.
/// # Returns
/// The list.
fn join_words(words: &[String]) -> String {
    match words.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => words.concat(),
    }
}

impl WriteTransaction<'_> {
    /// Refuse a land whose tree holds a working file that `gos v purge` removed, by the
    /// rule of a purged working file, since L would name bytes that no SQLite file holds.
    /// # Arguments
    /// * `name` - The name of the branch.
    /// * `tip` - The tip of the branch.
    /// # Returns
    /// Success when the SQLite file holds each working file of the tree.
    /// # Errors
    /// Refuses the first purged working file by its path, and SQL failures.
    async fn refuse_purged_land(
        &mut self,
        name: &str,
        tip: &RecordedCommit,
    ) -> Result<(), StorageError> {
        for file in &tip.files {
            if let Some(at) = self.purge_time(file).await? {
                return Err(StorageError::state(format!(
                    "land refuses {name:?}: the tip {} names {}, and a public check-in may not name bytes that a purge removed. Remove the path on the branch with gos v rm and commit, then land again; nothing was changed",
                    tip.hash,
                    super::purge::purged_line(&file.path, &at)
                )));
            }
        }
        Ok(())
    }

    /// Refuse a land of a branch that does not start at the tip of `trunk` (open question
    /// c of the compartment addressing amendment).
    /// # Arguments
    /// * `name` - The name of the branch.
    /// * `tip` - The RID of the tip of the branch.
    /// * `trunk` - The tip of `trunk`, or the shared root before the first check-in of
    ///   `trunk`.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success when the first parent of the first check-in of the branch is the tip of
    /// `trunk`.
    /// # Errors
    /// Refuses another start, with the start and the tip, and SQL failures.
    async fn refuse_moved_trunk(
        &mut self,
        name: &str,
        tip: i64,
        trunk: &str,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let rows = bounded_rows(self, START, vec![Value::Integer(tip)], 1, 256, work).await?;
        let start = text_cell(rows.concat().as_slice())?;
        if start != trunk {
            return Err(StorageError::state(format!(
                "land refuses {name:?}: the branch starts at {start}, and the tip of trunk is {trunk}. Land takes a branch that starts at the tip of trunk, so that L drops no change of trunk, and this build has no merge. Run gos v update trunk, start a new branch there with gos v commit --branch NEW, bring the changes of {name} into it, and land that branch; nothing was changed"
            )));
        }
        Ok(())
    }

    /// Plan the check-in C of each compartment whose notes the land brings to `trunk`, and
    /// refuse a land that would drop notes of `trunk`.
    ///
    /// For each native compartment, the C of the land holds the tree of the paired C of
    /// the tip of the branch and follows the paired C of the tip of `trunk` (CBR-03). The
    /// land writes it only when the two trees differ, as a commit writes a C only for a
    /// compartment whose tree changed. Otherwise L takes the paired C of the tip of
    /// `trunk` through its first parent, with the same notes.
    ///
    /// The land refuses when the notes of `trunk` changed a path after the branch took its
    /// notes and the branch does not hold that change (CBR-T31, the section "Land"). The
    /// base is the nearest C that the paired C of both tips descend from, or the empty
    /// tree of the root. When the paired C of the tip of `trunk` is that base, the notes
    /// of the branch hold every note of `trunk`. A path of the base that a purge removed
    /// counts as absent.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `name` - The name of the branch.
    /// * `tip` - The RID and the hash of the tip of the branch.
    /// * `trunk` - The RID and the hash of the tip of `trunk`.
    /// * `root` - The shared root.
    /// * `same` - Whether the tree of the tip of the branch is the tree of the tip of
    ///   `trunk`. Such a land records nothing, so the plan then refuses no drop. Each C then
    ///   carries in `bring` the commands that copy each path that the branch changed since
    ///   the base, for the `No changes` refusal. It marks each copy that replaces a change
    ///   of `trunk`.
    /// * `limits` - The content and parser ceilings.
    /// * `ledgers` - The operation and parser ledgers.
    /// # Returns
    /// The C to write, in the order of the registry ID.
    /// # Errors
    /// Refuses each path of the notes of `trunk` that the land would drop, with the
    /// commands that copy it to the branch, and the refusals of the reads.
    #[allow(
        clippy::too_many_arguments,
        reason = "the plan takes both tips, the root and the ledgers"
    )]
    async fn plan_land_notes(
        &mut self,
        principal: &Principal,
        name: &str,
        tip: (i64, &str),
        trunk: (i64, &str),
        root: &RecordedCommit,
        same: bool,
        limits: AdmissionLimits,
        ledgers: (&mut Budget, &mut ParseWork),
    ) -> Result<Vec<LandC>, StorageError> {
        let (work, parse) = ledgers;
        let quoted = crate::vcs_tracking::shell_quote(name);
        let compartments = bounded_rows(self, NATIVE, Vec::new(), usize::MAX, 1024, work).await?;
        let mut planned = Vec::new();
        let mut lost = Vec::new();
        for row in &compartments {
            // Each row holds the ID and the name, as text.
            let (head, rest) = row.split_at(row.len().min(1));
            let id = text_cell(head)?;
            let compartment = text_cell(rest)?;
            let at_tip = self.paired_c(&id, tip, i64::MAX, work).await?;
            let at_trunk = self.paired_c(&id, trunk, i64::MAX, work).await?;
            if at_tip == at_trunk {
                continue;
            }
            let ours = self
                .c_or_root(principal, at_tip.as_ref(), root, limits, work, parse)
                .await?;
            let theirs = self
                .c_or_root(principal, at_trunk.as_ref(), root, limits, work, parse)
                .await?;
            if kept(&ours.files) == kept(&theirs.files) {
                continue;
            }
            let base = self
                .base_c(at_tip.as_ref(), at_trunk.as_ref(), root, work)
                .await?;
            let base = if base == at_trunk.as_ref().map(|(rid, _)| *rid) {
                theirs.clone()
            } else {
                match base {
                    Some(rid) => {
                        let hash = self.checkin_hash(rid, work).await?;
                        self.recorded_version(principal, &hash, limits, work, parse)
                            .await?
                    }
                    None => root.clone(),
                }
            };
            let (kept_base, kept_ours, kept_theirs) =
                (kept(&base.files), kept(&ours.files), kept(&theirs.files));
            let (base_files, our_files, their_files) = (&kept_base, &kept_ours, &kept_theirs);
            let all: std::collections::BTreeSet<&str> = their_files
                .keys()
                .chain(base_files.keys())
                .chain(our_files.keys())
                .copied()
                .collect();
            let bring = if same {
                // With the code of trunk, the land records nothing, and its refusal names
                // the commit on trunk that brings each change of the branch since the base.
                // A change of trunk alone stays, and a copy over one says so. A path that
                // both sides changed the same way needs no copy.
                let paths: Vec<&str> = all
                    .iter()
                    .copied()
                    .filter(|path| {
                        our_files.get(path) != base_files.get(path)
                            && our_files.get(path) != their_files.get(path)
                    })
                    .collect();
                let from = CopyFrom {
                    version: &quoted,
                    words: "the branch",
                    replaced: "trunk",
                    files: our_files,
                };
                (!paths.is_empty())
                    .then(|| copy_words(&compartment, &from, their_files, Some(base_files), &paths))
            } else {
                let paths: Vec<&str> = all
                    .iter()
                    .copied()
                    .filter(|path| {
                        their_files.get(path) != base_files.get(path)
                            && our_files.get(path) != their_files.get(path)
                    })
                    .collect();
                if !paths.is_empty() {
                    let from = CopyFrom {
                        version: "trunk",
                        words: "trunk",
                        replaced: "the branch",
                        files: their_files,
                    };
                    lost.push(copy_words(
                        &compartment,
                        &from,
                        our_files,
                        Some(base_files),
                        &paths,
                    ));
                    continue;
                }
                None
            };
            planned.push(LandC {
                id,
                name: compartment,
                parent: theirs,
                bring,
                tree: ours.files,
            });
        }
        if lost.is_empty() {
            return Ok(planned);
        }
        Err(StorageError::state(format!(
            "land refuses {name:?}: the notes of trunk changed after the branch took its notes, and the branch does not hold the change, so a land would drop it. {} Copy each change to the branch at the root of a working copy at its tip (gos v update {quoted}), run gos v commit -m COMMENT, then land again. The land then needs the version of trunk of each path named, so a change of the branch to such a path waits: commit it again on trunk after the land; nothing was changed",
            lost.join(" "),
        )))
    }

    /// Give a C whole, or the shared root for no C.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `c` - The RID and the hash of the C, or `None`.
    /// * `root` - The shared root.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The C with its files, captured and purged paths included, or the root.
    /// # Errors
    /// Gives the refusals of the read.
    async fn c_or_root(
        &mut self,
        principal: &Principal,
        c: Option<&(i64, String)>,
        root: &RecordedCommit,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<RecordedCommit, StorageError> {
        match c {
            Some((_, hash)) => {
                self.recorded_version(principal, hash, limits, work, parse)
                    .await
            }
            None => Ok(root.clone()),
        }
    }

    /// Give the nearest common ancestor of two C of one compartment, each C itself
    /// included, by the walk of their one parent in the table `plink` (rule P3).
    /// # Arguments
    /// * `ours` - The paired C of the tip of the branch, or `None`.
    /// * `theirs` - The paired C of the tip of `trunk`, or `None`.
    /// * `root` - The shared root, where each walk ends.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The RID of that C, or `None` when they share only the root.
    /// # Errors
    /// Refuses a walk longer than the check-ins of the SQLite file, and SQL failures.
    async fn base_c(
        &mut self,
        ours: Option<&(i64, String)>,
        theirs: Option<&(i64, String)>,
        root: &RecordedCommit,
        work: &mut Budget,
    ) -> Result<Option<i64>, StorageError> {
        let line = self
            .c_line(ours.map(|(rid, _)| *rid), root.rid, work)
            .await?;
        let seen: std::collections::BTreeSet<i64> = line.iter().copied().collect();
        Ok(self
            .c_line(theirs.map(|(rid, _)| *rid), root.rid, work)
            .await?
            .into_iter()
            .find(|rid| seen.contains(rid)))
    }

    /// Give a C and each C that it follows, nearest first, up to the root, which is left
    /// out.
    /// # Arguments
    /// * `c` - The RID of the C, or `None`.
    /// * `root` - The RID of the shared root.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The RIDs.
    /// # Errors
    /// Refuses a walk longer than the check-ins of the SQLite file, and SQL failures.
    async fn c_line(
        &mut self,
        c: Option<i64>,
        root: i64,
        work: &mut Budget,
    ) -> Result<Vec<i64>, StorageError> {
        let bound = super::recorded_history::bounded_scalar(
            self,
            "SELECT count(*) FROM plink",
            Vec::new(),
            work,
        )
        .await?;
        let mut line = Vec::new();
        let mut next = c;
        // A C follows the root or another C (rule P3), so the walk ends at the root. A
        // check-in with no parent gives 0 and ends it too.
        while let Some(rid) = next.filter(|rid| *rid != root && *rid != 0) {
            ensure(
                i64::try_from(line.len()).unwrap_or(i64::MAX) <= bound,
                "the walk of the parents of a check-in C did not reach the root",
            )?;
            line.push(rid);
            next = Some(
                super::recorded_history::bounded_scalar(
                    self,
                    PARENT,
                    vec![Value::Integer(rid)],
                    work,
                )
                .await?,
            );
        }
        Ok(line)
    }

    /// Give the hash of a check-in by its RID.
    /// # Arguments
    /// * `rid` - The RID.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The full hash.
    /// # Errors
    /// Refuses a RID of no artifact, and SQL failures.
    async fn checkin_hash(&mut self, rid: i64, work: &mut Budget) -> Result<String, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT uuid FROM blob WHERE rid=?1",
            vec![Value::Integer(rid)],
            1,
            256,
            work,
        )
        .await?;
        text_cell(rows.concat().as_slice())
    }

    /// Refuse each path that L adds to `trunk` and that the walk of `gos v add .` on
    /// `trunk` would leave out, by the rule of that walk, so a land makes public no working
    /// file that add would skip (owner decision of 2026-12-31).
    ///
    /// The walk leaves out a name that begins with `.` unless the setting `dotfiles` is on,
    /// and a path that a pattern of the setting `ignore-glob` or `clean-glob` matches. The
    /// settings are the rows of the table `config` of the SQLite file, as add reads them.
    /// Whatever the settings say, it also leaves out a working file whose name Fossil
    /// reserves, or whose name is that of a copy of `gos v backup`. A named add refuses
    /// those too, so the refusal gives no add for them.
    /// # Arguments
    /// * `name` - The name of the branch.
    /// * `added` - The paths of the tree that the tip of `trunk` does not hold.
    /// * `tracking` - The path ceiling of add.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success when the walk would reach each added path.
    /// # Errors
    /// Refuses with every such path, the rule that leaves each out, and the way to share
    /// it; a pattern failure and SQL failures.
    async fn refuse_skipped_land(
        &mut self,
        name: &str,
        added: &[&str],
        tracking: super::TrackingLimits,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        if added.is_empty() {
            return Ok(());
        }
        let rules = self
            .walk_rules(&super::AddOptions::default(), tracking, None)
            .await?;
        let mut skipped = Vec::new();
        // The paths go into commands that the user may paste, so each is quoted for a
        // POSIX shell, as the held-back line of add quotes it. A named add shares a path
        // that the settings leave out, and refuses a name that the walk leaves out
        // whatever the settings say.
        let (mut removed, mut shared, mut never) = (String::new(), String::new(), Vec::new());
        for path in added {
            work.charge_decoded(path.len())?;
            if let Some((part, rule)) = rules.skips(path, tracking)? {
                skipped.push(skip_words(path, part, rule));
                let quoted = format!(" --path {}", crate::vcs_tracking::shell_quote(path));
                removed.push_str(&quoted);
                // The first rule gives the reason, and a name that no add takes, whichever
                // rule the walk meets first, gets no add.
                if super::tracking::capture::never_added(path) {
                    never.push(format!("{path:?}"));
                } else {
                    shared.push_str(&quoted);
                }
            }
        }
        if skipped.is_empty() {
            return Ok(());
        }
        let branch = crate::vcs_tracking::shell_quote(name);
        let listed = join_words(&skipped);
        if never.is_empty() {
            return Err(StorageError::state(format!(
                "land refuses {name:?}: its tip holds {listed}, which the tip of trunk does not hold. The walk of gos v add . on trunk leaves such a path out, so a land may not make it public. To share it, land the branch without it and then add it by name on trunk, since add tracks a named path whatever the settings say. On the branch run gos v rm{removed} and gos v commit -m COMMENT, which keep the working files, then gos v land {branch} -m COMMENT, unless those paths were the only change of the branch. Then run gos v update trunk, gos v add{shared} at the root of the working copy, and gos v commit -m COMMENT. To keep it private, leave it out of the land in the same way; nothing was changed"
            )));
        }
        // A name that gos v add refuses can never be shared, so the way out only leaves
        // it out of the land.
        let share = if shared.is_empty() {
            String::new()
        } else {
            format!(
                ". To share the others, then run gos v update trunk, gos v add{shared} at the root of the working copy, and gos v commit -m COMMENT, since add tracks a named path whatever the settings say"
            )
        };
        Err(StorageError::state(format!(
            "land refuses {name:?}: its tip holds {listed}, which the tip of trunk does not hold. The walk of gos v add . on trunk leaves such a path out, so a land may not make it public. gos v add refuses {} by name too, so no land may share such a path. On the branch run gos v rm{removed} and gos v commit -m COMMENT, which keep the working files, then gos v land {branch} -m COMMENT, unless those paths were the only change of the branch{share}; nothing was changed",
            join_words(&never)
        )))
    }

    /// Refuse a path that L adds to `trunk` and that a pattern of a compartment claims,
    /// by the rule of add, as a commit refuses a pending add of such a path.
    /// # Arguments
    /// * `name` - The name of the branch.
    /// * `added` - The paths of the tree that the tip of `trunk` does not hold.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success when no pattern claims an added path.
    /// # Errors
    /// Refuses the first claimed path by its name, and SQL failures.
    async fn refuse_claimed_land(
        &mut self,
        name: &str,
        added: &[&str],
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        if added.is_empty() {
            return Ok(());
        }
        let claims = self.path_claims(work).await?;
        for path in added {
            work.charge_decoded(path.len())?;
            if let Some(claim) = claims.named(path, false).map_err(StorageError::state)? {
                return Err(StorageError::state(format!(
                    "land refuses {name:?}: its tip holds {path:?} as code, which trunk does not hold, and {}. A land would make it public on trunk. Run gos v rm --path {path:?} on the branch and commit, then land again; nothing was changed",
                    super::path_roles::owner_words(claim)
                )));
            }
        }
        Ok(())
    }
}

impl LocalOwnerRepository {
    /// Land the tree of the tip of a private branch on `trunk`, as one new public
    /// check-in L.
    ///
    /// L holds the tree of the tip of the branch, has the tip of `trunk` as its one
    /// parent, and carries the user, the comment and the date of the request. It is
    /// written through the writer of a commit on `trunk`, so its bytes are those of
    /// `fossil commit` at the tip of `trunk` with that tree. Each working file that L adds
    /// or changes on `trunk` becomes public through the put of a commit, which refuses
    /// bytes that are not the version of a working file alone. The check-ins of the
    /// branch stay private.
    ///
    /// In the same transaction it writes the check-in C of each compartment whose notes
    /// the land brings, through the writer of a C of a commit.
    ///
    /// No working copy moves. The command adds L and each C to the generation and to the
    /// pending version of the working copy where it runs, as `branch new` and a pin C do,
    /// and keeps its head and its rows.
    /// # Arguments
    /// * `checkout` - The admitted working copy.
    /// * `request` - The branch, the user, the comment, the date and the dry run.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// L, the tip of the branch, the old tip of `trunk`, the paths that L publishes and
    /// each C.
    /// # Errors
    /// Each refusal comes before any write, in this order. It refuses a working copy over
    /// a Git worktree, and the restore guard. It refuses `trunk`, a branch of a
    /// compartment, an unknown name, a shared branch (as unsupported) and a closed branch.
    /// It refuses a tree with a purged working file, and a branch that does not start at
    /// the tip of `trunk`.
    ///
    /// It then refuses a land that would drop a change of the notes of `trunk`, and an added
    /// path that a compartment claims. It refuses an added path that the walk of
    /// `gos v add .` on `trunk` would leave out by the setting `dotfiles`, `ignore-glob` or
    /// `clean-glob`. It refuses a new top-level name that the tip of
    /// `trunk` does not hold, and a tree equal to the tree of the tip of `trunk`. It also refuses a date that does not follow every
    /// check-in, and gives the refusals of the put, of the write and of the proof of the
    /// working copy.
    pub async fn land_branch(
        &mut self,
        checkout: &str,
        request: LandRequest<'_>,
        limits: AdmissionLimits,
    ) -> Result<LandOutcome, StorageError> {
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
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
            ensure(&before == request.expected, "land checkout changed")?;
            tx.require_recording_empty_tables().await?;
            tx.require_ready_checkout(checkout).await?;
            ensure(
                tx.checkout_targets(checkout, &mut work).await?
                    == super::compartment_branch::Targets::Alone,
                GIT_LAND,
            )?;
            // L is public, so the guard refuses it. The put refuses it too; this names it
            // before the reads.
            tx.refuse_restore_guard().await?;
            let root = tx.public_root().await?;
            let walk = tx
                .walk_recorded_history(
                    &self.principal,
                    &root,
                    limits,
                    &mut work,
                    &mut parse,
                    Reach::Parent,
                    Some(checkout),
                )
                .await?;
            let trunk = walk.trunk().clone();
            let found = land_tip(&walk, request.branch)?.clone();
            let tip = tx
                .recorded_version(&self.principal, &found.hash, limits, &mut work, &mut parse)
                .await?;
            tx.refuse_purged_land(request.branch, &tip).await?;
            tx.refuse_moved_trunk(request.branch, tip.rid, &trunk.hash, &mut work)
                .await?;
            // As a commit with nothing to record, a land that changes no file of trunk
            // records nothing.
            let same = tip.files.len() == trunk.files.len()
                && tip.files.iter().zip(&trunk.files).all(|(a, b)| {
                    a.path == b.path && a.hash == b.hash && a.mode == b.mode
                });
            let notes = tx
                .plan_land_notes(
                    &self.principal,
                    request.branch,
                    (tip.rid, &tip.hash),
                    (trunk.rid, &trunk.hash),
                    &walk.shared,
                    same,
                    limits,
                    (&mut work, &mut parse),
                )
                .await?;
            let old: std::collections::BTreeMap<&str, &RecordedFile> = trunk
                .files
                .iter()
                .map(|file| (file.path.as_str(), file))
                .collect();
            let added: Vec<&str> = tip
                .files
                .iter()
                .filter(|file| !old.contains_key(file.path.as_str()))
                .map(|file| file.path.as_str())
                .collect();
            tx.refuse_claimed_land(request.branch, &added, &mut work)
                .await?;
            tx.refuse_skipped_land(request.branch, &added, request.tracking, &mut work)
                .await?;
            refuse_new_tops(request.branch, &trunk.files, &added, &mut work)?;
            if same {
                // A public check-in with no change of the code would publish its comment,
                // so the notes alone do not land; a commit of notes on trunk brings them.
                let notes: Vec<String> = notes
                    .iter()
                    .filter_map(|c| {
                        c.bring.as_ref().map(|words| format!(
                            " Its notes of the compartment {} differ from those of trunk. To bring them, run gos v update trunk, then copy them at the root of the working copy. {words} Then run gos v commit -m COMMENT.",
                            c.name
                        ))
                    })
                    .collect();
                return Err(StorageError::state(format!(
                    "No changes: the tip of {:?} holds the tree of the tip of trunk, so the land records nothing.{}",
                    request.branch,
                    notes.concat()
                )));
            }
            let chosen = match request.clock {
                Some(_) => {
                    super::recording::clock_date(request.clock, tx.latest_event_date(&mut work).await?)?
                }
                None => None,
            };
            let date = chosen.as_deref().map_or(request.date, str::as_bytes);
            let began = super::recording::recording_clock(&mut tx, &mut work).await?;
            let receipt = tx.recording_receipt(began, &mut work).await?;
            // Each file that L adds or changes on trunk becomes public, one at a time, as
            // the put of a commit on trunk publishes a stored private version.
            let mut publish = Vec::new();
            let mut names = Vec::new();
            for file in &tip.files {
                if old.get(file.path.as_str()).is_some_and(|known| known.hash == file.hash) {
                    continue;
                }
                let bytes = tx
                    .read_recording_content_budget(&self.principal, &file.hash, &mut work)
                    .await?;
                tx.recording_put(
                    &self.principal,
                    &file.hash,
                    bytes,
                    receipt,
                    Some(&mut names),
                    limits,
                    &mut work,
                )
                .await?;
                publish.push(file.path.clone());
            }
            let latest = latest_checkin(&mut tx, &mut work).await?;
            let commit = NewCheckIn {
                spec: PrivateManifestSpec {
                    parents: PrivateParents::Shared {
                        parent: manifest_parent(&trunk),
                        start: None,
                        close: false,
                    },
                    files: &[],
                    actor: request.actor,
                    comment: request.comment,
                    date,
                    branch: "trunk",
                    tags: &[],
                    code: None,
                },
                files: &tip.files,
                parents: Parents {
                    root: &walk.shared,
                    primary: &trunk,
                    included: None,
                    private: false,
                    branch: None,
                },
                after: trunk.julian.max(latest),
                receipt,
                ready: None,
            };
            let (_, hash, _) = tx
                .write_check_in(
                    &self.principal,
                    commit,
                    Some(&mut names),
                    DeltaPlan::default(),
                    limits,
                    &mut work,
                    &mut parse,
                    PHASES,
                )
                .await?;
            // The C of each compartment names L, goes on the compartment branch of trunk,
            // and follows the paired C of the old tip of trunk, the first parent of L.
            // L is new, so it has no child to pin (CBR-05a).
            let mut compartments = Vec::new();
            for (written, c) in (1i64..).zip(&notes) {
                let branch = super::compartment_branch::code_branch_name(&c.id, "trunk");
                let new = NewC {
                    id: &c.id,
                    branch: &branch,
                    parent: &c.parent,
                    files: &c.tree,
                    card: CodeCard {
                        kind: CardKind::Code,
                        value: &hash,
                    },
                    actor: request.actor,
                    comment: request.comment,
                    date,
                    written,
                    receipt,
                };
                let (_, native_name) = tx
                    .write_c(&self.principal, new, &walk.shared, DeltaPlan::default(), limits, &mut work, &mut parse)
                    .await?;
                let (before, after) = (kept(&c.parent.files), kept(&c.tree));
                let changed = before
                    .keys()
                    .chain(after.keys())
                    .copied()
                    .collect::<std::collections::BTreeSet<&str>>()
                    .into_iter()
                    .filter(|path| before.get(path) != after.get(path))
                    .map(str::to_owned)
                    .collect();
                compartments.push(CompartmentCheckIn {
                    compartment: c.id.clone(),
                    name: c.name.clone(),
                    native_name,
                    changed,
                });
            }
            // L and each C count in the generation of the working copy, as a pin C does.
            let written = i64::try_from(compartments.len())
                .ok()
                .and_then(|count| count.checked_add(1))
                .ok_or(StorageError::state("recording generation exhausted"))?;
            tx.advance_branch_counters(checkout, &before, written, &mut work)
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            Ok(LandOutcome {
                hash,
                tip: tip.hash.clone(),
                parent: trunk.hash.clone(),
                published: publish,
                compartments,
            })
        }
        .await;
        let result = tx.record(result);
        if request.dry_run {
            tx.rollback().await?;
        } else {
            tx.commit().await?;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::join_words;

    #[test]
    fn a_list_of_phrases_joins_as_in_english() {
        let words = |list: &[&str]| {
            list.iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(join_words(&words(&["a"])), "a");
        assert_eq!(join_words(&words(&["a", "b"])), "a and b");
        assert_eq!(join_words(&words(&["a", "b", "c"])), "a, b and c");
    }

    #[test]
    fn a_copy_of_a_capture_names_what_it_replaces_and_skips_a_path_that_the_source_lacks() {
        use super::{CopyFrom, Kept, copy_words};
        let (a, gone) = (
            ".gossil/capture/web/a.html",
            ".gossil/capture/web/gone.html",
        );
        let from: Kept<'_> = [(a, ("h1", 0))].into_iter().collect();
        let to: Kept<'_> = [(a, ("h2", 0)), (gone, ("h3", 0))].into_iter().collect();
        let base: Kept<'_> = [(a, ("h0", 0)), (gone, ("h3", 0))].into_iter().collect();
        let source = CopyFrom {
            version: "trunk",
            words: "trunk",
            replaced: "the branch",
            files: &from,
        };
        // The working copy changed a.html since the base, so the copy replaces that change.
        // The source lacks gone.html, and a capture never removes a file, so it gets no clause.
        assert_eq!(
            copy_words("agent", &source, &to, Some(&base), &[a, gone]),
            "In the compartment agent: for the capture web, which holds .gossil/capture/web/a.html, with DIR a new folder outside the working copy, run mkdir DIR && gos v cat -r trunk --compartment 'agent' --path '.gossil/capture/web/a.html' > DIR/'a.html' && gos v capture --from DIR --as 'web' --compartment 'agent', which replaces the change of the branch to .gossil/capture/web/a.html."
        );
    }
}
