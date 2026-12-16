//! Check `gos v source add` and `gos v source list` on the real binary, with Git
//! fixtures that `git` builds in a scratch folder.
//!
//! The checkout of each fixture is also a Git worktree, as in the walk-through of the
//! compartment addressing amendment. Each test needs `git` 2.46 or later. Without it, a
//! test fails with the status `not-run`, so a missing tool never counts as a pass.
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Stop the test with the distinct status `not-run` when no usable `git` exists.
fn require_git() {
    let output = Command::new("git").arg("--version").output();
    let Ok(output) = output else {
        panic!("not-run: no git executable on PATH; this case is not a pass");
    };
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    let version: Vec<u32> = text
        .trim()
        .trim_start_matches("git version ")
        .split('.')
        .take(2)
        .filter_map(|part| part.parse().ok())
        .collect();
    assert!(
        output.status.success() && version.len() == 2 && (version[0], version[1]) >= (2, 46),
        "not-run: git 2.46 or later is required, found {text:?}; this case is not a pass"
    );
}

/// Run `git` in `cwd` with no inherited Git variables and fixed identities.
/// # Arguments
/// * `home` - The fixture home, which is also the `HOME` of Git.
/// * `cwd` - The folder of the command.
/// * `args` - The arguments.
/// # Returns
/// Standard output.
fn git(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env(["GIT", "CONFIG", "NOSYSTEM"].join("_"), "1")
        .env(["GIT", "CONFIG", "GLOBAL"].join("_"), "/dev/null")
        .env("GIT_AUTHOR_NAME", "Fixture Author")
        .env("GIT_AUTHOR_EMAIL", "author@example.invalid")
        .env("GIT_AUTHOR_DATE", "1700000000 +0000")
        .env("GIT_COMMITTER_NAME", "Fixture Committer")
        .env("GIT_COMMITTER_EMAIL", "committer@example.invalid")
        .env("GIT_COMMITTER_DATE", "1700000000 +0000")
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Make a Git repository at `path` with one commit of `text`.
/// # Arguments
/// * `home` - The fixture home.
/// * `path` - The new worktree.
/// * `text` - The content of the one file, which makes the root commit unique.
fn git_repository(home: &Path, path: &Path, text: &str) {
    std::fs::create_dir_all(path).unwrap();
    git(home, path, &["init", "-q", "-b", "main"]);
    std::fs::write(path.join("README"), text).unwrap();
    git(home, path, &["add", "README"]);
    git(home, path, &["commit", "-q", "-m", text]);
}

/// Run `gos` in `cwd`.
/// # Arguments
/// * `home` - The fixture home.
/// * `cwd` - The folder of the command.
/// * `args` - The arguments after the executable.
/// # Returns
/// The finished process.
fn gos_in(home: &Path, cwd: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gos"));
    for (key, _) in std::env::vars_os() {
        if key
            .to_str()
            .is_some_and(|key| key.starts_with("GEST_") || key.starts_with("GIT_"))
        {
            command.env_remove(key);
        }
    }
    command
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_DATA_HOME", home)
        .env("GOSSIL_USER", "tester")
        .current_dir(cwd)
        .args(args.iter().map(OsStr::new))
        .output()
        .unwrap()
}

/// Run `gos` in the checkout root and require success.
/// # Arguments
/// * `home` - The fixture home.
/// * `args` - The arguments after the executable.
/// # Returns
/// Standard output.
fn gos(home: &Path, args: &[&str]) -> String {
    let output = gos_in(home, &home.join("root"), args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Make a fixture home, which is a Git worktree `root` that is also an open checkout of the
/// repository `repo`, with a bound project when `project` is true.
/// # Arguments
/// * `project` - Run `gos i init`.
/// # Returns
/// The scratch folder and the canonical home.
fn fixture(project: bool) -> (tempfile::TempDir, PathBuf) {
    require_git();
    let temp = tempfile::Builder::new()
        .prefix("gossil-source-")
        .tempdir()
        .unwrap();
    let home = temp.path().canonicalize().unwrap();
    git_repository(&home, &home.join("root"), "root");
    let repo = home.join("repo");
    gos(&home, &["v", "init", repo.to_str().unwrap()]);
    gos(
        &home,
        &[
            "v",
            "open",
            "--repository",
            repo.to_str().unwrap(),
            "--checkout",
            "work",
            "--root",
            ".",
        ],
    );
    if project {
        gos(&home, &["i", "init"]);
    }
    (temp, home)
}

/// Hash every file under a folder.
/// # Arguments
/// * `root` - The folder.
/// # Returns
/// The SHA-256 of each file and the target of each link, by path.
fn tree_hash(root: &Path) -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                stack.push(path);
            } else if meta.file_type().is_symlink() {
                let target = std::fs::read_link(&path).unwrap();
                out.insert(path, format!("link {}", target.display()));
            } else {
                let bytes = std::fs::read(&path).unwrap();
                out.insert(path, format!("{:x}", Sha256::digest(&bytes)));
            }
        }
    }
    out
}

/// Say whether text is a registry ID, which is 32 letters from `[k-z]`.
fn is_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| (b'k'..=b'z').contains(&b))
}

