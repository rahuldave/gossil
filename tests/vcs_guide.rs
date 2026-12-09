//! Run the user guide `docs/vcs.md` on the real executables.
//!
//! The module `guide_transcript` reads the commands of the guide, runs each one in a
//! fixture home with the user name `me`, and compares its output and its status with
//! the guide. It masks only the values that differ in each run, such as the IDs, the
//! hashes and the password. The fixture home stands for `~`.
//!
//! The section "Share files with a team" runs stock `fossil`. The default test leaves out
//! each command that starts with `fossil `, and runs every `gos` command. The ignored test
//! runs every command, with the pinned Fossil reference that `GOSSIL_FOSSIL_REFERENCE`
//! names.
//!
//! ## Recommendations
//! Run the ignored test with `just tutorial-fossil`, which runs the stock Fossil steps of
//! this guide and of the tutorial.
#[path = "support/guide_transcript.rs"]
mod guide_transcript;

use guide_transcript::{Masker, Step, run, steps};
use std::path::{Path, PathBuf};

/// Read the steps of the guide.
/// # Returns
/// Each command of the page, in order.
fn guide() -> Vec<Step> {
    let page = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/vcs.md");
    steps(&std::fs::read_to_string(page).unwrap())
}

/// Check that the guide runs each command that it teaches.
/// # Arguments
/// * `steps` - The steps of the page.
/// # Panics
/// Panics when the page runs no command of one of the verbs or no refused command, or
/// when its last command is not the stock Fossil read of a clone after a push.
fn covers_every_feature(steps: &[Step]) {
    // The guide walks init, open, add, commit, edit, status, update to an older version,
    // update back, cat, diff, revert, undo, redo, verify, and a backup and its restore. It
    // then commits on trunk, works on private and shared branches and tags, purges a
    // secret from a private branch, and shares through a clone.
    for verb in [
        "gos v init ",
        "gos v open ",
        "gos v add ",
        "gos v commit ",
        "gos v status ",
        "gos v log ",
        "gos v update ",
        "gos v cat ",
        "gos v diff ",
        "gos v revert ",
        "gos v undo ",
        "gos v redo ",
        "gos v verify ",
        "gos v backup ",
        "gos v branch list ",
        "gos v branch current ",
        "gos v branch new ",
        "gos v branch close ",
        "gos v tag add ",
        "gos v tag list ",
        "gos v tag find ",
        "gos v purge files ",
        "gos v purge list",
        "fossil clone ",
        "fossil remote off ",
        "fossil push ",
    ] {
        assert!(
            steps
                .iter()
                .any(|step| step.command.starts_with(verb) || step.command == verb.trim_end()),
            "the guide runs no {verb}"
        );
    }
    assert!(steps.iter().any(|step| step.status == 1));
    assert!(
        steps
            .iter()
            .any(|step| step.command.starts_with("gos v backup ")
                && step.command.contains("--restore")),
        "the guide restores no backup"
    );
    // The section "Work on a branch" names a version by each scope prefix.
    for prefix in ["-r private:", "-r shared:"] {
        assert!(
            steps.iter().any(|step| step.command.contains(prefix)),
            "the guide names no version with {prefix}"
        );
    }
    // A commit takes --scope only to start a shared branch, and the guide starts a private
    // branch with a commit.
    assert!(!steps.iter().any(|step| {
        step.command.starts_with("gos v commit ")
            && step.command.contains("--scope")
            && !step.command.contains("--branch")
    }));
    assert!(steps.iter().any(|step| {
        step.command.starts_with("gos v commit ")
            && step.command.contains("--branch ")
            && step.output.starts_with("Recorded private check-in: ")
    }));
    // The guide ends with a push of a later public commit on trunk to the stock clone, and
    // the timeline of the clone after it.
    let push = steps
        .iter()
        .rposition(|step| step.command.starts_with("fossil push "))
        .unwrap();
    assert!(
        steps[..push]
            .iter()
            .rev()
            .find(|step| step.command.starts_with("gos v commit "))
            .is_some_and(|step| step.output.starts_with("Recorded shared check-in: "))
    );
    assert_eq!(push + 2, steps.len());
    assert!(steps[push + 1].command.starts_with("fossil timeline "));
}

