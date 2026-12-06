//! Check `gos v branch`, the names of branches and tags in each command that takes a
//! version, and the `branch` and `tags` fields of the timeline, through fresh processes.
//!
//! The fixture records a private check-in, then a shared check-in, which also writes a
//! private check-in that includes it. So the repository holds `trunk` and the private
//! line. No command of this build writes a tag or another branch, so the tests that need
//! one write the rows of Fossil's `tag` and `tagxref` tables with SQL, as a stock
//! `fossil tag add` would. Those rows are not proven by `verify` until a later slice.
//!
//! The ignored test `stock_fossil_reads_the_same_names` compares the names with the
//! pinned Fossil 2.29. Run it with `just branch-oracle`.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// A fixture home with a repository and a registered checkout at `root`.
struct Checkout {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The fixture home.
    home: PathBuf,
    /// The checkout root.
    root: PathBuf,
    /// The repository file.
    repo: PathBuf,
    /// The executable under test.
    binary: &'static str,
    /// The group name, `vcs` or `v`.
    group: &'static str,
}

impl Checkout {
    /// Make a repository, register the checkout `work`, and record a private check-in
    /// and then a shared one.
    fn new(binary: &'static str, group: &'static str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_owned();
        let root = home.join("root");
        std::fs::create_dir(&root).unwrap();
        let repo = home.join("repo.gossil");
        let c = Self {
            _temp: temp,
            home,
            root,
            repo,
            binary,
            group,
        };
        let repo = c.repo.to_str().unwrap().to_owned();
        ok(c.run(&[
            group,
            "init",
            "--date-override",
            "2026-11-20 00:00:00",
            &repo,
        ]));
        let root = c.root.to_str().unwrap().to_owned();
        ok(c.run(&[
            group,
            "open",
            "--repository",
            &repo,
            "--checkout",
            "work",
            "--root",
            &root,
        ]));
        std::fs::write(c.root.join("a"), b"private one\n").unwrap();
        ok(c.verb("add", &["--path", "a"]));
        ok(c.verb("scope", &["--scope", "private", "--path", "a"]));
        c.commit("private", 1);
        std::fs::write(c.root.join("s"), b"shared one\n").unwrap();
        ok(c.verb("add", &["--path", "s"]));
        ok(c.verb("scope", &["--scope", "shared", "--path", "s"]));
        c.commit("shared", 2);
        c
    }

    /// Run the executable in the checkout root, with a clean environment.
    fn run(&self, args: &[&str]) -> Output {
        let mut command = Command::new(self.binary);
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

    /// Run one verb on the repository and the checkout `work`.
    fn verb(&self, verb: &str, flags: &[&str]) -> Output {
        let mut args = vec![self.group, verb];
        args.extend_from_slice(flags);
        args.extend_from_slice(&[
            "--repository",
            self.repo.to_str().unwrap(),
            "--checkout",
            "work",
        ]);
        self.run(&args)
    }

    /// Run `branch` with a subcommand and its flags.
    fn branch(&self, flags: &[&str]) -> Output {
        self.verb("branch", flags)
    }

    /// Commit every tracked file of one scope, at the second `second`.
    fn commit(&self, scope: &str, second: u32) {
        let date = format!("2026-11-20T00:00:{second:02}.000");
        ok(self.verb(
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
    }

    /// Read one text value of the repository.
    fn value(&self, query: &str) -> String {
        let rows = rows(&self.repo, query);
        let [row] = rows.as_slice() else {
            panic!("one row: {rows:?}")
        };
        row.clone()
    }

    /// The name of the private line.
    fn line(&self) -> String {
        self.value("SELECT 'gossil-private/'||value FROM config WHERE name='server-code'")
    }

    /// The hash of the tip of the shared line.
    fn shared_tip(&self) -> String {
        self.value("SELECT shared_head FROM g_checkout")
    }

    /// The hash of the tip of the private line.
    fn private_tip(&self) -> String {
        self.value("SELECT combined_head FROM g_checkout")
    }

    /// Give a check-in the tag `sym-NAME`, as `fossil tag add NAME` does, with SQL.
    fn tag(&self, name: &str, hash: &str) {
        sql(
            &self.repo,
            &format!(
                "INSERT OR IGNORE INTO tag(tagname) VALUES('sym-{name}');
                 INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid)
                 SELECT (SELECT tagid FROM tag WHERE tagname='sym-{name}'),1,rid,rid,NULL,2461000.0,rid
                 FROM blob WHERE uuid='{hash}';"
            ),
        );
    }
}

/// Run SQL on a repository with the library engine of the test.
fn sql(repo: &Path, statements: &str) {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            connection.execute_batch(statements).await.unwrap();
        });
}

