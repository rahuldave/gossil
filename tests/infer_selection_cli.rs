//! Check that each `gos v` command finds its checkout, its paths and its user as Fossil
//! does, through fresh processes.
//!
//! A command that needs a checkout reads the repository and the checkout from the
//! locator `.gossil/checkout.json` of the nearest folder at or above the current
//! folder. Its paths are relative to the current folder. A write without `--user`
//! takes the default user in the order of Fossil's `user_select`, and prints it. The
//! tests run each command from the root, from a subfolder and from outside, with a
//! moved checkout, a moved repository, two checkouts, a checkout moved inside another
//! and a symlinked folder.
//!
//! The ignored test `stock_fossil_takes_the_same_paths_from_a_subfolder` runs the same
//! commands from a subfolder of a checkout of the pinned Fossil 2.29, and compares the
//! paths. Run it with `just path-oracle`.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The executable under test.
const GOS: &str = env!("CARGO_BIN_EXE_gos");

/// A fixture home with a repository, a checkout `work` at `root` and the files
/// `top.txt`, `d/n.txt` and `d/e/m.txt`.
struct Fixture {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The fixture home, which no checkout holds.
    home: PathBuf,
    /// The checkout root.
    root: PathBuf,
    /// The repository file.
    repo: PathBuf,
}

impl Fixture {
    /// Make the repository, open `work` at the root and write the files.
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(temp.path()).unwrap();
        let root = home.join("root");
        std::fs::create_dir_all(root.join("d/e")).unwrap();
        let repo = home.join("repo.gossil");
        let fixture = Self {
            _temp: temp,
            home,
            root,
            repo,
        };
        let repo = fixture.repo.to_str().unwrap().to_owned();
        ok(fixture.run(&fixture.home, &["v", "init", &repo]));
        let root = fixture.root.to_str().unwrap().to_owned();
        ok(fixture.run(
            &fixture.home,
            &[
                "v",
                "open",
                "--repository",
                &repo,
                "--checkout",
                "work",
                "--root",
                &root,
            ],
        ));
        std::fs::write(fixture.root.join("top.txt"), "top\n").unwrap();
        std::fs::write(fixture.root.join("d/n.txt"), "n\n").unwrap();
        std::fs::write(fixture.root.join("d/e/m.txt"), "m\n").unwrap();
        fixture
    }

    /// The command in a folder, with a clean environment and the user `tester`, who
    /// is the administrator that `init` made.
    fn command(&self, dir: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(GOS);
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
            .current_dir(dir)
            .args(args);
        command
    }

    /// Run the command in a folder.
    fn run(&self, dir: &Path, args: &[&str]) -> Output {
        self.command(dir, args).output().unwrap()
    }

    /// The folder `d` of the checkout.
    fn sub(&self) -> PathBuf {
        self.root.join("d")
    }

    /// Track the two working files of `d` and commit them on trunk from `d`, then
    /// track `top.txt` and commit it. Give the output of the first commit.
    fn first_commit(&self) -> Output {
        let d = self.sub();
        ok(self.run(&d, &["v", "add", "--path", "n.txt", "--path", "e"]));
        let first = ok(self.run(&d, &["v", "commit", "-m", "one"]));
        ok(self.run(&d, &["v", "add", "--path", "../top.txt"]));
        ok(self.run(&d, &["v", "commit", "-m", "two"]));
        first
    }
}