/// Make a fixture home, and run the steps there.
/// # Arguments
/// * `steps` - The steps to run.
/// * `fossil` - The folder that holds `fossil`, when the run includes Fossil.
/// # Returns
/// The fixture, which the caller keeps until it has read the files.
fn run_in_home(steps: &[Step], fossil: Option<&Path>) -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_gos")).parent().unwrap();
    let mut path = vec![bin];
    path.extend(fossil);
    run(steps, &home, &path);
    (temp, home)
}

/// Check the files that the guide leaves in its checkout.
/// # Arguments
/// * `home` - The fixture home.
fn ends_with_the_files_of_the_page(home: &Path) {
    let work = home.join("demo/work");
    // The working copy ends at the tip of trunk, which holds no working file of the
    // private branch notes.
    assert!(!work.join("notes.txt").exists());
    assert_eq!(
        std::fs::read_to_string(work.join("README.md")).unwrap(),
        "# Demo\n"
    );
    assert_eq!(
        std::fs::read_to_string(work.join("plans/summer.txt")).unwrap(),
        "Paint the fence\nSwim in the lake\n"
    );
}

#[test]
/// Each `gos` command of the guide gives the output that the guide shows.
fn the_vcs_guide_runs_end_to_end() {
    let steps = guide();
    covers_every_feature(&steps);
    let without_fossil: Vec<Step> = steps
        .into_iter()
        .filter(|step| !step.command.starts_with("fossil "))
        .collect();
    let (_temp, home) = run_in_home(&without_fossil, None);
    ends_with_the_files_of_the_page(&home);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
/// Each command of the guide, stock Fossil included, gives the output that the guide shows.
fn the_vcs_guide_runs_with_stock_fossil() {
    let reference =
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable");
    let folder = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(&reference, folder.path().join("fossil")).unwrap();
    let (_temp, home) = run_in_home(&guide(), Some(folder.path()));
    ends_with_the_files_of_the_page(&home);
    // The guide leaves the stock clone beside the repository.
    assert!(home.join("demo/team.fossil").is_file());
}

#[test]
/// The parser reads commands, outputs and statuses, and the mask hides only the values
/// that differ in each run.
fn the_parser_and_the_mask_read_the_guide_format() {
    let guide = "text\n```sh\n$ skipped\n```\n```text\n$ a\none\ntwo\n$ b  # exit status 1\n```\n";
    let steps = steps(guide);
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0].command, "a");
    assert_eq!(steps[0].output, "one\ntwo\n");
    assert_eq!(steps[0].status, 0);
    assert_eq!(steps[1].command, "b");
    assert_eq!(steps[1].status, 1);
    let mut masker = Masker::default();
    assert_eq!(
        masker.mask("project-id: 0123456789abcdef\nadmin-user: me (initial remote-access password is \"x9\")\nhead 0123456789 and fedcba9876543210ff, short abc12\n"),
        "project-id: H1:16\nadmin-user: me (initial remote-access password is PASSWORD)\nhead H1:10 and H2:18, short abc12\n"
    );
    // The names go on across outputs, so that a later output keeps the same name.
    assert_eq!(masker.mask("fedcba9876"), "H2:10");
    // The time of a purge is masked after `purged on ` and in a line of `purge list`, and
    // a date elsewhere stays.
    let hash = "ab".repeat(32);
    assert_eq!(
        masker.mask(&format!(
            "a.txt: purged on 2026-12-09 14:01:32\n{hash} 2026-12-09 14:01:32 a.txt\nupdated-to: 2026-12-01 09:03:00 UTC\n"
        )),
        "a.txt: purged on TIME\nH3:64 TIME a.txt\nupdated-to: 2026-12-01 09:03:00 UTC\n"
    );
}