/// Read rows of a repository, each row as its values joined by `|`.
fn rows(repo: &Path, query: &str) -> Vec<String> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection.query(query, ()).await.unwrap();
            let mut values = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                let line: Vec<String> = (0..row.column_count())
                    .map(|index| match row.get_value(index).unwrap() {
                        libsql::Value::Null => "NULL".to_owned(),
                        libsql::Value::Integer(value) => value.to_string(),
                        libsql::Value::Real(value) => value.to_string(),
                        libsql::Value::Text(value) => value,
                        libsql::Value::Blob(value) => String::from_utf8(value).unwrap(),
                    })
                    .collect();
                values.push(line.join("|"));
            }
            values
        })
}

/// Require success and give standard output as text.
fn ok(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Require a refusal with an exit status and no output, and give standard error.
fn refused(output: Output, code: i32) -> String {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    String::from_utf8(output.stderr).unwrap()
}

/// Give the full bytes of the repository file, to show that a read changes nothing.
fn snapshot(c: &Checkout) -> Vec<u8> {
    std::fs::read(&c.repo).unwrap()
}

#[test]
/// `branch list`, `branch current` and `branch info` print the lines of
/// `fossil branch`, through both executables and both group names, and change no byte.
fn branch_commands_print_the_lines_of_fossil() {
    for (binary, group) in [
        (env!("CARGO_BIN_EXE_gos"), "v"),
        (env!("CARGO_BIN_EXE_gossil"), "vcs"),
    ] {
        let c = Checkout::new(binary, group);
        let line = c.line();
        let before = snapshot(&c);
        let list = format!("#  {line}\n * trunk\n");
        for flags in [
            &[][..],
            &["list"],
            &["ls"],
            &["list", "-a"],
            &["ls", "--all"],
        ] {
            assert_eq!(ok(c.branch(flags)), list, "{flags:?}");
        }
        assert_eq!(
            ok(c.branch(&["list", "-r"])),
            format!(" * trunk\n#  {line}\n")
        );
        // Both lines have the same date, so they stay in the order of their names, with
        // or without -r, as in Fossil.
        for flags in [&["list", "-t"][..], &["list", "-t", "-r"]] {
            assert_eq!(ok(c.branch(flags)), list, "{flags:?}");
        }
        assert_eq!(ok(c.branch(&["list", "-p"])), format!("   {line}\n"));
        assert_eq!(ok(c.branch(&["list", "-c"])), "");
        assert_eq!(ok(c.branch(&["list", "--closed"])), "");
        assert_eq!(ok(c.branch(&["list", "gossil-*"])), format!("#  {line}\n"));
        assert_eq!(ok(c.branch(&["list", "Trunk"])), "");
        assert_eq!(ok(c.branch(&["current"])), "trunk\n");
        let shared = c.shared_tip();
        let private = c.private_tip();
        let info = ok(c.branch(&[
            "info",
            "trunk",
            "shared:trunk",
            "private:trunk",
            "nope",
            &line,
            &format!("private:{line}"),
        ]));
        assert_eq!(
            info,
            format!(
                "trunk: open as of 2026-11-20 00:00:02 on {}\n\
                 shared:trunk: open as of 2026-11-20 00:00:02 on {}\n\
                 private:trunk: not an open branch\n\
                 nope: not an open branch\n\
                 {line}: open as of 2026-11-20 00:00:02 on {}\n\
                 private:{line}: open as of 2026-11-20 00:00:02 on {}\n",
                &shared[..16],
                &shared[..16],
                &private[..16],
                &private[..16]
            )
        );
        assert_eq!(ok(c.branch(&["info"])), "");
        assert_eq!(snapshot(&c), before);
        // Help needs no repository.
        let help = ok(c.run(&[group, "branch", "--help"]));
        assert!(
            help.starts_with("Usage: gossil vcs branch list|ls"),
            "{help}"
        );
        assert_eq!(ok(c.run(&[group, "branch", "-h"])), help);
        assert_eq!(ok(c.run(&[group, "help", "branch"])), help);
    }
}

#[test]
/// The branch of the checkout follows an update.
///
/// It is `trunk` at a shared check-in, and the shared branch of the included check-in
/// at a check-in of the private line.
fn the_current_branch_follows_the_checkout() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let line = c.line();
    ok(c.verb("update", &["trunk"]));
    assert_eq!(ok(c.branch(&["current"])), "trunk\n");
    assert_eq!(ok(c.branch(&[])), format!("#  {line}\n * trunk\n"));
    ok(c.verb("update", &[&line]));
    assert_eq!(ok(c.branch(&["current"])), "trunk\n");
}