/// SRC-T01: two Git repositories get their own registry IDs, the list names each with
/// its location, and verify passes.
#[test]
fn src_t01_two_repositories_get_their_own_ids() {
    let (_temp, home) = fixture(true);
    let other = home.join("other");
    git_repository(&home, &other, "other");
    let first = gos(
        &home,
        &["v", "source", "add", "--backend", "git", "--path", "."],
    );
    let second = gos(
        &home,
        &[
            "v",
            "source",
            "add",
            "--backend",
            "git",
            "--path",
            other.to_str().unwrap(),
            "--label",
            "second <one>",
        ],
    );
    let first = first.lines().next().unwrap().to_owned();
    let second = second.lines().next().unwrap().to_owned();
    assert!(is_id(&first) && is_id(&second) && first != second);
    let list = gos(&home, &["v", "source", "list"]);
    // Each entry line is followed by the line of its one location: its ID, its root, the
    // default mark and no current change.
    let mut expected = vec![
        (
            format!("{first}\troot\tgit\tsha1\tprivate"),
            format!("\t{}\tdefault\t-", home.join("root").display()),
        ),
        (
            format!("{second}\tsecond <one>\tgit\tsha1\tprivate"),
            format!("\t{}\tdefault\t-", other.display()),
        ),
    ];
    expected.sort();
    let lines: Vec<&str> = list.lines().collect();
    assert_eq!(lines.len(), 4, "{list}");
    for (pair, (entry, location)) in lines.chunks(2).zip(&expected) {
        assert_eq!(pair[0], entry);
        let (id, rest) = pair[1].trim_start_matches("  ").split_at(32);
        assert!(pair[1].starts_with("  ") && is_id(id), "{list}");
        assert_eq!(rest, location);
    }
    // `--repository` lists from outside any checkout, and verify passes.
    let repo = home.join("repo");
    let outside = gos_in(
        &home,
        &home,
        &[
            "v",
            "source",
            "list",
            "--repository",
            repo.to_str().unwrap(),
        ],
    );
    assert_eq!(String::from_utf8(outside.stdout).unwrap(), list);
    let verified = gos(
        &home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
    assert!(verified.contains(", 1 issues,"), "{verified}");
    // A task and a commit still pass after the entries.
    gos(&home, &["i", "task", "create", "a task"]);
    gos(
        &home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
}

/// SRC-T12: no registry command changes a file under the Git directory.
#[test]
fn src_t12_the_git_directory_stays_unchanged() {
    let (_temp, home) = fixture(true);
    let dot_git = home.join("root/.git");
    let before = tree_hash(&dot_git);
    gos(
        &home,
        &["v", "source", "add", "--backend", "git", "--path", "."],
    );
    gos(&home, &["v", "source", "list"]);
    assert_eq!(tree_hash(&dot_git), before);
}

/// SRC-T13: `source add` refuses an empty repository, a shallow clone, a bare clone, a
/// plain file and a missing path before any effect, and names the reason. Each reason is
/// checked by words of the reason, not by words that the path already holds.
#[test]
fn src_t13_an_empty_repository_and_a_shallow_clone_are_refused() {
    let (_temp, home) = fixture(true);
    let empty = home.join("empty");
    std::fs::create_dir(&empty).unwrap();
    git(&home, &empty, &["init", "-q", "-b", "main"]);
    let source = home.join("root");
    git(
        &home,
        &source,
        &["commit", "-q", "--allow-empty", "-m", "two"],
    );
    let url = format!("file://{}", source.display());
    git(
        &home,
        &home,
        &["clone", "-q", "--depth", "1", &url, "shallow"],
    );
    git(&home, &home, &["clone", "-q", "--bare", &url, "bare"]);
    let plain = home.join("plain");
    std::fs::write(&plain, b"not a folder\n").unwrap();
    let repo = home.join("repo");
    for (path, status, reason) in [
        (empty, 78, "which has no commit"),
        (home.join("shallow"), 69, "is a shallow clone"),
        (home.join("bare"), 69, "is a bare Git repository"),
        (plain, 74, "Not a directory"),
        (home.join("absent"), 74, "No such file or directory"),
    ] {
        let before = std::fs::read(&repo).unwrap();
        // A bare clone, an empty or shallow worktree and a plain file keep every byte.
        let git_before = path.is_dir().then(|| tree_hash(&path));
        let file_before = path.is_file().then(|| std::fs::read(&path).unwrap());
        let output = gos_in(
            &home,
            &home.join("root"),
            &[
                "v",
                "source",
                "add",
                "--backend",
                "git",
                "--path",
                path.to_str().unwrap(),
            ],
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(status),
            "{}: {stderr}",
            path.display()
        );
        assert!(stderr.contains(reason), "{stderr}");
        assert!(output.stdout.is_empty());
        assert_eq!(std::fs::read(&repo).unwrap(), before);
        if let Some(git_before) = git_before {
            assert_eq!(tree_hash(&path), git_before);
        }
        if let Some(file_before) = file_before {
            assert_eq!(std::fs::read(&path).unwrap(), file_before);
        }
    }
    assert_eq!(gos(&home, &["v", "source", "list"]), "");
}

/// A clone of a registered repository shares its anchor, so add refuses it and names
/// the entry; a second add of one root names the entry too.
#[test]
fn an_entry_that_shares_an_anchor_or_a_root_is_refused() {
    let (_temp, home) = fixture(true);
    let first = gos(
        &home,
        &["v", "source", "add", "--backend", "git", "--path", "."],
    );
    let id = first.lines().next().unwrap();
    let url = format!("file://{}", home.join("root").display());
    git(&home, &home, &["clone", "-q", &url, "clone"]);
    let repo = home.join("repo");
    let before = std::fs::read(&repo).unwrap();
    for (path, reason) in [
        (
            "../clone",
            "is a clone or a worktree of the same Git repository; gos v source locate",
        ),
        (".", "location"),
    ] {
        let output = gos_in(
            &home,
            &home.join("root"),
            &["v", "source", "add", "--backend", "git", "--path", path],
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(78), "{stderr}");
        assert!(stderr.contains(id) && stderr.contains(reason), "{stderr}");
        assert_eq!(std::fs::read(&repo).unwrap(), before);
    }
    // Another repository with the label of the entry is refused too, because a label
    // names one compartment.
    git_repository(&home, &home.join("other"), "other");
    let output = gos_in(
        &home,
        &home.join("root"),
        &[
            "v",
            "source",
            "add",
            "--backend",
            "git",
            "--path",
            "../other",
            "--label",
            "root",
        ],
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(78), "{stderr}");
    assert!(
        stderr.contains(id) && stderr.contains("label root"),
        "{stderr}"
    );
    assert_eq!(std::fs::read(&repo).unwrap(), before);
}

/// Four runs of `source add` at once, for four clones of one repository, register one
/// entry. Each other run exits 78 and names the anchor commit, as when the runs follow
/// one another, though its own check before the write saw no entry.
#[test]
fn clones_added_at_once_are_refused_with_78() {
    for _ in 0..3 {
        let (_temp, home) = fixture(true);
        let url = format!("file://{}", home.join("root").display());
        let clones: Vec<String> = (0..4).map(|n| format!("clone{n}")).collect();
        for clone in &clones {
            git(&home, &home, &["clone", "-q", &url, clone]);
        }
        let outputs: Vec<Output> = std::thread::scope(|scope| {
            let runs: Vec<_> = clones
                .iter()
                .map(|clone| {
                    let path = format!("../{clone}");
                    let home = &home;
                    scope.spawn(move || {
                        gos_in(
                            home,
                            &home.join("root"),
                            &["v", "source", "add", "--backend", "git", "--path", &path],
                        )
                    })
                })
                .collect();
            runs.into_iter().map(|run| run.join().unwrap()).collect()
        });
        let passed = outputs.iter().filter(|out| out.status.success()).count();
        assert_eq!(passed, 1);
        for output in outputs.iter().filter(|out| !out.status.success()) {
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(78), "{stderr}");
            assert!(stderr.contains("anchor commit"), "{stderr}");
        }
        let verified = gos(
            &home,
            &[
                "v",
                "verify",
                "--repository",
                home.join("repo").to_str().unwrap(),
            ],
        );
        assert!(verified.starts_with("verified:"), "{verified}");
    }
}

/// Four runs of `source add` at once, for four repositories with one label, register
/// one entry. Each other run exits 78 and names the label, and `verify` passes.
#[test]
fn one_label_added_at_once_is_refused_with_78() {
    for _ in 0..3 {
        let (_temp, home) = fixture(true);
        let names: Vec<String> = (0..4).map(|n| format!("other{n}")).collect();
        for name in &names {
            git_repository(&home, &home.join(name), name);
        }
        let outputs: Vec<Output> = std::thread::scope(|scope| {
            let runs: Vec<_> = names
                .iter()
                .map(|name| {
                    let path = format!("../{name}");
                    let home = &home;
                    scope.spawn(move || {
                        gos_in(
                            home,
                            &home.join("root"),
                            &[
                                "v",
                                "source",
                                "add",
                                "--backend",
                                "git",
                                "--path",
                                &path,
                                "--label",
                                "same",
                            ],
                        )
                    })
                })
                .collect();
            runs.into_iter().map(|run| run.join().unwrap()).collect()
        });
        let passed = outputs.iter().filter(|out| out.status.success()).count();
        assert_eq!(passed, 1);
        for output in outputs.iter().filter(|out| !out.status.success()) {
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(78), "{stderr}");
            assert!(stderr.contains("label same"), "{stderr}");
        }
        let verified = gos(
            &home,
            &[
                "v",
                "verify",
                "--repository",
                home.join("repo").to_str().unwrap(),
            ],
        );
        assert!(verified.starts_with("verified:"), "{verified}");
    }
}