/// Require a successful command, and show its error otherwise.
fn ok(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// Require a refusal with the status 1 whose error holds each of `words`.
fn refused(output: Output, words: &[&str]) {
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{error}");
    for word in words {
        assert!(error.contains(word), "{word:?} in {error}");
    }
}

/// The standard output as text.
fn text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The path of each line of `status`, as printed.
fn status_paths(output: &Output) -> Vec<String> {
    text(output)
        .lines()
        .skip(1)
        .filter_map(|line| line.split('\t').nth(1))
        .map(|path| path.trim_matches('"').to_owned())
        .collect()
}

/// Each command that needs a checkout runs from the root and from a subfolder with no
/// `--repository` and no `--checkout`, and refuses outside a checkout with a message
/// that names `gos v open`. A commit needs neither `--all-tracked` nor `--user`.
#[test]
fn each_command_finds_its_checkout() {
    let f = Fixture::new();
    let commit = f.first_commit();
    assert!(
        text(&commit).ends_with("User: tester (from GOSSIL_USER)\n"),
        "{}",
        text(&commit)
    );
    let d = f.sub();
    let reads: &[&[&str]] = &[
        &["v", "info"],
        &["v", "status"],
        &["v", "timeline"],
        &["v", "log", "--format", "text"],
        &["v", "cat", "--path", "n.txt"],
        &["v", "diff"],
        &["v", "status", "--compartment", "main"],
        &["v", "diff", "--compartment", "main"],
        &["v", "cat", "--path", "n.txt", "--compartment", "main"],
        &["v", "log", "--compartment", "main"],
        &["v", "branch", "list"],
        &["v", "branch", "current"],
        &["v", "tag", "list"],
        &["v", "user", "default"],
    ];
    for args in reads {
        // From the root, a path of `cat` is relative to the root.
        let at_root: Vec<&str> = args
            .iter()
            .map(|arg| if *arg == "n.txt" { "d/n.txt" } else { arg })
            .collect();
        ok(f.run(&f.root, &at_root));
        ok(f.run(&d, args));
        refused(f.run(&f.home, args), &["no checkout holds", "gos v open"]);
    }
    std::fs::write(d.join("n.txt"), "edited\n").unwrap();
    let writes: &[&[&str]] = &[
        &["v", "revert", "--path", "n.txt"],
        &["v", "undo"],
        &["v", "redo"],
        &["v", "undo", "--compartment", "main"],
        &["v", "revert", "--compartment", "main", "--path", "n.txt"],
        &["v", "update"],
        &["v", "tag", "add", "t1", "current"],
        &["v", "tag", "cancel", "t1", "current"],
        &["v", "branch", "new", "feature", "current"],
        &["v", "checkout", "feature"],
        &["v", "branch", "close", "feature"],
        &["v", "branch", "reopen", "feature"],
        &["v", "rm", "--path", "e/m.txt"],
        &["v", "add", "--path", "e/m.txt"],
        &["v", "user", "default", "tester"],
        &["v", "fork", "--root", "../../forked", "--branch", "forked"],
    ];
    for args in writes {
        refused(f.run(&f.home, args), &["no checkout holds", "gos v open"]);
        ok(f.run(&d, args));
    }
    // `update --compartment` finds its checkout too, and then exits 69 in Gossil alone.
    let args = ["v", "update", "--compartment", "main"];
    refused(f.run(&f.home, &args), &["no checkout holds", "gos v open"]);
    let gone = f.run(&d, &args);
    assert_eq!(
        gone.status.code(),
        Some(69),
        "{}",
        String::from_utf8_lossy(&gone.stderr)
    );
    assert!(String::from_utf8_lossy(&gone.stderr).contains("update --compartment is gone"));
    // The tag and the branch took the default user, and said so.
    let tag = ok(f.run(&d, &["v", "tag", "add", "t2", "current"]));
    assert_eq!(text(&tag), "User: tester (from local check-out)\n");
    // The long form still works, from the root.
    let repo = f.repo.to_str().unwrap();
    ok(f.run(
        &f.root,
        &["v", "status", "--repository", repo, "--checkout", "work"],
    ));
    // Close takes the checkout of the folder too. A repository with history keeps
    // one checkout, so open another first.
    let other = f.home.join("other");
    std::fs::create_dir(&other).unwrap();
    ok(f.run(
        &other,
        &[
            "v",
            "open",
            "--repository",
            repo,
            "--checkout",
            "two",
            "--root",
            ".",
        ],
    ));
    refused(f.run(&f.home, &["v", "close"]), &["no checkout holds"]);
    ok(f.run(&d, &["v", "close", "--force"]));
    assert!(!f.root.join(".gossil/checkout.json").exists());
}

/// Each path is relative to the current folder, and a path that leaves the checkout is
/// refused. `status` prints each path from the current folder, as `fossil status`
/// does, and `add` prints it from the root, as `fossil add` does.
#[test]
fn paths_are_relative_to_the_current_folder() {
    let f = Fixture::new();
    let d = f.sub();
    let add = ok(f.run(
        &d,
        &[
            "v",
            "add",
            "--path",
            "n.txt",
            "--path",
            "../top.txt",
            "--path",
            "e",
        ],
    ));
    assert_eq!(status_paths(&add), ["d/e/m.txt", "d/n.txt", "top.txt"]);
    assert_eq!(
        status_paths(&ok(f.run(&d, &["v", "status"]))),
        ["e/m.txt", "n.txt", "../top.txt"]
    );
    assert_eq!(
        status_paths(&ok(f.run(&d.join("e"), &["v", "status"]))),
        ["m.txt", "../n.txt", "../../top.txt"]
    );
    ok(f.run(&d, &["v", "commit", "-m", "one"]));
    let cat = ok(f.run(&d.join("e"), &["v", "cat", "--path", "m.txt"]));
    assert_eq!(cat.stdout, b"m\n");
    std::fs::write(d.join("n.txt"), "two\n").unwrap();
    let diff = ok(f.run(&d, &["v", "diff", "--path", "n.txt"]));
    assert!(text(&diff).contains("d/n.txt"), "{}", text(&diff));
    // An absolute path in the checkout is taken; one outside it is refused.
    let absolute = d.join("n.txt");
    ok(f.run(
        &d.join("e"),
        &["v", "revert", "--path", absolute.to_str().unwrap()],
    ));
    assert_eq!(std::fs::read(d.join("n.txt")).unwrap(), b"n\n");
    for path in ["../../x", "/etc/passwd", "../.."] {
        refused(
            f.run(&d, &["v", "add", "--path", path]),
            &["file outside of the checkout"],
        );
    }
    // An empty path would name the whole folder, so it is refused.
    refused(
        f.run(&d, &["v", "revert", "--path", ""]),
        &["an empty path names no file"],
    );
    ok(f.run(&d, &["v", "rm", "--path", "./e/../e/m.txt"]));
    let status = ok(f.run(&f.root, &["v", "status"]));
    assert!(
        text(&status).contains("D\t\"d/e/m.txt\""),
        "{}",
        text(&status)
    );
}

/// Two checkouts of one repository each find their own locator.
#[test]
fn two_checkouts_each_find_their_own() {
    let f = Fixture::new();
    let other = f.home.join("other");
    std::fs::create_dir(&other).unwrap();
    ok(f.run(
        &other,
        &[
            "v",
            "open",
            "--repository",
            f.repo.to_str().unwrap(),
            "--checkout",
            "two",
            "--root",
            ".",
        ],
    ));
    let info = |dir: &Path| text(&ok(f.run(dir, &["v", "info"])));
    let root = |dir: &Path| format!("local-root: {:?}", dir.to_str().unwrap());
    assert!(
        info(&f.sub()).contains(&root(&f.root)),
        "{}",
        info(&f.sub())
    );
    assert!(info(&other).contains(&root(&other)), "{}", info(&other));
    // A flag that names the other checkout conflicts with the locator.
    refused(
        f.run(&other, &["v", "status", "--checkout", "work"]),
        &["explicit checkout conflicts with checkout locator"],
    );
    let elsewhere = f.home.join("elsewhere.gossil");
    ok(f.run(&f.home, &["v", "init", elsewhere.to_str().unwrap()]));
    refused(
        f.run(
            &other,
            &["v", "status", "--repository", elsewhere.to_str().unwrap()],
        ),
        &["explicit repository conflicts with checkout locator"],
    );
}

/// A new checkout inside another is refused, as before. A checkout folder moved inside
/// another checkout is found first, because the nearest locator wins.
#[test]
fn the_nearest_locator_wins() {
    let f = Fixture::new();
    let d = f.sub();
    let refusal = f.run(
        &d,
        &[
            "v",
            "open",
            "--repository",
            f.repo.to_str().unwrap(),
            "--checkout",
            "inner",
            "--root",
            ".",
        ],
    );
    assert!(!refusal.status.success());
    let second = f.home.join("second.gossil");
    ok(f.run(&f.home, &["v", "init", second.to_str().unwrap()]));
    let away = f.home.join("away");
    std::fs::create_dir(&away).unwrap();
    ok(f.run(
        &away,
        &[
            "v",
            "open",
            "--repository",
            second.to_str().unwrap(),
            "--checkout",
            "inner",
            "--root",
            ".",
        ],
    ));
    let inside = d.join("away");
    std::fs::rename(&away, &inside).unwrap();
    // The moved folder is found by its own locator, and must be bound again.
    refused(f.run(&inside, &["v", "info"]), &["gos v open"]);
    ok(f.run(
        &inside,
        &[
            "v",
            "open",
            "--repository",
            second.to_str().unwrap(),
            "--checkout",
            "inner",
        ],
    ));
    let root = |dir: &Path| format!("local-root: {:?}", dir.to_str().unwrap());
    assert!(text(&ok(f.run(&inside, &["v", "info"]))).contains(&root(&inside)));
    assert!(text(&ok(f.run(&d, &["v", "info"]))).contains(&root(&f.root)));
}

/// A folder reached through a symbolic link finds the checkout of its real folder.
#[test]
fn a_symlinked_folder_finds_the_checkout() {
    let f = Fixture::new();
    f.first_commit();
    let link = f.home.join("link");
    std::os::unix::fs::symlink(f.sub(), &link).unwrap();
    assert_eq!(
        status_paths(&ok(f.run(&link, &["v", "status"]))),
        ["e/m.txt", "n.txt", "../top.txt"]
    );
    assert_eq!(
        ok(f.run(&link, &["v", "cat", "--path", "n.txt"])).stdout,
        b"n\n"
    );
}

/// A moved checkout folder and a moved repository file each refuse with a message that
/// names `gos v open`, which binds them again.
#[test]
fn a_moved_checkout_or_repository_names_gos_v_open() {
    let f = Fixture::new();
    f.first_commit();
    let moved = f.home.join("moved");
    std::fs::rename(&f.root, &moved).unwrap();
    refused(f.run(&moved.join("d"), &["v", "status"]), &["gos v open"]);
    std::fs::rename(&moved, &f.root).unwrap();
    let new = f.home.join("new.gossil");
    std::fs::rename(&f.repo, &new).unwrap();
    let error = f.run(&f.sub(), &["v", "status"]);
    assert!(!error.status.success());
    let message = String::from_utf8_lossy(&error.stderr);
    assert!(
        message.contains("is gone; if it moved, run gos v open --repository NEW --checkout work"),
        "{message}"
    );
    ok(f.run(
        &f.sub(),
        &[
            "v",
            "open",
            "--repository",
            new.to_str().unwrap(),
            "--checkout",
            "work",
        ],
    ));
    ok(f.run(&f.sub(), &["v", "status"]));
}

/// A write takes `--user`, then the default of the checkout, then the default of the
/// repository, then the first environment variable that names a login of the
/// repository, as Fossil's `user_select` does. With none, it refuses and records
/// nothing.
#[test]
fn the_user_follows_the_order_of_fossil() {
    let f = Fixture::new();
    f.first_commit();
    let d = f.sub();
    let mut edit = 0;
    let mut commit = |command: &mut Command| {
        edit += 1;
        std::fs::write(d.join("n.txt"), format!("edit {edit}\n")).unwrap();
        command.output().unwrap()
    };
    let given = ok(commit(
        &mut f.command(&d, &["v", "commit", "-m", "given", "--user", "someone"]),
    ));
    assert!(!text(&given).contains("User:"), "{}", text(&given));
    // A name that is not a login of the repository is skipped, as in Fossil.
    let mut skipped = f.command(&d, &["v", "commit", "-m", "skipped"]);
    skipped
        .env("GOSSIL_USER", "stranger")
        .env("USER", "tester")
        .env_remove("LOGNAME")
        .env_remove("USERNAME");
    assert!(text(&ok(commit(&mut skipped))).ends_with("User: tester (from USER)\n"));
    let mut nobody = f.command(&d, &["v", "commit", "-m", "nobody"]);
    nobody
        .env("GOSSIL_USER", "stranger")
        .env_remove("USER")
        .env_remove("LOGNAME")
        .env_remove("USERNAME");
    let before = text(&ok(f.run(&d, &["v", "timeline"])));
    refused(
        commit(&mut nobody),
        &["cannot tell who you are", "gos v user default"],
    );
    assert_eq!(text(&ok(f.run(&d, &["v", "timeline"]))), before);
    // The default of the repository, which `fossil user default -R` writes.
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(&f.repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            connection
                .execute(
                    "INSERT INTO config(name,value,mtime) VALUES('default-user','developer',0)",
                    (),
                )
                .await
                .unwrap();
        });
    assert_eq!(
        text(&ok(f.run(&d, &["v", "user", "default", "-v"]))),
        "developer (determined by repository)\n"
    );
    // The default of the checkout comes before it, and verify admits its row.
    assert!(text(&ok(f.run(&d, &["v", "user", "default", "carol"]))).is_empty());
    let local = ok(commit(&mut f.command(&d, &["v", "commit", "-m", "local"])));
    assert!(text(&local).ends_with("User: carol (from local check-out)\n"));
    ok(f.run(
        &f.home,
        &["v", "verify", "--repository", f.repo.to_str().unwrap()],
    ));
    assert!(text(&ok(f.run(&d, &["v", "timeline"]))).contains("\"actor\":\"carol\""));
    // An empty name clears it.
    ok(f.run(&d, &["v", "user", "default", ""]));
    assert_eq!(
        text(&ok(f.run(&d, &["v", "user", "default"]))),
        "developer\n"
    );
    let unsupported = f.run(&d, &["v", "user", "new", "ann"]);
    assert_eq!(unsupported.status.code(), Some(69));
}

