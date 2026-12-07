//! Check `gos v branch`, the names of branches and tags in each command that takes a
//! version, and the `branch` and `tags` fields of the timeline, through fresh processes.
//!
//! The fixture records a private check-in, then a shared check-in, which also writes a
//! private check-in that includes it. So the repository holds `trunk` and the private
//! line. The tests of private branches then write them with `commit --branch`, `branch
//! new`, `branch close` and `branch reopen`. No command of this build writes a tag, so
//! the tests that need one write the rows of Fossil's `tag` and `tagxref` tables with
//! SQL, as a stock `fossil tag add` would. `verify` refuses those rows.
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
        let c = Self::bare(binary, group);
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

    /// Make a repository and register the checkout `work`, with no check-in.
    fn bare(binary: &'static str, group: &'static str) -> Self {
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
    // An update to an S keeps the private files.
    ok(c.verb("update", &["v1"]));
    assert_eq!(std::fs::read(c.root.join("a")).unwrap(), b"private one\n");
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
        (
            &["new", "x", "trunk"][..],
            1,
            "branch new requires --user USER --date-override DATE",
        ),
        (
            &["close", "x"][..],
            1,
            "branch close requires --user USER --date-override DATE",
        ),
        (
            &["reopen", "x"][..],
            1,
            "branch reopen requires --user USER --date-override DATE",
        ),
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
        (
            &["new", "x", "trunk", "--user", "", "--date-override", "d"][..],
            1,
            "branch user limit",
        ),
        (
            &["new", "x", "trunk", "--user", "u", "--date-override", ""][..],
            1,
            "branch date limit",
        ),
        (
            &[
                "new",
                "x",
                "trunk",
                "--user",
                "u",
                "--date-override",
                "d",
                "--scope",
                "both",
            ][..],
            1,
            "--scope requires private or shared",
        ),
        (
            &["new", "x", "--user", "u", "--date-override", "d"][..],
            1,
            "branch new takes NAME BASIS",
        ),
        (
            &["close", "--user", "u", "--date-override", "d"][..],
            1,
            "branch close takes at least one NAME",
        ),
        (
            &[
                "new",
                "x",
                "trunk",
                "--user",
                "u",
                "--date-override",
                "d",
                "--nosync",
                "--nosync",
            ][..],
            1,
            "--nosync",
        ),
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
/// A shared leaf whose branch is the name of the private line is refused by name. A
/// shared leaf of another name is the tip of a shared branch, so when a changed row
/// renames the tip of trunk, the walk finds fewer check-ins than the checkout counts.
fn a_leaf_of_another_branch_is_refused() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let shared = c.shared_tip();
    let line = c.line();
    sql(
        &c.repo,
        &format!(
            "UPDATE tagxref SET value='{line}' WHERE rid=(SELECT rid FROM blob WHERE uuid='{shared}') AND tagid=(SELECT tagid FROM tag WHERE tagname='branch')"
        ),
    );
    let error = refused(c.verb("timeline", &[]), 1);
    assert!(
        error.contains(&format!(
            "the shared check-in {shared} is a leaf of the branch \"{line}\", which no shared check-in may have"
        )),
        "{error}"
    );
    sql(
        &c.repo,
        &format!(
            "UPDATE tagxref SET value='feature' WHERE rid=(SELECT rid FROM blob WHERE uuid='{shared}') AND tagid=(SELECT tagid FROM tag WHERE tagname='branch')"
        ),
    );
    let error = refused(c.verb("timeline", &[]), 1);
    assert!(
        error.contains("recording generation/history mismatch"),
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
/// A row of `g_checkin_scope` that names no check-in of a private branch is refused by
/// `verify` and by every command that writes, and a read command does not read the
/// table.
fn a_row_of_the_checkin_scope_table_is_refused() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let shared = c.shared_tip();
    sql(
        &c.repo,
        &format!("INSERT INTO g_checkin_scope VALUES('{shared}','s','private')"),
    );
    let verify = c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]);
    let error = refused(verify, 74);
    assert!(
        error.contains("a row of g_checkin_scope names no check-in of a private branch"),
        "{error}"
    );
    let message = "a row of g_checkin_scope names no check-in of a private branch";
    std::fs::write(c.root.join("a"), b"edit\n").unwrap();
    std::fs::write(c.root.join("n"), b"new\n").unwrap();
    let writes: [(&str, Vec<&str>); 11] = [
        ("commit", commit_flags(9)),
        ("update", vec!["trunk"]),
        ("checkout", vec!["trunk"]),
        ("revert", vec!["--path", "a"]),
        ("add", vec!["--path", "n"]),
        ("rm", vec!["--path", "a"]),
        ("scope", vec!["--scope", "shared", "--path", "a"]),
        (
            "branch",
            vec![
                "new",
                "x",
                "trunk",
                "--user",
                "tester",
                "--date-override",
                "2026-11-20T00:00:09",
            ],
        ),
        (
            "branch",
            vec![
                "close",
                "x",
                "--user",
                "tester",
                "--date-override",
                "2026-11-20T00:00:09",
            ],
        ),
        (
            "commit",
            vec!["--branch", "x"]
                .into_iter()
                .chain(commit_flags(9))
                .collect(),
        ),
        (
            "commit",
            vec!["-n"].into_iter().chain(commit_flags(9)).collect(),
        ),
    ];
    for (verb, flags) in writes {
        let before = snapshot(&c);
        let output = c.verb(verb, &flags);
        assert!(!output.status.success(), "{verb} {flags:?}");
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains(message), "{verb} {flags:?}: {error}");
        assert_eq!(snapshot(&c), before, "{verb} {flags:?}");
    }
    // The issue commands that write refuse it too.
    let error = refused(c.run(&["i", "init"]), 74);
    assert!(error.contains(message), "{error}");
    // A read command reads no row of the table.
    for (verb, flags) in [
        ("status", vec![]),
        ("timeline", vec![]),
        ("info", vec![]),
        ("branch", vec!["list"]),
    ] {
        ok(c.verb(verb, &flags));
    }
}

/// The flags of a private commit at the second `second`.
fn commit_flags(second: u32) -> Vec<&'static str> {
    let date: &'static str =
        Box::leak(format!("2026-11-20T00:00:{second:02}.000").into_boxed_str());
    vec![
        "--all-tracked",
        "--user",
        "tester",
        "--comment",
        "change",
        "--date-override",
        date,
    ]
}

/// Give the bytes of a stored artifact, through its delta chain, with no adapter of
/// Gossil but the delta decoder.
fn artifact(c: &Checkout, hash: &str) -> String {
    use std::io::Read;
    let mut links = Vec::new();
    let mut rid = c.value(&format!("SELECT rid FROM blob WHERE uuid='{hash}'"));
    loop {
        let packed = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                let database = libsql::Builder::new_local(&c.repo).build().await.unwrap();
                let connection = database.connect().unwrap();
                let mut rows = connection
                    .query(&format!("SELECT content FROM blob WHERE rid={rid}"), ())
                    .await
                    .unwrap();
                let row = rows.next().await.unwrap().unwrap();
                row.get::<Vec<u8>>(0).unwrap()
            });
        let mut unpacked = Vec::new();
        flate2::read::ZlibDecoder::new(&packed[4..])
            .read_to_end(&mut unpacked)
            .unwrap();
        links.push(unpacked);
        let source = rows(&c.repo, &format!("SELECT srcid FROM delta WHERE rid={rid}"));
        match source.as_slice() {
            [source] => rid = source.clone(),
            _ => break,
        }
    }
    let mut bytes = links.pop().unwrap();
    while let Some(delta) = links.pop() {
        bytes = gossil::delta::apply(&bytes, &delta, gossil::delta::Limits::default()).unwrap();
    }
    String::from_utf8(bytes).unwrap()
}

/// Give the cards of an artifact that start with a letter, without the letter.
fn cards(text: &str, letter: char) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.strip_prefix(&format!("{letter} ")))
        .map(str::to_owned)
        .collect()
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

/// Give the 40 digits of the hash that `gos v update -n NAME` would move to, or the
/// exit status and the refusal.
///
/// An update to an S keeps the private files of the checkout, so when the S is the S of
/// the private check-in of the checkout, the summary names that private check-in.
/// [`reaches`] maps that case.
fn gos_hash(c: &Checkout, name: &str) -> Result<String, (Option<i32>, String)> {
    let out = c.verb("update", &["-n", name]);
    if !out.status.success() {
        return Err((out.status.code(), String::from_utf8(out.stderr).unwrap()));
    }
    let text = String::from_utf8(out.stdout).unwrap();
    let line = text
        .lines()
        .find_map(|line| {
            line.strip_prefix("updated-to:")
                .or_else(|| line.strip_prefix("checkout:"))
        })
        .unwrap_or_else(|| panic!("{name}: {text}"));
    Ok(line.trim_start()[..40].to_owned())
}

/// Say whether `gos v update` to a name reached the check-in that Fossil names: the
/// same check-in, or a private check-in whose S it is, which keeps the private files.
fn reaches(c: &Checkout, ours: &str, theirs: &str) -> bool {
    ours == theirs
        || c.value(&format!(
            "SELECT count(*) FROM plink p JOIN blob k ON k.rid=p.cid JOIN blob s ON s.rid=p.pid WHERE k.uuid LIKE '{ours}%' AND s.uuid LIKE '{theirs}%' AND (p.isprim=0 OR NOT EXISTS(SELECT 1 FROM plink q WHERE q.cid=p.cid AND q.isprim=0)) AND k.rid IN (SELECT rid FROM private)"
        )) == "1"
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
/// the branch of a checkout at a check-in of the private line, and an update to an S
/// that keeps the private files.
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
        ("2026-12-01-rc", &private),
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
    // verify names the tag of a control artifact that stock Fossil wrote.
    let verify = c.run(&["v", "verify", "--repository", &repo]);
    let error = refused(verify, 74);
    assert!(
        error.contains("sets the tag \"v1\", which this build does not read"),
        "{error}"
    );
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
        "2026-12-01-rc",
        &shared[..12],
        &private[..12],
        &shared,
    ] {
        let theirs = fossil_hash(&binary, &c, name).unwrap_or_else(|| panic!("fossil {name}"));
        let ours = gos_hash(&c, name).unwrap();
        assert!(reaches(&c, &ours, &theirs), "{name}: {ours} {theirs}");
        compared += 1;
    }
    assert_eq!(compared, 14);
    if !shared.starts_with("cafe0123") && !private.starts_with("cafe0123") {
        assert!(reaches(
            &c,
            &gos_hash(&c, "cafe0123").unwrap(),
            &fossil_hash(&binary, &c, "cafe0123").unwrap()
        ));
    }
    // Mapped: Fossil gives the newest check-in of a name of both scopes, and Gossil asks
    // for a prefix, which selects the check-in of each scope.
    let newest = fossil_hash(&binary, &c, "dup").unwrap();
    assert!([&shared[..40], &private[..40]].contains(&newest.as_str()));
    let (code, error) = gos_hash(&c, "dup").unwrap_err();
    assert_eq!(code, Some(1));
    assert!(error.contains("give private:dup or shared:dup"), "{error}");
    assert_eq!(gos_hash(&c, "private:dup").unwrap(), private[..40]);
    assert!(reaches(
        &c,
        &gos_hash(&c, "shared:dup").unwrap(),
        &shared[..40]
    ));
    assert_eq!(fossil_hash(&binary, &c, "private:dup"), None);
    // Mapped: Fossil reads a:b as a tag name, and Gossil refuses the prefix a: with 69.
    assert_eq!(fossil_hash(&binary, &c, "a:b").unwrap(), shared[..40]);
    assert_eq!(gos_hash(&c, "a:b").unwrap_err().0, Some(69));
    assert!(reaches(
        &c,
        &gos_hash(&c, "shared:a:b").unwrap(),
        &shared[..40]
    ));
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

/// Run a private commit with more flags, at the second `second`.
fn commit_with(c: &Checkout, flags: &[&str], second: u32) -> Output {
    let mut all: Vec<&str> = flags.to_vec();
    all.extend(commit_flags(second));
    c.verb("commit", &all)
}

/// The hash that a line of output names after its prefix.
fn named(output: &str, prefix: &str) -> String {
    output
        .lines()
        .find_map(|line| line.strip_prefix(prefix))
        .unwrap_or_else(|| panic!("{prefix}: {output}"))
        .trim()
        .to_owned()
}

/// Run `verify` and require a pass.
fn verified(c: &Checkout) {
    ok(c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]));
}

#[test]
/// `commit --branch NAME` records every tracked file of both scopes as private content in
/// the first check-in W of a private branch, with the cards of `fossil commit --branch`.
/// A later commit on the branch follows W and keeps its base S, and each path whose
/// chosen scope differs from the rule gets a row of `g_checkin_scope`.
fn a_private_branch_records_both_scopes() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let line = c.line();
    let base = c.shared_tip();
    let l2 = c.private_tip();
    std::fs::write(c.root.join("s"), b"shared on the branch\n").unwrap();
    std::fs::write(c.root.join("a"), b"private on the branch\n").unwrap();
    let out = ok(commit_with(&c, &["--branch", "feat"], 3));
    let w1 = named(&out, "Recorded private check-in:");
    let text = artifact(&c, &w1);
    assert_eq!(cards(&text, 'P'), vec![format!("{l2} {base}")]);
    assert_eq!(
        cards(&text, 'T'),
        vec![
            "*branch * feat".to_owned(),
            "*sym-feat *".to_owned(),
            format!("-sym-{line} *"),
        ]
    );
    assert_eq!(cards(&text, 'F').len(), 2);
    // W is private, with no receipt of publication, and the shared file is new private
    // content.
    assert_eq!(
        c.value(&format!(
            "SELECT count(*) FROM private p JOIN blob b ON b.rid=p.rid WHERE b.uuid='{w1}'"
        )),
        "1"
    );
    assert_eq!(
        c.value(&format!(
            "SELECT count(*) FROM g_public_receipt WHERE supporting_root='{w1}' OR native_hash='{w1}'"
        )),
        "0"
    );
    assert_eq!(
        c.value("SELECT shared_head||' '||combined_head FROM g_checkout"),
        format!("{base} {w1}")
    );
    assert_eq!(ok(c.branch(&["current"])), "feat\n");
    assert_eq!(
        ok(c.branch(&["list"])),
        format!("#* feat\n#  {line}\n   trunk\n")
    );
    verified(&c);
    // A later W follows W1 and keeps the base S, with no T card.
    std::fs::write(c.root.join("a"), b"private two\n").unwrap();
    let w2 = named(&ok(commit_with(&c, &[], 4)), "Recorded private check-in:");
    let text = artifact(&c, &w2);
    assert_eq!(cards(&text, 'P'), vec![format!("{w1} {base}")]);
    assert!(cards(&text, 'T').is_empty(), "{text}");
    verified(&c);
    // A new file of the shared scope, which the base S lacks, and a shared file that
    // moves to the private scope, each get a row.
    std::fs::write(c.root.join("n"), b"new\n").unwrap();
    ok(c.verb("add", &["--path", "n"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "n"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "s"]));
    let w3 = named(&ok(commit_with(&c, &[], 5)), "Recorded private check-in:");
    assert_eq!(
        rows(
            &c.repo,
            "SELECT checkin||' '||path||' '||scope FROM g_checkin_scope ORDER BY path"
        ),
        vec![format!("{w3} n shared"), format!("{w3} s private")]
    );
    verified(&c);
    // A change of scope alone is a change.
    ok(c.verb("scope", &["--scope", "private", "--path", "n"]));
    let w4 = named(&ok(commit_with(&c, &[], 6)), "Recorded private check-in:");
    assert_eq!(
        rows(
            &c.repo,
            &format!("SELECT path||' '||scope FROM g_checkin_scope WHERE checkin='{w4}'")
        ),
        vec!["s private".to_owned()]
    );
    verified(&c);
    // An update to trunk leaves the private files of W, and an update back to the
    // branch writes them with the scopes of the rows.
    ok(c.verb("update", &["trunk"]));
    assert!(!c.root.join("n").exists());
    assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"shared one\n");
    assert_eq!(ok(c.branch(&["current"])), "trunk\n");
    ok(c.verb("update", &["feat"]));
    assert_eq!(std::fs::read(c.root.join("n")).unwrap(), b"new\n");
    let status = ok(c.verb("status", &[]));
    assert!(status.contains("R\tprivate\t\"n\""), "{status}");
    assert!(status.contains("R\tprivate\t\"s\""), "{status}");
    assert_eq!(
        c.value("SELECT shared_head||' '||combined_head FROM g_checkout"),
        format!("{base} {w4}")
    );
    // Plain update stays on the branch, at its leaf.
    ok(c.verb("update", &["prev"]));
    ok(c.verb("update", &[]));
    assert_eq!(c.private_tip(), w4);
    verified(&c);
}

