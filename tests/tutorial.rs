//! Run the tutorial `docs/tutorial.md` on the real executables.
//!
//! The module `guide_transcript` reads the commands of the tutorial, runs each one in a
//! fixture home with the user name `me`, and compares its output and its status with the
//! page. It masks only the values that differ in each run, such as the hashes, the Gest
//! IDs, the passwords and the times of the tasks. A command of the page that names a task
//! by its short ID runs with the ID of the same task in the run.
//!
//! The section on sharing runs stock `fossil`. The default test leaves out each command
//! that starts with `fossil `, and runs every `gos` command. The ignored test runs every
//! command, with the pinned Fossil reference that `GOSSIL_FOSSIL_REFERENCE` names.
//!
//! ## Recommendations
//! Run the ignored test with `just tutorial-fossil`. A pull request that adds or changes a
//! user-visible command changes the tutorial and this test together.
#[path = "support/guide_transcript.rs"]
mod guide_transcript;

use guide_transcript::{Masker, Step, next_folder, run, steps};
use std::path::{Path, PathBuf};

/// Read the steps of the tutorial.
/// # Returns
/// Each command of the page, in order.
fn tutorial() -> Vec<Step> {
    let page = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/tutorial.md");
    steps(&std::fs::read_to_string(page).unwrap())
}

/// Tell whether a step runs stock Fossil.
/// # Arguments
/// * `step` - The step.
/// # Returns
/// Whether its command starts with `fossil `.
fn is_fossil(step: &Step) -> bool {
    step.command.starts_with("fossil ")
}