#[test]
/// Each command that takes a version reads branch and tag names, with the prefixes
/// `private:`, `shared:` and `tag:`, and a tag that stock Fossil would write.
fn names_select_versions_in_every_command() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let line = c.line();
    let shared = c.shared_tip();
    let private = c.private_tip();
    // cat reads each name.
    for name in ["trunk", "tag:trunk", "shared:trunk"] {
        assert_eq!(
            ok(c.verb("cat", &["--path", "s", "-r", name])),
            "shared one\n"
        );
        let error = refused(c.verb("cat", &["--path", "a", "-r", name]), 1);
        assert_eq!(error, format!("file a does not exist in check-in {name}\n"));
    }
    for name in [
        line.clone(),
        format!("private:{line}"),
        format!("tag:{line}"),
    ] {
        assert_eq!(
            ok(c.verb("cat", &["--path", "a", "-r", &name])),
            "private one\n"
        );
    }
    // A tag of stock Fossil, on each line.
    c.tag("v1", &shared);
    c.tag("wip", &private);
    assert_eq!(
        ok(c.verb("cat", &["--path", "s", "-r", "v1"])),
        "shared one\n"
    );
    assert_eq!(
        ok(c.verb("cat", &["--path", "a", "-r", "wip"])),
        "private one\n"
    );
    // The timeline gives the branch and the tags of each check-in.
    let timeline = ok(c.verb("timeline", &[]));
    let entries: Vec<serde_json::Value> = timeline
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(entries.len(), 4, "{timeline}");
    assert_eq!(entries[0]["branch"], line.as_str());
    let mut tags = vec![line.clone(), "wip".into()];
    tags.sort();
    assert_eq!(entries[0]["tags"], serde_json::json!(tags));
    assert_eq!(entries[1]["hash"], shared.as_str());
    assert_eq!(entries[1]["branch"], "trunk");
    assert_eq!(entries[1]["tags"], serde_json::json!(["trunk", "v1"]));
    // update, checkout, diff and revert read the same names.
    ok(c.verb("update", &["v1"]));
    assert!(!c.root.join("a").exists());
    assert_eq!(ok(c.branch(&["current"])), "trunk\n");
    ok(c.verb("checkout", &["wip"]));
    assert_eq!(std::fs::read(c.root.join("a")).unwrap(), b"private one\n");
    ok(c.verb("update", &[&format!("shared:{}", "trunk")]));
    ok(c.verb("update", &[&format!("private:{line}")]));
    std::fs::write(c.root.join("s"), b"edited\n").unwrap();
    let diff = ok(c.verb("diff", &["--from", "v1", "--brief"]));
    assert_eq!(diff, "ADDED    a\nCHANGED  s\n");
    ok(c.verb("revert", &["--path", "s", "-r", "shared:v1"]));
    assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"shared one\n");
    // A hexadecimal name that is the prefix of no version is a tag name, as in Fossil.
    c.tag("beef0123", &private);
    if !shared.starts_with("beef0123") {
        assert_eq!(
            ok(c.verb("cat", &["--path", "a", "-r", "beef0123"])),
            "private one\n"
        );
    }
    // A hash prefix wins over a name of the same spelling, which tag: then reads.
    c.tag(&shared[..8], &private);
    assert_eq!(
        ok(c.verb("cat", &["--path", "s", "-r", &shared[..8]])),
        "shared one\n"
    );
    assert_eq!(
        ok(c.verb(
            "cat",
            &["--path", "a", "-r", &format!("tag:{}", &shared[..8])]
        )),
        "private one\n"
    );
}