#[test]
/// A commit from a version that is not the leaf of its line is a fork, which needs a
/// name: it exits 1 with `would fork` and names `--branch NAME`. `--allow-fork` exits 69.
/// A fork of the private line and a fork of a private branch each start a new branch.
fn a_fork_needs_a_name() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let line = c.line();
    let l2 = c.private_tip();
    ok(c.verb("update", &["prev"]));
    let l1 = c.private_tip();
    assert_ne!(l1, l2);
    std::fs::write(c.root.join("a"), b"forked\n").unwrap();
    let before = snapshot(&c);
    let error = refused(commit_with(&c, &[], 3), 1);
    assert!(error.contains("would fork"), "{error}");
    assert!(error.contains("--branch NAME"), "{error}");
    assert!(error.contains("private line"), "{error}");
    let error = refused(commit_with(&c, &["--allow-fork"], 3), 69);
    assert!(error.contains("--branch NAME"), "{error}");
    let error = refused(commit_with(&c, &["--private"], 3), 69);
    assert!(error.contains("--branch NAME"), "{error}");
    assert_eq!(snapshot(&c), before);
    // L1 includes the root, so the W that forks it has the root as its base.
    let root =
        c.value("SELECT uuid FROM blob WHERE rid=(SELECT min(objid) FROM event WHERE type='ci')");
    let w1 = named(
        &ok(commit_with(&c, &["-b", "fork1"], 3)),
        "Recorded private check-in:",
    );
    let text = artifact(&c, &w1);
    assert_eq!(cards(&text, 'P'), vec![format!("{l1} {root}")]);
    assert!(text.contains(&format!("T -sym-{line} *\n")), "{text}");
    std::fs::write(c.root.join("a"), b"forked two\n").unwrap();
    let w2 = named(&ok(commit_with(&c, &[], 4)), "Recorded private check-in:");
    // A fork of the branch, from W1, names the branch and needs a name too.
    ok(c.verb("update", &["prev"]));
    std::fs::write(c.root.join("a"), b"forked three\n").unwrap();
    let error = refused(commit_with(&c, &[], 5), 1);
    assert!(error.contains("would fork"), "{error}");
    assert!(
        error.contains("the tip of its private branch \"fork1\" is"),
        "{error}"
    );
    assert!(error.contains(&w2), "{error}");
    let w3 = named(
        &ok(commit_with(&c, &["--branch", "fork2"], 5)),
        "Recorded private check-in:",
    );
    let text = artifact(&c, &w3);
    assert_eq!(cards(&text, 'P'), vec![format!("{w1} {root}")]);
    assert!(text.contains("T -sym-fork1 *\n"), "{text}");
    // The name of the branch that the commit leaves, and the name of an open branch,
    // are refused.
    ok(c.verb("update", &["fork1"]));
    std::fs::write(c.root.join("a"), b"forked four\n").unwrap();
    let error = refused(commit_with(&c, &["--branch", "fork2"], 6), 1);
    assert!(
        error.contains("an open branch named \"fork2\" already exists"),
        "{error}"
    );
    let error = refused(commit_with(&c, &["--branch", "fork1"], 6), 1);
    assert!(
        error.contains("an open branch named \"fork1\" already exists"),
        "{error}"
    );
    // A shared commit on a private branch exits 69, and a shared branch from a private
    // check-in exits 1.
    let error = refused(commit_with(&c, &["--scope", "shared"], 6), 69);
    assert!(error.contains("merge"), "{error}");
    let error = refused(
        commit_with(&c, &["--scope", "shared", "--branch", "pub"], 6),
        1,
    );
    assert!(
        error.contains("a private check-in cannot carry a public name"),
        "{error}"
    );
    verified(&c);
}

#[test]
/// Each name rule of a new branch exits 1 and names the rule.
fn a_new_branch_name_follows_the_rules() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("a"), b"edit\n").unwrap();
    let before = snapshot(&c);
    for (name, words) in [
        ("a b", "space"),
        ("a:b", "colon"),
        ("cafe", "hexadecimal"),
        ("tip", "keyword"),
        ("ckout", "keyword"),
        ("gossil-private/x", "gossil-private/"),
        ("wiki-x", "wiki-"),
        ("trunk", "trunk"),
    ] {
        let error = refused(commit_with(&c, &["--branch", name], 3), 1);
        assert!(error.contains(words), "{name}: {error}");
        let error = refused(
            c.branch(&[
                "new",
                name,
                "trunk",
                "--user",
                "tester",
                "--date-override",
                "2026-11-20T00:00:03",
            ]),
            1,
        );
        assert!(error.contains(words), "{name}: {error}");
    }
    assert_eq!(snapshot(&c), before);
}

#[test]
/// `branch new` writes the first W of a private branch with the tree of its basis, and
/// leaves the checkout where it is. Its dry run rolls back.
fn branch_new_makes_a_private_branch() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let base = c.shared_tip();
    let l2 = c.private_tip();
    let new = |name: &str, basis: &str, second: u32, more: &[&str]| {
        let date = format!("2026-11-20T00:00:{second:02}");
        let mut flags = vec![
            "new",
            name,
            basis,
            "--user",
            "tester",
            "--date-override",
            &date,
        ];
        flags.extend_from_slice(more);
        c.branch(&flags)
    };
    let before = snapshot(&c);
    let out = ok(new("dry", "trunk", 3, &["-n"]));
    assert!(out.starts_with("New branch: "), "{out}");
    assert_eq!(snapshot(&c), before);
    let view = c.value("SELECT shared_head||' '||combined_head FROM g_checkout");
    let out = ok(new("x<y", "trunk", 3, &["--private"]));
    let w = named(&out, "New branch:");
    assert_eq!(
        c.value("SELECT shared_head||' '||combined_head FROM g_checkout"),
        view
    );
    let text = artifact(&c, &w);
    assert_eq!(
        cards(&text, 'C'),
        vec!["Create\\snew\\sbranch\\snamed\\s\"x&lt;y\"".to_owned()]
    );
    assert_eq!(cards(&text, 'P'), vec![base.clone()]);
    assert_eq!(cards(&text, 'F'), cards(&artifact(&c, &base), 'F'),);
    assert_eq!(
        cards(&text, 'T'),
        vec![
            "*branch * x<y".to_owned(),
            "*sym-x<y *".to_owned(),
            "-sym-trunk *".to_owned()
        ]
    );
    verified(&c);
    // From an L, the W has two parents.
    let w2 = named(
        &ok(new("from-line", &l2, 4, &["--scope", "private"])),
        "New branch:",
    );
    assert_eq!(cards(&artifact(&c, &w2), 'P'), vec![format!("{l2} {base}")]);
    verified(&c);
    // An update to the new branch writes the files of the basis.
    ok(c.verb("update", &["from-line"]));
    assert_eq!(ok(c.branch(&["current"])), "from-line\n");
    // Refusals.
    let before = snapshot(&c);
    for (more, code, words) in [
        (
            &["--scope", "shared", "--private"][..],
            1,
            "--scope shared or --private, not both",
        ),
        (&["--bgcolor", "red"][..], 69, "--bgcolor"),
        (&["-c", "red"][..], 69, "-c"),
        (&["--nosign"][..], 69, "--nosign"),
        (&["--user-override", "u"][..], 69, "--user"),
    ] {
        let error = refused(new("other", "trunk", 5, more), code);
        assert!(error.contains(words), "{more:?}: {error}");
    }
    let error = refused(new("x<y", "trunk", 5, &[]), 1);
    assert!(
        error.contains("an open branch named \"x<y\" already exists"),
        "{error}"
    );
    let error = refused(new("other", "nope", 5, &[]), 1);
    assert!(error.contains("nope"), "{error}");
    let error = refused(new("other", "trunk", 1, &[]), 1);
    assert!(error.contains("date"), "{error}");
    let error = refused(
        c.branch(&["new", "x", "--user", "u", "--date-override", "d"]),
        1,
    );
    assert!(error.contains("branch new takes NAME BASIS"), "{error}");
    assert_eq!(snapshot(&c), before);
}

#[test]
/// `branch close` and `branch reopen` write one private control artifact, which a clone
/// never holds, with the comment of Fossil. A closed leaf refuses a commit.
fn close_and_reopen_write_private_control_artifacts() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let line = c.line();
    let shared = c.shared_tip();
    std::fs::write(c.root.join("a"), b"branch\n").unwrap();
    let w1 = named(
        &ok(commit_with(&c, &["--branch", "feat"], 3)),
        "Recorded private check-in:",
    );
    std::fs::write(c.root.join("a"), b"branch two\n").unwrap();
    let w2 = named(&ok(commit_with(&c, &[], 4)), "Recorded private check-in:");
    let mark = |verb: &str, names: &[&str], second: u32, more: &[&str]| {
        let date = format!("2026-11-20T00:00:{second:02}");
        let mut flags = vec![verb, "--user", "tester", "--date-override", &date];
        flags.extend_from_slice(more);
        flags.extend_from_slice(names);
        c.branch(&flags)
    };
    // A dry run with -v prints the artifact and rolls back.
    let before = snapshot(&c);
    let out = mark("close", &["feat"], 5, &["-n", "-v"]);
    let text = ok(out);
    assert!(text.starts_with(&format!("Closing branch [feat] {w2}\nDry-run mode: will roll back new artifact:\nD 2026-11-20T00:00:05\nT +closed {w2}\nU tester\n")), "{text}");
    assert!(
        text.ends_with("Dry-run mode: rolling back new artifact.\n"),
        "{text}"
    );
    assert_eq!(snapshot(&c), before);
    let out = mark("close", &["feat", &w1], 5, &[]);
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    let control = stdout
        .strip_prefix("Saved new control artifact ")
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_owned();
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        format!("Skipping non-leaf [{w1}] {w1}\n")
    );
    assert_eq!(
        c.value(&format!(
            "SELECT count(*) FROM private p JOIN blob b ON b.rid=p.rid WHERE b.uuid='{control}'"
        )),
        "1"
    );
    assert_eq!(
        c.value(&format!(
            "SELECT count(*) FROM unclustered u JOIN blob b ON b.rid=u.rid WHERE b.uuid='{control}'"
        )),
        "0"
    );
    assert_eq!(
        c.value(&format!(
            "SELECT comment FROM event e JOIN blob b ON b.rid=e.objid WHERE b.uuid='{control}' AND e.type='g'"
        )),
        format!("Edit [{}|{}]: Mark \"Closed\".", &w2[..16], &w2[..10])
    );
    verified(&c);
    assert_eq!(ok(c.branch(&["list"])), format!("#  {line}\n   trunk\n"));
    assert_eq!(ok(c.branch(&["list", "-c"])), "#* feat\n");
    // A commit on the closed leaf is refused, and so is a second close.
    std::fs::write(c.root.join("a"), b"branch three\n").unwrap();
    let error = refused(commit_with(&c, &[], 6), 1);
    assert!(
        error.contains("cannot commit against a closed leaf"),
        "{error}"
    );
    let out = mark("close", &["feat"], 6, &[]);
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        format!("Skipping closed leaf [feat] {w2}\nNo tags added - nothing to do.\n")
    );
    // trunk, the private line and a check-in of trunk are refused.
    let before = snapshot(&c);
    for (name, code) in [("trunk", 1), (line.as_str(), 1), (shared.as_str(), 1)] {
        let error = refused(mark("close", &[name], 6, &[]), code);
        assert!(!error.is_empty(), "{name}");
    }
    assert_eq!(snapshot(&c), before);
    // Reopen writes -closed, and the commit then goes on.
    let out = ok(mark("reopen", &["feat"], 6, &["-v"]));
    assert!(
        out.starts_with(&format!(
            "Re-opening branch [feat] {w2}\nSaved new control artifact "
        )),
        "{out}"
    );
    let out = mark("reopen", &["feat"], 7, &[]);
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        format!("Skipping non-closed leaf [feat] {w2}\nNo tags added - nothing to do.\n")
    );
    verified(&c);
    ok(commit_with(&c, &[], 8));
    verified(&c);
    // A control artifact must follow every check-in and control artifact.
    let error = refused(mark("close", &["feat"], 2, &[]), 1);
    assert!(error.contains("--date-override"), "{error}");
    // A public control artifact that names a private check-in is refused by verify.
    sql(
        &c.repo,
        &format!("DELETE FROM private WHERE rid=(SELECT rid FROM blob WHERE uuid='{control}')"),
    );
    let error = refused(
        c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]),
        74,
    );
    assert!(
        error.contains(&format!(
            "the public control artifact {control} names the private check-in {w2}"
        )),
        "{error}"
    );
}

#[test]
/// Each rule of the proof of a W refuses a changed row.
fn verify_refuses_a_changed_private_branch() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("n"), b"new\n").unwrap();
    ok(c.verb("add", &["--path", "n"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "n"]));
    let w1 = named(
        &ok(commit_with(&c, &["--branch", "feat"], 3)),
        "Recorded private check-in:",
    );
    verified(&c);
    let copy = c.home.join("copy.gossil");
    std::fs::copy(&c.repo, &copy).unwrap();
    let verify = |c: &Checkout| {
        refused(
            c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]),
            74,
        )
    };
    for (change, words) in [
        (
            format!("UPDATE g_checkin_scope SET path='zz' WHERE checkin='{w1}'"),
            "scope row differs from the rule",
        ),
        (
            format!("INSERT INTO g_checkin_scope VALUES('{w1}','a','private')"),
            "scope row differs from the rule",
        ),
        (
            format!("DELETE FROM private WHERE rid=(SELECT rid FROM blob WHERE uuid='{w1}')"),
            "unsupported recording checkout state",
        ),
        (
            format!(
                "DELETE FROM tagxref WHERE tagid=8 AND rid=(SELECT rid FROM blob WHERE uuid='{w1}')"
            ),
            "names no check-in of a private branch",
        ),
        (
            format!(
                "UPDATE tagxref SET mtime=mtime+1 WHERE rid=(SELECT rid FROM blob WHERE uuid='{w1}') AND tagid=(SELECT tagid FROM tag WHERE tagname='sym-feat')"
            ),
            "recording native projection differs",
        ),
        // A W stands beside its base S, and never in a carried pair.
        (
            "UPDATE g_checkout SET shared_head=(SELECT uuid FROM blob WHERE rid=(SELECT min(objid) FROM event WHERE type='ci'))".to_owned(),
            "recording checkout heads differ from the selected version",
        ),
    ] {
        std::fs::copy(&copy, &c.repo).unwrap();
        sql(&c.repo, &change);
        let error = verify(&c);
        assert!(error.contains(words), "{change}: {error}");
    }
}

#[test]
/// A plain name that starts like a date selects the branch of that name first, as in
/// Fossil, and a date that names no branch or tag exits 69.
fn a_name_that_starts_like_a_date_selects_its_branch() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("a"), b"dated\n").unwrap();
    let w = named(
        &ok(commit_with(&c, &["--branch", "2026-12-01-rc"], 3)),
        "Recorded private check-in:",
    );
    ok(c.verb("update", &["tip"]));
    ok(c.verb("update", &["2026-12-01-rc"]));
    assert_eq!(c.private_tip(), w);
    let error = refused(c.verb("update", &["2026-12-02"]), 69);
    assert!(error.contains("by a date"), "{error}");
    let error = refused(c.verb("update", &["2026-12-01T09:00"]), 69);
    assert!(error.contains("by a date"), "{error}");
}

#[test]
/// The options of `branch` may come before the subcommand, as in Fossil, and `--help`
/// works after a subcommand.
fn the_subcommand_may_follow_the_options() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let repo = c.repo.to_str().unwrap();
    assert_eq!(
        ok(c.run(&[
            "v",
            "branch",
            "--repository",
            repo,
            "--checkout",
            "work",
            "current"
        ])),
        "trunk\n"
    );
    let help = ok(c.run(&["v", "branch", "--help"]));
    for flags in [
        &["list", "--help"][..],
        &["current", "-h"],
        &["new", "--help"],
    ] {
        let mut args = vec!["v", "branch"];
        args.extend_from_slice(flags);
        assert_eq!(ok(c.run(&args)), help, "{flags:?}");
    }
}