/// A label or a root that holds a tab or a newline would break the lines of `source
/// list`, so add refuses it with 64 and writes nothing.
#[test]
fn a_tab_or_a_newline_in_a_label_or_a_root_is_refused() {
    let (_temp, home) = fixture(true);
    git_repository(&home, &home.join("new\nline"), "nl");
    let repo = home.join("repo");
    let before = std::fs::read(&repo).unwrap();
    for (path, label, words) in [
        (
            ".",
            Some("a\tb"),
            "the label a\\tb holds a control character",
        ),
        (
            ".",
            Some("a\nb"),
            "the label a\\nb holds a control character",
        ),
        (
            ".",
            Some("a\u{85}b"),
            "the label a\\u{85}b holds a control character",
        ),
        ("../new\nline", None, "new\\nline holds a control character"),
        (
            "../new\nline",
            Some("fine"),
            "new\\nline holds a control character",
        ),
    ] {
        let mut args = vec!["v", "source", "add", "--backend", "git", "--path", path];
        if let Some(label) = label {
            args.extend(["--label", label]);
        }
        let output = gos_in(&home, &home.join("root"), &args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(64), "{stderr}");
        assert!(stderr.contains(words), "{stderr}");
        assert!(output.stdout.is_empty());
        assert_eq!(std::fs::read(&repo).unwrap(), before);
    }
    assert_eq!(gos(&home, &["v", "source", "list"]), "");
}

/// A checkout with no bound project is refused, and the refusal names `gos i init`.
#[test]
fn a_checkout_without_a_project_is_refused() {
    let (_temp, home) = fixture(false);
    let repo = home.join("repo");
    let before = std::fs::read(&repo).unwrap();
    let output = gos_in(
        &home,
        &home.join("root"),
        &["v", "source", "add", "--backend", "git", "--path", "."],
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(78), "{stderr}");
    assert!(stderr.contains("gos i init"), "{stderr}");
    assert_eq!(std::fs::read(&repo).unwrap(), before);
}

/// Usage errors exit 64, another backend 69, and a folder outside any checkout 78.
#[test]
fn usage_errors_and_other_backends_are_refused() {
    let (_temp, home) = fixture(true);
    for (args, status) in [
        (&["v", "source"][..], 64),
        (&["v", "source", "add", "--path", "."][..], 64),
        (&["v", "source", "add", "--backend", "git"][..], 64),
        (
            &["v", "source", "add", "--backend", "native", "--path", "."][..],
            69,
        ),
        (&["v", "source", "list", "--label", "x"][..], 64),
        // `main` and `issues` are the fixed names of the two implicit compartments.
        (
            &[
                "v",
                "source",
                "add",
                "--backend",
                "git",
                "--path",
                ".",
                "--label",
                "main",
            ][..],
            64,
        ),
        (
            &[
                "v",
                "source",
                "add",
                "--backend",
                "git",
                "--path",
                ".",
                "--label",
                "issues",
            ][..],
            64,
        ),
    ] {
        let output = gos_in(&home, &home.join("root"), args);
        assert_eq!(output.status.code(), Some(status), "{args:?}");
    }
    let help = gos(&home, &["v", "source", "add", "--help"]);
    assert!(help.starts_with("Usage: gossil vcs source add"), "{help}");
    let outside = gos_in(
        &home,
        &home,
        &["v", "source", "add", "--backend", "git", "--path", "root"],
    );
    assert_eq!(outside.status.code(), Some(78));
}