#[test]
/// A name that both scopes hold is refused without a prefix, and each prefix selects
/// its scope. `branch info` refuses a plain name of an open branch of both scopes.
fn a_name_of_both_scopes_needs_a_prefix() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let shared = c.shared_tip();
    let private = c.private_tip();
    c.tag("dup", &shared);
    c.tag("dup", &private);
    let error = refused(c.verb("cat", &["--path", "s", "-r", "dup"]), 1);
    assert!(
        error.contains(
            "the name \"dup\" is a private name and a shared name; give private:dup or shared:dup"
        ),
        "{error}"
    );
    let error = refused(c.verb("update", &["tag:dup"]), 1);
    assert!(error.contains("give private:dup or shared:dup"), "{error}");
    assert_eq!(
        ok(c.verb("cat", &["--path", "a", "-r", "private:dup"])),
        "private one\n"
    );
    let error = refused(c.verb("cat", &["--path", "a", "-r", "shared:dup"]), 1);
    assert_eq!(error, "file a does not exist in check-in shared:dup\n");
    // The private tip on the branch trunk makes trunk an open branch of both scopes.
    sql(
        &c.repo,
        &format!(
            "UPDATE tagxref SET value='trunk' WHERE rid=(SELECT rid FROM blob WHERE uuid='{private}') AND tagid=(SELECT tagid FROM tag WHERE tagname='branch')"
        ),
    );
    let error = refused(c.branch(&["info", "trunk"]), 1);
    assert!(
        error.contains(
            "the branch \"trunk\" is open in both scopes; give private:trunk or shared:trunk"
        ),
        "{error}"
    );
    // A private check-in on a branch other than the private line names the branch of
    // the checkout.
    assert_eq!(ok(c.branch(&["current"])), "trunk\n");
    // The list marks the private scope of trunk as the branch of the checkout.
    let line = c.line();
    assert_eq!(
        ok(c.branch(&["list"])),
        format!("#  {line}\n   trunk\n#* trunk\n")
    );
    let info = ok(c.branch(&["info", "private:trunk", "shared:trunk"]));
    assert!(info.starts_with("private:trunk: open as of"), "{info}");
    assert_eq!(info.lines().count(), 2);
}

#[test]
/// Each refusal of a name exits with its status and changes nothing.
///
/// The status is 69 for a date and a prefix that this build lacks, and 1 for an empty,
/// a long or an unknown name.
fn name_refusals_name_the_cause() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let before = snapshot(&c);
    let long = "n".repeat(256);
    let tag_long = format!("tag:{long}");
    for (name, code, words) in [
        ("2026-11-20", 69, "a version named by a date"),
        ("date:2026-11-20", 69, "the prefix date: is not supported"),
        ("root:trunk", 69, "the prefix root: is not supported"),
        ("start:trunk", 69, "the prefix start: is not supported"),
        (
            "merge-in:trunk",
            69,
            "the prefix merge-in: is not supported",
        ),
        ("trunk:2026-11-20", 69, "a branch and a date"),
        (
            "teammate2:fix",
            69,
            "takes the prefix private:, shared: or tag:",
        ),
        ("tag:", 1, "1 to 255 bytes, and this one is empty"),
        ("private:", 1, "1 to 255 bytes, and this one is empty"),
        (long.as_str(), 1, "1 to 255 bytes, and this one has 256"),
        (tag_long.as_str(), 1, "1 to 255 bytes, and this one has 256"),
        ("nope", 1, "no check-in has the branch or tag name \"nope\""),
        (
            "private:trunk",
            1,
            "no private check-in has the branch or tag name \"trunk\"",
        ),
        (
            "shared:nope",
            1,
            "no shared check-in has the branch or tag name \"nope\"",
        ),
    ] {
        for (verb, flags) in [
            ("cat", vec!["--path", "s", "-r", name]),
            ("diff", vec!["-r", name]),
            ("update", vec![name]),
            ("checkout", vec![name]),
            ("revert", vec!["-r", name]),
        ] {
            let error = refused(c.verb(verb, &flags), code);
            assert!(error.contains(words), "{verb} {name}: {error}");
        }
        assert_eq!(snapshot(&c), before, "{name}");
    }
    // The branch commands take only the two scope prefixes.
    for (flags, code, words) in [
        (
            &["info", "tag:trunk"][..],
            69,
            "the prefix tag: is not supported",
        ),
        (
            &["info", "teammate2:x"][..],
            69,
            "takes the prefix private: or shared:",
        ),
        (&["info", "private:"][..], 1, "this one is empty"),
        (&["new", "x"][..], 69, "branch new is not supported"),
        (&["close", "x"][..], 69, "branch close is not supported"),
        (&["reopen", "x"][..], 69, "branch reopen is not supported"),
        (&["hide", "x"][..], 69, "branch hide is not supported"),
        (&["unhide", "x"][..], 69, "branch unhide is not supported"),
        (&["lsh"][..], 69, "branch lsh is not supported"),
        (&["list", "--merged"][..], 69, "does not support --merged"),
        (&["list", "-M"][..], 69, "does not support -M"),
        (&["list", "--self"][..], 69, "does not support --self"),
        (
            &["list", "--username", "u"][..],
            69,
            "does not support --username",
        ),
        (
            &["list", "--users", "2"][..],
            69,
            "does not support --users",
        ),
        (&["frob"][..], 1, "branch subcommand should be one of"),
        (&["list", "a", "b"][..], 1, "at most one GLOB"),
        (&["current", "x"][..], 1, "takes no name"),
    ] {
        let error = refused(c.branch(flags), code);
        assert!(error.contains(words), "{flags:?}: {error}");
    }
    let error = refused(c.run(&["v", "branch", "list"]), 1);
    assert!(
        error.contains("branch requires --repository REPO"),
        "{error}"
    );
    assert_eq!(snapshot(&c), before);
}