/// Run Fossil and require success.
fn fossil_ok(binary: &Path, home: &Path, dir: &Path, args: &[&str]) -> String {
    let output = fossil(binary, home, dir, args);
    assert!(
        output.status.success(),
        "fossil {args:?}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Give each file below a folder with its bytes, without the files of Fossil.
fn tree(root: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![root.to_owned()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            if name == ".fslckout" || name == "_FOSSIL_" || name == ".gossil" {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
            } else {
                out.insert(name, std::fs::read(&path).unwrap());
            }
        }
    }
    out
}

/// The native rows that a commit and a rebuild make, without `unsent`, which a
/// rebuild empties. Each file name and tag name stands in place of its number, because a
/// rebuild numbers tags in its own order. Each date has 16 significant digits, because
/// Fossil writes a date into SQL with its `%.17g`, which gives 16, and Gossil stores the
/// whole double.
const NATIVE: &[&str] = &[
    "SELECT rid,uuid,size FROM blob ORDER BY rid",
    "SELECT rid FROM private ORDER BY rid",
    "SELECT rid FROM unclustered ORDER BY rid",
    "SELECT rid FROM leaf ORDER BY rid",
    "SELECT tagid<=12,tagname FROM tag ORDER BY tagname",
    "SELECT t.tagname,x.tagtype,x.srcid,x.origid,x.value,printf('%.16g',x.mtime),x.rid FROM tagxref x JOIN tag t ON t.tagid=x.tagid ORDER BY x.rid,t.tagname",
    "SELECT pid,cid,isprim,printf('%.16g',mtime),baseid FROM plink ORDER BY cid,pid",
    "SELECT m.mid,m.fid,m.pmid,m.pid,f.name,m.mperm,m.isaux,p.name FROM mlink m JOIN filename f ON f.fnid=m.fnid LEFT JOIN filename p ON p.fnid=m.pfnid ORDER BY m.mid,f.name",
    "SELECT type,printf('%.16g',mtime),objid,tagid,uid,bgcolor,euser,user,ecomment,comment,brief FROM event ORDER BY objid",
];

/// Read the native tables of a repository.
fn native(repo: &Path) -> Vec<String> {
    NATIVE
        .iter()
        .flat_map(|query| {
            let mut table = vec![(*query).to_owned()];
            table.extend(rows(repo, query));
            table
        })
        .collect()
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just branch-oracle"]
/// The private branches of `gos` and of the pinned Fossil, compared on one history.
///
/// The test checks results 2, 4 and 6 of the branch and tag amendment, and a push:
///
/// - The first W from an S equals the manifest of `fossil commit --private --branch`.
/// - A `fossil rebuild` of a copy gives the same native rows, and `fossil open` of a
///   copy at each W gives the tree of `gos v checkout`.
/// - Both forms of a stock clone hold no private hash, branch name, comment or phantom.
/// - `fossil branch close` of a private branch writes a public control artifact, so its
///   clone holds a phantom, and `gos v branch close` writes a private one.
/// - A push to a stock clone sends no private artifact, and `gos` still verifies.
///
/// The mapped cases are the private default of `branch new`, the private close, the
/// two parents of a W that follows an L, and the refused unnamed fork.
fn stock_fossil_matches_private_branches() {
    let binary = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    // Result 6: the first W from an S, in gos and in a Fossil copy at that S.
    let b = Checkout::bare(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(b.root.join("s"), b"shared one\n").unwrap();
    ok(b.verb("add", &["--path", "s"]));
    ok(b.verb("scope", &["--scope", "shared", "--path", "s"]));
    b.commit("shared", 1);
    let s1 = b.shared_tip();
    let home = b.home.clone();
    let frepo = home.join("fossil.repo");
    std::fs::copy(&b.repo, &frepo).unwrap();
    let frepo_text = frepo.to_str().unwrap().to_owned();
    let work = home.join("fossil-work");
    std::fs::create_dir(&work).unwrap();
    fossil_ok(
        &binary,
        &home,
        &work,
        &["open", &frepo_text, &s1, "--force"],
    );
    fossil_ok(&binary, &home, &work, &["settings", "repo-cksum", "0"]);
    fossil_ok(&binary, &home, &work, &["settings", "autosync", "0"]);
    std::fs::write(work.join("s"), b"SECRET edit\n").unwrap();
    fossil_ok(
        &binary,
        &home,
        &work,
        &[
            "commit",
            "--private",
            "--branch",
            "secretbranch",
            "-m",
            "change",
            "--user-override",
            "tester",
            "--no-warnings",
            "--hash",
            "--date-override",
            "2026-11-20 00:00:02",
        ],
    );
    std::fs::write(b.root.join("s"), b"SECRET edit\n").unwrap();
    let w0 = named(
        &ok(commit_with(&b, &["--branch", "secretbranch"], 2)),
        "Recorded private check-in:",
    );
    let repo_text = b.repo.to_str().unwrap().to_owned();
    assert_eq!(
        fossil_ok(&binary, &home, &home, &["artifact", &w0, "-R", &repo_text]),
        fossil_ok(&binary, &home, &home, &["artifact", &w0, "-R", &frepo_text])
    );
    // Fossil closes the private branch with a public control artifact, so its clone
    // holds a phantom of the private check-in. gos writes a private one.
    fossil_ok(&binary, &home, &work, &["branch", "close", "secretbranch"]);
    let fclone = home.join("fossil-clone.fossil");
    fossil_ok(
        &binary,
        &home,
        &home,
        &["clone", &frepo_text, fclone.to_str().unwrap()],
    );
    assert_eq!(rows(&fclone, "SELECT count(*) FROM phantom"), ["1"]);
    let out = b.branch(&[
        "close",
        "secretbranch",
        "--user",
        "tester",
        "--date-override",
        "2026-11-20T00:00:03",
    ]);
    assert!(out.status.success(), "{out:?}");
    let gclone = home.join("gos-clone.fossil");
    fossil_ok(
        &binary,
        &home,
        &home,
        &["clone", &repo_text, gclone.to_str().unwrap()],
    );
    assert_eq!(rows(&gclone, "SELECT count(*) FROM phantom"), ["0"]);
    assert_eq!(
        rows(&gclone, "SELECT count(*) FROM tagxref WHERE tagid=9"),
        ["0"]
    );

    // The history of both lines and three private branches.
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let home = c.home.clone();
    let repo_text = c.repo.to_str().unwrap().to_owned();
    let secret = |second: u32, flags: &[&str]| {
        let date = format!("2026-11-20T00:00:{second:02}.000");
        let comment = format!("SECRET {second}");
        let mut all: Vec<&str> = flags.to_vec();
        all.extend_from_slice(&[
            "--all-tracked",
            "--user",
            "tester",
            "--comment",
            &comment,
            "--date-override",
            &date,
        ]);
        named(&ok(c.verb("commit", &all)), "Recorded private check-in:")
    };
    std::fs::write(c.root.join("a"), b"SECRET a\n").unwrap();
    std::fs::write(c.root.join("s"), b"SECRET s\n").unwrap();
    let w1 = secret(3, &["--branch", "secretbranch"]);
    std::fs::write(c.root.join("a"), b"SECRET a two\n").unwrap();
    let w2 = secret(4, &[]);
    let w3 = named(
        &ok(c.branch(&[
            "new",
            "secretnew",
            "trunk",
            "--user",
            "tester",
            "--date-override",
            "2026-11-20T00:00:05",
        ])),
        "New branch:",
    );
    ok(c.branch(&[
        "close",
        "secretbranch",
        "--user",
        "tester",
        "--date-override",
        "2026-11-20T00:00:06",
    ]));
    ok(c.verb("update", &["tip"]));
    std::fs::write(c.root.join("s"), b"shared two\n").unwrap();
    c.commit("shared", 7);
    verified(&c);
    let ws = [w1.clone(), w2.clone(), w3.clone()];
    // Result 2: a rebuild gives the same rows, apart from its time fudge of the shared
    // check-in that shares its date with its private check-in.
    let rebuilt = home.join("rebuilt.fossil");
    std::fs::copy(&c.repo, &rebuilt).unwrap();
    let rebuilt_text = rebuilt.to_str().unwrap().to_owned();
    fossil_ok(&binary, &home, &home, &["rebuild", &rebuilt_text]);
    fossil_ok(
        &binary,
        &home,
        &home,
        &[
            "sql",
            "-R",
            &rebuilt_text,
            "UPDATE event SET mtime=omtime WHERE omtime IS NOT NULL",
        ],
    );
    assert_eq!(native(&c.repo), native(&rebuilt));
    let integrity = fossil_ok(&binary, &home, &home, &["test-integrity", "-R", &repo_text]);
    assert!(integrity.contains(" 0 errors"), "{integrity}");
    // Stock Fossil opens a copy at each W, with the tree of gos v checkout.
    let copy = home.join("copy.fossil");
    std::fs::copy(&c.repo, &copy).unwrap();
    let copy_text = copy.to_str().unwrap().to_owned();
    for (index, hash) in ws.iter().enumerate() {
        let opened = home.join(format!("opened-{index}"));
        std::fs::create_dir(&opened).unwrap();
        fossil_ok(
            &binary,
            &home,
            &opened,
            &["open", &copy_text, hash, "--force"],
        );
        ok(c.verb("checkout", &[hash]));
        assert_eq!(tree(&opened), tree(&c.root), "{hash}");
        fossil_ok(&binary, &home, &opened, &["close", "--force"]);
    }
    ok(c.verb("update", &["tip"]));
    // Result 4: both forms of a stock clone hold no private hash, name, comment or
    // phantom.
    let private_names = rows(
        &c.repo,
        "SELECT b.uuid FROM blob b JOIN private p ON p.rid=b.rid ORDER BY b.uuid",
    );
    let leaks = |clone: &Path| {
        let clone_text = clone.to_str().unwrap().to_owned();
        let names = rows(clone, "SELECT uuid FROM blob");
        for name in &private_names {
            assert!(!names.contains(name), "{name}");
        }
        for query in [
            "SELECT count(*) FROM private",
            "SELECT count(*) FROM phantom",
            "SELECT count(*) FROM tag WHERE tagname LIKE '%secret%' OR tagname LIKE '%gossil-private%'",
            "SELECT count(*) FROM tagxref WHERE value LIKE '%secret%'",
            "SELECT count(*) FROM event WHERE comment LIKE '%SECRET%' OR comment LIKE '%secret%'",
            "SELECT count(*) FROM sqlite_schema WHERE name LIKE 'g\\_%' ESCAPE '\\'",
        ] {
            assert_eq!(rows(clone, query), ["0"], "{query}");
        }
        let held = fossil_ok(
            &binary,
            &home,
            &home,
            &[
                "sql",
                "-R",
                &clone_text,
                "SELECT count(*) FROM blob WHERE CAST(content(uuid) AS TEXT) LIKE '%SECRET%' OR CAST(content(uuid) AS TEXT) LIKE '%secret%' OR CAST(content(uuid) AS TEXT) LIKE '%gossil-private%'",
            ],
        );
        assert_eq!(held.trim(), "0", "{held}");
        let bytes = std::fs::read(clone).unwrap();
        for name in private_names.iter().map(String::as_bytes).chain([
            &b"secretbranch"[..],
            b"secretnew",
            b"SECRET",
        ]) {
            assert!(
                !bytes.windows(name.len()).any(|window| window == name),
                "{}",
                String::from_utf8_lossy(name)
            );
        }
        let integrity = fossil_ok(
            &binary,
            &home,
            &home,
            &["test-integrity", "-R", &clone_text],
        );
        assert!(integrity.contains(" 0 errors"), "{integrity}");
    };
    let plain = home.join("plain.fossil");
    fossil_ok(
        &binary,
        &home,
        &home,
        &["clone", &repo_text, plain.to_str().unwrap()],
    );
    leaks(&plain);
    let url = home.join("url.fossil");
    fossil_ok(
        &binary,
        &home,
        &home,
        &[
            "clone",
            &format!("file://{repo_text}"),
            url.to_str().unwrap(),
        ],
    );
    leaks(&url);
    // A push to the stock clone sends a later shared check-in and nothing private.
    fossil_ok(
        &binary,
        &home,
        &home,
        &["remote", "off", "-R", plain.to_str().unwrap()],
    );
    std::fs::write(c.root.join("s"), b"shared three\n").unwrap();
    c.commit("shared", 8);
    let later = c.shared_tip();
    ok(c.verb("update", &["secretnew"]));
    assert!(!c.root.join("a").exists());
    std::fs::write(c.root.join("s"), b"SECRET s three\n").unwrap();
    let w4 = secret(9, &[]);
    fossil_ok(
        &binary,
        &home,
        &home,
        &["push", plain.to_str().unwrap(), "-R", &repo_text, "--once"],
    );
    let private_names = rows(
        &c.repo,
        "SELECT b.uuid FROM blob b JOIN private p ON p.rid=b.rid ORDER BY b.uuid",
    );
    assert!(private_names.contains(&w4));
    let names = rows(&plain, "SELECT uuid FROM blob");
    assert!(names.contains(&later));
    for name in &private_names {
        assert!(!names.contains(name), "{name}");
    }
    leaks(&plain);
    // gos still verifies, commits and updates.
    verified(&c);
    std::fs::write(c.root.join("s"), b"SECRET s four\n").unwrap();
    secret(10, &[]);
    verified(&c);
    ok(c.verb("update", &["trunk"]));
    verified(&c);
    ok(c.verb("update", &["secretnew"]));
    verified(&c);
}

/// Store a control artifact by SQL, private and unsent, with its `event` row, as a
/// repository changed outside Gossil would hold it.
/// # Arguments
/// * `c` - The checkout.
/// * `body` - The cards before the Z card.
/// * `date` - The date of its event row, in SQL.
/// * `user` - The user of its event row.
/// * `comment` - The comment of its event row.
/// # Returns
/// The hash of the artifact.
fn put_control(c: &Checkout, body: &str, date: &str, user: &str, comment: &str) -> String {
    use std::io::Write;
    let digest = gossil::content_hash::hex(&gossil::artifact_checksum::md5(body.as_bytes()));
    let bytes = format!("{body}Z {digest}\n").into_bytes();
    let hash = gossil::content_hash::hex(&gossil::content_hash::sha3(&bytes, 256).unwrap());
    let mut packed = u32::try_from(bytes.len()).unwrap().to_be_bytes().to_vec();
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&bytes).unwrap();
    packed.extend(encoder.finish().unwrap());
    let content: String = packed.iter().map(|b| format!("{b:02x}")).collect();
    sql(
        &c.repo,
        &format!(
            "INSERT INTO blob(rcvid,size,uuid,content) VALUES((SELECT max(rcvid) FROM rcvfrom),{},'{hash}',X'{content}');
             INSERT INTO private(rid) SELECT rid FROM blob WHERE uuid='{hash}';
             INSERT INTO unsent(rid) SELECT rid FROM blob WHERE uuid='{hash}';
             INSERT INTO event(type,mtime,objid,user,comment) SELECT 'g',{date},rid,'{user}','{comment}' FROM blob WHERE uuid='{hash}';",
            bytes.len()
        ),
    );
    hash
}

#[test]
/// `verify` refuses each other change of a private branch and of its control
/// artifacts, and the commands that walk the history refuse two open leaves of one
/// branch.
fn verify_refuses_more_changes_of_a_private_branch() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("a"), b"one\n").unwrap();
    let w1 = named(
        &ok(commit_with(&c, &["--branch", "feat"], 3)),
        "Recorded private check-in:",
    );
    std::fs::write(c.root.join("a"), b"two\n").unwrap();
    let w2 = named(&ok(commit_with(&c, &[], 4)), "Recorded private check-in:");
    // Two open leaves of one branch. The read of verify moves the WAL into the file
    // before the copy.
    verified(&c);
    let open = c.home.join("open.gossil");
    std::fs::copy(&c.repo, &open).unwrap();
    sql(
        &open,
        &format!("INSERT INTO leaf(rid) SELECT rid FROM blob WHERE uuid='{w1}'"),
    );
    let error = refused(
        c.run(&["v", "verify", "--repository", open.to_str().unwrap()]),
        74,
    );
    assert!(error.contains("has two open leaves"), "{error}");
    ok(c.branch(&[
        "close",
        "feat",
        "--user",
        "tester",
        "--date-override",
        "2026-11-20T00:00:05",
    ]));
    verified(&c);
    let line = c.value(
        "SELECT b.uuid FROM blob b JOIN tagxref x ON x.rid=b.rid JOIN tag t ON t.tagid=x.tagid WHERE t.tagname GLOB 'sym-gossil-private/*' AND x.tagtype>0 ORDER BY x.mtime DESC LIMIT 1",
    );
    let copy = c.home.join("copy.gossil");
    std::fs::copy(&c.repo, &copy).unwrap();
    let rid = |hash: &str| format!("(SELECT rid FROM blob WHERE uuid='{hash}')");
    let close = |hash: &str| format!("Edit [{}|{}]: Mark \"Closed\".", &hash[..16], &hash[..10]);
    let cases: Vec<(String, &str)> = vec![
        ("DELETE FROM tag WHERE tagname='sym-feat'".to_owned(), ""),
        (
            format!(
                "UPDATE tagxref SET mtime=mtime+1 WHERE rid={} AND tagid=8",
                rid(&w2)
            ),
            "",
        ),
        (
            format!("INSERT INTO g_checkin_scope VALUES('{line}','a','shared')"),
            "names no check-in of a private branch",
        ),
        (
            format!("UPDATE event SET type='g' WHERE objid={}", rid(&w1)),
            "",
        ),
    ];
    for (change, words) in cases {
        std::fs::copy(&copy, &c.repo).unwrap();
        sql(&c.repo, &change);
        let error = refused(
            c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]),
            74,
        );
        assert!(error.contains(words), "{change}: {error}");
    }
    // Control artifacts that Gossil does not write.
    for (body, date, user, comment, words) in [
        (
            format!("D 2026-11-20T00:00:09\nT +sym-v1 {w2}\nU tester\n"),
            "julianday('2026-11-20T00:00:09')",
            "tester",
            "x".to_owned(),
            "sets the tag \"v1\"",
        ),
        (
            format!("D 2026-11-20T00:00:05\nT -closed {w2}\nU other\n"),
            "julianday('2026-11-20T00:00:05')",
            "other",
            format!(
                "Edit [{}|{}]: Remove the \"Closed\" mark.",
                &w2[..16],
                &w2[..10]
            ),
            "",
        ),
        (
            format!("D 2026-11-20T00:00:09\nT +closed {w2}\nT +closed {w1}\nU tester\n"),
            "julianday('2026-11-20T00:00:09')",
            "tester",
            close(&w1),
            "",
        ),
    ] {
        std::fs::copy(&copy, &c.repo).unwrap();
        put_control(&c, &body, date, user, &comment);
        let error = refused(
            c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]),
            74,
        );
        assert!(error.contains(words), "{body}: {error}");
    }
}

