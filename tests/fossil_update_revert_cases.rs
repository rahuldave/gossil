//! Port the cases of Fossil's `test/update.test` and `test/revert.test` to `gos`.
//!
//! The pinned Fossil 2.29 at `7e8ecf0ce4` holds both files. Each test below runs one of
//! their cases on the real `gos` binary, with the same files and the same steps, and
//! checks the lines, the files and the status after it. A case that Gossil does on
//! purpose in another way is a mapped deviation. Its test checks what Gossil does
//! instead, and the table gives the reason. The cases of `update.test` that merge an
//! edit into the target are not mapped, because Gossil has no merge.
//!
//! `fossil changes` maps to `gos v status`: `EDITED` is `E`, `ADDED` is `A` and
//! `DELETED` is `D`. `fossil addremove -n`, which lists the files that `addremove` would
//! add, maps to a check that the file is on disk and not tracked. `fossil rm`,
//! `fossil delete --soft` and `fossil rm --hard` map to `gos v rm`, which never deletes
//! the file. Where Fossil deletes it, the test deletes it too. As in `revert.test`, each
//! revert is followed by `gos v undo`, which must bring back the state before it.
//!
//! | Fossil case | Gossil test | Result |
//! |---|---|---|
//! | `update-already-up-to-date` | [`update_already_up_to_date`] | ported |
//! | `update-*-conflict-standard` | [`update_conflict_standard`] | deviation: an edit is refused |
//! | `update-*-add-overwrites` | [`update_add_overwrites`] | deviation: an untracked file in the way is refused, and no copy is made |
//! | `update-*-add-standard` | [`update_add_standard`] | ported |
//! | `update-*-update-change` | [`update_update_change`] | deviation: an edit is refused |
//! | `update-*-update-standard` | [`update_update_standard`] | ported |
//! | `update-*-update-missing` | [`update_update_missing`] | ported |
//! | `update-*-conflict-deleted` | [`update_conflict_deleted`] | deviation: a missing file is not an edit, so the update removes it |
//! | `update-*-remove` | [`update_remove`] | ported |
//! | `update-*-merge-renamed` | none | not mapped: merge |
//! | `update-*-merge-standard` | none | not mapped: merge |
//! | `update-*-merge-conflict` | none | not mapped: merge |
//! | `update-*-edited` | [`update_edited`] | deviation: an edit is refused |
//! | `update-*-unchanged` | [`update_unchanged`] | ported |
//! | `revert-1-1` | [`revert_1_1`] | ported, without the rename of `f3` |
//! | `revert-1-2` | [`revert_1_2`] | ported |
//! | `revert-1-3` | [`revert_1_3`] | ported |
//! | `revert-1-4` | [`revert_1_4`] | ported |
//! | `revert-1-5` | none | deviation: Gossil has no rename |
//! | `revert-1-6` | none | deviation: Gossil has no rename |
//! | `revert-1-7` | [`revert_1_7`] | ported, without the rename of `f3` |
//! | `revert-2-1` | none | deviation: Gossil has no rename |
//! | `revert-3-1` | none | deviation: Gossil has no rename |
//! | `revert-4-1` | [`revert_4_1`] | ported |
//! | `revert-4-2` | [`revert_4_2`] | ported |
//! | `revert-4-3` | [`revert_4_3`] | ported |
//! | `revert-4-4` | none | deviation: Gossil has no rename |
//! | `revert-4-5` | none | deviation: Gossil has no rename |
//! | `revert-5-1` | [`revert_5_1`] | ported |
//! | `revert-5-2` | [`revert_5_2`] | ported |
//! | `revert-5-3` | none | deviation: Gossil has no rename |
//! | `revert-5-4` | [`revert_5_4`] | ported |
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Output;

/// A repository and a checkout at `root`, in a fixture home.
struct Checkout {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The fixture home.
    home: PathBuf,
    /// The checkout root.
    root: PathBuf,
    /// The repository file.
    repo: PathBuf,
    /// The second of the next check-in.
    second: std::cell::Cell<u32>,
}