/// CMP-T35: add prints the lines of `.git/info/exclude`, `.gossil/` and each pattern
/// that claims a path, and after the user adds them there, `git status` shows nothing
/// that Gossil wrote.
#[test]
fn cmp_t35_the_printed_lines_keep_git_status_clean() {
    let (_temp, home) = fixture(true);
    let root = home.join("root");
    let printed = gos(
        &home,
        &["v", "source", "add", "--backend", "git", "--path", "."],
    );
    let mut lines = printed.lines();
    assert!(is_id(lines.next().unwrap()));
    assert_eq!(
        lines.next(),
        Some(
            "Add these lines to .git/info/exclude. The first keeps the files of Gossil out of Git, and the others are the patterns of the compartments. Git reads a pattern by its own rules, which differ from those of Gossil in letter case and in a * that spans a /, so check with git status that Git does not see a working file of a compartment. Do not add them to .gitignore, which Git commits:"
        )
    );
    let ignore: Vec<&str> = lines.collect();
    // The compartment agent of `gos i init` holds the four agent patterns.
    assert_eq!(
        ignore,
        [".gossil/", ".agents/*", ".claude/*", ".jlog/*", ".agent/*"]
    );
    assert_eq!(
        git(&home, &root, &["status", "--porcelain"]),
        "?? .gossil/\n"
    );
    let exclude = root.join(".git/info/exclude");
    let mut text = std::fs::read_to_string(&exclude).unwrap_or_default();
    for line in ignore {
        text.push_str(line);
        text.push('\n');
    }
    std::fs::write(&exclude, text).unwrap();
    assert_eq!(git(&home, &root, &["status", "--porcelain"]), "");
}