#[test]
/// A branch from a shared check-in, a branch from such a branch, a commit with no change
/// on a branch, the read commands beside a branch, and the refusals of `branch new` and
/// `branch close` that name another kind of check-in.
fn a_branch_from_a_shared_check_in_and_its_refusals() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let l1 = c.private_tip();
    std::fs::write(c.root.join("a"), b"private two\n").unwrap();
    c.commit("private", 3);
    let l2 = c.private_tip();
    ok(c.verb("update", &["trunk"]));
    std::fs::write(c.root.join("s"), b"shared on a branch\n").unwrap();
    std::fs::write(c.root.join("n"), b"new\n").unwrap();
    ok(c.verb("add", &["--path", "n"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "n"]));
    let w = named(
        &ok(commit_with(&c, &["--branch", "froms"], 4)),
        "Recorded private check-in:",
    );
    assert_eq!(
        rows(
            &c.repo,
            &format!("SELECT path,scope FROM g_checkin_scope WHERE checkin='{w}'")
        ),
        ["n|shared"]
    );
    verified(&c);
    // A commit with no change reads each file with --hash, and records nothing.
    let out = ok(commit_with(&c, &["--hash"], 5));
    assert!(out.contains("No changes"), "{out}");
    assert_eq!(c.private_tip(), w);
    // The read commands walk the history beside the branch.
    for (verb, flags) in [
        ("timeline", &[][..]),
        ("status", &[][..]),
        ("info", &[][..]),
        ("cat", &["--path", "n"][..]),
        ("diff", &["-r", "trunk"][..]),
    ] {
        ok(c.verb(verb, flags));
    }
    // A branch from the W, whose first parent is the shared check-in.
    let out = ok(c.branch(&[
        "new",
        "fromw",
        &w,
        "--user",
        "tester",
        "--date-override",
        "2026-11-20T00:00:06",
    ]));
    assert!(out.starts_with("New branch: "), "{out}");
    let fromw = named(&out, "New branch: ");
    // The new W keeps the scope of each file of its basis.
    assert_eq!(
        rows(
            &c.repo,
            &format!("SELECT path,scope FROM g_checkin_scope WHERE checkin='{fromw}'")
        ),
        ["n|shared"]
    );
    verified(&c);
    ok(c.verb("update", &["fromw"]));
    let status = ok(c.verb("status", &[]));
    assert!(status.contains("R\tshared\t\"n\""), "{status}");
    // One name twice closes its tip once.
    let out = ok(c.branch(&[
        "close",
        "froms",
        "froms",
        "--user",
        "tester",
        "--date-override",
        "2026-11-20T00:00:07",
    ]));
    assert_eq!(
        out.matches("Saved new control artifact").count(),
        1,
        "{out}"
    );
    let control =
        c.value("SELECT uuid FROM blob WHERE rid=(SELECT max(objid) FROM event WHERE type='g')");
    assert_eq!(artifact(&c, &control).matches("T +closed").count(), 1);
    verified(&c);
    // A new branch may not take the name of the branch of its basis, closed or not.
    let error = refused(
        c.branch(&[
            "new",
            "froms",
            "froms",
            "--user",
            "tester",
            "--date-override",
            "2026-11-20T00:00:08",
        ]),
        1,
    );
    assert!(
        error.contains("is on the branch \"froms\" already"),
        "{error}"
    );
    // A closed name may start a new branch from another basis, which a later commit
    // follows.
    ok(c.verb("update", &["tip"]));
    std::fs::write(c.root.join("a"), b"private reused\n").unwrap();
    let again = named(
        &ok(commit_with(&c, &["--branch", "froms"], 8)),
        "Recorded private check-in:",
    );
    verified(&c);
    std::fs::write(c.root.join("a"), b"private reused two\n").unwrap();
    ok(commit_with(&c, &[], 9));
    verified(&c);
    assert_eq!(
        rows(
            &c.repo,
            "SELECT count(*) FROM tag WHERE tagname='sym-froms'"
        ),
        ["1"]
    );
    assert_ne!(again, w);
    // Two branches close in one control artifact.
    let out = ok(c.branch(&[
        "close",
        "froms",
        "fromw",
        "--user",
        "tester",
        "--date-override",
        "2026-11-20T00:00:10",
    ]));
    assert_eq!(
        out.matches("Saved new control artifact").count(),
        1,
        "{out}"
    );
    let control =
        c.value("SELECT uuid FROM blob WHERE rid=(SELECT max(objid) FROM event WHERE type='g')");
    assert_eq!(artifact(&c, &control).matches("T +closed").count(), 2);
    assert_eq!(
        c.value(&format!(
            "SELECT count(*) FROM tagxref WHERE tagid=9 AND tagtype=1 AND srcid=(SELECT rid FROM blob WHERE uuid='{control}')"
        )),
        "2"
    );
    let comment = c.value("SELECT comment FROM event WHERE type='g' ORDER BY objid DESC LIMIT 1");
    assert_eq!(comment.matches("Mark \"Closed\".").count(), 2, "{comment}");
    verified(&c);
    // An older check-in of the private line is not a branch tip.
    let error = refused(
        c.branch(&[
            "close",
            &l1,
            "--user",
            "tester",
            "--date-override",
            "2026-11-20T00:00:08",
        ]),
        1,
    );
    assert!(error.contains("of the private line"), "{error}");
    // A basis with a tag of stock Fossil.
    c.tag("v1", &l2);
    let error = refused(
        c.branch(&[
            "new",
            "fromtag",
            &l2,
            "--user",
            "tester",
            "--date-override",
            "2026-11-20T00:00:08",
        ]),
        69,
    );
    assert!(error.contains("carries the tag \"sym-v1\""), "{error}");
}

#[test]
/// `status` refuses a row of `g_checkin_scope` that names no file of its W, and a commit
/// on a branch whose tag rows are gone changes nothing.
fn the_commands_at_a_branch_refuse_changed_rows() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("n"), b"new\n").unwrap();
    ok(c.verb("add", &["--path", "n"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "n"]));
    ok(commit_with(&c, &["--branch", "feat"], 3));
    let w = c.private_tip();
    assert_eq!(
        rows(
            &c.repo,
            &format!("SELECT count(*) FROM g_checkin_scope WHERE checkin='{w}'")
        ),
        ["1"]
    );
    verified(&c);
    let copy = c.home.join("copy.gossil");
    std::fs::copy(&c.repo, &copy).unwrap();
    sql(&c.repo, "UPDATE g_checkin_scope SET path='zz'");
    let before = snapshot(&c);
    let out = c.verb("update", &["tip"]);
    assert!(!out.status.success(), "{out:?}");
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("differs from the rule"), "{error}");
    assert_eq!(snapshot(&c), before);
    std::fs::copy(&copy, &c.repo).unwrap();
    sql(
        &c.repo,
        &format!(
            "DELETE FROM tagxref WHERE rid=(SELECT rid FROM blob WHERE uuid='{w}') AND tagid=(SELECT tagid FROM tag WHERE tagname='sym-feat')"
        ),
    );
    std::fs::write(c.root.join("n"), b"newer\n").unwrap();
    let before = snapshot(&c);
    let out = commit_with(&c, &[], 4);
    assert!(!out.status.success(), "{out:?}");
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("recording private branch tags"), "{error}");
    assert_eq!(snapshot(&c), before);
}

#[test]
/// A branch may start at the empty root check-in, by a commit or by `branch new`, and a
/// branch may start at such a branch. `verify` refuses a control artifact that has the
/// tags of Gossil but other bytes.
fn a_branch_from_the_root() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let root =
        c.value("SELECT uuid FROM blob WHERE rid=(SELECT min(objid) FROM event WHERE type='ci')");
    ok(c.verb("update", &[&root]));
    std::fs::write(c.root.join("r"), b"at the root\n").unwrap();
    ok(c.verb("add", &["--path", "r"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "r"]));
    let w = named(
        &ok(commit_with(&c, &["--branch", "fromroot"], 3)),
        "Recorded private check-in:",
    );
    verified(&c);
    for (name, basis, second) in [("again", root.as_str(), 4), ("fromw", w.as_str(), 5)] {
        let out = ok(c.branch(&[
            "new",
            name,
            basis,
            "--user",
            "tester",
            "--date-override",
            &format!("2026-11-20T00:00:{second:02}"),
        ]));
        assert!(out.starts_with("New branch: "), "{out}");
        verified(&c);
    }
    // A control artifact whose T card has a value, which Gossil never writes.
    put_control(
        &c,
        &format!("D 2026-11-20T00:00:09\nT +closed {w} why\nU tester\n"),
        "julianday('2026-11-20T00:00:09')",
        "tester",
        &format!("Edit [{}|{}]: Mark \"Closed\".", &w[..16], &w[..10]),
    );
    let error = refused(
        c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]),
        74,
    );
    assert!(
        error.contains("recording native projection differs"),
        "{error}"
    );
}

#[test]
/// A reopen refuses a closed leaf whose branch has another open leaf, or another leaf
/// that the same call reopens, so a branch never has two open leaves.
fn a_reopen_keeps_one_open_leaf() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let write = |args: &[&str], second: u32| {
        let date = format!("2026-11-20T00:00:{second:02}");
        let mut all = args.to_vec();
        all.extend_from_slice(&["--user", "tester", "--date-override", &date]);
        c.branch(&all)
    };
    let first = named(&ok(write(&["new", "feat", "trunk"], 3)), "New branch: ");
    ok(write(&["close", "feat"], 4));
    let second = named(&ok(write(&["new", "feat", "trunk"], 5)), "New branch: ");
    let before = snapshot(&c);
    let error = refused(write(&["reopen", &first], 6), 1);
    assert!(
        error.contains("an open branch named \"feat\" already exists"),
        "{error}"
    );
    assert_eq!(snapshot(&c), before);
    ok(write(&["close", "feat"], 7));
    verified(&c);
    // Both leaves are closed now; one call may not reopen both.
    let error = refused(write(&["reopen", &first, &second], 8), 1);
    assert!(
        error.contains("an open branch named \"feat\" already exists"),
        "{error}"
    );
    ok(write(&["reopen", &first], 9));
    verified(&c);
    ok(write(&["close", "feat"], 10));
    verified(&c);
}

#[test]
/// A new branch from a W with a row of `g_checkin_scope`, with no change, records
/// nothing, as from any other check-in.
fn a_new_branch_with_no_change_records_nothing() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("n"), b"new\n").unwrap();
    ok(c.verb("add", &["--path", "n"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "n"]));
    ok(commit_with(&c, &["--branch", "x"], 3));
    // A commit with no change may store the time of a racy file and the racy stamp.
    // So the test compares the history rows, and not the bytes of the file.
    let history = || {
        [
            "SELECT group_concat(uuid) FROM (SELECT uuid FROM blob ORDER BY uuid)",
            "SELECT group_concat(objid||type||mtime) FROM (SELECT * FROM event ORDER BY objid)",
            "SELECT group_concat(tagid||rid||tagtype) FROM (SELECT * FROM tagxref ORDER BY tagid, rid)",
            "SELECT group_concat(tagname) FROM (SELECT tagname FROM tag ORDER BY tagname)",
            "SELECT group_concat(cid||pid) FROM (SELECT * FROM plink ORDER BY cid, pid)",
            "SELECT count(*) FROM g_checkin_scope",
            "SELECT shared_head||' '||combined_head FROM g_checkout",
            "SELECT value FROM g_vvar WHERE name='checkout'",
        ]
        .map(|query| c.value(query))
    };
    let before = history();
    let out = ok(commit_with(&c, &["--branch", "y"], 4));
    assert!(out.contains("No changes"), "{out}");
    assert_eq!(history(), before);
    verified(&c);
}

#[test]
/// A private branch may come before the first check-in of the private line, and the
/// timeline and `cat` read its check-ins.
fn a_branch_before_the_private_line() {
    let c = Checkout::bare(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("s"), b"shared one\n").unwrap();
    ok(c.verb("add", &["--path", "s"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "s"]));
    c.commit("shared", 1);
    std::fs::write(c.root.join("s"), b"shared on feat\n").unwrap();
    let w = named(
        &ok(commit_with(&c, &["--branch", "feat"], 2)),
        "Recorded private check-in:",
    );
    verified(&c);
    let timeline = ok(c.verb("timeline", &[]));
    let line = timeline
        .lines()
        .find(|line| line.contains(&w))
        .unwrap_or_else(|| panic!("{timeline}"));
    assert!(line.contains("\"branch\":\"feat\""), "{line}");
    assert!(line.contains("\"private\":true"), "{line}");
    ok(c.verb("update", &["trunk"]));
    assert_eq!(
        ok(c.verb("cat", &["--path", "s", "-r", &w])),
        "shared on feat\n"
    );
    std::fs::write(c.root.join("p"), b"private\n").unwrap();
    ok(c.verb("add", &["--path", "p"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "p"]));
    c.commit("private", 3);
    verified(&c);
}

#[test]
/// A new check-in follows every check-in of the repository, also those of the other
/// lines, so the dates keep the order of the receipts.
fn a_check_in_follows_every_check_in() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("a"), b"on feat\n").unwrap();
    ok(commit_with(&c, &["--branch", "feat"], 9));
    ok(c.verb("update", &["tip"]));
    std::fs::write(c.root.join("a"), b"private later\n").unwrap();
    std::fs::write(c.root.join("s"), b"shared later\n").unwrap();
    let before = snapshot(&c);
    let date = "2026-11-20T00:00:08.000";
    for args in [
        &[
            "commit",
            "--all-tracked",
            "--user",
            "tester",
            "-m",
            "x",
            "--date-override",
            date,
        ][..],
        &[
            "commit",
            "--scope",
            "shared",
            "--all-tracked",
            "--user",
            "tester",
            "-m",
            "x",
            "--date-override",
            date,
        ][..],
        &[
            "branch",
            "new",
            "late",
            "trunk",
            "--user",
            "tester",
            "--date-override",
            date,
        ][..],
    ] {
        let error = refused(c.verb(args[0], &args[1..]), 1);
        assert!(
            error.contains(
                "must follow every check-in of the repository, private branches included; the newest is at 2026-11-20 00:00:09.000"
            ),
            "{args:?}: {error}"
        );
        assert_eq!(snapshot(&c), before, "{args:?}");
    }
}