impl Checkout {
    /// Make a repository and register the checkout `work` at an empty root, as
    /// `test_setup` of Fossil's tests does.
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_owned();
        let root = home.join("root");
        std::fs::create_dir(&root).unwrap();
        let repo = home.join("repo.fossil");
        let c = Self {
            _temp: temp,
            home,
            root,
            repo,
            second: std::cell::Cell::new(1),
        };
        let repo = c.repo.to_str().unwrap().to_owned();
        ok(c.run(&["v", "init", "--date-override", "2026-11-20T00:00:00", &repo]));
        let root = c.root.to_str().unwrap().to_owned();
        ok(c.verb("open", &["--root", &root]));
        c
    }

    /// Run `gos` in the checkout root, with a clean environment.
    fn run(&self, args: &[&str]) -> Output {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_gos"));
        for (key, _) in std::env::vars_os() {
            if key.to_str().is_some_and(|key| key.starts_with("GEST_")) {
                command.env_remove(key);
            }
        }
        command
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.home)
            .env("XDG_DATA_HOME", &self.home)
            .env("GOSSIL_USER", "tester")
            .current_dir(&self.root)
            .args(args)
            .output()
            .unwrap()
    }

    /// Run one `vcs` verb on the repository and the checkout `work`.
    fn verb(&self, verb: &str, flags: &[&str]) -> Output {
        let repo = self.repo.to_str().unwrap().to_owned();
        let mut args = vec!["v", verb, "--repository", &repo, "--checkout", "work"];
        args.extend_from_slice(flags);
        self.run(&args)
    }

    /// Write a file below the root.
    fn write(&self, path: &str, text: &str) {
        let full = self.root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }

    /// Read a file below the root.
    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root.join(path)).unwrap()
    }

    /// Say whether an entry is at a path below the root.
    fn exists(&self, path: &str) -> bool {
        self.root.join(path).symlink_metadata().is_ok()
    }

    /// Track paths, as `fossil add` does.
    fn add(&self, paths: &[&str]) {
        ok(self.verb("add", &with_paths(paths)));
    }

    /// Mark paths for removal, as `fossil rm` and `fossil delete --soft` do.
    fn rm(&self, paths: &[&str]) {
        ok(self.verb("rm", &with_paths(paths)));
    }

    /// Commit every tracked file in the private scope, as `fossil commit` does.
    fn commit(&self) {
        self.commit_in("private");
    }

    /// Commit every tracked file in one scope. A case that goes back to the root
    /// commits in the shared scope, because an update to a shared version keeps the
    /// private files.
    fn commit_in(&self, scope: &str) {
        ok(self.verb("scope", &["--scope", scope, "--path", "."]));
        let second = self.second.get();
        self.second.set(second + 1);
        let date = format!("2026-11-21T00:{:02}:{:02}", second / 60, second % 60);
        let out = ok(self.verb(
            "commit",
            &[
                "--scope",
                scope,
                "--all-tracked",
                "--user",
                "tester",
                "--comment",
                "change",
                "--date-override",
                &date,
            ],
        ));
        assert!(
            out.starts_with(&format!("Recorded {scope} check-in: ")),
            "{out}"
        );
    }

    /// Give the state letter of each tracked path that is not recorded and clean, as
    /// `fossil changes` lists each changed path.
    fn changes(&self) -> BTreeMap<String, String> {
        let out = ok(self.verb("status", &[]));
        out.lines()
            .skip(1)
            .filter_map(|line| {
                let mut fields = line.splitn(3, '\t');
                let (state, _, path) = (fields.next()?, fields.next()?, fields.next()?);
                let path: String = serde_json::from_str(path).unwrap();
                (state != "R").then(|| (path, state.to_owned()))
            })
            .collect()
    }

    /// Say whether a path is tracked.
    fn tracked(&self, path: &str) -> bool {
        let out = ok(self.verb("status", &[]));
        out.contains(&format!("\t{}\n", serde_json::to_string(path).unwrap()))
    }

    /// Run `gos v update -v` with more flags, and give the file lines, without the
    /// summary that follows the rule of dashes.
    fn update(&self, flags: &[&str]) -> Vec<String> {
        let mut all = vec!["-v"];
        all.extend_from_slice(flags);
        lines(&ok(self.verb("update", &all)))
    }

    /// Run a revert, check its lines, the changes after it and the files, then run
    /// undo and check that it brings back the changes before the revert, as
    /// `revert-test` of `revert.test` does.
    fn revert_test(
        &self,
        paths: &[&str],
        expected: &[&str],
        after: &[(&str, &str)],
        exists: &[&str],
        gone: &[&str],
        untracked: &[&str],
    ) {
        let before = self.changes();
        let files: BTreeMap<String, Option<String>> = walk(&self.root)
            .into_iter()
            .map(|path| {
                let text = std::fs::read_to_string(self.root.join(&path)).ok();
                (path, text)
            })
            .collect();
        let out = ok(self.verb("revert", &with_paths(paths)));
        let mut got: Vec<String> = out
            .lines()
            .filter(|line| !line.contains("gos v undo"))
            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        got.sort();
        let mut want: Vec<String> = expected.iter().map(|line| (*line).to_owned()).collect();
        want.sort();
        assert_eq!(got, want, "{out}");
        let after: BTreeMap<String, String> = after
            .iter()
            .map(|(path, state)| ((*path).to_owned(), (*state).to_owned()))
            .collect();
        assert_eq!(self.changes(), after);
        for path in exists {
            assert!(self.exists(path), "{path} must exist");
        }
        for path in gone {
            assert!(!self.exists(path), "{path} must not exist");
        }
        for path in untracked {
            assert!(
                self.exists(path) && !self.tracked(path),
                "{path} must be on disk and untracked"
            );
        }
        ok(self.verb("undo", &[]));
        assert_eq!(self.changes(), before, "undo brings back the changes");
        let again: BTreeMap<String, Option<String>> = walk(&self.root)
            .into_iter()
            .map(|path| {
                let text = std::fs::read_to_string(self.root.join(&path)).ok();
                (path, text)
            })
            .collect();
        assert_eq!(again, files, "undo brings back the files");
    }
}