/// Run the pinned Fossil reference in `cwd`.
/// # Arguments
/// * `home` - The fixture home.
/// * `cwd` - The folder of the command.
/// * `args` - The arguments.
/// # Returns
/// The finished process.
fn fossil(home: &Path, cwd: &Path, args: &[&str]) -> Output {
    Command::new("jlog")
        .arg("run")
        .arg(std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env("FOSSIL_HOME", home)
        .env("USER", "tester")
        .output()
        .unwrap()
}

/// Run the pinned Fossil and require success.
fn fossil_ok(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let output = fossil(home, cwd, args);
    assert!(
        output.status.success(),
        "fossil {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Read rows of a repository with `fossil sql`, from a scratch copy that the read may change.
/// # Arguments
/// * `home` - The fixture home.
/// * `repo` - The repository file.
/// * `sql` - One query.
/// # Returns
/// The output lines.
fn fossil_rows(home: &Path, repo: &Path, sql: &str) -> Vec<String> {
    let scratch = home.join("scratch-read");
    std::fs::copy(repo, &scratch).unwrap();
    let out = fossil_ok(home, home, &["sql", "-R", scratch.to_str().unwrap(), sql]);
    std::fs::remove_file(&scratch).unwrap();
    out.lines().map(str::to_owned).collect()
}

/// The carrier rows, with the date as a number, for comparison with a tolerance.
const CARRIER_ROWS: &str = "SELECT a.attachid,a.isLatest,a.src,a.target,a.filename,quote(a.comment),a.user,e.type,e.objid,quote(e.tagid),e.user,e.comment,a.mtime,e.mtime FROM attachment a JOIN event e ON e.objid=a.attachid ORDER BY a.attachid";

/// Split a row of [`CARRIER_ROWS`] into its exact part and its two dates.
fn split_dates(row: &str) -> (String, f64, f64) {
    let mut fields: Vec<&str> = row.split('|').collect();
    let event: f64 = fields.pop().unwrap().parse().unwrap();
    let attachment: f64 = fields.pop().unwrap().parse().unwrap();
    (fields.join("|"), attachment, event)
}

/// Check the record store against stock Fossil. A rebuild writes the same attachment and
/// event rows for the carrier, and both clone forms hold none of the private entry. A push
/// back from a stock clone keeps `gos v verify` passing, and Fossil's integrity check
/// passes.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just record-oracle"]
fn stock_fossil_reads_a_source_entry() {
    let (_temp, home) = fixture(true);
    let label = "zqlabelxv";
    let added = gos(
        &home,
        &[
            "v",
            "source",
            "add",
            "--backend",
            "git",
            "--path",
            ".",
            "--label",
            label,
        ],
    );
    let id = added.lines().next().unwrap().to_owned();
    let repo = home.join("repo");
    let repo_arg = repo.to_str().unwrap();
    // A linked worktree of the same Git repository gets a second location, and the default.
    let listed = gos(&home, &["v", "source", "list"]);
    let first_root = listed
        .lines()
        .find_map(|line| {
            line.strip_prefix("  ")
                .map(|line| line.split('\t').nth(1).unwrap().to_owned())
        })
        .unwrap();
    let linked = home.join("zqwtreexv");
    git(
        &home,
        Path::new(&first_root),
        &["worktree", "add", "-q", linked.to_str().unwrap()],
    );
    gos(
        &home,
        &[
            "v",
            "source",
            "locate",
            &id,
            "--path",
            linked.to_str().unwrap(),
            "--default",
        ],
    );
    let roots = [first_root.clone(), linked.to_str().unwrap().to_owned()];
    let hexes: Vec<String> = roots
        .iter()
        .map(|root| root.bytes().map(|byte| format!("{byte:02x}")).collect())
        .collect();
    let facts = fossil_rows(
        &home,
        &repo,
        "SELECT c.registry_ticket,c.declaration_payload,r.carrier_hash,(SELECT b.uuid FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN blob b ON b.rid=x.rid WHERE t.tagname='tkt-'||c.registry_ticket) FROM g_compartment c JOIN g_change_record r ON r.target_k=c.registry_ticket WHERE c.declaration_payload IS NOT NULL AND c.name='zqlabelxv'",
    );
    let [facts] = facts.as_slice() else {
        panic!("{facts:?}");
    };
    let facts: Vec<String> = facts.split('|').map(str::to_owned).collect();
    let (k, payload, carrier, entity) = (&facts[0], &facts[1], &facts[2], &facts[3]);
    // The integrity check of Fossil passes on the file.
    let integrity = home.join("integrity");
    std::fs::copy(&repo, &integrity).unwrap();
    let checked = fossil_ok(
        &home,
        &home,
        &["test-integrity", "-R", integrity.to_str().unwrap()],
    );
    assert!(checked.contains("0 errors"), "{checked}");
    // A rebuild writes the same carrier rows, within the date tolerance of tickets.
    let ours = fossil_rows(&home, &repo, CARRIER_ROWS);
    let rebuilt = home.join("rebuilt");
    std::fs::copy(&repo, &rebuilt).unwrap();
    fossil_ok(&home, &home, &["rebuild", "-R", rebuilt.to_str().unwrap()]);
    let theirs = fossil_rows(&home, &rebuilt, CARRIER_ROWS);
    // The carriers of the compartment `agent`, which `gos i init` made, and of the entry.
    assert_eq!(ours.len(), 2, "{ours:?}");
    assert_eq!(theirs.len(), 2, "{theirs:?}");
    let mut exact = Vec::new();
    for (ours, theirs) in ours.iter().zip(&theirs) {
        let (ours, our_a, our_e) = split_dates(ours);
        let (theirs, their_a, their_e) = split_dates(theirs);
        assert_eq!(ours, theirs);
        assert!((our_a - their_a).abs() < 1e-8 && (our_e - their_e).abs() < 1e-8);
        exact.push(ours);
    }
    let entry = format!(
        "Add attachment [/artifact/{}|gossil-compartment-{payload}.json] to ticket [{}|{}]",
        &payload[..16],
        &k[..16],
        &k[..10]
    );
    assert_eq!(
        exact.iter().filter(|row| row.contains(&entry)).count(),
        1,
        "{exact:?}"
    );
    let refused = gos_in(
        &home,
        &home,
        &["v", "verify", "--repository", rebuilt.to_str().unwrap()],
    );
    assert_eq!(refused.status.code(), Some(78));
    // Neither clone form holds a byte of the entry.
    let url = format!("file://{}", repo.display());
    for (source, name) in [(repo_arg, "clone-file"), (url.as_str(), "clone-url")] {
        let clone = home.join(name);
        fossil_ok(&home, &home, &["clone", source, clone.to_str().unwrap()]);
        let bytes = std::fs::read(&clone).unwrap();
        // A clone names the SQLite file that it came from, so the folder of the fixture,
        // which holds the first root, is in it. The root of the linked worktree is not, and
        // neither is the hex of a root.
        for secret in [
            k.as_str(),
            payload,
            carrier,
            entity,
            id.as_str(),
            label,
            "zqwtreexv",
            hexes[0].as_str(),
            hexes[1].as_str(),
        ] {
            assert!(
                !bytes
                    .windows(secret.len())
                    .any(|window| window == secret.as_bytes()),
                "{name} holds {secret}"
            );
        }
    }
    // A stock commit in a checkout of the clone, pushed back, keeps verify passing.
    let team = home.join("team");
    std::fs::create_dir(&team).unwrap();
    fossil_ok(
        &home,
        &team,
        &["open", home.join("clone-file").to_str().unwrap()],
    );
    std::fs::write(team.join("stock.txt"), "stock\n").unwrap();
    fossil_ok(&home, &team, &["add", "stock.txt"]);
    // The stock commit is dated an hour after the clock. A stock check-in within the
    // time-fudge window of Fossil after the root moves the event time of the root, which
    // verify refuses: a fault of main that this oracle does not test.
    let later = std::process::Command::new("date")
        .args(["-u", "-d", "+1 hour", "+%Y-%m-%dT%H:%M:%S"])
        .output()
        .unwrap();
    let later = String::from_utf8(later.stdout).unwrap();
    fossil_ok(
        &home,
        &team,
        &[
            "commit",
            "-m",
            "stock",
            "--user",
            "tester",
            "--no-warnings",
            "--date-override",
            later.trim(),
        ],
    );
    fossil_ok(&home, &team, &["push", repo_arg]);
    let verified = gos(&home, &["v", "verify", "--repository", repo_arg]);
    assert!(verified.starts_with("verified:"), "{verified}");
    assert!(gos(&home, &["v", "source", "list"]).contains(label));
}

/// Run one statement batch on a repository file with libSQL, as a stock edit would.
/// # Arguments
/// * `repo` - The repository file.
/// * `sql` - The statements.
fn edit(repo: &Path, sql: &str) {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            database
                .connect()
                .unwrap()
                .execute_batch(sql)
                .await
                .unwrap();
        });
}

/// Run `gos` in the checkout root and give its status and standard error.
/// # Arguments
/// * `home` - The fixture home.
/// * `args` - The arguments after the executable.
/// # Returns
/// The exit status and the standard error.
fn refused(home: &Path, args: &[&str]) -> (Option<i32>, String) {
    let output = gos_in(home, &home.join("root"), args);
    assert!(output.stdout.is_empty(), "{args:?}");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// Make a Git repository at `path` with one commit, in the object format `format`.
/// # Arguments
/// * `home` - The fixture home.
/// * `path` - The new worktree.
/// * `format` - `sha1` or `sha256`.
fn git_repository_of(home: &Path, path: &Path, format: &str) {
    std::fs::create_dir_all(path).unwrap();
    let format = format!("--object-format={format}");
    git(home, path, &["init", "-q", "-b", "main", &format]);
    std::fs::write(path.join("README"), "text").unwrap();
    git(home, path, &["add", "README"]);
    git(home, path, &["commit", "-q", "-m", "text"]);
}

/// A repository in the SHA-256 object format is registered with the format `sha256`,
/// and verify passes.
#[test]
fn a_sha256_repository_is_registered_with_its_format() {
    let (_temp, home) = fixture(true);
    let sha = home.join("sha");
    git_repository_of(&home, &sha, "sha256");
    let added = gos(
        &home,
        &[
            "v",
            "source",
            "add",
            "--backend",
            "git",
            "--path",
            sha.to_str().unwrap(),
        ],
    );
    let id = added.lines().next().unwrap();
    let list = gos(&home, &["v", "source", "list"]);
    let (entry, location) = list.split_once('\n').unwrap();
    assert_eq!(entry, format!("{id}\tsha\tgit\tsha256\tprivate"));
    assert!(
        location.ends_with(&format!("\t{}\tdefault\t-\n", sha.display())),
        "{list}"
    );
    let repo = home.join("repo");
    let verified = gos(
        &home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
    assert!(verified.starts_with("verified:"), "{verified}");
}

/// A ticket row of a compartment that holds another list of path patterns than its
/// ticket stops add with status 74, and add changes nothing.
#[test]
fn a_bad_list_of_a_compartment_stops_add() {
    let (_temp, home) = fixture(true);
    let repo = home.join("repo");
    edit(
        &repo,
        "UPDATE ticket SET gossil_paths='[\"a\",\"a\"]' WHERE gossil_paths IS NOT NULL",
    );
    let before = std::fs::read(&repo).unwrap();
    let (status, stderr) = refused(
        &home,
        &["v", "source", "add", "--backend", "git", "--path", "."],
    );
    assert_eq!(status, Some(74), "{stderr}");
    assert!(
        stderr.contains("stored issue rows differ from the ticket artifact"),
        "{stderr}"
    );
    assert_eq!(std::fs::read(&repo).unwrap(), before);
}

/// An entry whose declaration the repository does not hold stops add and list with
/// status 74, and add changes nothing.
#[test]
fn a_missing_declaration_stops_add_and_list() {
    let (_temp, home) = fixture(true);
    let repo = home.join("repo");
    gos(
        &home,
        &["v", "source", "add", "--backend", "git", "--path", "."],
    );
    edit(
        &repo,
        &format!(
            "UPDATE g_compartment SET declaration_payload='{}' WHERE declaration_payload IS NOT NULL",
            "0".repeat(64)
        ),
    );
    let other = home.join("other");
    git_repository(&home, &other, "other");
    let before = std::fs::read(&repo).unwrap();
    let path = other.to_str().unwrap();
    for args in [
        &["v", "source", "add", "--backend", "git", "--path", path][..],
        &["v", "source", "list"][..],
    ] {
        let (status, stderr) = refused(&home, args);
        assert_eq!(status, Some(74), "{args:?}: {stderr}");
        assert_eq!(stderr, "recording full content unavailable\n", "{args:?}");
    }
    assert_eq!(std::fs::read(&repo).unwrap(), before);
}

/// `source list` checks each row that it prints against the ticket and the declaration
/// of its entry, as `verify` does, so a hand edit of a row is refused, and not printed.
#[test]
fn list_refuses_a_hand_edited_row() {
    for (case, sql, words) in [
        (
            "a label",
            "UPDATE g_compartment SET name='edited' WHERE declaration_payload IS NOT NULL",
            "stored compartment rows differ from the repository",
        ),
        (
            "an object format",
            "UPDATE g_compartment SET object_format='sha256' WHERE declaration_payload IS NOT NULL",
            "stored compartment rows differ from the repository",
        ),
        (
            "a backend",
            "UPDATE g_compartment SET backend='native',store='native' WHERE declaration_payload IS NOT NULL",
            "stored compartment rows differ from the repository",
        ),
        (
            "a registry ticket that names the project",
            "UPDATE g_compartment SET registry_ticket=(SELECT tkt_uuid FROM ticket WHERE gossil_kind='project') WHERE declaration_payload IS NOT NULL",
            "stored compartment rows differ from the repository",
        ),
        (
            "a root",
            "UPDATE g_source_location SET root_path_hex='2f746d70'||root_path_hex",
            "a row of g_git_checkout names no location",
        ),
        (
            "a root that is no path",
            "UPDATE g_source_location SET root_path_hex='zz'",
            "a row of g_source_location names no location",
        ),
        (
            "a registry ID",
            "UPDATE g_source_location SET registry_id='kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk'",
            "a row of g_source_location names no location",
        ),
        (
            "a default location",
            "UPDATE g_git_checkout SET path='/elsewhere'",
            "a row of g_git_checkout names no location",
        ),
        (
            "the owner of a location",
            "UPDATE g_source_location SET owner_id='kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk'",
            "a row of g_source_location names no location",
        ),
        (
            "a forged location ID",
            "UPDATE g_source_location SET location_id='ABCDEFGHIJKLMNOPQRSTUVWXYZABCDEF'",
            "a row of g_source_location names no location",
        ),
        (
            "the owner of a default location",
            "UPDATE g_git_checkout SET owner_id='kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk'",
            "a row of g_git_checkout names no location",
        ),
        (
            "a default location of an unknown entry",
            "UPDATE g_git_checkout SET git_registry_id='kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk'",
            "a row of g_git_checkout names no location",
        ),
    ] {
        let (_temp, home) = fixture(true);
        let repo = home.join("repo");
        gos(
            &home,
            &["v", "source", "add", "--backend", "git", "--path", "."],
        );
        // A stock edit runs with the foreign keys off, as the sqlite3 shell does.
        edit(&repo, &format!("PRAGMA foreign_keys=OFF; {sql}"));
        let before = std::fs::read(&repo).unwrap();
        let (status, stderr) = refused(&home, &["v", "source", "list"]);
        assert_eq!(status, Some(74), "{case}: {stderr}");
        // The guards of the location tables, which each command runs at open, may refuse
        // the row first.
        assert!(
            stderr.contains(words)
                || stderr.contains("unsupported nonempty table: g_source_location")
                || stderr.contains("unsupported nonempty table: g_git_checkout"),
            "{case}: {stderr}"
        );
        let (status, stderr) = refused(
            &home,
            &["v", "verify", "--repository", repo.to_str().unwrap()],
        );
        assert_ne!(status, Some(0), "{case}: verify passed");
        // The full proof checks the foreign keys first, so it may refuse an owner there.
        assert!(
            stderr.contains(words)
                || stderr.contains("foreign key integrity failure")
                || stderr.contains("unsupported nonempty table: g_source_location")
                || stderr.contains("unsupported nonempty table: g_git_checkout"),
            "{case}: verify: {stderr}"
        );
        assert_eq!(std::fs::read(&repo).unwrap(), before, "{case}");
    }
}

/// A write that refuses after the checks of add passed, here for a row of a table that
/// must stay empty, gives its own refusal when no entry holds the root or an anchor, and
/// changes nothing.
#[test]
fn a_refusal_of_the_write_is_given_as_it_is() {
    let (_temp, home) = fixture(true);
    let repo = home.join("repo");
    edit(&repo, "INSERT INTO concealed(hash,content) VALUES('x','y')");
    let before = std::fs::read(&repo).unwrap();
    let (status, stderr) = refused(
        &home,
        &["v", "source", "add", "--backend", "git", "--path", "."],
    );
    assert_eq!(status, Some(74), "{stderr}");
    assert_eq!(stderr, "unsupported nonempty table: concealed\n");
    assert_eq!(std::fs::read(&repo).unwrap(), before);
    edit(&repo, "DELETE FROM concealed");
    assert_eq!(gos(&home, &["v", "source", "list"]), "");
}

/// A repository file that the user may not write stops add by name, before any effect.
/// Root writes every file, so the test runs only for another user.
#[test]
fn a_read_only_repository_stops_add() {
    use std::os::unix::fs::PermissionsExt;
    let (_temp, home) = fixture(true);
    let repo = home.join("repo");
    let set = |mode: u32| {
        std::fs::set_permissions(&repo, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    set(0o444);
    if std::fs::OpenOptions::new().write(true).open(&repo).is_ok() {
        set(0o644);
        return;
    }
    let before = std::fs::read(&repo).unwrap();
    let (status, stderr) = refused(
        &home,
        &["v", "source", "add", "--backend", "git", "--path", "."],
    );
    set(0o644);
    assert_eq!(status, Some(74), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "the repository file {} is read-only, and this command writes to it",
            repo.display()
        )),
        "{stderr}"
    );
    assert_eq!(std::fs::read(&repo).unwrap(), before);
    assert_eq!(gos(&home, &["v", "source", "list"]), "");
}

/// List refuses a missing repository with status 74, and a folder outside any checkout,
/// with no `--repository`, with status 78.
#[test]
fn list_refuses_a_missing_repository_and_a_folder_outside_any_checkout() {
    let (_temp, home) = fixture(true);
    let missing = home.join("missing");
    let (status, stderr) = refused(
        &home,
        &[
            "v",
            "source",
            "list",
            "--repository",
            missing.to_str().unwrap(),
        ],
    );
    assert_eq!(status, Some(74), "{stderr}");
    assert_eq!(stderr, "local repository file unavailable\n");
    let outside = gos_in(&home, &home, &["v", "source", "list"]);
    let stderr = String::from_utf8_lossy(&outside.stderr);
    assert_eq!(outside.status.code(), Some(78), "{stderr}");
    assert!(
        stderr.contains("so the command cannot find the repository; give --repository REPO"),
        "{stderr}"
    );
    assert!(outside.stdout.is_empty());
}

/// A worktree folder whose name is not UTF-8 needs `--label`, with status 64; with a
/// label, add registers it.
#[test]
fn a_folder_name_that_is_not_utf8_needs_a_label() {
    use std::os::unix::ffi::OsStrExt;
    let (_temp, home) = fixture(true);
    let odd = home.join(OsStr::from_bytes(b"odd\xff"));
    git_repository(&home, &odd, "odd");
    let run = |label: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_gos"))
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &home)
            .env("XDG_DATA_HOME", &home)
            .env("GOSSIL_USER", "tester")
            .current_dir(home.join("root"))
            .args(["v", "source", "add", "--backend", "git", "--path"])
            .arg(&odd)
            .args(label)
            .output()
            .unwrap()
    };
    let output = run(&[]);
    assert_eq!(output.status.code(), Some(64));
    assert!(String::from_utf8_lossy(&output.stderr).starts_with(
        "gossil: the name of the worktree folder is not UTF-8, so source add needs --label TEXT\n"
    ));
    let output = run(&["--label", "odd"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let list = gos(&home, &["v", "source", "list"]);
    assert!(list.contains("\todd\tgit\tsha1\tprivate\n"), "{list}");
    // The root is not UTF-8, so the entry has a location and no default location.
    let repo = home.join("repo");
    assert_eq!(
        query(&repo, "SELECT count(*) FROM g_source_location"),
        ["1"]
    );
    assert_eq!(query(&repo, "SELECT count(*) FROM g_git_checkout"), ["0"]);
    let verified = gos(
        &home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
    assert!(verified.starts_with("verified:"), "{verified}");
}

/// Give the first column of each row of a query on a repository file, as text.
/// # Arguments
/// * `repo` - The repository file.
/// * `sql` - The query.
/// # Returns
/// The values.
fn query(repo: &Path, sql: &str) -> Vec<String> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection.query(sql, ()).await.unwrap();
            let mut out = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                out.push(match row.get_value(0).unwrap() {
                    libsql::Value::Integer(n) => n.to_string(),
                    libsql::Value::Text(t) => t,
                    other => format!("{other:?}"),
                });
            }
            out
        })
}