/// The edges of the locator and of the default user: a `.gossil` folder with no
/// locator, a repository name that is not UTF-8, an empty or long user, and a
/// default that is set and printed at once.
#[test]
fn the_edges_of_the_locator_and_the_user() {
    use std::os::unix::ffi::OsStrExt;
    let f = Fixture::new();
    f.first_commit();
    let d = f.sub();
    // A repository name that is not UTF-8 cannot name the repository of `info`.
    let mut info = f.command(&d, &["v", "info", "--repository"]);
    info.arg(std::ffi::OsStr::from_bytes(b"repo\xff.gossil"));
    refused(info.output().unwrap(), &["repository path must be UTF-8"]);
    // An empty variable is skipped, as in Fossil.
    let mut empty = f.command(&d, &["v", "user", "default", "-v"]);
    empty.env("GOSSIL_USER", "").env("USER", "tester");
    assert_eq!(
        text(&ok(empty.output().unwrap())),
        "tester (determined by USER)\n"
    );
    // A default longer than 4096 bytes is refused, and nothing is stored.
    let long = "u".repeat(4097);
    refused(
        f.run(&d, &["v", "user", "default", &long]),
        &["a default user must be 1 to 4096 bytes"],
    );
    // With `-v`, a new default is stored and printed with its source.
    assert_eq!(
        text(&ok(f.run(&d, &["v", "user", "default", "-v", "dana"]))),
        "dana (determined by local check-out)\n"
    );
    // A `.gossil` folder with no locator names the open that writes it again.
    std::fs::remove_file(f.root.join(".gossil/checkout.json")).unwrap();
    refused(
        f.run(&d, &["v", "status"]),
        &["has a .gossil folder with no checkout.json", "gos v open"],
    );
}