/// Run a shared commit with more flags, at the second `second`.
fn shared_with(c: &Checkout, flags: &[&str], second: u32) -> Output {
    let mut all: Vec<&str> = vec!["--scope", "shared"];
    all.extend_from_slice(flags);
    all.extend(commit_flags(second));
    c.verb("commit", &all)
}

/// Run `branch` with a subcommand that writes, as `tester`, at the second `second`.
fn branch_at(c: &Checkout, flags: &[&str], second: u32) -> Output {
    let date = format!("2026-11-20T00:00:{second:02}.000");
    let mut all: Vec<&str> = flags.to_vec();
    all.extend_from_slice(&["--user", "tester", "--date-override", &date]);
    c.branch(&all)
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just branch-oracle"]
/// The shared branches of `gos` and of the pinned Fossil, compared on one history.
///
/// Each side runs the same history from one copy: `branch new` of a shared branch, a
/// commit on it, a named fork of `trunk` with `commit --branch --close`, a reopen, a
/// commit on the fork and a close. Each manifest and control artifact is byte-equal.
/// Then `gos` adds a private branch and a check-in of the private line beside them. A
/// rebuild gives the same native rows, `fossil open` at each S gives the tree of
/// `gos v checkout`, and both forms of a stock clone and a push hold no private hash,
/// path, branch name or comment.
fn stock_fossil_matches_shared_branches() {
    let binary = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let home = c.home.clone();
    let repo_text = c.repo.to_str().unwrap().to_owned();
    let frepo = home.join("fossil.repo");
    std::fs::copy(&c.repo, &frepo).unwrap();
    let frepo_text = frepo.to_str().unwrap().to_owned();
    let work = home.join("fossil-work");
    std::fs::create_dir(&work).unwrap();
    let trunk = c.shared_tip();
    fossil_ok(
        &binary,
        &home,
        &work,
        &["open", &frepo_text, &trunk, "--force"],
    );
    fossil_ok(&binary, &home, &work, &["settings", "repo-cksum", "0"]);
    fossil_ok(&binary, &home, &work, &["settings", "autosync", "0"]);
    let f = |args: &[&str]| fossil_ok(&binary, &home, &work, args);
    let fdate = |second: u32| format!("2026-11-20 00:00:{second:02}");
    let fcommit = |second: u32, flags: &[&str]| {
        let date = fdate(second);
        let mut all = vec!["commit", "-m", "change", "--user-override", "tester"];
        all.extend_from_slice(&["--no-warnings", "--hash", "--date-override", &date]);
        all.extend_from_slice(flags);
        f(&all)
    };
    let same = |hash: &str| {
        assert_eq!(
            fossil_ok(&binary, &home, &home, &["artifact", hash, "-R", &repo_text]),
            fossil_ok(
                &binary,
                &home,
                &home,
                &["artifact", hash, "-R", &frepo_text]
            ),
            "{hash}"
        );
    };
    let mut shared = Vec::new();
    // A shared branch from trunk, with the comment and cards of fossil branch new.
    let feat = named(
        &ok(branch_at(
            &c,
            &["new", "feat", "trunk", "--scope", "shared"],
            3,
        )),
        "New branch:",
    );
    let date = fdate(3);
    let fossil_feat = named(
        &f(&[
            "branch",
            "new",
            "feat",
            "trunk",
            "--date-override",
            &date,
            "--user-override",
            "tester",
        ]),
        "New branch:",
    );
    assert_eq!(feat, fossil_feat);
    same(&feat);
    shared.push(feat.clone());
    // A commit on the branch.
    ok(c.verb("update", &["feat"]));
    f(&["update", "feat"]);
    for root in [&c.root, &work] {
        std::fs::write(root.join("s"), b"feat one\n").unwrap();
    }
    let feat2 = named(&ok(shared_with(&c, &[], 4)), "Recorded shared check-in:");
    fcommit(4, &[]);
    same(&feat2);
    shared.push(feat2.clone());
    // A named fork of trunk, closed as it is made.
    ok(c.verb("update", &["trunk"]));
    f(&["update", "trunk"]);
    for root in [&c.root, &work] {
        std::fs::write(root.join("s"), b"fork one\n").unwrap();
    }
    let fork = named(
        &ok(shared_with(&c, &["--branch", "fork", "--close"], 5)),
        "Recorded shared check-in:",
    );
    fcommit(5, &["--branch", "fork", "--close"]);
    same(&fork);
    shared.push(fork.clone());
    // Reopen, a commit on the fork, and a close of the first branch.
    let mark = |verb: &str, name: &str, second: u32| {
        let gos = named(
            &ok(branch_at(&c, &[verb, name], second)),
            "Saved new control artifact ",
        );
        let date = fdate(second);
        let stock = named(
            &f(&[
                "branch",
                verb,
                name,
                "--date-override",
                &date,
                "--user-override",
                "tester",
            ]),
            "Saved new control artifact ",
        );
        let gos = gos.split(' ').next().unwrap().to_owned();
        assert_eq!(gos, stock.split(' ').next().unwrap());
        same(&gos);
    };
    mark("reopen", "fork", 6);
    ok(c.verb("update", &["fork"]));
    f(&["update", "fork"]);
    for root in [&c.root, &work] {
        std::fs::write(root.join("s"), b"fork two\n").unwrap();
    }
    let fork2 = named(&ok(shared_with(&c, &[], 7)), "Recorded shared check-in:");
    fcommit(7, &[]);
    same(&fork2);
    shared.push(fork2.clone());
    mark("close", "feat", 8);
    verified(&c);
    // A private branch from the closed leaf of feat, and a check-in of the private
    // line, stand beside the shared branches.
    ok(c.verb("update", &["feat"]));
    std::fs::write(c.root.join("s"), b"SECRET w\n").unwrap();
    std::fs::write(c.root.join("secret-path"), b"SECRET path\n").unwrap();
    ok(c.verb("add", &["--path", "secret-path"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "secret-path"]));
    let mut secret_flags = vec!["--branch", "secretw", "--comment", "SECRET w"];
    secret_flags.extend(
        commit_flags(9)
            .into_iter()
            .filter(|flag| *flag != "change" && *flag != "--comment"),
    );
    named(
        &ok(c.verb("commit", &secret_flags)),
        "Recorded private check-in:",
    );
    ok(c.verb("update", &["tip"]));
    std::fs::write(c.root.join("a"), b"SECRET a\n").unwrap();
    let mut line_flags = vec!["--comment", "SECRET line"];
    line_flags.extend(
        commit_flags(10)
            .into_iter()
            .filter(|flag| *flag != "change" && *flag != "--comment"),
    );
    named(
        &ok(c.verb("commit", &line_flags)),
        "Recorded private check-in:",
    );
    verified(&c);
    // A rebuild gives the same rows, apart from its time fudge of the shared check-in
    // that shares its date with its private check-in.
    let rebuilt = home.join("rebuilt.fossil");
    std::fs::copy(&c.repo, &rebuilt).unwrap();
    let rebuilt_text = rebuilt.to_str().unwrap().to_owned();
    fossil_ok(&binary, &home, &home, &["rebuild", &rebuilt_text]);
    fossil_ok(
        &binary,
        &home,
        &home,
        &[
            "sql",
            "-R",
            &rebuilt_text,
            "UPDATE event SET mtime=omtime WHERE omtime IS NOT NULL",
        ],
    );
    assert_eq!(native(&c.repo), native(&rebuilt));
    let integrity = fossil_ok(&binary, &home, &home, &["test-integrity", "-R", &repo_text]);
    assert!(integrity.contains(" 0 errors"), "{integrity}");
    // Stock Fossil opens a copy at each S, with the tree of gos v checkout.
    let copy = home.join("copy.fossil");
    std::fs::copy(&c.repo, &copy).unwrap();
    let copy_text = copy.to_str().unwrap().to_owned();
    for (index, hash) in shared.iter().enumerate() {
        let opened = home.join(format!("opened-{index}"));
        std::fs::create_dir(&opened).unwrap();
        fossil_ok(
            &binary,
            &home,
            &opened,
            &["open", &copy_text, hash, "--force"],
        );
        ok(c.verb("checkout", &[hash]));
        // The checkout keeps the private files of the private tip beside the S.
        let (own, kept): (
            std::collections::BTreeMap<_, _>,
            std::collections::BTreeMap<_, _>,
        ) = tree(&c.root)
            .into_iter()
            .partition(|(path, _)| path != "a" && path != "secret-path");
        assert_eq!(tree(&opened), own, "{hash}");
        assert!(
            kept.values().all(|bytes| bytes.starts_with(b"SECRET")),
            "{hash}"
        );
        fossil_ok(&binary, &home, &opened, &["close", "--force"]);
    }
    // Both forms of a stock clone hold every S and no private hash, path, branch name,
    // comment or phantom.
    let private_names = rows(
        &c.repo,
        "SELECT b.uuid FROM blob b JOIN private p ON p.rid=b.rid ORDER BY b.uuid",
    );
    let leaks = |clone: &Path| {
        let clone_text = clone.to_str().unwrap().to_owned();
        let names = rows(clone, "SELECT uuid FROM blob");
        for name in &private_names {
            assert!(!names.contains(name), "{name}");
        }
        for name in &shared {
            assert!(names.contains(name), "{name}");
        }
        for query in [
            "SELECT count(*) FROM private",
            "SELECT count(*) FROM phantom",
            "SELECT count(*) FROM tag WHERE tagname LIKE '%secret%' OR tagname LIKE '%gossil-private%'",
            "SELECT count(*) FROM tagxref WHERE value LIKE '%secret%'",
            "SELECT count(*) FROM event WHERE comment LIKE '%SECRET%' OR comment LIKE '%secret%'",
            "SELECT count(*) FROM filename WHERE name LIKE '%secret%'",
            "SELECT count(*) FROM sqlite_schema WHERE name LIKE 'g\\_%' ESCAPE '\\'",
        ] {
            assert_eq!(rows(clone, query), ["0"], "{query}");
        }
        let held = fossil_ok(
            &binary,
            &home,
            &home,
            &[
                "sql",
                "-R",
                &clone_text,
                "SELECT count(*) FROM blob WHERE CAST(content(uuid) AS TEXT) LIKE '%SECRET%' OR CAST(content(uuid) AS TEXT) LIKE '%secret%' OR CAST(content(uuid) AS TEXT) LIKE '%gossil-private%'",
            ],
        );
        assert_eq!(held.trim(), "0", "{held}");
        let bytes = std::fs::read(clone).unwrap();
        for name in private_names.iter().map(String::as_bytes).chain([
            &b"secretw"[..],
            b"secret-path",
            b"SECRET",
        ]) {
            assert!(
                !bytes.windows(name.len()).any(|window| window == name),
                "{}",
                String::from_utf8_lossy(name)
            );
        }
        // The closes and the reopen come with the clone.
        assert_eq!(
            rows(clone, "SELECT count(*) FROM event WHERE type='g'"),
            ["2"]
        );
        let integrity = fossil_ok(
            &binary,
            &home,
            &home,
            &["test-integrity", "-R", &clone_text],
        );
        assert!(integrity.contains(" 0 errors"), "{integrity}");
    };
    let plain = home.join("plain.fossil");
    fossil_ok(
        &binary,
        &home,
        &home,
        &["clone", &repo_text, plain.to_str().unwrap()],
    );
    leaks(&plain);
    let url = home.join("url.fossil");
    fossil_ok(
        &binary,
        &home,
        &home,
        &[
            "clone",
            &format!("file://{repo_text}"),
            url.to_str().unwrap(),
        ],
    );
    leaks(&url);
    // A push to the stock clone sends a later S of the fork and nothing private.
    fossil_ok(
        &binary,
        &home,
        &home,
        &["remote", "off", "-R", plain.to_str().unwrap()],
    );
    ok(c.verb("update", &["fork"]));
    std::fs::write(c.root.join("s"), b"fork three\n").unwrap();
    let later = named(&ok(shared_with(&c, &[], 11)), "Recorded shared check-in:");
    fossil_ok(
        &binary,
        &home,
        &home,
        &["push", plain.to_str().unwrap(), "-R", &repo_text, "--once"],
    );
    assert!(rows(&plain, "SELECT uuid FROM blob").contains(&later));
    leaks(&plain);
    verified(&c);
}

#[test]
/// A shared branch takes shared commits at its leaf, and each writes the next private
/// check-in beside its S. An update to an S of the branch keeps the private files, and
/// a private commit there includes the leaf of the branch.
fn a_shared_branch_takes_shared_commits() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let trunk = c.shared_tip();
    let line = c.private_tip();
    let line_tip = || {
        c.value("SELECT b.uuid FROM blob b JOIN leaf l ON l.rid=b.rid JOIN tagxref x ON x.rid=b.rid AND x.tagid=8 WHERE x.value GLOB 'gossil-private/*'")
    };
    // A dry run names the branch that it would publish, and writes nothing.
    let before = snapshot(&c);
    let dry = ok(branch_at(
        &c,
        &["new", "feat", "trunk", "--scope", "shared", "-n"],
        3,
    ));
    assert!(
        dry.starts_with("PUBLISH branch feat\nNew branch: "),
        "{dry}"
    );
    assert!(
        dry.ends_with("Dry-run mode: rolling back the new branch.\n"),
        "{dry}"
    );
    assert_eq!(snapshot(&c), before);
    let feat = named(
        &ok(branch_at(
            &c,
            &["new", "feat", "trunk", "--scope", "shared"],
            3,
        )),
        "New branch:",
    );
    let text = artifact(&c, &feat);
    assert_eq!(cards(&text, 'P'), vec![trunk.clone()]);
    assert!(
        text.contains("T *branch * feat\nT *sym-feat *\nT -sym-trunk *\n"),
        "{text}"
    );
    assert!(
        text.starts_with("C Create\\snew\\sbranch\\snamed\\s\"feat\"\n"),
        "{text}"
    );
    assert_eq!(
        c.value(&format!(
            "SELECT count(*) FROM private WHERE rid=(SELECT rid FROM blob WHERE uuid='{feat}')"
        )),
        "0"
    );
    // The checkout stays at the private line.
    assert_eq!(line_tip(), line);
    verified(&c);
    // An update to the branch keeps the private file.
    ok(c.verb("update", &["feat"]));
    assert_eq!(ok(c.branch(&["current"])), "feat\n");
    assert_eq!(std::fs::read(c.root.join("a")).unwrap(), b"private one\n");
    assert_eq!(c.value("SELECT combined_head FROM g_checkout"), line);
    verified(&c);
    // Each shared commit on the branch writes the next private check-in beside it.
    std::fs::write(c.root.join("s"), b"feat one\n").unwrap();
    let out = ok(shared_with(&c, &[], 4));
    let f2 = named(&out, "Recorded shared check-in:");
    let l2 = named(&out, "Recorded private check-in:");
    assert_eq!(cards(&artifact(&c, &f2), 'P'), vec![feat.clone()]);
    assert!(!artifact(&c, &f2).contains("\nT "));
    assert_eq!(cards(&artifact(&c, &l2), 'P'), vec![format!("{line} {f2}")]);
    std::fs::write(c.root.join("s"), b"feat two\n").unwrap();
    let out = ok(shared_with(&c, &[], 5));
    let f3 = named(&out, "Recorded shared check-in:");
    let l3 = named(&out, "Recorded private check-in:");
    assert_eq!(line_tip(), l3);
    verified(&c);
    // A private commit there writes an L that includes the leaf of the branch.
    std::fs::write(c.root.join("a"), b"private on feat\n").unwrap();
    let l4 = named(&ok(commit_with(&c, &[], 6)), "Recorded private check-in:");
    assert_eq!(cards(&artifact(&c, &l4), 'P'), vec![format!("{l3} {f3}")]);
    assert_eq!(ok(c.branch(&["current"])), "feat\n");
    verified(&c);
    // A shared commit at an older S of the branch would fork, and names the leaf.
    ok(c.verb("update", &[&f2]));
    assert_eq!(
        std::fs::read(c.root.join("a")).unwrap(),
        b"private on feat\n"
    );
    std::fs::write(c.root.join("s"), b"forked\n").unwrap();
    let error = refused(shared_with(&c, &[], 7), 1);
    assert!(
        error.contains(&format!("the tip of its shared branch \"feat\" is {f3}")),
        "{error}"
    );
    ok(c.verb("revert", &["--path", "s"]));
    // A plain update goes to the tip of the private line, whose S is the leaf.
    ok(c.verb("update", &[]));
    assert_eq!(c.value("SELECT shared_head FROM g_checkout"), f3);
    assert_eq!(c.value("SELECT combined_head FROM g_checkout"), l4);
    // A private branch from there starts at the private check-in, with the leaf of
    // the branch as its base.
    std::fs::write(c.root.join("s"), b"private on feat\n").unwrap();
    let w = named(
        &ok(commit_with(&c, &["--branch", "wip"], 7)),
        "Recorded private check-in:",
    );
    assert_eq!(cards(&artifact(&c, &w), 'P'), vec![format!("{l4} {f3}")]);
    verified(&c);
    // A shared commit back on trunk writes the next private check-in, which includes
    // the new S of trunk.
    ok(c.verb("update", &["trunk"]));
    assert_eq!(c.value("SELECT combined_head FROM g_checkout"), l4);
    std::fs::write(c.root.join("s"), b"trunk two\n").unwrap();
    let out = ok(shared_with(&c, &[], 8));
    let s2 = named(&out, "Recorded shared check-in:");
    let l5 = named(&out, "Recorded private check-in:");
    assert_eq!(cards(&artifact(&c, &s2), 'P'), vec![trunk.clone()]);
    assert_eq!(cards(&artifact(&c, &l5), 'P'), vec![format!("{l4} {s2}")]);
    assert_eq!(ok(c.branch(&["current"])), "trunk\n");
    verified(&c);
    let timeline = ok(c.verb("timeline", &[]));
    assert!(
        timeline.contains(&format!("\"hash\":\"{f3}\"")),
        "{timeline}"
    );
    assert!(timeline.contains("\"branch\":\"feat\""), "{timeline}");
}