/// The full proof refuses a change to the fixed rows `main` and `issues` of
/// `g_compartment`, and a row with no declaration that no compartment gives.
#[test]
fn verify_refuses_an_edit_of_a_fixed_compartment_row() {
    for (case, sql) in [
        (
            "a deleted main",
            "DELETE FROM g_compartment WHERE name='main'",
        ),
        (
            "a deleted issues",
            "DELETE FROM g_compartment WHERE name='issues'",
        ),
        (
            "a changed role",
            "UPDATE g_compartment SET role='code' WHERE name='issues'",
        ),
        (
            "a changed store",
            "UPDATE g_compartment SET store='git' WHERE name='main'",
        ),
        (
            "an extra row",
            "INSERT INTO g_compartment(scope_key,compartment_id,name,role,store,backend,object_format,registry_ticket,declaration_payload) VALUES('combined','zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz','extra','code','native','native',NULL,NULL,NULL)",
        ),
    ] {
        let (_temp, home) = fixture(true);
        let repo = home.join("repo");
        gos(
            &home,
            &["v", "source", "add", "--backend", "git", "--path", "."],
        );
        edit(&repo, sql);
        let (status, stderr) = refused(
            &home,
            &["v", "verify", "--repository", repo.to_str().unwrap()],
        );
        assert_ne!(status, Some(0), "{case}");
        assert!(
            stderr.contains("stored compartment rows differ from the repository"),
            "{case}: {stderr}"
        );
    }
}

