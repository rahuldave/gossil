//! Run the user guide `docs/vcs.md` on the real executables.
//!
//! The guide shows each command after `$ ` in a `text` block, with its output under it.
//! This test reads the guide, runs each command in order with `sh -c`, in a fixture home
//! with the user name `me`, and compares the output with the guide. A command that
//! ends with `# exit status N` must exit with that status, and every other command with
//! status 0. A command `cd DIR` changes the folder of the commands after it.
//!
//! The output of a run differs from the guide in its IDs, its hashes and its password.
//! The project ID and the server ID of `gos v init` are new in each run. So is the name
//! of the private branch, which each check-in names, so the hash of each check-in is new
//! too. The comparison gives each run of 10 or more hexadecimal digits a name, `H1`,
//! `H2` and so on, in the order in which a transcript first shows it, with its length. A
//! hash and its first 10 digits get the same name. So a hash that a run prints in the
//! place of another still fails the comparison. The password of `gos v init` is masked.
//! The fixture home stands for `~`.
use std::path::{Path, PathBuf};

/// One command of the guide, with its expected output and exit status.
struct Step {
    /// The command line, without the `$ ` and the status comment.
    command: String,
    /// The output lines under it.
    output: String,
    /// The exit status that it must give.
    status: i32,
}

/// Read the commands of the `text` blocks of a guide.
/// # Arguments
/// * `guide` - The Markdown text.
/// # Returns
/// Each command, in order.
fn steps(guide: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    let mut inside = false;
    for line in guide.lines() {
        if line.starts_with("```") {
            inside = line == "```text";
            continue;
        }
        if !inside {
            continue;
        }
        if let Some(command) = line.strip_prefix("$ ") {
            let (command, status) = match command.split_once("  # exit status ") {
                Some((command, status)) => (command, status.parse().unwrap()),
                None => (command, 0),
            };
            steps.push(Step {
                command: command.to_owned(),
                output: String::new(),
                status,
            });
        } else {
            let step = steps.last_mut().expect("output before a command");
            step.output.push_str(line);
            step.output.push('\n');
        }
    }
    steps
}

/// Give each hash of a transcript a name, in the order of its first use, and mask
/// the password of `gos v init`.
#[derive(Default)]
struct Masker {
    /// The name of each hash, by its first 10 digits.
    names: std::collections::HashMap<String, usize>,
}

impl Masker {
    /// Mask one output.
    /// # Arguments
    /// * `text` - The output.
    /// # Returns
    /// The output with each hash named and the password replaced.
    fn mask(&mut self, text: &str) -> String {
        let text = match text.split_once(" (initial remote-access password is \"") {
            Some((head, rest)) => {
                let tail = rest.split_once('"').map_or("", |(_, tail)| tail);
                format!("{head} (initial remote-access password is PASSWORD{tail}")
            }
            None => text.to_owned(),
        };
        let mut out = String::new();
        let mut run = String::new();
        for c in text.chars().chain(std::iter::once('\0')) {
            if c.is_ascii_digit() || ('a'..='f').contains(&c) {
                run.push(c);
                continue;
            }
            if run.len() >= 10 {
                let next = self.names.len() + 1;
                let name = *self.names.entry(run[..10].to_owned()).or_insert(next);
                out.push_str(&format!("H{name}:{}", run.len()));
            } else {
                out.push_str(&run);
            }
            run.clear();
            if c != '\0' {
                out.push(c);
            }
        }
        out
    }
}

/// Run each command of the guide, and compare its output and its status.
/// # Arguments
/// * `steps` - The commands.
/// * `home` - The fixture home, which stands for `~`.
/// * `bin` - The folder of the executables under test.
fn run(steps: &[Step], home: &Path, bin: &Path) {
    let mut cwd = home.to_path_buf();
    let (mut expected, mut actual) = (Masker::default(), Masker::default());
    let path = format!("{}:/usr/bin:/bin", bin.display());
    for step in steps {
        if let Some(dir) = step.command.strip_prefix("cd ") {
            cwd = match dir.strip_prefix("~/") {
                Some(rest) => home.join(rest),
                None => PathBuf::from(dir),
            };
            assert!(step.output.is_empty(), "{}", step.command);
            continue;
        }
        let mut command = std::process::Command::new("sh");
        command.env_clear();
        command
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home)
            .env("XDG_DATA_HOME", home)
            .env("USER", "me")
            .env("LOGNAME", "me")
            .env("PATH", &path)
            .env("LANG", "C")
            .current_dir(&cwd)
            .arg("-c")
            .arg(&step.command);
        // A run with coverage writes the profile of each executable where this says.
        if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
            command.env("LLVM_PROFILE_FILE", profile);
        }
        let output = command.output().unwrap();
        let mut text = String::from_utf8(output.stdout).unwrap();
        text.push_str(&String::from_utf8(output.stderr).unwrap());
        let text = text.replace(home.to_str().unwrap(), "~");
        assert_eq!(
            output.status.code(),
            Some(step.status),
            "{}\n{text}",
            step.command
        );
        assert_eq!(
            actual.mask(&text),
            expected.mask(&step.output),
            "{}",
            step.command
        );
    }
}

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
    run(&steps, &home, bin);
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