/// A folder below the root whose name is not UTF-8 cannot turn a path into a path
/// from the root, so a command there refuses the path and changes nothing.
#[test]
fn a_folder_that_is_not_utf8_refuses_a_path_below_it() {
    use std::os::unix::ffi::OsStrExt;
    let f = Fixture::new();
    let odd = f.root.join(std::ffi::OsStr::from_bytes(b"d\xff"));
    std::fs::create_dir_all(&odd).unwrap();
    std::fs::write(odd.join("n.txt"), "n\n").unwrap();
    let before = text(&ok(f.run(&f.root, &["v", "status"])));
    refused(
        f.run(&odd, &["v", "add", "--path", "n.txt"]),
        &["a folder name of the checkout is not UTF-8"],
    );
    assert_eq!(text(&ok(f.run(&f.root, &["v", "status"]))), before);
}

/// Count the rows of `g_vvar` of the repository.
fn vvar_rows(repo: &Path) -> i64 {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection
                .query("SELECT count(*) FROM g_vvar", ())
                .await
                .unwrap();
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap()
        })
}

/// A default user sits beside the racy stamp and the three undo keys of an update,
/// so the checkout holds all eight keys of `g_vvar`, and each command admits them.
#[test]
fn a_default_user_sits_beside_the_undo_keys() {
    let f = Fixture::new();
    f.first_commit();
    let d = f.sub();
    ok(f.run(&d, &["v", "user", "default", "carol"]));
    // A move to the root, which holds no working file, removes the folder `d`, so the
    // later commands run from the root of the working copy.
    let d = f.root.clone();
    let timeline = text(&ok(f.run(&d, &["v", "timeline"])));
    let root: serde_json::Value = serde_json::from_str(timeline.lines().last().unwrap()).unwrap();
    let root = root["hash"].as_str().unwrap().to_owned();
    ok(f.run(&d, &["v", "update", &root]));
    let after_update = vvar_rows(&f.repo);
    ok(f.run(&d, &["v", "status"]));
    ok(f.run(&d, &["v", "undo"]));
    let after_undo = vvar_rows(&f.repo);
    // The update saves three undo keys, and the undo saves the same three.
    assert_eq!((after_update, after_undo), (8, 8));
    ok(f.run(&d, &["v", "redo"]));
    ok(f.run(&d, &["v", "status"]));
    ok(f.run(
        &f.home,
        &["v", "verify", "--repository", f.repo.to_str().unwrap()],
    ));
    let tag = ok(f.run(&d, &["v", "tag", "add", "nine", "tip"]));
    assert!(
        text(&tag).ends_with("User: carol (from local check-out)\n"),
        "{}",
        text(&tag)
    );
}