/// Give `--path PATH` for each path.
fn with_paths<'a>(paths: &[&'a str]) -> Vec<&'a str> {
    paths.iter().flat_map(|path| ["--path", *path]).collect()
}

/// List the files below a root, without the `.gossil` folder, in path order.
fn walk(root: &Path) -> Vec<String> {
    let mut all = Vec::new();
    let mut pending = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            if prefix.is_empty() && name == ".gossil" {
                continue;
            }
            let path = format!("{prefix}{name}");
            if entry.file_type().unwrap().is_dir() {
                pending.push((entry.path(), format!("{path}/")));
            } else {
                all.push(path);
            }
        }
    }
    all.sort();
    all
}

/// Require success with an empty stderr, and give stdout.
fn ok(output: Output) -> String {
    assert!(
        output.status.success(),
        "status {:?}: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Require exit status 1, and give stderr.
fn refused(output: Output) -> String {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    String::from_utf8(output.stderr).unwrap()
}

/// Keep the file lines of an update, which come before the rule of dashes. [`own`]
/// then drops the `UNCHANGED` lines of the files of earlier cases, as `test_update`
/// drops them.
fn lines(text: &str) -> Vec<String> {
    text.lines()
        .take_while(|line| !line.starts_with("-----"))
        .map(str::to_owned)
        .collect()
}

/// Drop the `UNCHANGED` lines of the files that a case did not make.
fn own(lines: Vec<String>, name: &str) -> Vec<String> {
    lines
        .into_iter()
        .filter(|line| !line.starts_with("UNCHANGED ") || line.contains(name))
        .collect()
}

/// The part of `test_update_setup` that each case of `update.test` shares: commit a
/// file, commit a second version, and update to the previous version.
fn two_versions(c: &Checkout, name: &str) {
    c.write(name, "1\n");
    c.add(&[name]);
    c.commit();
    c.write(name, "2\n");
    c.commit();
    ok(c.verb("update", &["prev"]));
}

#[test]
/// `update-already-up-to-date`: an update at the tip changes nothing.
fn update_already_up_to_date() {
    let c = Checkout::new();
    let out = ok(c.verb("update", &["-v"]));
    assert!(
        out.starts_with(&format!("{}\ncheckout:     ", "-".repeat(79))),
        "{out}"
    );
    assert!(
        out.ends_with("changes:      None. Already up-to-date.\n"),
        "{out}"
    );
}

#[test]
/// `conflict-standard`: a file added in the checkout under the name that the tip adds.
/// Fossil reports a conflict and keeps the file as an edit. Gossil refuses the update,
/// because the pending addition is an edit, and changes nothing.
fn update_conflict_standard() {
    let c = Checkout::new();
    c.write("f", "1\n");
    c.add(&["f"]);
    c.commit_in("shared");
    ok(c.verb("update", &["prev"]));
    c.write("f", "2\n");
    c.add(&["f"]);
    let error = refused(c.verb("update", &["-v"]));
    assert!(error.contains("there are unsaved changes"), "{error}");
    assert_eq!(c.read("f"), "2\n");
    assert_eq!(c.changes(), BTreeMap::from([("f".into(), "A".into())]));
}

#[test]
/// `add-overwrites`: an untracked file is in the way of a file of the tip. Fossil
/// copies it to `NAME-original` and overwrites it. Gossil refuses the update, as Git
/// does, and writes no copy. An untracked file with the bytes of the tip is adopted.
fn update_add_overwrites() {
    let c = Checkout::new();
    c.write("f", "1\n");
    c.add(&["f"]);
    c.commit_in("shared");
    ok(c.verb("update", &["prev"]));
    assert!(!c.exists("f"));
    c.write("f", "mine\n");
    let error = refused(c.verb("update", &["-v"]));
    assert!(
        error.contains("untracked entries are in the way"),
        "{error}"
    );
    assert_eq!(c.read("f"), "mine\n");
    assert!(!c.exists("f-original"));
    c.write("f", "1\n");
    assert_eq!(c.update(&[]), ["ADD f"]);
    assert!(c.changes().is_empty());
}

#[test]
/// `add-standard`: the tip adds a file.
fn update_add_standard() {
    let c = Checkout::new();
    c.write("f", "1\n");
    c.add(&["f"]);
    c.commit_in("shared");
    ok(c.verb("update", &["prev"]));
    assert_eq!(c.update(&[]), ["ADD f"]);
    assert_eq!(c.read("f"), "1\n");
    assert!(c.changes().is_empty());
}

#[test]
/// `update-change`: a file of the checkout is marked for removal, and the tip changes
/// it. Fossil writes it as an unmanaged file. Gossil refuses the update, because the
/// pending removal is an edit.
fn update_update_change() {
    let c = Checkout::new();
    two_versions(&c, "f");
    c.rm(&["f"]);
    std::fs::remove_file(c.root.join("f")).unwrap();
    let error = refused(c.verb("update", &["-v"]));
    assert!(error.contains("there are unsaved changes"), "{error}");
    assert!(!c.exists("f"));
    assert_eq!(c.changes(), BTreeMap::from([("f".into(), "D".into())]));
}

#[test]
/// `update-standard`: the tip changes a file.
fn update_update_standard() {
    let c = Checkout::new();
    two_versions(&c, "f");
    assert_eq!(c.read("f"), "1\n");
    assert_eq!(c.update(&[]), ["UPDATE f"]);
    assert_eq!(c.read("f"), "2\n");
    assert!(c.changes().is_empty());
}

#[test]
/// `update-missing`: a tracked file is missing, and the tip changes it.
fn update_update_missing() {
    let c = Checkout::new();
    two_versions(&c, "f");
    std::fs::remove_file(c.root.join("f")).unwrap();
    assert_eq!(c.update(&[]), ["UPDATE f"]);
    assert_eq!(c.read("f"), "2\n");
    assert!(c.changes().is_empty());
}

#[test]
/// `conflict-deleted`: a tracked file is missing, and the tip removes it. Fossil
/// counts the missing file as an edit and reports a conflict. In Gossil a missing file
/// is not an edit, because the file can be written again, so the update removes it.
fn update_conflict_deleted() {
    let c = Checkout::new();
    c.write("f", "1\n");
    c.add(&["f"]);
    c.commit();
    c.rm(&["f"]);
    std::fs::remove_file(c.root.join("f")).unwrap();
    c.commit();
    ok(c.verb("update", &["prev"]));
    std::fs::remove_file(c.root.join("f")).unwrap();
    assert_eq!(c.update(&[]), ["REMOVE f"]);
    assert!(!c.exists("f"));
    assert!(c.changes().is_empty());
    assert!(!c.tracked("f"));
}

#[test]
/// `remove`: the tip removes a file.
fn update_remove() {
    let c = Checkout::new();
    c.write("f", "1\n");
    c.add(&["f"]);
    c.commit();
    c.rm(&["f"]);
    std::fs::remove_file(c.root.join("f")).unwrap();
    c.commit();
    ok(c.verb("update", &["prev"]));
    assert_eq!(c.read("f"), "1\n");
    assert_eq!(c.update(&[]), ["REMOVE f"]);
    assert!(!c.exists("f"));
    assert!(c.changes().is_empty());
}

#[test]
/// `edited`: a file is edited, and the tip adds another file. Fossil keeps the edit
/// and adds the file. Gossil refuses the update, because it has no merge, and names
/// the edited file.
fn update_edited() {
    let c = Checkout::new();
    c.write("f", "1\n");
    c.add(&["f"]);
    c.commit();
    c.write("f.other", "1\n");
    c.add(&["f.other"]);
    c.commit();
    ok(c.verb("update", &["prev"]));
    c.write("f", "edit\n");
    let error = refused(c.verb("update", &["-v"]));
    assert!(error.contains("EDITED   f\n"), "{error}");
    assert!(!c.exists("f.other"));
    assert_eq!(c.changes(), BTreeMap::from([("f".into(), "E".into())]));
}

#[test]
/// `unchanged`: with `-v`, the update lists the file that it adds and the file that it
/// leaves.
fn update_unchanged() {
    let c = Checkout::new();
    c.write("other", "0\n");
    c.add(&["other"]);
    c.commit();
    c.write("f.unchanged", "1\n");
    c.add(&["f.unchanged"]);
    c.commit();
    c.write("f", "2\n");
    c.add(&["f"]);
    c.commit();
    ok(c.verb("update", &["prev"]));
    assert_eq!(
        own(c.update(&[]), "f.unchanged"),
        ["ADD f", "UNCHANGED f.unchanged"]
    );
    assert!(c.changes().is_empty());
}

/// The checkout of the first setup of `revert.test`: `f1`, `f2` and `f3` committed,
/// then `f0` added, `f1` deleted and removed, and `f2` edited. The rename of `f3` to
/// `f3n` is left out, because Gossil has no rename.
fn revert_setup_1() -> Checkout {
    let c = Checkout::new();
    for name in ["f1", "f2", "f3"] {
        c.write(name, name);
    }
    c.add(&["f1", "f2", "f3"]);
    c.commit();
    c.write("f0", "f0");
    c.add(&["f0"]);
    std::fs::remove_file(c.root.join("f1")).unwrap();
    c.rm(&["f1"]);
    c.write("f2", "f2.1");
    c
}

#[test]
/// `revert-1-1`: a revert with no path reverts every change.
fn revert_1_1() {
    let c = revert_setup_1();
    c.revert_test(
        &[],
        &["UNMANAGE f0", "REVERT f1", "REVERT f2"],
        &[],
        &["f0", "f1", "f2", "f3"],
        &[],
        &["f0"],
    );
    // The undo after the revert brings the edit back.
    assert_eq!(c.read("f2"), "f2.1");
}

#[test]
/// `revert-1-2`: a revert of a pending addition stops tracking it, and keeps the file.
fn revert_1_2() {
    let c = revert_setup_1();
    c.revert_test(
        &["f0"],
        &["UNMANAGE f0"],
        &[("f1", "D"), ("f2", "E")],
        &["f0", "f2"],
        &["f1"],
        &["f0"],
    );
}

#[test]
/// `revert-1-3`: a revert of a pending removal brings the file back.
fn revert_1_3() {
    let c = revert_setup_1();
    c.revert_test(
        &["f1"],
        &["REVERT f1"],
        &[("f0", "A"), ("f2", "E")],
        &["f0", "f1", "f2"],
        &[],
        &[],
    );
    c.revert_test(
        &["f1"],
        &["REVERT f1"],
        &[("f0", "A"), ("f2", "E")],
        &["f1"],
        &[],
        &[],
    );
}

#[test]
/// `revert-1-4`: a revert of an edited file brings back its bytes.
fn revert_1_4() {
    let c = revert_setup_1();
    c.revert_test(
        &["f2"],
        &["REVERT f2"],
        &[("f0", "A"), ("f1", "D")],
        &["f0", "f2"],
        &["f1"],
        &[],
    );
}

#[test]
/// `revert-1-7`: a revert of several paths.
fn revert_1_7() {
    let c = revert_setup_1();
    c.revert_test(
        &["f0", "f2"],
        &["UNMANAGE f0", "REVERT f2"],
        &[("f1", "D")],
        &["f0", "f2", "f3"],
        &["f1"],
        &["f0"],
    );
}

/// The checkout of the fourth setup of `revert.test`: `d/f2`, `d/f3` and `d/f4`
/// committed, then `d/f1` added, `d/f2` edited and `d/f3` removed without a delete.
/// With `f0`, the fifth setup, which commits `f0` beside them.
fn revert_setup_4(with_f0: bool) -> Checkout {
    let c = Checkout::new();
    for name in ["d/f1", "d/f2", "d/f3", "d/f4"] {
        c.write(name, name);
    }
    if with_f0 {
        c.write("f0", "f0");
        c.add(&["f0", "d"]);
    } else {
        c.add(&["d"]);
    }
    // `fossil delete d/f1` before the first commit drops the pending addition.
    ok(c.verb("revert", &["--path", "d/f1"]));
    c.commit();
    c.add(&["d/f1"]);
    c.write("d/f2", "4-1:d/f2");
    c.rm(&["d/f3"]);
    c
}

#[test]
/// `revert-4-1`: a revert of a pending addition in a folder.
fn revert_4_1() {
    let c = revert_setup_4(false);
    c.revert_test(
        &["d/f1"],
        &["UNMANAGE d/f1"],
        &[("d/f2", "E"), ("d/f3", "D")],
        &["d/f1", "d/f2", "d/f3"],
        &[],
        &["d/f1"],
    );
}

#[test]
/// `revert-4-2`: a revert of an edited file in a folder.
fn revert_4_2() {
    let c = revert_setup_4(false);
    c.revert_test(
        &["d/f2"],
        &["REVERT d/f2"],
        &[("d/f1", "A"), ("d/f3", "D")],
        &["d/f1", "d/f2", "d/f3"],
        &[],
        &[],
    );
}

#[test]
/// `revert-4-3`: a revert of a pending removal in a folder whose file stayed on disk.
fn revert_4_3() {
    let c = revert_setup_4(false);
    c.revert_test(
        &["d/f3"],
        &["REVERT d/f3"],
        &[("d/f1", "A"), ("d/f2", "E")],
        &["d/f1", "d/f2", "d/f3"],
        &[],
        &[],
    );
}

#[test]
/// `revert-5-1`: a revert of a folder reverts each change below it.
fn revert_5_1() {
    let c = revert_setup_4(true);
    c.revert_test(
        &["d"],
        &["UNMANAGE d/f1", "REVERT d/f2", "REVERT d/f3"],
        &[],
        &["f0", "d/f1", "d/f2", "d/f3"],
        &[],
        &["d/f1"],
    );
}

#[test]
/// `revert-5-2`: a revert of a file and a folder.
fn revert_5_2() {
    let c = revert_setup_4(true);
    c.write("f0", "5-2:f0");
    c.revert_test(
        &["f0", "d"],
        &["UNMANAGE d/f1", "REVERT d/f2", "REVERT d/f3", "REVERT f0"],
        &[],
        &["f0", "d/f1", "d/f2", "d/f3"],
        &[],
        &["d/f1"],
    );
}

#[test]
/// `revert-5-4`: a revert of two folders, with additions at several depths and an
/// edit. The state comes from the steps of `revert.test` before the case, less the
/// rename of the folder in `revert-5-3`.
fn revert_5_4() {
    let c = revert_setup_4(true);
    c.write("f0", "5-2:f0");
    // `revert.test` commits the changes of the fifth setup and of `f0`.
    c.commit();
    for name in ["d/e/fe1", "d/e/f/ff1", "d1/e/fe1", "d1/e/fe2"] {
        c.write(name, name);
    }
    c.add(&["d1/e/fe1"]);
    c.commit();
    c.write("d1/e/fe1", "5-4:d1/e/fe1");
    c.add(&["d", "d1"]);
    c.revert_test(
        &["d", "d1"],
        &[
            "UNMANAGE d/f3",
            "UNMANAGE d/e/fe1",
            "UNMANAGE d/e/f/ff1",
            "REVERT d1/e/fe1",
            "UNMANAGE d1/e/fe2",
        ],
        &[],
        &[
            "d/f1",
            "d/f2",
            "d/f3",
            "d/f4",
            "d/e/fe1",
            "d/e/f/ff1",
            "d1/e/fe1",
            "d1/e/fe2",
        ],
        &[],
        &["d/f3", "d/e/fe1", "d/e/f/ff1", "d1/e/fe2"],
    );
    // The undo after the revert brings the edit back.
    assert_eq!(c.read("d1/e/fe1"), "5-4:d1/e/fe1");
}