/// `gos i task list` and `task show` leave out the artifact entity of a registry entry.
#[test]
fn task_reads_leave_out_a_registry_entry() {
    let (_temp, home) = fixture(true);
    let added = gos(
        &home,
        &["v", "source", "add", "--backend", "git", "--path", "."],
    );
    let id = added.lines().next().unwrap().to_owned();
    gos(
        &home,
        &["i", "task", "create", "a task", "--description", "d"],
    );
    let list = gos(&home, &["i", "task", "list", "--json"]);
    let list: serde_json::Value = serde_json::from_str(&list).unwrap();
    let ids: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 1, "{ids:?}");
    assert_ne!(ids[0], id);
    let text = gos(&home, &["i", "task", "list"]);
    assert!(!text.contains(&id[..8]), "{text}");
    let output = gos_in(&home, &home.join("root"), &["i", "task", "show", &id[..8]]);
    assert!(!output.status.success());
    assert!(!String::from_utf8_lossy(&output.stdout).contains("root"));
}

/// A root folder named `main` or `issues`, with no `--label`, takes a fixed name, so add
/// refuses it with 64 and writes nothing.
#[test]
fn a_root_folder_with_a_fixed_name_needs_a_label() {
    let (_temp, home) = fixture(true);
    let repo = home.join("repo");
    for name in ["main", "issues"] {
        git_repository(&home, &home.join(name), name);
        let before = std::fs::read(&repo).unwrap();
        let path = format!("../{name}");
        let (status, stderr) = refused(
            &home,
            &["v", "source", "add", "--backend", "git", "--path", &path],
        );
        assert_eq!(status, Some(64), "{stderr}");
        assert!(
            stderr.contains(&format!("{name} is the fixed name of a compartment")),
            "{stderr}"
        );
        assert_eq!(std::fs::read(&repo).unwrap(), before);
    }
}