/// Check that the tutorial runs each command that a new user needs.
/// # Arguments
/// * `steps` - The steps of the page.
/// # Panics
/// Panics when the page prints no version, runs no command of one of the verbs, no
/// private branch, no public commit, a commit with `--scope`, no shared branch, no refused
/// command, or no publication of a working file of a private branch.
fn covers_every_feature(steps: &[Step]) {
    assert!(
        steps
            .iter()
            .any(|step| step.command == "gos --version" && step.output.starts_with("gossil ")),
        "the tutorial prints no version"
    );
    let verbs = [
        "gos v init ",
        "gos v open ",
        "gos v add ",
        "gos v commit ",
        "gos v status ",
        "gos v timeline ",
        "gos v log ",
        "gos v info ",
        "gos v update ",
        "gos v checkout ",
        "gos v cat ",
        "gos v links ",
        "gos v links --private",
        "gos v links change:",
        "gos v diff ",
        "gos v revert ",
        "gos v undo ",
        "gos v redo ",
        "gos v rm ",
        "gos v verify ",
        "gos v backup ",
        "gos v lock ",
        "gos v unlock ",
        "gos v close ",
        "gos v branch list ",
        "gos v branch new ",
        "gos v branch close ",
        "gos v fork ",
        "gos v tag add ",
        "gos v tag list ",
        "gos v tag find ",
        "gos v user default",
        "gos v source add ",
        "gos v source list",
        "gos v source locate ",
        "gos v source forget ",
        "gos v compartment new ",
        "gos v compartment edit ",
        "gos v compartment list",
        "gos v compartment show ",
        "gos v purge files ",
        "gos v purge list",
        "gos v capture ",
        "gos v capture list",
        "gos v capture export ",
        "gos i init",
        "gos i task create ",
        "gos i task list",
        "gos i task show ",
        "gos v change start task:",
        "gos v change bind ",
        "gos v change hooks install ",
        "gos v change show ",
        "gos v change show --at ",
        "gos v change link ",
        "gos v change unlink ",
        "gos v change describe ",
        "gos v change done ",
        "gos v change new ",
        "fossil clone ",
        "fossil remote off ",
        "fossil push ",
    ];
    for verb in verbs {
        assert!(
            steps
                .iter()
                .any(|step| step.command.starts_with(verb) || step.command == verb.trim_end()),
            "the tutorial runs no {verb}"
        );
    }
    // The page starts a private branch with a commit, and records a public check-in on
    // trunk with a plain commit, which takes no --scope.
    assert!(steps.iter().any(|step| {
        step.command.starts_with("gos v commit ")
            && step.command.contains("--branch ")
            && step.output.starts_with("Recorded private check-in: ")
    }));
    assert!(steps.iter().any(|step| {
        step.command.starts_with("gos v commit ")
            && !step.command.contains("--scope")
            && step.output.starts_with("Recorded shared check-in: ")
    }));
    assert!(
        !steps
            .iter()
            .any(|step| step.command.starts_with("gos v commit ")
                && step.command.contains("--scope"))
    );
    assert!(steps.iter().any(|step| {
        step.command.starts_with("gos v branch new ") && step.command.contains("--scope shared")
    }));
    assert!(steps.iter().any(|step| step.status == 1));
    // The page publishes the plan of a private branch: it copies the bytes onto trunk with
    // cat, and the dry run and a later stock clone name the working file.
    let publish = steps
        .iter()
        .position(|step| {
            step.command
                .starts_with("gos v cat -r plans --path agent-notes/plan.md > ")
        })
        .expect("the tutorial publishes no private file");
    assert!(
        steps[publish..]
            .iter()
            .any(|step| step.output.starts_with("PUBLISH agent-notes/plan.md\n"))
    );
    assert!(
        steps[publish..]
            .iter()
            .any(|step| step.command.starts_with("fossil ls ")
                && step.output.contains("agent-notes/plan.md"))
    );
    // A commit records a working file that the compartment agent claims on the branch of
    // the compartment, and a later stock clone does not hold it. `add .` on trunk holds
    // back a new top-level folder and exits 3.
    let trace = steps
        .iter()
        .position(|step| {
            step.command
                .starts_with("gos v commit --comment \"Log the session\"")
                && step.status == 0
                && step
                    .output
                    .starts_with("Recorded private check-in of the compartment agent: ")
        })
        .expect("the tutorial records no working file of a compartment");
    assert!(steps.iter().any(|step| {
        step.command == "gos v add --path ."
            && step.status == 3
            && step
                .output
                .contains("add held back the new top-level folder")
    }));
    assert!(steps[trace..].iter().any(|step| {
        step.command.starts_with("fossil ls ")
            && step.output.contains("hello.py")
            && !step.output.contains(".agents/")
    }));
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

/// Check the files that the tutorial leaves in its checkout.
/// # Arguments
/// * `home` - The fixture home.
fn ends_with_the_files_of_the_page(home: &Path) {
    let work = home.join("demo/hello");
    assert_eq!(
        std::fs::read_to_string(work.join("agent-notes/plan.md")).unwrap(),
        "# Plan\n\n- Write a greeting script\n- Take the name from the command line\n"
    );
    assert!(work.join("agent-notes/questions.md").is_file());
    assert_eq!(
        std::fs::read_to_string(work.join("README.md")).unwrap(),
        "# Hello\n\nRun python3 hello.py NAME.\n\nIt greets NAME.\n"
    );
}

#[test]
/// Each `gos` command of the tutorial gives the output that the page shows.
fn the_tutorial_runs_end_to_end() {
    let steps = tutorial();
    covers_every_feature(&steps);
    let without_fossil: Vec<Step> = steps.into_iter().filter(|step| !is_fossil(step)).collect();
    let (_temp, home) = run_in_home(&without_fossil, None);
    ends_with_the_files_of_the_page(&home);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
/// Each command of the tutorial, stock Fossil included, gives the output that the page shows.
fn the_tutorial_runs_with_stock_fossil() {
    let reference =
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable");
    let folder = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(&reference, folder.path().join("fossil")).unwrap();
    let (_temp, home) = run_in_home(&tutorial(), Some(folder.path()));
    ends_with_the_files_of_the_page(&home);
}

#[test]
/// The mask names Gest IDs and hides the times, the passwords, the version, the byte
/// counts of a push and of a backup, and the time of the copy that a restore keeps. A command of the page runs with the ID of the run.
fn the_mask_hides_the_values_of_one_run() {
    let mut page = Masker::default();
    assert_eq!(
        page.mask("  ✓  created task  tnmyvmzx\nid  tnmyvmzxoknqypwtkkpzytlumoxkqvqs\n"),
        "  ✓  created task  G1:8\nid  G1:32\n"
    );
    assert_eq!(
        page.mask("created at   2026-12-05T20:08:46.324062908Z\nwork notes\n"),
        "created at   TIME\nwork notes\n"
    );
    assert_eq!(
        page.mask("gossil 0.34.0: Fossil\nadmin-user: me (password is \"Ab3\")\n"),
        "gossil VERSION: Fossil\nadmin-user: me (password is PASSWORD)\n"
    );
    assert_eq!(
        page.mask("Push done, wire bytes sent: 831  received: 301  remote: \n"),
        "Push done, wire bytes sent: N  received: N  remote:\n"
    );
    assert_eq!(
        page.mask("Backed up repository x to ~/b.gossil (782336 bytes)\n"),
        "Backed up repository x to ~/b.gossil (N bytes)\n"
    );
    assert_eq!(
        page.mask("is in ~/r.gossil.before-restore-20261207T101500Z; it holds\n"),
        "is in ~/r.gossil.before-restore-TIME; it holds\n"
    );
    assert_eq!(
        page.mask("  0.0% complete...\r  100.0% complete...\r\n"),
        "  100.0% complete...\n"
    );
    let mut run = Masker::default();
    assert_eq!(
        run.mask("  ✓  created task  qqkkrsvm\n"),
        "  ✓  created task  G1:8\n"
    );
    assert_eq!(
        page.translate("gos i task show tnmyvmzx", &run),
        "gos i task show qqkkrsvm"
    );
}

#[test]
/// Two Gest IDs get two names. A word that is not an ID, a time without its `Z` and a
/// version without a dot stay as they are.
fn the_mask_names_only_ids_times_and_versions() {
    let mut page = Masker::default();
    assert_eq!(
        page.mask("tnmyvmzx qqkkrsvm tnmyvmzx\n"),
        "G1:8 G2:8 G1:8\n"
    );
    for text in [
        "tnmyvmz\n",
        "tnmyvmzxk\n",
        "abghijkm\n",
        "TNMYVMZX\n",
        "2026-11-25T12:21:52.339358\n",
        "gossil 1 works\n",
        "gossil .\n",
    ] {
        assert_eq!(page.mask(text), text, "{text:?}");
    }
    assert_eq!(page.mask("gossil 0.36.2\n"), "gossil VERSION\n");
    // The D card of an artifact and a time with an offset are times.
    assert_eq!(page.mask("D 2026-11-25T12:21:52.339358064\n"), "D TIME\n");
    assert_eq!(
        page.mask("\"2026-11-25T12:21:52.339358064+00:00\"\n"),
        "\"TIME\"\n"
    );
}

#[test]
/// A command of the page runs with the hash and the full ID of the run that have the
/// same names, cut to the length that the page shows.
fn translate_gives_the_values_of_the_run() {
    let id = "tnmyvmzxoknqypwtkkpzytlumoxkqvqs";
    let other = "qqkkrsvmoknqypwtkkpzytlumoxkqvqs";
    let mut page = Masker::default();
    page.mask(&format!("hash 0123456789abcdef id {id}\n"));
    let mut run = Masker::default();
    run.mask(&format!("hash fedcba9876543210 id {other}\n"));
    assert_eq!(
        page.translate("gos v update 0123456789", &run),
        "gos v update fedcba9876"
    );
    assert_eq!(
        page.translate(&format!("gos i task show {id}"), &run),
        format!("gos i task show {other}")
    );
    assert_eq!(
        page.translate("gos i task show tnmyvmzx", &run),
        "gos i task show qqkkrsvm"
    );
    // A word that is neither, or a hash in capitals, stays as it is.
    assert_eq!(
        page.translate("echo ABCDEF0123 ab", &run),
        "echo ABCDEF0123 ab"
    );
}

#[test]
/// Translate panics on an ID or a hash that no earlier output of the page showed.
fn translate_panics_on_a_value_of_no_earlier_output() {
    let page = Masker::default();
    let run = Masker::default();
    for command in ["gos i task show tnmyvmzx", "gos v update 0123456789"] {
        let result = std::panic::catch_unwind(|| page.translate(command, &run));
        assert!(result.is_err(), "{command}");
    }
}

#[test]
/// `cd` moves to a folder below the home for `~/`, to an absolute folder, or to a
/// folder below the current one.
fn cd_starts_a_relative_folder_at_the_current_one() {
    let home = Path::new("/home/me");
    let cwd = Path::new("/home/me/demo");
    assert_eq!(next_folder(cwd, home, "~/x"), PathBuf::from("/home/me/x"));
    assert_eq!(next_folder(cwd, home, "/srv"), PathBuf::from("/srv"));
    assert_eq!(
        next_folder(cwd, home, "hello"),
        PathBuf::from("/home/me/demo/hello")
    );
}
