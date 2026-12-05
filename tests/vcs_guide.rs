//! Run the user guide `docs/vcs.md` on the real executables.
//!
//! The module `guide_transcript` reads the commands of the guide, runs each one in a
//! fixture home with the user name `me`, and compares its output and its status with
//! the guide. It masks only the values that differ in each run, such as the IDs, the
//! hashes and the password. The fixture home stands for `~`.
#[path = "support/guide_transcript.rs"]
mod guide_transcript;

use guide_transcript::{Masker, run, steps};
use std::path::Path;

#[test]
/// The commands of the guide give the outputs that the guide shows.
fn the_vcs_guide_runs_end_to_end() {
    let guide =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/vcs.md")).unwrap();
    let steps = steps(&guide);
    // The guide walks init, open, add, scope, commit, edit, status, update to an older
    // version, update back, revert, undo and redo.
    for verb in [
        "init", "open", "add", "scope", "commit", "status", "log", "update", "revert", "undo",
        "redo", "verify",
    ] {
        let prefix = format!("gos v {verb} ");
        assert!(
            steps.iter().any(|step| step.command.starts_with(&prefix)),
            "the guide runs no {verb}"
        );
    }
    assert!(steps.iter().any(|step| step.status == 1));
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_gos")).parent().unwrap();
    run(&steps, &home, &[bin]);
    // The checkout ends at the tip, with the bytes of the second check-in.
    assert_eq!(
        std::fs::read_to_string(home.join("demo/work/notes.txt")).unwrap(),
        "Buy milk\nBuy bread\n"
    );
    assert_eq!(
        std::fs::read_to_string(home.join("demo/work/README.md")).unwrap(),
        "# Demo\n"
    );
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
}