#[test]
/// A leaf on a branch other than `trunk` and the private line, which stock Fossil can
/// write, is refused by name until a later slice, and so is a leaf with no branch.
fn a_leaf_of_another_branch_is_refused() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let shared = c.shared_tip();
    sql(
        &c.repo,
        &format!(
            "UPDATE tagxref SET value='feature' WHERE rid=(SELECT rid FROM blob WHERE uuid='{shared}') AND tagid=(SELECT tagid FROM tag WHERE tagname='branch')"
        ),
    );
    let error = refused(c.verb("timeline", &[]), 1);
    assert!(
        error.contains(&format!(
            "the shared check-in {shared} is a leaf of the branch \"feature\"; this build reads only trunk and the private line"
        )),
        "{error}"
    );
    sql(
        &c.repo,
        &format!(
            "DELETE FROM tagxref WHERE rid=(SELECT rid FROM blob WHERE uuid='{shared}') AND tagid=(SELECT tagid FROM tag WHERE tagname='branch')"
        ),
    );
    let error = refused(c.verb("timeline", &[]), 1);
    assert!(
        error.contains("recording shared line has a leaf with no branch"),
        "{error}"
    );
    let error = refused(c.branch(&["current"]), 1);
    assert_eq!(
        error,
        format!("the checkout version {shared} has no branch\n")
    );
}

#[test]
/// A check-in with no branch tag has the branch null in the timeline.
fn a_check_in_with_no_branch_has_a_null_branch() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    sql(
        &c.repo,
        "DELETE FROM tagxref WHERE rid=(SELECT min(objid) FROM event WHERE type='ci') AND tagid=(SELECT tagid FROM tag WHERE tagname='branch')",
    );
    let timeline = ok(c.verb("timeline", &[]));
    let root = timeline.lines().last().unwrap();
    assert!(
        root.ends_with("\"private\":false,\"branch\":null,\"tags\":[\"trunk\"]}"),
        "{root}"
    );
}

#[test]
/// The table `g_checkin_scope` of catalog 7 stays empty in this build.
///
/// `verify` and a commit each refuse a row in it.
fn a_row_of_the_checkin_scope_table_is_refused() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let shared = c.shared_tip();
    sql(
        &c.repo,
        &format!("INSERT INTO g_checkin_scope VALUES('{shared}','s','shared')"),
    );
    let message = "unsupported nonempty catalog7 table: g_checkin_scope";
    let verify = c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]);
    assert!(refused(verify, 74).contains(message));
    std::fs::write(c.root.join("a"), b"edit\n").unwrap();
    let error = refused(
        c.verb(
            "commit",
            &[
                "--all-tracked",
                "--user",
                "tester",
                "--comment",
                "x",
                "--date-override",
                "2026-11-20T00:00:09.000",
            ],
        ),
        1,
    );
    assert!(error.contains(message), "{error}");
}