/// Run the pinned Fossil reference in a folder.
fn fossil(binary: &Path, home: &Path, dir: &Path, args: &[&str]) -> Output {
    Command::new("jlog")
        .arg("run")
        .arg(binary)
        .args(args)
        .current_dir(dir)
        .env("HOME", home)
        .env("FOSSIL_HOME", home)
        .env("USER", "tester")
        .output()
        .unwrap()
}

/// The paths of the lines of `fossil changes`, as printed.
fn fossil_paths(output: &Output) -> Vec<String> {
    text(output)
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1))
        .map(str::to_owned)
        .collect()
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just path-oracle"]
/// From a subfolder, stock Fossil and `gos` take the same files for `add`, `rm`,
/// `revert` and `cat`, refuse the same paths outside the checkout, and `status`
/// prints the same paths in the same order as `fossil changes`.
fn stock_fossil_takes_the_same_paths_from_a_subfolder() {
    let binary = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let f = Fixture::new();
    let stock = f.home.join("stock");
    std::fs::create_dir(&stock).unwrap();
    let stock_repo = f.home.join("stock.fossil");
    ok(fossil(
        &binary,
        &f.home,
        &f.home,
        &["init", stock_repo.to_str().unwrap()],
    ));
    ok(fossil(
        &binary,
        &f.home,
        &stock,
        &["open", stock_repo.to_str().unwrap()],
    ));
    std::fs::create_dir_all(stock.join("d/e")).unwrap();
    std::fs::write(stock.join("top.txt"), "top\n").unwrap();
    std::fs::write(stock.join("d/n.txt"), "n\n").unwrap();
    std::fs::write(stock.join("d/e/m.txt"), "m\n").unwrap();
    let (ours, theirs) = (f.sub(), stock.join("d"));
    let names = ["n.txt", "../top.txt", "e"];
    let mut add = vec!["v", "add"];
    add.extend(names.iter().flat_map(|name| ["--path", *name]));
    ok(f.run(&ours, &add));
    let mut stock_add = vec!["add"];
    stock_add.extend(names);
    ok(fossil(&binary, &f.home, &theirs, &stock_add));
    for dir in ["", "e"] {
        assert_eq!(
            status_paths(&ok(f.run(&ours.join(dir), &["v", "status"]))),
            fossil_paths(&ok(fossil(
                &binary,
                &f.home,
                &theirs.join(dir),
                &["changes"]
            ))),
            "status from d/{dir}"
        );
    }
    ok(f.run(&ours, &["v", "commit", "-m", "one"]));
    ok(fossil(
        &binary,
        &f.home,
        &theirs,
        &["commit", "-m", "one", "--no-warnings"],
    ));
    assert_eq!(
        ok(f.run(&ours.join("e"), &["v", "cat", "--path", "../n.txt"])).stdout,
        ok(fossil(
            &binary,
            &f.home,
            &theirs.join("e"),
            &["cat", "../n.txt"]
        ))
        .stdout
    );
    for path in ["../../x", "/etc/passwd"] {
        let gos = f.run(&ours, &["v", "add", "--path", path]);
        let stock = fossil(&binary, &f.home, &theirs, &["add", path]);
        assert_eq!(gos.status.code(), stock.status.code(), "{path}");
        assert!(String::from_utf8_lossy(&stock.stderr).contains("outside of check-out tree"));
    }
    std::fs::write(ours.join("n.txt"), "edited\n").unwrap();
    std::fs::write(theirs.join("n.txt"), "edited\n").unwrap();
    ok(f.run(&ours.join("e"), &["v", "revert", "--path", "../n.txt"]));
    ok(fossil(
        &binary,
        &f.home,
        &theirs.join("e"),
        &["revert", "../n.txt"],
    ));
    assert_eq!(
        std::fs::read(ours.join("n.txt")).unwrap(),
        std::fs::read(theirs.join("n.txt")).unwrap()
    );
    ok(f.run(&ours, &["v", "rm", "--path", "e/m.txt"]));
    ok(fossil(&binary, &f.home, &theirs, &["rm", "e/m.txt"]));
    for dir in ["", "e"] {
        assert_eq!(
            status_paths(&ok(f.run(&ours.join(dir), &["v", "status"])))
                .into_iter()
                .filter(|path| path.ends_with("m.txt"))
                .collect::<Vec<_>>(),
            fossil_paths(&ok(fossil(
                &binary,
                &f.home,
                &theirs.join(dir),
                &["changes"]
            ))),
            "removal from d/{dir}"
        );
    }
}