#[test]
/// `commit --scope shared --branch` names a fork of any S, `--close` closes the new
/// check-in, and each refusal of the start, the close and a closed leaf exits 1.
fn a_shared_fork_takes_a_name_and_may_close() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let trunk = c.shared_tip();
    let line = c.private_tip();
    // From the private line a shared branch starts at the shared head, so with no
    // change it records nothing. A commit with no change may store new file times, so
    // the snapshot follows it.
    assert_eq!(
        ok(shared_with(&c, &["--branch", "fork"], 3)),
        "No changes\n"
    );
    let before = snapshot(&c);
    // --close of trunk and of the private line.
    let error = refused(commit_with(&c, &["--close"], 3), 1);
    assert!(
        error.contains("Gossil refuses to close the private line"),
        "{error}"
    );
    assert_eq!(snapshot(&c), before);
    ok(c.verb("update", &["trunk"]));
    std::fs::write(c.root.join("s"), b"fork one\n").unwrap();
    let error = refused(shared_with(&c, &["--close"], 3), 1);
    assert!(error.contains("Gossil refuses to close trunk"), "{error}");
    // A dry run names the branch first.
    let dry = ok(shared_with(&c, &["--branch", "fork", "-n"], 3));
    assert!(dry.starts_with("PUBLISH branch fork\nPUBLISH s\n"), "{dry}");
    let fork = named(
        &ok(shared_with(&c, &["--branch", "fork", "--close"], 3)),
        "Recorded shared check-in:",
    );
    let text = artifact(&c, &fork);
    assert_eq!(cards(&text, 'P'), vec![trunk.clone()]);
    assert!(
        text.contains("T *branch * fork\nT *sym-fork *\nT +closed *\nT -sym-trunk *\n"),
        "{text}"
    );
    verified(&c);
    let listed = ok(c.branch(&["list", "--closed"]));
    assert!(listed.contains("fork"), "{listed}");
    // A commit against the closed leaf is refused, and so is the name of its branch.
    std::fs::write(c.root.join("s"), b"fork two\n").unwrap();
    let before = snapshot(&c);
    let error = refused(shared_with(&c, &[], 4), 1);
    assert!(
        error.contains("cannot commit against a closed leaf")
            && error.contains("shared branch \"fork\""),
        "{error}"
    );
    let error = refused(shared_with(&c, &["--branch", "fork"], 4), 1);
    assert!(
        error.contains("is on the branch \"fork\" already"),
        "{error}"
    );
    assert_eq!(snapshot(&c), before);
    // A second fork of the same S, then the open name is refused.
    let fork2 = named(
        &ok(shared_with(&c, &["--branch", "other"], 4)),
        "Recorded shared check-in:",
    );
    assert!(artifact(&c, &fork2).contains("T -sym-fork *\n"));
    ok(c.verb("update", &["trunk"]));
    let error = refused(shared_with(&c, &["--branch", "other"], 5), 1);
    assert!(
        error.contains("an open branch named \"other\" already exists"),
        "{error}"
    );
    // A shared branch takes no name of the rules, and no basis of the private line.
    let error = refused(shared_with(&c, &["--branch", "trunk"], 5), 1);
    assert!(error.contains("is trunk"), "{error}");
    let error = refused(
        branch_at(&c, &["new", "x", &line, "--scope", "shared"], 5),
        1,
    );
    assert!(
        error.contains("a private check-in cannot carry a public name"),
        "{error}"
    );
    let error = refused(
        branch_at(&c, &["new", "other", "trunk", "--scope", "shared"], 5),
        1,
    );
    assert!(
        error.contains("an open branch named \"other\" already exists"),
        "{error}"
    );
    // A basis with a tag of stock Fossil is refused.
    c.tag("release", &trunk);
    let error = refused(
        branch_at(&c, &["new", "x", "trunk", "--scope", "shared"], 5),
        69,
    );
    assert!(error.contains("carries the tag \"sym-release\""), "{error}");
}

#[test]
/// A file of a shared branch other than `trunk` moves to the private scope: the new S
/// of the branch leaves it out, and the new private check-in keeps it.
fn a_shared_branch_takes_a_withdrawal() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let line = c.private_tip();
    let feat = named(
        &ok(branch_at(
            &c,
            &["new", "feat", "trunk", "--scope", "shared"],
            3,
        )),
        "New branch:",
    );
    ok(c.verb("update", &["feat"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "s"]));
    let out = ok(shared_with(&c, &[], 4));
    let f2 = named(&out, "Recorded shared check-in:");
    let l2 = named(&out, "Recorded private check-in:");
    let shared = artifact(&c, &f2);
    assert_eq!(cards(&shared, 'P'), vec![feat]);
    assert!(!shared.contains("\nF s "), "{shared}");
    let private = artifact(&c, &l2);
    assert_eq!(cards(&private, 'P'), vec![format!("{line} {f2}")]);
    assert!(private.contains("\nF s "), "{private}");
    assert_eq!(ok(c.branch(&["current"])), "feat\n");
    assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"shared one\n");
    verified(&c);
}

#[test]
/// `branch close` and `reopen` write a public control artifact for shared leaves and a
/// private one for private leaves, in one call. A check-in of trunk is refused, and an
/// older S of a branch is skipped.
fn close_and_reopen_of_both_scopes() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let trunk = c.shared_tip();
    let feat = named(
        &ok(branch_at(
            &c,
            &["new", "feat", "trunk", "--scope", "shared"],
            3,
        )),
        "New branch:",
    );
    ok(c.verb("update", &["feat"]));
    std::fs::write(c.root.join("s"), b"feat one\n").unwrap();
    named(&ok(shared_with(&c, &[], 4)), "Recorded shared check-in:");
    let wip = named(
        &ok(branch_at(&c, &["new", "wip", "trunk"], 5)),
        "New branch:",
    );
    let out = branch_at(&c, &["close", "feat", "wip", &feat], 6);
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        stdout.matches("Saved new control artifact").count(),
        2,
        "{stdout}"
    );
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains(&format!("Skipping non-leaf [{feat}] {feat}")),
    );
    let public = named(&stdout, "Saved new control artifact ");
    let public = public.split(' ').next().unwrap();
    let text = artifact(&c, public);
    assert!(!text.contains(&wip), "{text}");
    assert_eq!(
        c.value(&format!(
            "SELECT count(*) FROM private WHERE rid=(SELECT rid FROM blob WHERE uuid='{public}')"
        )),
        "0"
    );
    assert_eq!(
        c.value(&format!(
            "SELECT count(*) FROM g_public_receipt WHERE native_hash='{public}'"
        )),
        "1"
    );
    verified(&c);
    // trunk, and a check-in of trunk, are refused.
    let before = snapshot(&c);
    for name in ["trunk", trunk.as_str()] {
        let error = refused(branch_at(&c, &["close", name], 7), 1);
        assert!(error.contains("trunk"), "{name}: {error}");
    }
    assert_eq!(snapshot(&c), before);
    // A shared and a private branch may share a name, one in each scope.
    ok(branch_at(&c, &["reopen", "feat"], 7));
    ok(branch_at(&c, &["new", "feat", "trunk"], 8));
    verified(&c);
    let error = refused(
        branch_at(&c, &["new", "feat", "trunk", "--scope", "shared"], 9),
        1,
    );
    assert!(
        error.contains("an open branch named \"feat\" already exists"),
        "{error}"
    );
}

#[test]
/// Each changed row of a shared branch or of its close is refused by `verify`.
fn verify_refuses_changed_shared_branch_rows() {
    let fresh = || {
        let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
        ok(c.verb("update", &["trunk"]));
        std::fs::write(c.root.join("s"), b"fork\n").unwrap();
        let fork = named(
            &ok(shared_with(&c, &["--branch", "fork", "--close"], 3)),
            "Recorded shared check-in:",
        );
        verified(&c);
        (c, fork)
    };
    let refuses = |c: &Checkout, statement: &str| {
        sql(&c.repo, statement);
        let verify = c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]);
        assert!(!verify.status.success(), "{statement}");
    };
    // The row of the close card.
    let (c, fork) = fresh();
    refuses(
        &c,
        &format!(
            "UPDATE tagxref SET tagtype=0 WHERE tagid=9 AND rid=(SELECT rid FROM blob WHERE uuid='{fork}')"
        ),
    );
    // A scope row of an S.
    let (c, fork) = fresh();
    refuses(
        &c,
        &format!("INSERT INTO g_checkin_scope VALUES('{fork}','s','private')"),
    );
    // A public control artifact, with each row that `branch reopen` writes for it, is
    // admitted when it names a leaf of a shared branch, and refused when it names a
    // check-in of trunk.
    let public_control = |c: &Checkout, target: &str, card: &str, tagtype: u8| {
        let hash = put_control(
            c,
            &format!("D 2026-11-20T00:00:09\nT {card} {target}\nU tester\n"),
            "julianday('2026-11-20T00:00:09')",
            "tester",
            &format!(
                "Edit [{}|{}]: {}.",
                &target[..16],
                &target[..10],
                if tagtype == 1 {
                    "Mark \"Closed\""
                } else {
                    "Remove the \"Closed\" mark"
                }
            ),
        );
        sql(
            &c.repo,
            &format!(
                "DELETE FROM private WHERE rid=(SELECT rid FROM blob WHERE uuid='{hash}');
                 INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,julianday('now'),NULL,NULL);
                 UPDATE blob SET rcvid=(SELECT max(rcvid) FROM rcvfrom) WHERE uuid='{hash}';
                 INSERT INTO unclustered(rid) SELECT rid FROM blob WHERE uuid='{hash}';
                 INSERT INTO g_public_receipt(native_hash,validation_class,supporting_root) VALUES('{hash}','local-explicit-publication','{hash}');
                 REPLACE INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid)
                 SELECT 9,{tagtype},(SELECT rid FROM blob WHERE uuid='{hash}'),rid,NULL,julianday('2026-11-20T00:00:09'),rid FROM blob WHERE uuid='{target}';"
            ),
        );
        c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()])
    };
    let (c, fork) = fresh();
    let out = public_control(&c, &fork, "-closed", 0);
    assert!(out.status.success(), "{out:?}");
    let (c, _) = fresh();
    let trunk = c.value("SELECT b.uuid FROM blob b JOIN leaf l ON l.rid=b.rid JOIN tagxref x ON x.rid=b.rid AND x.tagid=8 WHERE x.value='trunk'");
    let out = public_control(&c, &trunk, "+closed", 1);
    assert!(!out.status.success(), "{out:?}");
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.contains("recording native projection differs"),
        "{error}"
    );
    // A later S of a shared branch whose parent has another branch.
    let (c, _) = fresh();
    ok(c.verb("update", &["trunk"]));
    std::fs::write(c.root.join("s"), b"feat\n").unwrap();
    let feat = named(
        &ok(shared_with(&c, &["--branch", "feat"], 4)),
        "Recorded shared check-in:",
    );
    std::fs::write(c.root.join("s"), b"feat two\n").unwrap();
    let later = named(&ok(shared_with(&c, &[], 5)), "Recorded shared check-in:");
    verified(&c);
    sql(
        &c.repo,
        &format!(
            "UPDATE tagxref SET value='other' WHERE tagid=8 AND rid=(SELECT rid FROM blob WHERE uuid='{later}')"
        ),
    );
    let error = refused(
        c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]),
        74,
    );
    assert!(
        error.contains("recording shared branch shape"),
        "{feat}: {error}"
    );
    // Two open leaves of one shared branch.
    let (c, fork) = fresh();
    ok(c.verb("update", &["trunk"]));
    std::fs::write(c.root.join("s"), b"fork again\n").unwrap();
    ok(shared_with(&c, &["--branch", "fork2"], 4));
    refuses(
        &c,
        &format!(
            "UPDATE tagxref SET tagtype=0 WHERE tagid=9 AND rid=(SELECT rid FROM blob WHERE uuid='{fork}'); UPDATE tagxref SET value='fork' WHERE tagid=8 AND value='fork2'"
        ),
    );
    let error = refused(c.verb("timeline", &[]), 1);
    assert!(
        error.contains("recording shared branch \"fork\" has two open leaves"),
        "{error}"
    );
}

#[test]
/// A fork of a line of a private branch names the leaf of that line, and says that it
/// is closed, when a second line of the name stands beside it. That leaf cannot be
/// reopened while the other line is open, so the refusal names the open leaf.
fn a_fork_names_the_leaf_of_its_own_line() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("a"), b"one\n").unwrap();
    let w1 = named(
        &ok(commit_with(&c, &["--branch", "feat"], 3)),
        "Recorded private check-in:",
    );
    std::fs::write(c.root.join("a"), b"two\n").unwrap();
    let w2 = named(&ok(commit_with(&c, &[], 4)), "Recorded private check-in:");
    ok(branch_at(&c, &["close", "feat"], 5));
    let other = named(
        &ok(branch_at(&c, &["new", "feat", "trunk"], 6)),
        "New branch:",
    );
    ok(c.verb("update", &[&w1]));
    std::fs::write(c.root.join("a"), b"three\n").unwrap();
    let error = refused(commit_with(&c, &[], 7), 1);
    assert!(
        error.contains(&format!(
            "the leaf of its private branch \"feat\" is {w2}, which is closed"
        )),
        "{error}"
    );
    assert!(
        error.contains(&format!(
            "another line of that name is open at {other}, so that leaf cannot be reopened. Run gos v update {other}"
        )),
        "{error}"
    );
    assert!(!error.contains("Reopen it"), "{error}");
}

#[test]
/// A commit behind the closed leaf of the only line of its name names the reopen of
/// that leaf.
fn a_fork_behind_a_closed_leaf_names_the_reopen() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("a"), b"one\n").unwrap();
    let w1 = named(
        &ok(commit_with(&c, &["--branch", "feat"], 3)),
        "Recorded private check-in:",
    );
    std::fs::write(c.root.join("a"), b"two\n").unwrap();
    let w2 = named(&ok(commit_with(&c, &[], 4)), "Recorded private check-in:");
    ok(branch_at(&c, &["close", "feat"], 5));
    ok(c.verb("update", &[&w1]));
    std::fs::write(c.root.join("a"), b"three\n").unwrap();
    let before = snapshot(&c);
    let error = refused(commit_with(&c, &[], 6), 1);
    assert!(
        error.contains(&format!(
            "the leaf of its private branch \"feat\" is {w2}, which is closed. Reopen it with gos v branch reopen {w2}"
        )),
        "{error}"
    );
    assert_eq!(snapshot(&c), before);
}