/// Run the pinned Fossil reference through jlog in a folder.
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

/// Give the 40 digits of the hash that `fossil info NAME` prints, or `None` when
/// Fossil cannot resolve the name.
fn fossil_hash(binary: &Path, c: &Checkout, name: &str) -> Option<String> {
    let repo = c.repo.to_str().unwrap();
    let out = fossil(binary, &c.home, &c.home, &["info", name, "-R", repo]);
    let text = String::from_utf8(out.stdout).unwrap();
    let line = text.lines().next()?;
    let rest = line.strip_prefix("hash:")?.trim_start();
    Some(rest[..40].to_owned())
}

/// Give the 40 digits of the hash that `gos v update -n NAME` would move to, from the
/// shared root, or the exit status and the refusal.
fn gos_hash(c: &Checkout, name: &str) -> Result<String, (Option<i32>, String)> {
    let out = c.verb("update", &["-n", name]);
    if !out.status.success() {
        return Err((out.status.code(), String::from_utf8(out.stderr).unwrap()));
    }
    let text = String::from_utf8(out.stdout).unwrap();
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("updated-to:"))
        .unwrap_or_else(|| panic!("{name}: {text}"));
    Ok(line.trim_start()[..40].to_owned())
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just branch-oracle"]
/// Stock Fossil writes tags into a Gossil repository, and reads the same names, branches
/// and tags as Gossil.
///
/// The test compares `fossil info NAME` with `gos v update -n NAME`, `fossil branch`
/// with `gos v branch`, and `fossil timeline -F '%H %b %t'` with the timeline.
///
/// Each deviation that the branch and tag amendment chooses is a mapped case. The cases
/// are a name of both scopes, a name with a colon, the prefixes `private:` and `shared:`,
/// and the branch of a checkout at a check-in of the private line.
fn stock_fossil_reads_the_same_names() {
    let binary = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let repo = c.repo.to_str().unwrap().to_owned();
    let line = c.line();
    let shared = c.shared_tip();
    let private = c.private_tip();
    let root =
        c.value("SELECT uuid FROM blob WHERE rid=(SELECT min(objid) FROM event WHERE type='ci')");
    // Stock Fossil tags each line, with a name of both scopes, a name with a colon and a
    // hexadecimal name.
    for (name, hash) in [
        ("v1", &shared),
        ("wip", &private),
        ("a:b", &shared),
        ("cafe0123", &shared),
        ("dup", &shared),
        ("dup", &private),
    ] {
        let out = fossil(
            &binary,
            &c.home,
            &c.home,
            &["tag", "add", name, hash, "-R", &repo],
        );
        assert!(out.status.success(), "{name}: {out:?}");
    }
    ok(c.verb("update", &[&root]));
    // The names that both read alike.
    let mut compared = 0;
    for name in [
        "v1",
        "tag:v1",
        "wip",
        "tag:wip",
        "trunk",
        "tag:trunk",
        line.as_str(),
        &format!("tag:{line}"),
        "tag:a:b",
        "tag:cafe0123",
        &shared[..12],
        &private[..12],
        &shared,
    ] {
        let theirs = fossil_hash(&binary, &c, name).unwrap_or_else(|| panic!("fossil {name}"));
        assert_eq!(gos_hash(&c, name).unwrap(), theirs, "{name}");
        compared += 1;
    }
    assert_eq!(compared, 13);
    if !shared.starts_with("cafe0123") && !private.starts_with("cafe0123") {
        assert_eq!(
            gos_hash(&c, "cafe0123").unwrap(),
            fossil_hash(&binary, &c, "cafe0123").unwrap()
        );
    }
    // Mapped: Fossil gives the newest check-in of a name of both scopes, and Gossil asks
    // for a prefix, which selects the check-in of each scope.
    let newest = fossil_hash(&binary, &c, "dup").unwrap();
    assert!([&shared[..40], &private[..40]].contains(&newest.as_str()));
    let (code, error) = gos_hash(&c, "dup").unwrap_err();
    assert_eq!(code, Some(1));
    assert!(error.contains("give private:dup or shared:dup"), "{error}");
    assert_eq!(gos_hash(&c, "private:dup").unwrap(), private[..40]);
    assert_eq!(gos_hash(&c, "shared:dup").unwrap(), shared[..40]);
    assert_eq!(fossil_hash(&binary, &c, "private:dup"), None);
    // Mapped: Fossil reads a:b as a tag name, and Gossil refuses the prefix a: with 69.
    assert_eq!(fossil_hash(&binary, &c, "a:b").unwrap(), shared[..40]);
    assert_eq!(gos_hash(&c, "a:b").unwrap_err().0, Some(69));
    assert_eq!(gos_hash(&c, "shared:a:b").unwrap(), shared[..40]);
    // The timeline gives the branch and the tags of each check-in, as Fossil does.
    let theirs = fossil(
        &binary,
        &c.home,
        &c.home,
        &[
            "timeline", "-R", &repo, "-F", "%H|%b|%t", "-n", "0", "-t", "ci",
        ],
    );
    let theirs: Vec<String> = String::from_utf8(theirs.stdout)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("+++"))
        .map(|line| {
            let mut parts = line.splitn(3, '|');
            let (hash, branch, tags) = (
                parts.next().unwrap(),
                parts.next().unwrap(),
                parts.next().unwrap(),
            );
            let mut tags: Vec<&str> = tags.split(", ").collect();
            tags.sort_unstable();
            format!("{hash}|{branch}|{}", tags.join(","))
        })
        .collect();
    let ours: Vec<String> = ok(c.verb("timeline", &["-n", "0"]))
        .lines()
        .map(|line| {
            let value: serde_json::Value = serde_json::from_str(line).unwrap();
            let mut tags: Vec<&str> = value["tags"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tag| tag.as_str().unwrap())
                .collect();
            tags.sort_unstable();
            format!(
                "{}|{}|{}",
                value["hash"].as_str().unwrap(),
                value["branch"].as_str().unwrap(),
                tags.join(",")
            )
        })
        .collect();
    assert_eq!(ours, theirs);
    // fossil branch without a checkout marks no branch; with a Fossil checkout of a copy
    // at the shared tip it marks trunk, as Gossil does there.
    let unmarked = |text: String| text.replace(" * ", "   ");
    for flags in [
        &["list"][..],
        &["list", "-a"],
        &["list", "-r"],
        &["list", "-t"],
        &["list", "-t", "-r"],
        &["list", "-p"],
        &["list", "-c"],
        &["list", "gossil-*"],
    ] {
        let mut args = vec!["branch"];
        args.extend_from_slice(flags);
        args.extend_from_slice(&["-R", &repo]);
        let theirs = fossil(&binary, &c.home, &c.home, &args);
        assert!(theirs.status.success(), "{flags:?}: {theirs:?}");
        let theirs = String::from_utf8(theirs.stdout).unwrap();
        assert_eq!(unmarked(ok(c.branch(flags))), theirs, "{flags:?}");
    }
    let names = ["trunk", line.as_str(), "nope", "v1"];
    let mut args = vec!["branch", "info"];
    args.extend_from_slice(&names);
    args.extend_from_slice(&["-R", &repo]);
    let theirs = fossil(&binary, &c.home, &c.home, &args);
    let mut info = vec!["info"];
    info.extend_from_slice(&names);
    assert_eq!(
        ok(c.branch(&info)),
        String::from_utf8(theirs.stdout).unwrap()
    );
    let copy = c.home.join("copy.fossil");
    std::fs::copy(&c.repo, &copy).unwrap();
    let work = c.home.join("fossil-work");
    std::fs::create_dir(&work).unwrap();
    let opened = fossil(
        &binary,
        &c.home,
        &work,
        &["open", copy.to_str().unwrap(), &shared, "--force"],
    );
    assert!(opened.status.success(), "{opened:?}");
    ok(c.verb("update", &["trunk"]));
    for flags in [&["list"][..], &["current"]] {
        let mut args = vec!["branch"];
        args.extend_from_slice(flags);
        let theirs = fossil(&binary, &c.home, &work, &args);
        assert_eq!(
            ok(c.branch(flags)),
            String::from_utf8(theirs.stdout).unwrap(),
            "{flags:?}"
        );
    }
    // Mapped: at a check-in of the private line, Fossil names the private line, and
    // Gossil names the shared branch that the check-in includes.
    let moved = fossil(&binary, &c.home, &work, &["checkout", &private, "--force"]);
    assert!(moved.status.success(), "{moved:?}");
    ok(c.verb("update", &[&line]));
    let theirs = fossil(&binary, &c.home, &work, &["branch", "current"]);
    assert_eq!(
        String::from_utf8(theirs.stdout).unwrap(),
        format!("{line}\n")
    );
    assert_eq!(ok(c.branch(&["current"])), "trunk\n");
}