/// `compartment new` and `compartment edit` find the checkout from a subfolder, and
/// refuse outside a checkout with status 78 and a message that names `gos v open`.
#[test]
fn compartment_new_and_edit_find_their_checkout() {
    let f = Fixture::new();
    f.first_commit();
    let d = f.sub();
    ok(f.run(&d, &["i", "init"]));
    for args in [
        &["v", "compartment", "new", "notes", "--path", "notes/*"][..],
        &["v", "compartment", "edit", "notes", "--add-path", "more/*"][..],
    ] {
        // The compartment commands give the status of an issue command, 78.
        let out = f.run(&f.home, args);
        assert_eq!(out.status.code(), Some(78), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("no checkout holds"));
        ok(f.run(&d, args));
    }
    let shown = ok(f.run(&d, &["v", "compartment", "show", "notes", "--paths"]));
    assert_eq!(text(&shown), "notes/*\nmore/*\n");
}

/// `capture` finds the checkout from a subfolder, takes a relative `--from` from the
/// current folder, refuses outside a checkout with a message that names `gos v open`, and
/// `cat` reads a captured path from the root in any folder.
#[test]
fn capture_finds_its_checkout() {
    let f = Fixture::new();
    f.first_commit();
    let d = f.sub();
    ok(f.run(&d, &["i", "init"]));
    let src = f.home.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("t.txt"), "t\n").unwrap();
    let from = src.to_str().unwrap();
    refused(
        f.run(&f.home, &["v", "capture", "--from", from, "--as", "s"]),
        &["no checkout holds", "gos v open"],
    );
    ok(f.run(&d, &["v", "capture", "--from", from, "--as", "s"]));
    // A relative --from counts from the current folder.
    std::fs::write(src.join("t.txt"), "t2\n").unwrap();
    ok(f.run(&d, &["v", "capture", "--from", "../../src", "--as", "s"]));
    let cat = ok(f.run(&d, &["v", "cat", "--path", ".gossil/capture/s/t.txt"]));
    assert_eq!(text(&cat), "t2\n");
    // Export and list find the checkout from a subfolder, and a relative --to counts
    // from the current folder.
    let list = ok(f.run(&d, &["v", "capture", "list"]));
    assert!(
        text(&list).starts_with("s in agent: 1 file, at "),
        "{}",
        text(&list)
    );
    ok(f.run(
        &d,
        &["v", "capture", "export", "--as", "s", "--to", "../../out"],
    ));
    assert_eq!(
        std::fs::read_to_string(f.home.join("out/t.txt")).unwrap(),
        "t2\n"
    );
    for args in [
        &["v", "capture", "list"][..],
        &["v", "capture", "export", "--as", "s", "--to", "out2"],
    ] {
        refused(f.run(&f.home, args), &["no checkout holds", "gos v open"]);
    }
    assert!(!f.home.join("out2").exists());
}