#[test]
/// A change of scope on a private branch names a plain commit, which records it there.
fn a_scope_move_on_a_branch_names_a_plain_commit() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("n"), b"new\n").unwrap();
    ok(c.verb("add", &["--path", "n"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "n"]));
    ok(commit_with(&c, &["--branch", "x"], 3));
    ok(c.verb("scope", &["--scope", "private", "--path", "n"]));
    let error = refused(c.verb("update", &["trunk"]), 1);
    assert!(error.contains("SCOPE    n (shared>private)"), "{error}");
    assert!(
        error.contains(
            "Record each change of scope with gos v commit, which records it on the private branch"
        ),
        "{error}"
    );
    assert!(!error.contains("--scope shared"), "{error}");
    // The plain commit records the move.
    ok(commit_with(&c, &[], 4));
    ok(c.verb("update", &["trunk"]));
    verified(&c);
}

#[test]
/// `--close` closes a new private branch, or the next check-in of an open one, and a
/// commit with `--close` and no change records nothing.
fn close_on_a_private_commit() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("a"), b"one\n").unwrap();
    let w1 = named(
        &ok(commit_with(&c, &["--branch", "x"], 3)),
        "Recorded private check-in:",
    );
    // A commit with no change may store the new time of a file that it read, so the
    // count of check-ins and tags shows that it recorded nothing.
    let counts = "SELECT (SELECT count(*) FROM event)||'/'||(SELECT count(*) FROM tagxref)";
    let before = c.value(counts);
    let out = ok(commit_with(&c, &["--close"], 4));
    assert!(out.contains("No changes"), "{out}");
    assert_eq!(c.value(counts), before);
    std::fs::write(c.root.join("a"), b"two\n").unwrap();
    let before = snapshot(&c);
    let out = commit_with(&c, &["--close", "-n"], 4);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(snapshot(&c), before);
    let w2 = named(
        &ok(commit_with(&c, &["--close"], 4)),
        "Recorded private check-in:",
    );
    let text = artifact(&c, &w2);
    assert_eq!(cards(&text, 'P')[0].split(' ').next().unwrap(), w1);
    assert!(text.contains("T +closed *\n"), "{text}");
    verified(&c);
    let error = refused(commit_with(&c, &[], 5), 1);
    assert!(
        error.contains("cannot commit against a closed leaf"),
        "{error}"
    );
    ok(c.verb("update", &["tip"]));
    std::fs::write(c.root.join("a"), b"three\n").unwrap();
    let w3 = named(
        &ok(commit_with(&c, &["--branch", "y", "--close"], 5)),
        "Recorded private check-in:",
    );
    assert!(artifact(&c, &w3).contains("T *branch * y\nT *sym-y *\nT +closed *\n"));
    verified(&c);
}

#[test]
/// A shared branch from the root cancels `trunk`, and a reopen of a check-in that
/// `--close` closed replaces the row of its card, and both verify.
fn a_shared_branch_from_the_root_and_a_reopen_of_a_closed_fork() {
    let b = Checkout::bare(env!("CARGO_BIN_EXE_gos"), "v");
    let root = b.shared_tip();
    std::fs::write(b.root.join("s"), b"from the root\n").unwrap();
    ok(b.verb("add", &["--path", "s"]));
    ok(b.verb("scope", &["--scope", "shared", "--path", "s"]));
    let fork = named(
        &ok(shared_with(&b, &["--branch", "early", "--close"], 1)),
        "Recorded shared check-in:",
    );
    let text = artifact(&b, &fork);
    assert_eq!(cards(&text, 'P'), vec![root]);
    assert!(text.contains("T +closed *\nT -sym-trunk *\n"), "{text}");
    verified(&b);
    ok(branch_at(&b, &["reopen", "early"], 2));
    verified(&b);
    std::fs::write(b.root.join("s"), b"later\n").unwrap();
    named(&ok(shared_with(&b, &[], 3)), "Recorded shared check-in:");
    verified(&b);
}

#[test]
/// A shared branch may start at a shared check-in that is not a tip, of trunk or of
/// another shared branch, by a commit there or by `branch new`. Its P card names that
/// check-in, its cancel names the branch of that check-in, and its files are those of
/// the check-in with the change.
fn a_shared_branch_from_an_older_shared_check_in() {
    let b = Checkout::bare(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(b.root.join("s"), b"one\n").unwrap();
    std::fs::write(b.root.join("t"), b"keep\n").unwrap();
    ok(b.verb("add", &["--path", "s", "--path", "t"]));
    ok(b.verb(
        "scope",
        &["--scope", "shared", "--path", "s", "--path", "t"],
    ));
    let s1 = named(&ok(shared_with(&b, &[], 1)), "Recorded shared check-in:");
    std::fs::write(b.root.join("s"), b"two\n").unwrap();
    let s2 = named(&ok(shared_with(&b, &[], 2)), "Recorded shared check-in:");
    let file = |hash: &str, path: &str| {
        cards(&artifact(&b, hash), 'F')
            .into_iter()
            .find(|card| card.starts_with(&format!("{path} ")))
            .unwrap()
    };
    let check = |hash: &str, parent: &str, cancel: &str| {
        let text = artifact(&b, hash);
        assert_eq!(cards(&text, 'P'), vec![parent.to_owned()], "{text}");
        assert!(text.contains(&format!("T -sym-{cancel} *\n")), "{text}");
        assert_eq!(file(hash, "t"), file(parent, "t"));
    };
    // A commit at the older S of trunk.
    ok(b.verb("update", &[&s1]));
    std::fs::write(b.root.join("s"), b"fork\n").unwrap();
    let fork = named(
        &ok(shared_with(&b, &["--branch", "fork"], 3)),
        "Recorded shared check-in:",
    );
    check(&fork, &s1, "trunk");
    assert_ne!(file(&fork, "s"), file(&s1, "s"));
    assert_ne!(file(&fork, "s"), file(&s2, "s"));
    verified(&b);
    // branch new at the older S of trunk.
    let made = named(
        &ok(branch_at(&b, &["new", "made", &s1, "--scope", "shared"], 4)),
        "New branch:",
    );
    check(&made, &s1, "trunk");
    assert_eq!(file(&made, "s"), file(&s1, "s"));
    verified(&b);
    // A commit, and branch new, at an older S of a shared branch.
    std::fs::write(b.root.join("s"), b"fork two\n").unwrap();
    named(&ok(shared_with(&b, &[], 5)), "Recorded shared check-in:");
    ok(b.verb("update", &[&fork]));
    std::fs::write(b.root.join("s"), b"fork of fork\n").unwrap();
    let deeper = named(
        &ok(shared_with(&b, &["--branch", "deeper"], 6)),
        "Recorded shared check-in:",
    );
    check(&deeper, &fork, "fork");
    let again = named(
        &ok(branch_at(
            &b,
            &["new", "again", &fork, "--scope", "shared"],
            7,
        )),
        "New branch:",
    );
    check(&again, &fork, "fork");
    assert_eq!(file(&again, "s"), file(&fork, "s"));
    verified(&b);
}

#[test]
/// With no private line, a private commit at an S of a shared branch writes the first
/// private check-in there. It names that S as its only parent and cancels the branch of
/// that S, as `fossil commit --private --branch` does.
fn the_first_private_check_in_on_a_shared_branch() {
    let c = Checkout::bare(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("s"), b"shared one\n").unwrap();
    ok(c.verb("add", &["--path", "s"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "s"]));
    c.commit("shared", 1);
    let release = named(
        &ok(branch_at(
            &c,
            &["new", "release-1", "trunk", "--scope", "shared"],
            2,
        )),
        "New branch:",
    );
    ok(c.verb("update", &["release-1"]));
    std::fs::write(c.root.join("p"), b"private\n").unwrap();
    ok(c.verb("add", &["--path", "p"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "p"]));
    let l1 = named(&ok(commit_with(&c, &[], 3)), "Recorded private check-in:");
    let text = artifact(&c, &l1);
    assert_eq!(cards(&text, 'P'), vec![release.clone()]);
    let line = c.line();
    assert!(
        text.contains(&format!(
            "T *branch * {line}\nT *sym-{line} *\nT -sym-release-1 *\n"
        )),
        "{text}"
    );
    assert_eq!(ok(c.branch(&["current"])), "release-1\n");
    verified(&c);
    // A shared commit on the branch writes the next private check-in, which keeps
    // the private file and includes the new S.
    std::fs::write(c.root.join("s"), b"release two\n").unwrap();
    let out = ok(shared_with(&c, &[], 4));
    let r2 = named(&out, "Recorded shared check-in:");
    let l2 = named(&out, "Recorded private check-in:");
    assert_eq!(cards(&artifact(&c, &r2), 'P'), vec![release]);
    let text = artifact(&c, &l2);
    assert_eq!(cards(&text, 'P'), vec![format!("{l1} {r2}")]);
    assert!(text.contains("T -sym-trunk *\n"), "{text}");
    verified(&c);
}

#[test]
/// Plain `update` never changes the shared branch of the checkout, and never goes back
/// to an older private check-in. It goes to the tip of the private line when the S of
/// that tip is on the branch, and otherwise to the leaf of the branch, beside the tip.
fn plain_update_stays_on_its_shared_branch() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let trunk = c.shared_tip();
    let l1 = c.private_tip();
    let f1 = named(
        &ok(branch_at(
            &c,
            &["new", "feat", "trunk", "--scope", "shared"],
            3,
        )),
        "New branch:",
    );
    ok(c.verb("update", &["feat"]));
    std::fs::write(c.root.join("s"), b"feat two\n").unwrap();
    let out = ok(shared_with(&c, &[], 4));
    let f2 = named(&out, "Recorded shared check-in:");
    let l2 = named(&out, "Recorded private check-in:");
    let heads = || {
        (
            c.value("SELECT shared_head FROM g_checkout"),
            c.value("SELECT combined_head FROM g_checkout"),
        )
    };
    // From an older S of the branch, plain update goes to the tip, whose S is the leaf.
    ok(c.verb("update", &[&f1]));
    assert_eq!(heads(), (f1.clone(), l2.clone()));
    assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"shared one\n");
    ok(c.verb("update", &[]));
    assert_eq!(heads(), (f2.clone(), l2.clone()));
    assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"feat two\n");
    // At the private tip, whose S is the leaf of the branch, plain update stays there,
    // also after a private commit, and from an older L of the branch it goes to the tip.
    let out = ok(c.verb("update", &[]));
    assert!(out.ends_with("Already up-to-date.\n"), "{out}");
    assert_eq!(heads(), (f2.clone(), l2.clone()));
    assert_eq!(ok(c.branch(&["current"])), "feat\n");
    std::fs::write(c.root.join("a"), b"private on feat\n").unwrap();
    let l2b = named(&ok(commit_with(&c, &[], 5)), "Recorded private check-in:");
    let out = ok(c.verb("update", &[]));
    assert!(out.ends_with("Already up-to-date.\n"), "{out}");
    assert_eq!(heads(), (f2.clone(), l2b.clone()));
    assert_eq!(ok(c.branch(&["current"])), "feat\n");
    ok(c.verb("update", &[&l2]));
    assert_eq!(heads(), (f2.clone(), l2.clone()));
    ok(c.verb("update", &[]));
    assert_eq!(heads(), (f2.clone(), l2b.clone()));
    assert_eq!(ok(c.branch(&["current"])), "feat\n");
    let l2 = l2b;
    // On trunk, the S of the tip is on another branch, so plain update stays at the
    // leaf of trunk beside the tip, and never goes back to l1, the older L on trunk.
    ok(c.verb("update", &["trunk"]));
    assert_eq!(heads(), (trunk.clone(), l2.clone()));
    let out = ok(c.verb("update", &[]));
    assert!(out.ends_with("Already up-to-date.\n"), "{out}");
    assert_eq!(heads(), (trunk.clone(), l2.clone()));
    assert_ne!(heads().1, l1);
    assert_eq!(
        std::fs::read(c.root.join("a")).unwrap(),
        b"private on feat\n"
    );
    assert_eq!(ok(c.branch(&["current"])), "trunk\n");
    verified(&c);
    // A private commit there moves the private line back to trunk.
    std::fs::write(c.root.join("a"), b"private on trunk\n").unwrap();
    let l3 = named(&ok(commit_with(&c, &[], 6)), "Recorded private check-in:");
    assert_eq!(
        cards(&artifact(&c, &l3), 'P'),
        vec![format!("{l2} {trunk}")]
    );
    ok(c.verb("update", &[]));
    assert_eq!(heads(), (trunk, l3));
    verified(&c);
}

#[test]
/// `commit --branch` at a carried pair starts a private branch whose first check-in
/// follows the private check-in and takes the shared head as its base, with the tree
/// of the checkout.
fn a_private_branch_from_a_carried_pair_follows_its_private_check_in() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let s1 = c.shared_tip();
    std::fs::write(c.root.join("s"), b"shared two\n").unwrap();
    let out = ok(shared_with(&c, &[], 3));
    let l2 = named(&out, "Recorded private check-in:");
    ok(c.verb("update", &[&s1]));
    assert_eq!((c.shared_tip(), c.private_tip()), (s1.clone(), l2.clone()));
    std::fs::write(c.root.join("s"), b"on wip\n").unwrap();
    let w1 = named(
        &ok(commit_with(&c, &["--branch", "wip"], 4)),
        "Recorded private check-in:",
    );
    let text = artifact(&c, &w1);
    assert_eq!(cards(&text, 'P'), vec![format!("{l2} {s1}")]);
    let line = c.value(&format!(
        "SELECT substr(value,1) FROM tagxref WHERE tagid=8 AND rid=(SELECT rid FROM blob WHERE uuid='{l2}')"
    ));
    assert!(
        cards(&text, 'T').contains(&format!("-sym-{line} *")),
        "{text}"
    );
    assert!(
        cards(&text, 'F').iter().any(|card| card.starts_with("a ")),
        "{text}"
    );
    assert_eq!(ok(c.branch(&["current"])), "wip\n");
    verified(&c);
    ok(c.verb("update", &["trunk"]));
    ok(c.verb("update", &["wip"]));
    assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"on wip\n");
    assert_eq!(std::fs::read(c.root.join("a")).unwrap(), b"private one\n");
    verified(&c);
}

#[test]
/// Plain update at the leaf of a shared branch beside a private tip whose S is on
/// trunk stays on that branch, and from an older private check-in on trunk, when the
/// S of the private tip is on another branch, it goes to the leaf of trunk with the
/// private files of the tip.
fn plain_update_keeps_the_branch_and_the_private_tip() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let s1 = c.shared_tip();
    let l2 = c.private_tip();
    let heads = || (c.shared_tip(), c.private_tip());
    ok(branch_at(
        &c,
        &["new", "feat", "trunk", "--scope", "shared"],
        3,
    ));
    ok(c.verb("update", &["feat"]));
    std::fs::write(c.root.join("s"), b"feat two\n").unwrap();
    let f2 = named(&ok(shared_with(&c, &[], 4)), "Recorded shared check-in:");
    ok(c.verb("update", &["trunk"]));
    std::fs::write(c.root.join("a"), b"private three\n").unwrap();
    let l3 = named(&ok(commit_with(&c, &[], 5)), "Recorded private check-in:");
    assert_eq!(heads(), (s1.clone(), l3.clone()));
    // At the leaf of feat beside l3, whose S is on trunk, plain update stays on feat.
    ok(c.verb("update", &["feat"]));
    assert_eq!(heads(), (f2.clone(), l3.clone()));
    let out = ok(c.verb("update", &[]));
    assert!(out.ends_with("Already up-to-date.\n"), "{out}");
    assert_eq!(heads(), (f2.clone(), l3.clone()));
    assert_eq!(ok(c.branch(&["current"])), "feat\n");
    assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"feat two\n");
    // A private commit there makes a tip whose S is on feat. From the older l2 on
    // trunk, plain update goes to the leaf of trunk and keeps the private files of the
    // tip, never those of l2.
    std::fs::write(c.root.join("a"), b"private four\n").unwrap();
    let l4 = named(&ok(commit_with(&c, &[], 6)), "Recorded private check-in:");
    ok(c.verb("update", &[&l2]));
    assert_eq!(heads(), (s1.clone(), l2.clone()));
    assert_eq!(std::fs::read(c.root.join("a")).unwrap(), b"private one\n");
    ok(c.verb("update", &[]));
    assert_eq!(heads(), (s1.clone(), l4.clone()));
    assert_eq!(std::fs::read(c.root.join("a")).unwrap(), b"private four\n");
    assert_eq!(ok(c.branch(&["current"])), "trunk\n");
    // `--latest` names the tip, l4 beside f2, where plain update stays on trunk.
    for verb in ["update", "checkout"] {
        ok(c.verb("update", &[&l2]));
        ok(c.verb(verb, &["--latest"]));
        assert_eq!(heads(), (f2.clone(), l4.clone()), "{verb}");
        assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"feat two\n");
    }
    verified(&c);
}