#[test]
/// A branch whose newest check-in has the tag `closed` is left out of the plain list,
/// listed by `-a` and `-c`, and is not an open branch for `branch info`, as in Fossil.
fn a_closed_branch_follows_the_flags_of_fossil() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let line = c.line();
    let private = c.private_tip();
    sql(
        &c.repo,
        &format!(
            "INSERT OR IGNORE INTO tag(tagname) VALUES('closed');
             INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid)
             SELECT (SELECT tagid FROM tag WHERE tagname='closed'),1,rid,rid,NULL,2461000.0,rid
             FROM blob WHERE uuid='{private}';"
        ),
    );
    assert_eq!(ok(c.branch(&["list"])), " * trunk\n");
    assert_eq!(
        ok(c.branch(&["list", "-a"])),
        format!("#  {line}\n * trunk\n")
    );
    assert_eq!(ok(c.branch(&["list", "-c"])), format!("#  {line}\n"));
    assert_eq!(ok(c.branch(&["list", "-c", "-a"])), format!("#  {line}\n"));
    assert_eq!(
        ok(c.branch(&["info", &line])),
        format!("{line}: not an open branch\n")
    );
}

#[test]
/// `-t` lists the most recently changed branch first, and `-t -r` the oldest first.
fn the_newest_branch_comes_first_with_t() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let line = c.line();
    let shared = c.shared_tip();
    // The shared tip becomes the newest check-in of all.
    sql(
        &c.repo,
        &format!(
            "UPDATE event SET mtime=mtime+1 WHERE objid=(SELECT rid FROM blob WHERE uuid='{shared}')"
        ),
    );
    assert_eq!(
        ok(c.branch(&["list", "-t"])),
        format!(" * trunk\n#  {line}\n")
    );
    assert_eq!(
        ok(c.branch(&["list", "-t", "-r"])),
        format!("#  {line}\n * trunk\n")
    );
    // The order by name does not change.
    assert_eq!(ok(c.branch(&["list"])), format!("#  {line}\n * trunk\n"));
}