/// Add refuses a `--repository` that is not the repository of the checkout of the current
/// folder, and writes nothing to either file.
#[test]
fn add_refuses_another_repository_than_the_checkout() {
    let (_temp, home) = fixture(true);
    let repo = home.join("repo");
    let other = home.join("other.repo");
    gos(&home, &["v", "init", other.to_str().unwrap()]);
    let (before, other_before) = (
        std::fs::read(&repo).unwrap(),
        std::fs::read(&other).unwrap(),
    );
    let (status, stderr) = refused(
        &home,
        &[
            "v",
            "source",
            "add",
            "--backend",
            "git",
            "--path",
            ".",
            "--repository",
            other.to_str().unwrap(),
        ],
    );
    assert_ne!(status, Some(0), "{stderr}");
    assert!(
        stderr.contains("explicit repository conflicts with checkout locator"),
        "{stderr}"
    );
    assert_eq!(std::fs::read(&repo).unwrap(), before);
    assert_eq!(std::fs::read(&other).unwrap(), other_before);
}

/// The executable `gossil` and the group name `vcs` run add and list as `gos v` does.
#[test]
fn every_executable_and_group_name_runs_source() {
    let (_temp, home) = fixture(true);
    let run = |exe: &str, args: &[&str]| {
        let output = Command::new(exe)
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &home)
            .env("XDG_DATA_HOME", &home)
            .env("GOSSIL_USER", "tester")
            .current_dir(home.join("root"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{exe} {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let (gossil, gos) = (env!("CARGO_BIN_EXE_gossil"), env!("CARGO_BIN_EXE_gos"));
    let added = run(
        gossil,
        &["vcs", "source", "add", "--backend", "git", "--path", "."],
    );
    let id = added.lines().next().unwrap();
    let list = run(gos, &["v", "source", "list"]);
    assert!(list.starts_with(&format!("{id}\troot\t")), "{list}");
    for (exe, group) in [(gossil, "vcs"), (gossil, "v"), (gos, "vcs")] {
        assert_eq!(run(exe, &[group, "source", "list"]), list, "{exe} {group}");
    }
}

/// Each write refuses an attachment that is not a private record carrier on an artifact
/// entity, before any effect. A private attachment on the project ticket gets the refusal
/// of a table that must stay empty. A public attachment on the private artifact ticket of
/// an entry gets the refusal of a public artifact that names a private ticket.
#[test]
fn add_refuses_an_attachment_that_no_command_writes() {
    for (case, private, words) in [
        (
            "a private attachment on the project",
            true,
            "unsupported nonempty table: attachment",
        ),
        (
            "a public attachment on an entry",
            false,
            "Do not push this file",
        ),
    ] {
        let (_temp, home) = fixture(true);
        let repo = home.join("repo");
        gos(
            &home,
            &["v", "source", "add", "--backend", "git", "--path", "."],
        );
        let kind = if private { "project" } else { "artifact" };
        let target = query(
            &repo,
            &format!("SELECT tkt_uuid FROM ticket WHERE gossil_kind='{kind}'"),
        );
        // A blob of the matching scope that no attachment holds stands for the attachment.
        let test = if private { "IN" } else { "NOT IN" };
        let rid = query(
            &repo,
            &format!(
                "SELECT min(rid) FROM blob WHERE rid {test} (SELECT rid FROM private) AND rid NOT IN (SELECT attachid FROM attachment)"
            ),
        );
        edit(
            &repo,
            &format!(
                "INSERT INTO attachment(attachid,mtime,src,target,filename,comment,user) VALUES({},2461000.5,NULL,'{}','note.txt','','me')",
                rid[0], target[0]
            ),
        );
        std::fs::write(home.join("root/fresh.txt"), "fresh\n").unwrap();
        let before = std::fs::read(&repo).unwrap();
        let (status, stderr) = refused(&home, &["v", "add", "--path", "fresh.txt"]);
        assert_ne!(status, Some(0), "{case}");
        assert!(stderr.contains(words), "{case}: {stderr}");
        assert_eq!(std::fs::read(&repo).unwrap(), before, "{case}");
    }
}

#[path = "support/closed_stdout.rs"]
mod closed_stdout;

/// A failed write to stdout after add exits 74 and says so. The entry is stored, as
/// the write came first.
#[test]
fn a_closed_stdout_exits_74() {
    let (_temp, home) = fixture(true);
    let mut command = Command::new(env!("CARGO_BIN_EXE_gos"));
    command
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &home)
        .env("XDG_DATA_HOME", &home)
        .env("GOSSIL_USER", "tester")
        .current_dir(home.join("root"))
        .args(["v", "source", "add", "--backend", "git", "--path", "."]);
    let output = closed_stdout::configure(command).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(74), "{stderr}");
    assert!(stderr.starts_with("gossil: stdout failed: "), "{stderr}");
    assert!(gos(&home, &["v", "source", "list"]).contains("\troot\tgit\tsha1\tprivate\n"));
}

/// Add waits for the write lock that another connection holds, tries a second time
/// after the busy timeout, and then exits 74 and names the holder. It writes nothing.
#[test]
fn add_beside_a_held_write_lock_exits_74_after_two_waits() {
    let (_temp, home) = fixture(true);
    let repo = home.join("repo");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let database = runtime
        .block_on(libsql::Builder::new_local(&repo).build())
        .unwrap();
    let holder = database.connect().unwrap();
    runtime
        .block_on(holder.execute("BEGIN IMMEDIATE", ()))
        .unwrap();
    let start = std::time::Instant::now();
    let (status, stderr) = refused(
        &home,
        &["v", "source", "add", "--backend", "git", "--path", "."],
    );
    let waited = start.elapsed();
    runtime.block_on(holder.execute("ROLLBACK", ())).unwrap();
    assert_eq!(status, Some(74), "{stderr}");
    assert!(
        stderr.contains("database is locked") && stderr.contains("holds the write lock"),
        "{stderr}"
    );
    assert!(waited >= std::time::Duration::from_secs(29), "{waited:?}");
    assert_eq!(gos(&home, &["v", "source", "list"]), "");
}