#[test]
/// A private branch whose first check-in names a shared check-in of the shared branch
/// of the same name as its base is refused by name, before any write, from a carried
/// pair, from a private check-in and through `branch new`. Another name is taken.
fn a_private_branch_never_takes_the_name_of_the_branch_of_its_base() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let f1 = named(
        &ok(branch_at(
            &c,
            &["new", "fix", "trunk", "--scope", "shared"],
            3,
        )),
        "New branch:",
    );
    ok(c.verb("update", &["fix"]));
    std::fs::write(c.root.join("a"), b"private on fix\n").unwrap();
    let refusal = format!("the shared check-in {f1} is on the shared branch \"fix\"");
    // From the carried pair of f1 and the private tip.
    let before = snapshot(&c);
    let error = refused(commit_with(&c, &["--branch", "fix"], 4), 1);
    assert!(error.contains(&refusal), "{error}");
    assert_eq!(snapshot(&c), before);
    // From a private check-in that includes f1.
    let l3 = named(&ok(commit_with(&c, &[], 5)), "Recorded private check-in:");
    std::fs::write(c.root.join("a"), b"private again\n").unwrap();
    let before = snapshot(&c);
    let error = refused(commit_with(&c, &["--branch", "fix"], 6), 1);
    assert!(error.contains(&refusal), "{error}");
    let error = refused(branch_at(&c, &["new", "fix", &l3], 6), 1);
    assert!(error.contains(&refusal), "{error}");
    assert_eq!(snapshot(&c), before);
    // Another name starts the branch.
    let w1 = named(
        &ok(commit_with(&c, &["--branch", "fix-private"], 7)),
        "Recorded private check-in:",
    );
    assert_eq!(cards(&artifact(&c, &w1), 'P'), vec![format!("{l3} {f1}")]);
    verified(&c);
}

#[test]
/// A change of scope and a pending private addition at the leaf of a shared branch
/// block an update, and the way out that the refusal names works there.
fn the_way_out_of_an_update_works_on_a_shared_branch() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    ok(branch_at(
        &c,
        &["new", "feat", "trunk", "--scope", "shared"],
        3,
    ));
    ok(c.verb("update", &["feat"]));
    // A move of a shared file to the private scope.
    ok(c.verb("scope", &["--scope", "private", "--path", "s"]));
    let before = snapshot(&c);
    let error = refused(c.verb("update", &["trunk"]), 1);
    assert!(error.contains("  SCOPE    s (shared>private)"), "{error}");
    assert!(error.contains("gos v commit --scope shared"), "{error}");
    assert_eq!(snapshot(&c), before);
    ok(shared_with(&c, &[], 4));
    verified(&c);
    // A pending private addition.
    std::fs::write(c.root.join("n"), b"new\n").unwrap();
    ok(c.verb("add", &["--path", "n"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "n"]));
    let error = refused(c.verb("update", &["trunk"]), 1);
    assert!(error.contains("gos v commit"), "{error}");
    ok(commit_with(&c, &[], 5));
    assert_eq!(ok(c.branch(&["current"])), "feat\n");
    verified(&c);
}

#[test]
/// `--close` with no branch names the line that it would close: the private line for a
/// private commit, though no private line exists yet, and `trunk` for a shared one.
fn close_names_the_line_with_no_private_line() {
    let c = Checkout::bare(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("s"), b"shared one\n").unwrap();
    ok(c.verb("add", &["--path", "s"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "s"]));
    c.commit("shared", 1);
    std::fs::write(c.root.join("p"), b"private\n").unwrap();
    ok(c.verb("add", &["--path", "p"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "p"]));
    let before = snapshot(&c);
    let error = refused(commit_with(&c, &["--close"], 2), 1);
    assert!(
        error.starts_with("Gossil refuses to close the private line"),
        "{error}"
    );
    std::fs::write(c.root.join("s"), b"shared two\n").unwrap();
    let error = refused(shared_with(&c, &["--close"], 2), 1);
    assert!(
        error.starts_with("Gossil refuses to close trunk"),
        "{error}"
    );
    assert_eq!(snapshot(&c), before);
}

#[test]
/// A commit at a closed leaf names the open leaf of another line of the name, which a
/// reopen would skip. When every line of the name is closed, it names the leaf by hash.
fn a_closed_leaf_names_the_open_line_of_its_name() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("a"), b"one\n").unwrap();
    let w1 = named(
        &ok(commit_with(&c, &["--branch", "feat"], 3)),
        "Recorded private check-in:",
    );
    ok(branch_at(&c, &["close", "feat"], 4));
    let other = named(
        &ok(branch_at(&c, &["new", "feat", "trunk"], 5)),
        "New branch:",
    );
    ok(c.verb("update", &[&w1]));
    std::fs::write(c.root.join("a"), b"two\n").unwrap();
    let before = snapshot(&c);
    let error = refused(commit_with(&c, &[], 6), 1);
    assert!(
        error.contains(&format!(
            "cannot commit against a closed leaf: {w1} is the closed leaf of the private branch \"feat\". Another line of that name is open at {other}, so this leaf cannot be reopened. Run gos v update {other} to commit on that line, or start a new branch with --branch NAME"
        )),
        "{error}"
    );
    assert_eq!(snapshot(&c), before);
    // With the other line closed too, the reopen names the leaf by its hash.
    ok(c.verb("revert", &[]));
    ok(branch_at(&c, &["close", &other], 6));
    std::fs::write(c.root.join("a"), b"two\n").unwrap();
    let error = refused(commit_with(&c, &[], 7), 1);
    assert!(
        error.contains(&format!("Reopen it with gos v branch reopen {w1}, or")),
        "{error}"
    );
    ok(c.verb("revert", &[]));
    ok(branch_at(&c, &["reopen", &w1], 7));
    std::fs::write(c.root.join("a"), b"two\n").unwrap();
    ok(commit_with(&c, &[], 8));
    verified(&c);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just branch-oracle"]
/// The private line on a shared branch other than `trunk`, compared with the pinned
/// Fossil on one history.
///
/// The test checks result 7 of the branch and tag amendment, with results 2, 4 and 5:
///
/// - The first L on `release-1` equals the manifest of `fossil commit --private --branch
///   gossil-private/<server-code>` from the same S.
/// - The history moves the private line to `trunk` and back, with a shared commit on
///   each branch. A `fossil open` of a copy at each L gives the tree of `gos v checkout`.
/// - A `fossil rebuild` of a copy gives the same native rows.
/// - Both forms of a stock clone hold every S and no private hash, path, branch name or
///   comment, and a push sends a later S and nothing private.
fn stock_fossil_matches_the_private_line_on_shared_branches() {
    let binary = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let c = Checkout::bare(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("s"), b"shared one\n").unwrap();
    ok(c.verb("add", &["--path", "s"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "s"]));
    c.commit("shared", 1);
    let trunk = c.shared_tip();
    let release = named(
        &ok(branch_at(
            &c,
            &["new", "release-1", "trunk", "--scope", "shared"],
            2,
        )),
        "New branch:",
    );
    let home = c.home.clone();
    let repo_text = c.repo.to_str().unwrap().to_owned();
    let frepo = home.join("fossil.repo");
    std::fs::copy(&c.repo, &frepo).unwrap();
    let frepo_text = frepo.to_str().unwrap().to_owned();
    let work = home.join("fossil-work");
    std::fs::create_dir(&work).unwrap();
    fossil_ok(
        &binary,
        &home,
        &work,
        &["open", &frepo_text, &release, "--force"],
    );
    fossil_ok(&binary, &home, &work, &["settings", "repo-cksum", "0"]);
    fossil_ok(&binary, &home, &work, &["settings", "autosync", "0"]);
    // The first L on release-1, in gos and in Fossil.
    ok(c.verb("update", &["release-1"]));
    for root in [&c.root, &work] {
        std::fs::write(root.join("secret-p"), b"SECRET p\n").unwrap();
    }
    ok(c.verb("add", &["--path", "secret-p"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "secret-p"]));
    let mut flags = vec!["--comment", "SECRET line"];
    flags.extend(
        commit_flags(3)
            .into_iter()
            .filter(|flag| *flag != "change" && *flag != "--comment"),
    );
    let l1 = named(&ok(c.verb("commit", &flags)), "Recorded private check-in:");
    let line = c.line();
    fossil_ok(&binary, &home, &work, &["add", "secret-p"]);
    let stock = named(
        &fossil_ok(
            &binary,
            &home,
            &work,
            &[
                "commit",
                "-m",
                "SECRET line",
                "--user-override",
                "tester",
                "--no-warnings",
                "--hash",
                "--date-override",
                "2026-11-20 00:00:03",
                "--private",
                "--branch",
                &line,
            ],
        ),
        "New_Version:",
    );
    assert_eq!(l1, stock);
    assert_eq!(
        fossil_ok(&binary, &home, &home, &["artifact", &l1, "-R", &repo_text]),
        fossil_ok(&binary, &home, &home, &["artifact", &l1, "-R", &frepo_text]),
    );
    verified(&c);
    // The private line moves to trunk, takes a shared commit there, and moves back to
    // release-1 for a shared commit there.
    let mut lines = vec![l1.clone()];
    let mut shared = vec![trunk.clone(), release.clone()];
    ok(c.verb("update", &["trunk"]));
    std::fs::write(c.root.join("secret-p"), b"SECRET p on trunk\n").unwrap();
    let mut flags = vec!["--comment", "SECRET two"];
    flags.extend(
        commit_flags(4)
            .into_iter()
            .filter(|flag| *flag != "change" && *flag != "--comment"),
    );
    lines.push(named(
        &ok(c.verb("commit", &flags)),
        "Recorded private check-in:",
    ));
    std::fs::write(c.root.join("s"), b"trunk two\n").unwrap();
    let out = ok(shared_with(&c, &[], 5));
    shared.push(named(&out, "Recorded shared check-in:"));
    lines.push(named(&out, "Recorded private check-in:"));
    ok(c.verb("update", &["release-1"]));
    assert_eq!(
        std::fs::read(c.root.join("secret-p")).unwrap(),
        b"SECRET p on trunk\n"
    );
    std::fs::write(c.root.join("s"), b"release two\n").unwrap();
    let out = ok(shared_with(&c, &[], 6));
    shared.push(named(&out, "Recorded shared check-in:"));
    lines.push(named(&out, "Recorded private check-in:"));
    assert_eq!(ok(c.branch(&["current"])), "release-1\n");
    verified(&c);
    // A rebuild gives the same rows, apart from its time fudge of a shared check-in
    // that shares its date with its private check-in.
    let rebuilt = home.join("rebuilt.fossil");
    std::fs::copy(&c.repo, &rebuilt).unwrap();
    let rebuilt_text = rebuilt.to_str().unwrap().to_owned();
    fossil_ok(&binary, &home, &home, &["rebuild", &rebuilt_text]);
    fossil_ok(
        &binary,
        &home,
        &home,
        &[
            "sql",
            "-R",
            &rebuilt_text,
            "UPDATE event SET mtime=omtime WHERE omtime IS NOT NULL",
        ],
    );
    assert_eq!(native(&c.repo), native(&rebuilt));
    let integrity = fossil_ok(&binary, &home, &home, &["test-integrity", "-R", &repo_text]);
    assert!(integrity.contains(" 0 errors"), "{integrity}");
    // Stock Fossil opens a copy at each L and each S with the tree of gos v checkout.
    let copy = home.join("copy.fossil");
    std::fs::copy(&c.repo, &copy).unwrap();
    let copy_text = copy.to_str().unwrap().to_owned();
    for (index, hash) in lines.iter().enumerate() {
        let opened = home.join(format!("opened-{index}"));
        std::fs::create_dir(&opened).unwrap();
        fossil_ok(
            &binary,
            &home,
            &opened,
            &["open", &copy_text, hash, "--force"],
        );
        ok(c.verb("checkout", &[hash]));
        assert_eq!(tree(&opened), tree(&c.root), "{hash}");
        fossil_ok(&binary, &home, &opened, &["close", "--force"]);
    }
    // Both forms of a stock clone hold every S and no private content.
    let private_names = rows(
        &c.repo,
        "SELECT b.uuid FROM blob b JOIN private p ON p.rid=b.rid ORDER BY b.uuid",
    );
    for hash in &lines {
        assert!(private_names.contains(hash), "{hash}");
    }
    let leaks = |clone: &Path, shared: &[String]| {
        let clone_text = clone.to_str().unwrap().to_owned();
        let names = rows(clone, "SELECT uuid FROM blob");
        for name in &private_names {
            assert!(!names.contains(name), "{name}");
        }
        for name in shared {
            assert!(names.contains(name), "{name}");
        }
        for query in [
            "SELECT count(*) FROM private",
            "SELECT count(*) FROM phantom",
            "SELECT count(*) FROM tag WHERE tagname LIKE '%secret%' OR tagname LIKE '%gossil-private%'",
            "SELECT count(*) FROM tagxref WHERE value LIKE '%secret%' OR value LIKE '%gossil-private%'",
            "SELECT count(*) FROM event WHERE comment LIKE '%SECRET%' OR comment LIKE '%secret%'",
            "SELECT count(*) FROM filename WHERE name LIKE '%secret%'",
            "SELECT count(*) FROM sqlite_schema WHERE name LIKE 'g\\_%' ESCAPE '\\'",
        ] {
            assert_eq!(rows(clone, query), ["0"], "{query}");
        }
        let held = fossil_ok(
            &binary,
            &home,
            &home,
            &[
                "sql",
                "-R",
                &clone_text,
                "SELECT count(*) FROM blob WHERE CAST(content(uuid) AS TEXT) LIKE '%SECRET%' OR CAST(content(uuid) AS TEXT) LIKE '%secret%' OR CAST(content(uuid) AS TEXT) LIKE '%gossil-private%'",
            ],
        );
        assert_eq!(held.trim(), "0", "{held}");
        let bytes = std::fs::read(clone).unwrap();
        for name in private_names.iter().map(String::as_bytes).chain([
            &b"secret-p"[..],
            b"SECRET",
            line.as_bytes(),
        ]) {
            assert!(
                !bytes.windows(name.len()).any(|window| window == name),
                "{}",
                String::from_utf8_lossy(name)
            );
        }
        let integrity = fossil_ok(
            &binary,
            &home,
            &home,
            &["test-integrity", "-R", &clone_text],
        );
        assert!(integrity.contains(" 0 errors"), "{integrity}");
    };
    let plain = home.join("plain.fossil");
    fossil_ok(
        &binary,
        &home,
        &home,
        &["clone", &repo_text, plain.to_str().unwrap()],
    );
    leaks(&plain, &shared);
    let url = home.join("url.fossil");
    fossil_ok(
        &binary,
        &home,
        &home,
        &[
            "clone",
            &format!("file://{repo_text}"),
            url.to_str().unwrap(),
        ],
    );
    leaks(&url, &shared);
    // A push to the stock clone sends a later S of release-1 and nothing private.
    fossil_ok(
        &binary,
        &home,
        &home,
        &["remote", "off", "-R", plain.to_str().unwrap()],
    );
    ok(c.verb("update", &["release-1"]));
    std::fs::write(c.root.join("s"), b"release three\n").unwrap();
    let out = ok(shared_with(&c, &[], 7));
    shared.push(named(&out, "Recorded shared check-in:"));
    fossil_ok(
        &binary,
        &home,
        &home,
        &["push", plain.to_str().unwrap(), "-R", &repo_text, "--once"],
    );
    leaks(&plain, &shared);
    verified(&c);
    // A commit and an update after the push still pass.
    std::fs::write(c.root.join("secret-p"), b"SECRET p after\n").unwrap();
    ok(commit_with(&c, &[], 8));
    ok(c.verb("update", &["trunk"]));
    verified(&c);
}