#[test]
/// Fossil copies each propagating tag of the primary parent to a new check-in. This
/// build cannot, so a commit on a parent with a propagating tag that stock Fossil added
/// exits 69 and changes nothing. A commit whose parent lacks it goes on.
fn a_commit_refuses_a_parent_with_a_propagating_tag() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let shared = c.shared_tip();
    let private = c.private_tip();
    let propagate = |name: &str, hash: &str| {
        sql(
            &c.repo,
            &format!(
                "INSERT OR IGNORE INTO tag(tagname) VALUES('{name}');
                 INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid)
                 SELECT (SELECT tagid FROM tag WHERE tagname='{name}'),2,rid,rid,NULL,2461000.0,rid
                 FROM blob WHERE uuid='{hash}';"
            ),
        );
    };
    propagate("sym-pp", &shared);
    let commit = |scope: &str, second: u32| {
        c.verb(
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
                &format!("2026-11-20T00:00:{second:02}.000"),
            ],
        )
    };
    std::fs::write(c.root.join("s"), b"shared two\n").unwrap();
    let before = snapshot(&c);
    let error = refused(commit("shared", 3), 69);
    assert_eq!(
        error,
        format!(
            "gossil: the parent check-in {shared} carries the propagating tag \"sym-pp\", which this build cannot carry to a new check-in\n"
        )
    );
    assert_eq!(snapshot(&c), before);
    // The private line follows the private tip, which lacks the tag.
    std::fs::write(c.root.join("a"), b"private two\n").unwrap();
    ok(commit("private", 3));
    propagate("bgcolor", &c.private_tip());
    std::fs::write(c.root.join("a"), b"private three\n").unwrap();
    let error = refused(commit("private", 4), 69);
    assert!(error.contains("\"bgcolor\""), "{error}");
    assert_ne!(c.private_tip(), private);
}
