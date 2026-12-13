//! Check what Gossil does when stock Fossil adds public artifacts to a Gossil file.
//!
//! Each ignored test builds one Gossil repository with a shared check-in on `trunk`, a
//! private branch of two check-ins that tracks a private working file, a shared branch,
//! a private and a shared tag, and a private task. The working copy ends on `trunk`. It makes a stock clone of the file and a checkout of the clone. Then
//! stock Fossil changes the file in one way, most often by a commit in the clone and
//! a push back, and the test checks five things:
//!
//! 1. The reads work: `timeline`, `log`, `info`, `status`, `cat`, `diff`, `branch list`,
//!    `tag list`, `task list` and `task show`.
//! 2. `verify` passes, or it names the true fault and the recovery.
//! 3. The owner can update and commit again, on `trunk` and on the private branch.
//! 4. A push of the file to the clone sends no private hash, path, branch, tag,
//!    comment or file content.
//! 5. A case that Gossil refuses has a recovery, which the test runs.
//!
//! Run them with `just shared-oracle`, which gives the pinned Fossil in
//! `GOSSIL_FOSSIL_REFERENCE`.
//!
//! The tests that are not ignored need no Fossil. Each oracle test records the rows
//! that stock Fossil wrote as a patch in `tests/fixtures/stock/`, the output of
//! `sqldiff` between the file before and after the stock command, when
//! `GOSSIL_WRITE_STOCK_PATCHES` is set. The Gossil side of the fixture is the same in
//! every run, because it fixes the server code, the user and every date. So each test
//! that is not ignored builds the same file, applies the patch, and runs the checks of the
//! oracle that need no Fossil on the real binaries.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The strings and the path that only the private side of a fixture holds.
const PRIVATE: &[&str] = &[
    "PRIVSECRET",
    "PRIVCOMMENT",
    "PRIVIDEA",
    "PRIVBRANCHCOMMENT",
    "privbranch",
    "privtag",
    "PRIVTASK",
    "notes/plan.md",
    "PRIVEQUAL",
];

/// The reserved start of a branch name, `gossil-private/`, which no public branch may
/// take. Some tests make the clone write it itself, so the check looks for it only in
/// the artifacts that a push adds.
const PRIVATE_LINE: &str = "gossil-private/";

/// The server code of every fixture, so that each run writes the same artifacts.
const SERVER: &str = "5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e";

/// The first bytes of the private working file `notes/plan.md`, which the first
/// check-in of the private branch `privbranch` records.
const PLAN: &str = "secret plan PRIVSECRET\n";

/// One Gossil repository, its checkout, a stock clone and a checkout of the clone.
struct Fixture {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The home of every process.
    home: PathBuf,
    /// The Gossil checkout.
    ck: PathBuf,
    /// The Gossil repository file.
    repo: PathBuf,
    /// The copy of the file before stock Fossil wrote to it.
    backup: PathBuf,
    /// The stock clone.
    clone: PathBuf,
    /// The checkout of the stock clone.
    tco: PathBuf,
    /// The pinned Fossil.
    fossil: PathBuf,
}

/// Give the text of a successful run, or fail with its output.
fn ok(output: Output, what: &str) -> String {
    assert!(
        output.status.success(),
        "{what}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Give the message of a refused run, and check its status.
fn refused(output: Output, code: i32, what: &str) -> String {
    assert_eq!(
        output.status.code(),
        Some(code),
        "{what}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stderr).unwrap()
}

/// Read the rows of one query from a repository file, each as its columns joined by `|`.
fn rows(repo: &Path, sql: &str) -> Vec<String> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection.query(sql, ()).await.unwrap();
            let mut values = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                let line: Vec<String> = (0..row.column_count())
                    .map(|index| match row.get_value(index).unwrap() {
                        libsql::Value::Null => "NULL".to_owned(),
                        libsql::Value::Integer(value) => value.to_string(),
                        libsql::Value::Real(value) => value.to_string(),
                        libsql::Value::Text(value) => value,
                        libsql::Value::Blob(value) => format!("{} bytes", value.len()),
                    })
                    .collect();
                values.push(line.join("|"));
            }
            values
        })
}

/// Run SQL statements on a repository file.
fn exec(repo: &Path, sql: &str) {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            connection.execute_batch(sql).await.unwrap();
        });
}

/// Write one value as an SQL literal that reads back as the same value.
fn literal(value: libsql::Value) -> String {
    match value {
        libsql::Value::Null => "NULL".to_owned(),
        libsql::Value::Integer(value) => value.to_string(),
        libsql::Value::Real(value) => format!("{value:?}"),
        libsql::Value::Text(value) => format!("'{}'", value.replace('\'', "''")),
        libsql::Value::Blob(value) => format!(
            "x'{}'",
            value
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        ),
    }
}

/// Give the SQL that turns the file `before` into the file `after`, row by row, for
/// each table that both hold. Statistics of `ANALYZE` are left out.
fn diff_rows(after: &Path, before: &Path) -> String {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(after).build().await.unwrap();
            let connection = database.connect().unwrap();
            connection
                .execute(
                    &format!("ATTACH '{}' AS b", before.to_str().unwrap()),
                    (),
                )
                .await
                .unwrap();
            let mut tables = Vec::new();
            let mut rows = connection
                .query(
                    "SELECT m.name,l.wr FROM main.sqlite_schema m JOIN pragma_table_list l ON l.name=m.name AND l.schema='main' WHERE m.type='table' AND m.name NOT LIKE 'sqlite_%' AND m.name IN (SELECT name FROM b.sqlite_schema WHERE type='table') ORDER BY m.name",
                    (),
                )
                .await
                .unwrap();
            while let Some(row) = rows.next().await.unwrap() {
                let name: String = row.get(0).unwrap();
                let without: i64 = row.get(1).unwrap();
                tables.push((name, without != 0));
            }
            let mut patch = String::new();
            for (table, without) in tables {
                let mut columns = Vec::new();
                let mut info = connection
                    .query(&format!("SELECT name FROM pragma_table_info('{table}')"), ())
                    .await
                    .unwrap();
                while let Some(row) = info.next().await.unwrap() {
                    columns.push(row.get::<String>(0).unwrap());
                }
                let mut all = if without { vec![] } else { vec!["rowid".to_owned()] };
                all.extend(columns.iter().map(|column| format!("\"{column}\"")));
                let list = all.join(",");
                for (from, other, insert) in [("b", "main", false), ("main", "b", true)] {
                    let mut rows = connection
                        .query(
                            &format!(
                                "SELECT {list} FROM {from}.\"{table}\" EXCEPT SELECT {list} FROM {other}.\"{table}\""
                            ),
                            (),
                        )
                        .await
                        .unwrap();
                    while let Some(row) = rows.next().await.unwrap() {
                        let values: Vec<String> = (0..all.len())
                            .map(|index| literal(row.get_value(index as i32).unwrap()))
                            .collect();
                        if insert {
                            patch.push_str(&format!(
                                "INSERT INTO \"{table}\"({list}) VALUES({});\n",
                                values.join(",")
                            ));
                        } else {
                            let test: Vec<String> = all
                                .iter()
                                .zip(&values)
                                .map(|(column, value)| format!("{column} IS {value}"))
                                .collect();
                            patch.push_str(&format!(
                                "DELETE FROM \"{table}\" WHERE {};\n",
                                test.join(" AND ")
                            ));
                        }
                    }
                }
            }
            patch
        })
}

/// Give the one value of a query.
fn one(repo: &Path, sql: &str) -> String {
    let rows = rows(repo, sql);
    assert_eq!(rows.len(), 1, "{sql}: {rows:?}");
    rows[0].clone()
}

impl Fixture {
    /// Build the fixture: the Gossil history, its backup, the clone and its checkout.
    fn new() -> Self {
        Self::with_fossil(Self::gossil())
    }

    /// Add the clone and its checkout to the Gossil side `f`.
    fn with_fossil(mut f: Self) -> Self {
        f.fossil = PathBuf::from(
            std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
        );
        let repo = f.repo.to_str().unwrap().to_owned();
        let clone = f.clone.to_str().unwrap().to_owned();
        ok(f.fossil(&f.home, &["clone", &repo, &clone]), "clone");
        ok(
            f.fossil(&f.home, &["remote", "off", "-R", &clone]),
            "remote off",
        );
        ok(f.fossil(&f.tco, &["open", &clone, "trunk"]), "fossil open");
        ok(
            f.fossil(&f.tco, &["settings", "autosync", "off"]),
            "autosync",
        );
        f
    }

    /// Build a Gossil side with one shared check-in alone, and its backup, so that the
    /// generation of the checkout is small.
    fn minimal() -> Self {
        let f = Self::bare();
        std::fs::write(f.ck.join("hello.py"), "print('hi')\n").unwrap();
        std::fs::write(f.ck.join("README.md"), "# Hello\n").unwrap();
        ok(
            f.v(&["add", "--path", "hello.py", "--path", "README.md"]),
            "add",
        );
        f.commit("Add script", "2026-12-01T09:02:00.000", &[]);
        f.save_backup();
        f
    }

    /// Build the Gossil side of the fixture alone, and its backup, with no Fossil.
    fn gossil() -> Self {
        let f = Self::bare();
        Self::history(f)
    }

    /// Make the repository and its checkout `work`, with no check-in.
    fn bare() -> Self {
        Self::bare_at("2026-12-01T09:00:00")
    }

    /// Make the repository, dated `date`, and its checkout `work`, with no check-in.
    fn bare_at(date: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let ck = temp.path().join("ck");
        let tco = temp.path().join("tco");
        for dir in [&home, &ck, &tco] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let f = Self {
            repo: temp.path().join("repo.gossil"),
            backup: temp.path().join("backup.gossil"),
            clone: temp.path().join("team.fossil"),
            _temp: temp,
            home,
            ck,
            tco,
            fossil: PathBuf::new(),
        };
        let repo = f.repo.to_str().unwrap().to_owned();
        ok(
            f.gos(&["v", "init", "--date-override", date, &repo]),
            "init",
        );
        exec(
            &f.repo,
            &format!("UPDATE config SET value='{SERVER}' WHERE name='server-code'"),
        );
        ok(
            f.gos(&[
                "v",
                "open",
                "--repository",
                &repo,
                "--checkout",
                "work",
                "--root",
                f.ck.to_str().unwrap(),
            ]),
            "open",
        );
        f
    }

    /// Write the history of the full fixture in `f`, and its backup.
    fn history(f: Self) -> Self {
        std::fs::write(f.ck.join("hello.py"), "print('hi')\n").unwrap();
        std::fs::write(f.ck.join("README.md"), "# Hello\n").unwrap();
        ok(
            f.v(&["add", "--path", "hello.py", "--path", "README.md"]),
            "add",
        );
        f.commit("Add script", "2026-12-01T09:02:00.000", &[]);
        // The private branch `privbranch` starts at the shared check-in, and tracks the
        // private working file `notes/plan.md` in two check-ins.
        std::fs::create_dir_all(f.ck.join("notes")).unwrap();
        std::fs::write(f.ck.join("notes/plan.md"), PLAN).unwrap();
        ok(f.v(&["add", "--path", "notes"]), "add notes");
        f.commit(
            "Private plan PRIVCOMMENT",
            "2026-12-01T09:03:00",
            &["--branch", "privbranch"],
        );
        std::fs::write(f.ck.join("notes/plan.md"), format!("{PLAN}idea PRIVIDEA\n")).unwrap();
        f.commit("Idea PRIVBRANCHCOMMENT", "2026-12-01T09:03:30", &[]);
        // The working copy goes back to `trunk`, which holds no private working file.
        ok(f.v(&["update", "trunk"]), "update trunk");
        ok(
            f.v(&[
                "branch",
                "new",
                "--user",
                "me",
                "--date-override",
                "2026-12-01T09:04:00.000",
                "--scope",
                "shared",
                "docs",
                "trunk",
            ]),
            "branch new",
        );
        ok(
            f.v(&[
                "tag",
                "add",
                "--user",
                "me",
                "--date-override",
                "2026-12-01T09:05:00.000",
                "privtag",
                "trunk",
            ]),
            "private tag",
        );
        ok(
            f.v(&[
                "tag",
                "add",
                "--user",
                "me",
                "--date-override",
                "2026-12-01T09:06:00.000",
                "--scope",
                "shared",
                "v0.1",
                "trunk",
            ]),
            "shared tag",
        );
        ok(f.gos(&["i", "init"]), "issue init");
        ok(
            f.gos(&[
                "i",
                "task",
                "create",
                "Private task PRIVTASK",
                "--description",
                "d",
            ]),
            "task create",
        );
        f.save_backup();
        f
    }

    /// Build the Gossil side of the fixture, with tasks added until the order of the
    /// ticket names differs from the order of creation, and its backup.
    ///
    /// Fossil's `ticket_rebuild` numbers the tickets again in the order of their names,
    /// which are random. When that order is the order of creation, the rebuild can write
    /// the same rows, so a test that needs a changed row would fail at random.
    fn unsorted_tickets() -> Self {
        let f = Self::gossil();
        for n in 0..32 {
            let names = rows(&f.repo, "SELECT tkt_uuid FROM ticket ORDER BY tkt_id");
            if !names.is_sorted() {
                f.save_backup();
                return f;
            }
            ok(
                f.gos(&[
                    "i",
                    "task",
                    "create",
                    &format!("Extra {n}"),
                    "--description",
                    "d",
                ]),
                "task create",
            );
        }
        panic!("32 tasks kept the order of their names");
    }

    /// Copy the repository file, as the state before a stock command.
    fn snapshot(&self) -> PathBuf {
        exec(&self.repo, "PRAGMA wal_checkpoint(TRUNCATE)");
        let copy = self.home.join("before.gossil");
        std::fs::copy(&self.repo, &copy).unwrap();
        copy
    }

    /// Write the rows that stock Fossil wrote since `before` as the patch `name`, when
    /// `GOSSIL_WRITE_STOCK_PATCHES` is set.
    ///
    /// The patch deletes each row of `before` that the file no longer holds, and inserts
    /// each row that the file holds and `before` did not, with its rowid. It writes each
    /// real in the shortest form that reads back as the same bits, which `sqldiff` does
    /// not, because the proof compares the dates of Fossil exactly.
    fn capture(&self, name: &str, before: &Path) {
        if std::env::var_os("GOSSIL_WRITE_STOCK_PATCHES").is_none() {
            return;
        }
        exec(&self.repo, "PRAGMA wal_checkpoint(TRUNCATE)");
        let patch = diff_rows(&self.repo, before);
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/stock/{name}.sql"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, patch).unwrap();
    }

    /// Apply the patch `name` that [`Self::capture`] wrote, as stock Fossil would write
    /// its rows, after a copy of the file as the backup.
    fn apply(&self, name: &str) {
        exec(&self.repo, "PRAGMA wal_checkpoint(TRUNCATE)");
        self.save_backup();
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/stock/{name}.sql"));
        let patch = std::fs::read_to_string(&path).unwrap();
        assert!(!patch.is_empty(), "{name}");
        exec(&self.repo, &format!("BEGIN;{patch}COMMIT;"));
    }

    /// Run `gos` in the Gossil checkout. `gos v init` names the administrator from the
    /// user of the shell, so each run gives the user of the Fossil runs, and the rows of
    /// the patches match on any host.
    fn gos(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_gos"))
            .args(args)
            .current_dir(&self.ck)
            .env("HOME", &self.home)
            .env("USER", "rahul")
            .env("LOGNAME", "rahul")
            .env_remove("GOSSIL_USER")
            .env_remove("USERNAME")
            .output()
            .unwrap()
    }

    /// Run a `gos v` command with the repository and the checkout. A fixed date of the
    /// fixtures may be after the clock, so a command with a date also takes
    /// `--allow-future`.
    fn v(&self, args: &[&str]) -> Output {
        let (verb, rest) = args.split_first().unwrap();
        let repo = self.repo.to_str().unwrap();
        let mut all = vec!["v", verb, "--repository", repo, "--checkout", "work"];
        all.extend_from_slice(rest);
        if let Some(at) = all.iter().position(|arg| *arg == "--date-override") {
            all.insert(at + 2, "--allow-future");
        }
        self.gos(&all)
    }

    /// Commit every tracked working file on the branch of the working copy, or on a new
    /// branch that `extra` names.
    fn commit(&self, comment: &str, date: &str, extra: &[&str]) -> String {
        let mut args = vec![
            "commit",
            "--all-tracked",
            "--user",
            "me",
            "--comment",
            comment,
            "--date-override",
            date,
        ];
        args.extend_from_slice(extra);
        ok(self.v(&args), comment)
    }

    /// Run the pinned Fossil in a folder.
    fn fossil(&self, dir: &Path, args: &[&str]) -> Output {
        Command::new("jlog")
            .arg("run")
            .arg(&self.fossil)
            .args(args)
            .current_dir(dir)
            .env("HOME", &self.home)
            .env("FOSSIL_HOME", &self.home)
            .env("USER", "rahul")
            .output()
            .unwrap()
    }

    /// Run the pinned Fossil in the checkout of the clone, and require success.
    fn team(&self, args: &[&str]) -> String {
        ok(self.fossil(&self.tco, args), &format!("fossil {args:?}"))
    }

    /// Commit in the checkout of the clone.
    fn team_commit(&self, comment: &str, date: &str, extra: &[&str]) {
        let mut args = vec!["commit", "-m", comment, "--date-override", date];
        args.extend_from_slice(extra);
        self.team(&args);
    }

    /// Push the clone to the Gossil file.
    fn push_back(&self) {
        let repo = self.repo.to_str().unwrap();
        let clone = self.clone.to_str().unwrap();
        ok(
            self.fossil(&self.home, &["push", repo, "-R", clone, "--once"]),
            "push back",
        );
    }

    /// Append a line to a file of the checkout of the clone.
    fn team_edit(&self, path: &str, line: &str) {
        let path = self.tco.join(path);
        let mut text = std::fs::read_to_string(&path).unwrap_or_default();
        text.push_str(line);
        std::fs::write(path, text).unwrap();
    }

    /// Open a second checkout `two` of the repository at the tip of `trunk`, and give
    /// its folder.
    fn second(&self) -> PathBuf {
        let two = self.home.parent().unwrap().join("two");
        std::fs::create_dir_all(&two).unwrap();
        ok(
            self.gos(&[
                "v",
                "open",
                "--repository",
                self.repo.to_str().unwrap(),
                "--checkout",
                "two",
                "--root",
                two.to_str().unwrap(),
            ]),
            "open two",
        );
        two
    }

    /// Run a `gos v` command in the checkout `id` at `dir`.
    fn v_in(&self, id: &str, dir: &Path, args: &[&str]) -> Output {
        let (verb, rest) = args.split_first().unwrap();
        let repo = self.repo.to_str().unwrap();
        let mut all = vec!["v", verb, "--repository", repo, "--checkout", id];
        all.extend_from_slice(rest);
        Command::new(env!("CARGO_BIN_EXE_gos"))
            .args(&all)
            .current_dir(dir)
            .env("HOME", &self.home)
            .env("USER", "rahul")
            .env("LOGNAME", "rahul")
            .env_remove("GOSSIL_USER")
            .env_remove("USERNAME")
            .output()
            .unwrap()
    }

    /// Check that each read of files works in the checkout `id` at `dir`.
    fn vcs_reads(&self, id: &str, dir: &Path) {
        for args in [
            vec!["timeline"],
            vec!["log", "--limit", "3"],
            vec!["info"],
            vec!["status"],
            vec!["cat", "--path", "README.md"],
            vec!["diff"],
            vec!["branch", "list", "-a"],
            vec!["tag", "list"],
        ] {
            ok(
                self.v_in(id, dir, &args),
                &format!("gos v {args:?} in {id}"),
            );
        }
    }

    /// Check that each read works.
    fn reads(&self) {
        self.vcs_reads("work", &self.ck);
        let list = ok(self.gos(&["i", "task", "list", "--json"]), "task list");
        let list: serde_json::Value = serde_json::from_str(&list).unwrap();
        let id = list[0]["id"].as_str().unwrap()[..8].to_owned();
        ok(self.gos(&["i", "task", "show", &id]), "task show");
    }

    /// Run `verify` and require a pass.
    fn verified(&self) {
        let repo = self.repo.to_str().unwrap();
        ok(self.gos(&["v", "verify", "--repository", repo]), "verify");
    }

    /// Run `verify` and give its refusal.
    fn verify_refuses(&self) -> String {
        let repo = self.repo.to_str().unwrap();
        refused(
            self.gos(&["v", "verify", "--repository", repo]),
            74,
            "verify",
        )
    }

    /// Update to the leaf of the branch of the working copy and commit there, then commit
    /// on the private branch `privbranch`, go back to `trunk`, and verify.
    fn owner_commits(&self, date: u32) {
        ok(self.v(&["update"]), "update");
        let mut text = std::fs::read_to_string(self.ck.join("hello.py")).unwrap();
        text.push_str("x\n");
        std::fs::write(self.ck.join("hello.py"), text).unwrap();
        self.commit("after", &format!("2026-12-0{date}T10:01:00.000"), &[]);
        ok(self.v(&["update", "privbranch"]), "update privbranch");
        let mut text = std::fs::read_to_string(self.ck.join("notes/plan.md")).unwrap();
        text.push_str("more PRIVSECRET\n");
        std::fs::write(self.ck.join("notes/plan.md"), text).unwrap();
        self.commit("private after", &format!("2026-12-0{date}T10:02:00"), &[]);
        ok(self.v(&["update", "trunk"]), "update trunk");
        self.verified();
    }

    /// Push the Gossil file to the clone, and check that the clone holds no private
    /// string, private hash, private ticket ID, or artifact that names a private hash.
    fn push_holds_nothing_private(&self) {
        let repo = self.repo.to_str().unwrap();
        let clone = self.clone.to_str().unwrap();
        let held = rows(&self.clone, "SELECT uuid FROM blob WHERE size>=0");
        ok(
            self.fossil(&self.home, &["push", clone, "-R", repo, "--once"]),
            "push",
        );
        let private: Vec<String> =
            rows(&self.repo, "SELECT uuid FROM blob JOIN private USING(rid)");
        // The ID of a private task, which a public ticket change would name.
        let tickets: Vec<String> = rows(
            &self.repo,
            "SELECT DISTINCT substr(t.tagname,5) FROM tag t JOIN tagxref x ON x.tagid=t.tagid JOIN private p ON p.rid=x.rid WHERE t.tagname GLOB 'tkt-*'",
        );
        let mut text = std::fs::read(&self.clone).unwrap();
        for hash in rows(&self.clone, "SELECT uuid FROM blob WHERE size>=0") {
            assert!(
                !private.contains(&hash),
                "the clone holds the private artifact {hash}"
            );
            let artifact = self.fossil(&self.home, &["artifact", &hash, "-R", clone]);
            if !held.contains(&hash) {
                let added = String::from_utf8_lossy(&artifact.stdout);
                assert!(
                    !added.contains(PRIVATE_LINE),
                    "the push sent {hash}: {added}"
                );
            }
            text.extend_from_slice(&artifact.stdout);
        }
        let text = String::from_utf8_lossy(&text);
        for needle in PRIVATE
            .iter()
            .copied()
            .chain(private.iter().map(String::as_str))
            .chain(tickets.iter().map(String::as_str))
        {
            assert!(!text.contains(needle), "the clone holds {needle}");
        }
    }

    /// The hash of the public check-in with a comment.
    fn public(&self, comment: &str) -> String {
        one(
            &self.repo,
            &format!(
                "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.comment='{comment}' AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid)"
            ),
        )
    }

    /// Run the checks of a case that Gossil admits that need no Fossil.
    fn admitted_here(&self) {
        self.reads();
        self.verified();
        self.owner_commits(3);
        self.reads();
    }

    /// Restore the backup over the repository file with `gos v backup --restore`, as
    /// each recovery says. The backup holds the path patterns of the repository, so the
    /// restore guard is then cleared with `--restore-done --yes`.
    fn restore(&self) {
        let (repo, backup) = (self.repo.to_str().unwrap(), self.backup.to_str().unwrap());
        for args in [
            &["v", "backup", "--repository", repo, "--restore", backup][..],
            &[
                "v",
                "backup",
                "--repository",
                repo,
                "--restore-done",
                "--yes",
            ],
        ] {
            let out = self.gos(args);
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    /// Write the backup with `gos v backup`, over an older one.
    fn save_backup(&self) {
        let (repo, backup) = (self.repo.to_str().unwrap(), self.backup.to_str().unwrap());
        let out = self.gos(&["v", "backup", "--repository", repo, "--overwrite", backup]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// Run `verify`, a commit on the branch of the working copy and one that starts a
/// private branch, `revert`, `update`, `add`, `rm`, `undo`,
/// `branch new`, `gos i task create` and an open of a new checkout on a file that the
/// rule of the public artifacts refuses, and give the refusal of `verify`.
///
/// Each run must refuse with `words`, and no write may change the file. The check runs
/// every one of them before it fails, so a change of the rule that stops one site shows
/// at `verify` and at each write.
/// # Panics
/// Panics with each run that did not refuse with `words`.
fn rule_refuses(f: &Fixture, words: &str) -> String {
    let mut faults = Vec::new();
    let mut check = |site: &str, output: Output, code: i32| {
        let message = String::from_utf8_lossy(&output.stderr).into_owned();
        if output.status.code() != Some(code) || !message.contains(words) {
            faults.push(format!("{site}: {:?} {message}", output.status.code()));
        }
        message
    };
    let repo = f.repo.to_str().unwrap();
    let verified = check("verify", f.gos(&["v", "verify", "--repository", repo]), 74);
    let before = std::fs::read(&f.repo).unwrap();
    let path = f.ck.join("hello.py");
    let kept = std::fs::read(&path).unwrap();
    std::fs::write(&path, "print('hi')\nmine\n").unwrap();
    for branch in [&[][..], &["--branch", "beside"]] {
        let mut args = vec![
            "commit",
            "--all-tracked",
            "--user",
            "me",
            "--comment",
            "beside",
            "--date-override",
            "2026-12-02T10:00:00.000",
        ];
        args.extend_from_slice(branch);
        check(&format!("commit {branch:?}"), f.v(&args), 1);
    }
    check("revert", f.v(&["revert", "--path", "hello.py"]), 1);
    std::fs::write(&path, kept).unwrap();
    check("update", f.v(&["update"]), 1);
    check("update trunk", f.v(&["update", "trunk"]), 1);
    // Every other write runs the same check, so a sample of them must refuse alike.
    std::fs::write(f.ck.join("fresh.txt"), "fresh\n").unwrap();
    check("add", f.v(&["add", "--path", "fresh.txt"]), 1);
    std::fs::remove_file(f.ck.join("fresh.txt")).unwrap();
    check("rm", f.v(&["rm", "--path", "hello.py"]), 1);
    check("undo", f.v(&["undo"]), 1);
    let branch = [
        "branch",
        "new",
        "--user",
        "me",
        "--date-override",
        "2026-12-05T10:00:00.000",
        "fresh",
        "trunk",
    ];
    check("branch new", f.v(&branch), 1);
    let task = ["i", "task", "create", "Another task", "--description", "d"];
    check("task create", f.gos(&task), 74);
    let three = f.home.join("three");
    std::fs::create_dir_all(&three).unwrap();
    let open = [
        "v",
        "open",
        "--repository",
        repo,
        "--checkout",
        "three",
        "--root",
        three.to_str().unwrap(),
    ];
    check("open of a new checkout", f.gos(&open), 1);
    if std::fs::read(&f.repo).unwrap() != before {
        faults.push("a refused write changed the file".to_owned());
    }
    assert!(
        faults.is_empty(),
        "the rule did not refuse with {words:?} at: {faults:#?}"
    );
    verified
}

/// Assert that a commit behind a stock tip is refused with the way to update.
fn behind_tip_refused(f: &Fixture) {
    std::fs::write(f.ck.join("hello.py"), "print('hi')\nmine\n").unwrap();
    let message = refused(
        f.v(&[
            "commit",
            "--all-tracked",
            "--user",
            "me",
            "--comment",
            "behind",
            "--date-override",
            "2026-12-02T10:00:00.000",
        ]),
        1,
        "behind",
    );
    assert!(message.contains("would fork"), "{message}");
    assert!(message.contains("gos v update"), "{message}");
    ok(f.v(&["revert", "--path", "hello.py"]), "revert");
}

/// Commit a new working file `own.txt` on the shared branch of the working copy, which a
/// fork case needs before the stock commit.
fn own_commit(f: &Fixture) {
    std::fs::write(f.ck.join("own.txt"), "own\n").unwrap();
    ok(f.v(&["add", "--path", "own.txt"]), "add");
    f.commit("own", "2026-12-02T08:00:00.000", &[]);
}

/// The checks after a stock commit on `trunk`.
fn trunk_checks(f: &Fixture) {
    let status = ok(f.v(&["status"]), "status");
    assert!(status.contains("NOTE: trunk moved to "), "{status}");
    behind_tip_refused(f);
    f.reads();
    f.verified();
    let update = ok(f.v(&["update"]), "update");
    assert!(update.contains("UPDATE README.md"), "{update}");
    // The working copy holds the tree of the stock tip alone, with no private file.
    assert!(!f.ck.join("notes/plan.md").exists());
    f.owner_commits(3);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock commit on `trunk`, pushed back, moves the shared tip: status says so, a
/// commit behind it is refused, and update moves there.
fn stock_commit_on_trunk() {
    let f = Fixture::new();
    let before = f.snapshot();
    f.team_edit("README.md", "b\n");
    f.team_commit("stock on trunk", "2026-12-02T09:00:00", &[]);
    f.push_back();
    f.capture("trunk", &before);
    trunk_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of a stock commit on `trunk` give the checks of the oracle.
fn a_stock_commit_on_trunk() {
    let f = Fixture::gossil();
    f.apply("trunk");
    trunk_checks(&f);
}

/// The checks of two checkouts after a stock commit on `trunk`: in each, the reads
/// work, status names the new tip, and plain update moves there.
fn two_checkout_checks(f: &Fixture, two: &Path) {
    let stock = f.public("stock on trunk");
    for (id, dir) in [("work", f.ck.as_path()), ("two", two)] {
        f.vcs_reads(id, dir);
        let status = ok(f.v_in(id, dir, &["status"]), "status");
        let note = format!("NOTE: trunk moved to {}", &stock[..10]);
        assert!(status.contains(&note), "{id}: {status}");
    }
    f.verified();
    for (id, dir) in [("work", f.ck.as_path()), ("two", two)] {
        let update = ok(f.v_in(id, dir, &["update"]), "update");
        assert!(update.contains("UPDATE README.md"), "{id}: {update}");
        assert_eq!(
            std::fs::read_to_string(dir.join("README.md")).unwrap(),
            "# Hello\nb\n",
            "{id}"
        );
        let status = ok(f.v_in(id, dir, &["status"]), "status");
        assert!(!status.contains("NOTE:"), "{id}: {status}");
        let info = ok(f.v_in(id, dir, &["info"]), "info");
        assert!(info.contains(&stock), "{id}: {info}");
        f.vcs_reads(id, dir);
    }
    // Plain update on `trunk` writes the tree of the stock tip alone, so neither
    // working copy holds the private working file.
    for dir in [f.ck.as_path(), two] {
        assert!(!dir.join("notes/plan.md").exists(), "{}", dir.display());
    }
    f.verified();
    f.owner_commits(3);
    let update = ok(f.v_in("two", two, &["update"]), "update two");
    assert!(update.contains("UPDATE hello.py"), "{update}");
    f.vcs_reads("two", two);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock commit on `trunk`, pushed back to a repository with two checkouts, moves
/// the shared tip of both: each checkout reads, sees the new tip in status, and moves
/// there with plain update.
fn stock_commit_on_trunk_with_two_checkouts() {
    let f = Fixture::new();
    let two = f.second();
    let before = f.snapshot();
    f.team_edit("README.md", "b\n");
    f.team_commit("stock on trunk", "2026-12-02T09:00:00", &[]);
    f.push_back();
    f.capture("trunk-two", &before);
    two_checkout_checks(&f, &two);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of a stock commit on `trunk` give the checks of the oracle in two
/// checkouts.
fn a_stock_commit_on_trunk_with_two_checkouts() {
    let f = Fixture::gossil();
    let two = f.second();
    f.apply("trunk-two");
    two_checkout_checks(&f, &two);
}

/// The checks after three stock commits on `trunk` above one check-in of Gossil: the
/// stock check-ins do not count against the generation of the checkout, so update,
/// a shared commit and verify pass.
fn three_stock_checks(f: &Fixture) {
    let status = ok(f.v(&["status"]), "status");
    assert!(status.contains("NOTE: trunk moved to "), "{status}");
    f.vcs_reads("work", &f.ck);
    f.verified();
    let update = ok(f.v(&["update"]), "update");
    assert!(update.contains("UPDATE README.md"), "{update}");
    assert_eq!(
        std::fs::read_to_string(f.ck.join("README.md")).unwrap(),
        "# Hello\none\ntwo\nthree\n"
    );
    std::fs::write(f.ck.join("hello.py"), "print('hi')\nx\n").unwrap();
    f.commit("after", "2026-12-03T10:01:00.000", &[]);
    f.verified();
    f.vcs_reads("work", &f.ck);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// Three stock commits on `trunk`, pushed back above one check-in of Gossil, are more
/// check-ins than the generation of the checkout, and Gossil still admits them.
fn three_stock_commits_above_one_of_gossil() {
    let f = Fixture::with_fossil(Fixture::minimal());
    let before = f.snapshot();
    for (line, date) in [
        ("one\n", "2026-12-02T09:00:00"),
        ("two\n", "2026-12-02T09:01:00"),
        ("three\n", "2026-12-02T09:02:00"),
    ] {
        f.team_edit("README.md", line);
        f.team_commit(line.trim(), date, &[]);
    }
    f.push_back();
    f.capture("three-stock", &before);
    three_stock_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of three stock commits above one check-in of Gossil give the checks of
/// the oracle.
fn three_stock_check_ins_above_one_of_gossil() {
    let f = Fixture::minimal();
    f.apply("three-stock");
    three_stock_checks(&f);
}

/// The checks after a stock branch and two stock commits on `trunk`.
fn branch_checks(f: &Fixture) {
    let branches = ok(f.v(&["branch", "list", "-a"]), "branch list");
    assert!(branches.contains("feature"), "{branches}");
    let status = ok(f.v(&["status"]), "status");
    assert!(status.contains("NOTE: trunk moved to"), "{status}");
    f.admitted_here();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock commit that starts a branch, and two stock commits, are admitted.
fn stock_commits_on_a_new_branch_and_two_on_trunk() {
    let f = Fixture::new();
    let before = f.snapshot();
    f.team_edit("README.md", "b\n");
    f.team_commit(
        "stock branch",
        "2026-12-02T09:00:00",
        &["--branch", "feature"],
    );
    f.team(&["update", "trunk"]);
    f.team_edit("README.md", "c\n");
    f.team_commit("one", "2026-12-02T09:01:00", &[]);
    f.team_edit("README.md", "d\n");
    f.team_commit("two", "2026-12-02T09:02:00", &[]);
    f.push_back();
    f.capture("branch", &before);
    branch_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of a stock branch and two stock commits give the checks of the oracle.
fn stock_commits_on_a_branch_and_on_trunk() {
    let f = Fixture::gossil();
    f.apply("branch");
    branch_checks(&f);
}

/// The checks after stock control artifacts, a wiki page and an unversioned file.
fn controls_checks(f: &Fixture) {
    let tags = ok(f.v(&["tag", "list"]), "tag list");
    assert!(tags.contains("stocktag"), "{tags}");
    // The timeline prints the comment of the C card, and not the amended one.
    let timeline = ok(f.v(&["timeline"]), "timeline");
    assert!(!timeline.contains("amended comment"), "{timeline}");
    f.admitted_here();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock tag, a close of a shared branch, an edit of a comment and of a user, a wiki
/// page and its edit, an empty wiki page and an unversioned file are admitted.
fn stock_controls_wiki_and_unversioned_files() {
    let f = Fixture::new();
    let before = f.snapshot();
    let trunk = f.public("Add script");
    f.team(&["tag", "add", "stocktag", "trunk"]);
    f.team(&["branch", "close", "docs"]);
    f.team(&["amend", &trunk, "--comment", "amended comment"]);
    f.team(&["amend", &trunk, "--author", "bob"]);
    std::fs::write(f.tco.join("page.txt"), "page text\n").unwrap();
    f.team(&["wiki", "create", "Page", "page.txt"]);
    std::fs::write(f.tco.join("page.txt"), "page text, edited\n").unwrap();
    f.team(&["wiki", "commit", "Page", "page.txt"]);
    std::fs::write(f.tco.join("empty.txt"), "").unwrap();
    f.team(&["wiki", "create", "Empty", "empty.txt"]);
    f.push_back();
    std::fs::write(f.tco.join("uv.txt"), "uv bytes\n").unwrap();
    f.team(&["uv", "add", "uv.txt", "-R", f.repo.to_str().unwrap()]);
    f.capture("controls", &before);
    controls_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of stock controls, a wiki page and an unversioned file give the checks of
/// the oracle.
fn stock_controls_a_wiki_page_and_an_unversioned_file() {
    let f = Fixture::gossil();
    f.apply("controls");
    controls_checks(&f);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A commit made with stock Fossil in the Gossil file itself, and a pull of the clone
/// into it, are admitted.
fn stock_commit_in_the_file_and_a_pull() {
    let f = Fixture::new();
    let before = f.snapshot();
    let direct = f.home.join("direct");
    std::fs::create_dir_all(&direct).unwrap();
    let repo = f.repo.to_str().unwrap().to_owned();
    ok(
        f.fossil(&direct, &["open", "--force", &repo, "trunk"]),
        "open the file",
    );
    std::fs::write(direct.join("direct.txt"), "direct\n").unwrap();
    ok(f.fossil(&direct, &["add", "direct.txt"]), "add");
    ok(
        f.fossil(
            &direct,
            &[
                "commit",
                "-m",
                "direct",
                "--date-override",
                "2026-12-02T09:00:00",
            ],
        ),
        "commit",
    );
    ok(f.fossil(&direct, &["close"]), "close");
    f.team_edit("README.md", "pulled\n");
    f.team_commit("pulled", "2026-12-02T09:01:00", &[]);
    let clone = f.clone.to_str().unwrap().to_owned();
    ok(
        f.fossil(&f.home, &["pull", &clone, "-R", &repo, "--once"]),
        "pull",
    );
    f.capture("direct", &before);
    f.admitted_here();
    f.push_holds_nothing_private();
}

#[test]
/// The rows of a stock commit in the file and of a pull give the checks of the oracle.
fn a_stock_commit_in_the_file_and_a_pull() {
    let f = Fixture::gossil();
    f.apply("direct");
    f.admitted_here();
}

/// The checks after a stock merge, rename, cherry-pick and branch.
fn merge_checks(f: &Fixture) {
    f.reads();
    f.verified();
    ok(f.v(&["update"]), "update");
    assert!(f.ck.join("hi.py").exists());
    std::fs::write(f.ck.join("hi.py"), "print('hi')\nx\n").unwrap();
    f.commit("after", "2026-12-03T10:01:00.000", &[]);
    f.verified();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A merge of a shared branch into `trunk`, a rename, a cherry-pick and a branch from
/// a tagged check-in are admitted.
fn stock_merge_rename_cherry_pick_and_branch_new() {
    let f = Fixture::new();
    let before = f.snapshot();
    f.team(&["update", "docs"]);
    std::fs::write(f.tco.join("c.txt"), "c\n").unwrap();
    f.team(&["add", "c.txt"]);
    f.team_commit("on docs", "2026-12-02T08:30:00", &[]);
    let docs = f.team(&["info"]);
    let docs = docs
        .lines()
        .find_map(|line| line.strip_prefix("checkout:"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned();
    f.team(&["update", "trunk"]);
    f.team(&["merge", "--cherrypick", &docs]);
    f.team_commit("cherry", "2026-12-02T09:00:00", &[]);
    f.team(&["merge", "docs"]);
    f.team_commit("merge docs", "2026-12-02T09:01:00", &[]);
    f.team(&["mv", "hello.py", "hi.py"]);
    std::fs::rename(f.tco.join("hello.py"), f.tco.join("hi.py")).unwrap();
    f.team_commit("rename", "2026-12-02T09:02:00", &[]);
    f.team(&[
        "branch",
        "new",
        "feat",
        "trunk",
        "--date-override",
        "2026-12-02T09:03:00",
    ]);
    f.push_back();
    f.capture("merge", &before);
    merge_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of a stock merge, rename, cherry-pick and branch give the checks of the
/// oracle.
fn a_stock_merge_rename_cherry_pick_and_branch() {
    let f = Fixture::gossil();
    f.apply("merge");
    merge_checks(&f);
}

/// The checks after a stock fork of `trunk`.
fn fork_checks(f: &Fixture) {
    let status = ok(f.v(&["status"]), "status");
    assert!(
        status.contains("WARNING: trunk has a second open leaf"),
        "{status}"
    );
    f.reads();
    f.verified();
}

/// The checks after a stock merge of the fork.
fn fork_merge_checks(f: &Fixture) {
    let status = ok(f.v(&["status"]), "status");
    assert!(!status.contains("WARNING"), "{status}");
    f.reads();
    f.verified();
    f.owner_commits(3);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A fork of `trunk`, from a stock commit beside an owner commit, keeps the reads and
/// the commits working, and status warns of it. A stock merge of the two leaves joins
/// them, from either leaf.
fn a_fork_of_trunk_and_its_merge() {
    for from_stock_leaf in [false, true] {
        let f = Fixture::new();
        own_commit(&f);
        let before = f.snapshot();
        f.team_edit("README.md", "b\n");
        f.team_commit("stock fork", "2026-12-02T09:00:00", &[]);
        f.push_back();
        f.capture("fork", &before);
        fork_checks(&f);
        // The recovery: bring the leaf of Gossil to the clone, merge there, push back.
        let repo = f.repo.to_str().unwrap().to_owned();
        let clone = f.clone.to_str().unwrap().to_owned();
        ok(
            f.fossil(&f.home, &["pull", &repo, "-R", &clone, "--once"]),
            "pull",
        );
        let (own, stock) = (f.public("own"), f.public("stock fork"));
        let (from, other) = if from_stock_leaf {
            (stock, own)
        } else {
            (own, stock)
        };
        let before = f.snapshot();
        f.team(&["update", &from]);
        f.team(&["merge", &other]);
        f.team_commit("merge fork", "2026-12-02T09:30:00", &[]);
        f.push_back();
        f.capture(&format!("fork-merge-{from_stock_leaf}"), &before);
        fork_merge_checks(&f);
        f.push_holds_nothing_private();
    }
}

#[test]
/// The rows of a stock fork of `trunk`, and of its merge from either leaf, give the
/// checks of the oracle.
fn a_stock_fork_of_trunk_and_its_merge() {
    for from_stock_leaf in [false, true] {
        let f = Fixture::gossil();
        own_commit(&f);
        f.apply("fork");
        fork_checks(&f);
        f.apply(&format!("fork-merge-{from_stock_leaf}"));
        fork_merge_checks(&f);
    }
}

/// Commit `own.txt` on the shared branch `docs`, before a stock fork of it.
fn docs_commit(f: &Fixture) {
    ok(f.v(&["update", "docs"]), "update docs");
    own_commit(f);
}

/// The checks after a stock fork of the shared branch `docs`.
fn docs_fork_checks(f: &Fixture) {
    let status = ok(f.v(&["status"]), "status");
    assert!(
        status.contains("WARNING: docs has a second open leaf"),
        "{status}"
    );
    f.reads();
    f.verified();
    // A shared commit on `docs` makes the leaf of Gossil newer than the stock fork.
    std::fs::write(f.ck.join("own.txt"), "own again\n").unwrap();
    f.commit("own docs", "2026-12-03T09:00:00.000", &[]);
    let status = ok(f.v(&["status"]), "status");
    assert!(
        status.contains("WARNING: docs has a second open leaf"),
        "{status}"
    );
    f.verified();
    ok(f.v(&["update", "trunk"]), "update trunk");
    f.owner_commits(3);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A fork of a shared branch is admitted, as one of `trunk` is.
fn a_fork_of_a_shared_branch() {
    let f = Fixture::new();
    docs_commit(&f);
    let before = f.snapshot();
    f.team(&["update", "docs"]);
    f.team_edit("README.md", "b\n");
    f.team_commit("stock docs fork", "2026-12-02T09:00:00", &[]);
    f.push_back();
    f.capture("docs-fork", &before);
    docs_fork_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of a stock fork of a shared branch give the checks of the oracle.
fn a_stock_fork_of_a_shared_branch() {
    let f = Fixture::gossil();
    docs_commit(&f);
    f.apply("docs-fork");
    docs_fork_checks(&f);
}

/// The checks after a stock tip on `trunk` that holds the path of the private working
/// file of `privbranch`. A working copy on `trunk` holds no private working file, so
/// the path is free.
fn collide_checks(f: &Fixture) {
    assert!(!f.ck.join("notes/plan.md").exists());
    // An edit of a file that the stock tip changed: the update refuses it, and a
    // commit refuses to fork. The way out: keep the edit aside, revert, update, and
    // make the edit again in the new version of the file.
    std::fs::write(f.ck.join("README.md"), "# Hello\nmine\n").unwrap();
    let edits = refused(f.v(&["update"]), 1, "update with an edit");
    assert!(edits.contains("README.md"), "{edits}");
    // The refusal comes before any write.
    assert!(!f.ck.join("notes/plan.md").exists());
    let fork = refused(
        f.v(&[
            "commit",
            "--all-tracked",
            "--user",
            "me",
            "--comment",
            "c",
            "--date-override",
            "2026-12-02T10:00:30.000",
        ]),
        1,
        "commit behind",
    );
    assert!(
        fork.contains("make the edit again in the new version of the working file, instead of copying your copy back"),
        "{fork}"
    );
    ok(f.v(&["revert", "--path", "README.md"]), "revert");
    ok(f.v(&["update"]), "update");
    assert_eq!(
        std::fs::read_to_string(f.ck.join("notes/plan.md")).unwrap(),
        "team notes\n"
    );
    let mut text = std::fs::read_to_string(f.ck.join("README.md")).unwrap();
    text.push_str("mine\n");
    std::fs::write(f.ck.join("README.md"), text).unwrap();
    f.commit("mine", "2026-12-02T10:01:00.000", &[]);
    f.reads();
    f.verified();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock tip on `trunk` that adds the path of the private working file of a private
/// branch is admitted, and an update on `trunk` writes it. An edit of a file that the
/// stock tip changed is refused with the way to keep it.
fn a_stock_tip_that_needs_a_merge_or_holds_a_private_path() {
    let f = Fixture::new();
    let before = f.snapshot();
    std::fs::create_dir_all(f.tco.join("notes")).unwrap();
    std::fs::write(f.tco.join("notes/plan.md"), "team notes\n").unwrap();
    f.team(&["add", "notes/plan.md"]);
    f.team_edit("README.md", "b\n");
    f.team_commit("team plan", "2026-12-02T09:00:00", &[]);
    f.push_back();
    f.capture("collide", &before);
    collide_checks(&f);
}

#[test]
/// The rows of a stock tip that holds the path of the private working file of a private
/// branch give the checks of the oracle.
fn a_stock_tip_that_holds_a_private_path() {
    let f = Fixture::gossil();
    f.apply("collide");
    collide_checks(&f);
}

/// The checks after a stock close of a private branch, and its recovery.
fn private_close_checks(f: &Fixture) {
    f.reads();
    // Verify and each write refuse the control artifact with the same words.
    let message = rule_refuses(f, "names the private check-in");
    assert!(message.contains("Do not push this file"), "{message}");
    f.restore();
    ok(
        f.v(&[
            "branch",
            "close",
            "--user",
            "me",
            "--date-override",
            "2026-12-02T09:00:00.000",
            "privbranch",
        ]),
        "gos branch close",
    );
    f.verified();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock close of a private branch in the Gossil file names a private hash in a
/// public artifact. Reads work, verify names the fault, and the backup recovers.
fn a_stock_close_of_a_private_branch_is_refused() {
    let f = Fixture::new();
    let before = f.snapshot();
    let repo = f.repo.to_str().unwrap().to_owned();
    ok(
        f.fossil(&f.home, &["branch", "close", "privbranch", "-R", &repo]),
        "close",
    );
    f.capture("private-close", &before);
    private_close_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of a stock close of a private branch give the checks of the oracle.
fn a_stock_close_of_a_private_branch() {
    let f = Fixture::gossil();
    f.apply("private-close");
    private_close_checks(&f);
}

/// The checks after a stock cancel of the private tag `privtag`, and its recovery.
fn private_tag_cancel_checks(f: &Fixture) {
    f.reads();
    // Verify and each write refuse the control artifact with the same words.
    let message = rule_refuses(f, "cancels the private tag \"privtag\"");
    assert!(message.contains("Do not push this file"), "{message}");
    assert!(message.contains("(by rahul"), "{message}");
    f.restore();
    ok(
        f.v(&[
            "tag",
            "cancel",
            "--user",
            "me",
            "--date-override",
            "2026-12-02T09:00:00.000",
            "privtag",
            "trunk",
        ]),
        "gos tag cancel",
    );
    f.verified();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock cancel of a private tag in the Gossil file writes a public control artifact
/// that names the tag, so a clone would get its name. Reads work, verify and each
/// write name the fault, and the backup recovers.
fn a_stock_cancel_of_a_private_tag_is_refused() {
    let f = Fixture::new();
    let before = f.snapshot();
    let repo = f.repo.to_str().unwrap().to_owned();
    let public_controls =
        "SELECT count(*) FROM event e WHERE e.type='g' AND e.objid NOT IN(SELECT rid FROM private)";
    let controls: i64 = one(&f.repo, public_controls).parse().unwrap();
    ok(
        f.fossil(
            &f.home,
            &[
                "tag",
                "cancel",
                "privtag",
                "trunk",
                "--date-override",
                "2026-12-02T08:30:00",
                "-R",
                &repo,
            ],
        ),
        "cancel",
    );
    assert_eq!(one(&f.repo, public_controls), (controls + 1).to_string());
    f.capture("cancel-private-tag", &before);
    private_tag_cancel_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of a stock cancel of a private tag give the checks of the oracle.
fn a_stock_cancel_of_a_private_tag() {
    let f = Fixture::gossil();
    f.apply("cancel-private-tag");
    private_tag_cancel_checks(&f);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock `fossil branch new` from the check-in that has the private tag `privtag`
/// cancels that tag by a card of the new public check-in, so a clone would get its
/// name. Verify and each write name the fault, and the backup recovers.
fn a_stock_branch_from_a_privately_tagged_check_in_is_refused() {
    let f = Fixture::new();
    let before = f.snapshot();
    let repo = f.repo.to_str().unwrap().to_owned();
    ok(
        f.fossil(
            &f.home,
            &[
                "branch",
                "new",
                "rel2",
                "trunk",
                "--date-override",
                "2026-12-02T08:30:00",
                "-R",
                &repo,
            ],
        ),
        "branch new",
    );
    assert_eq!(
        one(
            &f.repo,
            "SELECT count(*) FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE t.tagname='sym-privtag' AND x.tagtype=0 AND x.srcid NOT IN(SELECT rid FROM private)"
        ),
        "1"
    );
    f.capture("branch-private-tag", &before);
    private_tag_cancel_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of a stock branch from a check-in with a private tag give the checks of the
/// oracle.
fn a_stock_branch_from_a_privately_tagged_check_in() {
    let f = Fixture::gossil();
    f.apply("branch-private-tag");
    private_tag_cancel_checks(&f);
}

/// Give the fixture a shared check-in that `commit --tag dual` tags, then a private tag
/// of the same name on the leaf of the private branch `privbranch`, and return the full
/// hash of the shared check-in.
fn shared_and_private_tag(f: &Fixture) -> String {
    ok(f.v(&["update", "trunk"]), "update trunk");
    std::fs::write(f.ck.join("hello.py"), "print('dual')\n").unwrap();
    f.commit("Tag dual", "2026-12-03T09:00:00.000", &["--tag", "dual"]);
    let shared = one(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN tagxref x ON x.rid=b.rid JOIN tag t ON t.tagid=x.tagid WHERE t.tagname='sym-dual' AND b.rid NOT IN(SELECT rid FROM private)",
    );
    ok(
        f.v(&[
            "tag",
            "add",
            "--user",
            "me",
            "--date-override",
            "2026-12-03T09:01:00.000",
            "dual",
            "privbranch",
        ]),
        "private dual",
    );
    f.verified();
    shared
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock cancel of a shared tag that a public check-in added is accepted, though a
/// private tag has the same name. The manifest of that check-in published the name, and
/// the cancel overwrote the row of `tagxref` that showed it.
fn a_stock_cancel_of_a_shared_tag_with_a_private_twin_is_accepted() {
    let f = Fixture::new();
    let shared = shared_and_private_tag(&f);
    let before = f.snapshot();
    let repo = f.repo.to_str().unwrap().to_owned();
    ok(
        f.fossil(
            &f.home,
            &[
                "tag",
                "cancel",
                "dual",
                &shared,
                "--date-override",
                "2026-12-03T09:30:00",
                "-R",
                &repo,
            ],
        ),
        "cancel",
    );
    f.verified();
    // A second stock cancel of the name, on an older shared check-in, is accepted too,
    // because the manifest of the tagged check-in still shows that the name is public.
    let older = f.public("Add script");
    ok(
        f.fossil(
            &f.home,
            &[
                "tag",
                "cancel",
                "dual",
                &older,
                "--date-override",
                "2026-12-03T09:31:00",
                "-R",
                &repo,
            ],
        ),
        "second cancel",
    );
    f.capture("cancel-shared-tag-twin", &before);
    f.verified();
    f.push_holds_nothing_private();
}

#[test]
/// The rows of a stock cancel of a shared tag with a private twin give the checks of the
/// oracle.
fn a_stock_cancel_of_a_shared_tag_with_a_private_twin() {
    let f = Fixture::gossil();
    shared_and_private_tag(&f);
    f.apply("cancel-shared-tag-twin");
    f.verified();
}

/// The hash of the first private artifact of the event type `kind`.
fn private_of(f: &Fixture, kind: &str) -> String {
    one(
        &f.repo,
        &format!(
            "SELECT b.uuid FROM event e JOIN blob b ON b.rid=e.objid JOIN private p ON p.rid=b.rid WHERE e.type='{kind}' ORDER BY b.rid LIMIT 1"
        ),
    )
}

/// The checks after `fossil publish` of the private artifact `hash`: the reads work,
/// verify and each write refuse it by name, and the backup recovers.
fn published_checks(f: &Fixture, hash: &str) {
    f.vcs_reads("work", &f.ck);
    let message = rule_refuses(f, &format!("the artifact {hash} is in the private ledger"));
    assert!(
        message.contains("as after a stock fossil publish"),
        "{message}"
    );
    assert!(message.contains("Do not push this file"), "{message}");
    f.restore();
    f.verified();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// `fossil publish` in the Gossil file of a private tag and of a private task makes
/// private content public in place. Verify and each write refuse it by name, so a
/// push never sends the private tag name or the task.
fn stock_publish_of_a_private_tag_and_task_is_refused() {
    let f = Fixture::new();
    let repo = f.repo.to_str().unwrap().to_owned();
    for (kind, patch) in [("g", "publish-tag"), ("t", "publish-task")] {
        let before = f.snapshot();
        let hash = private_of(&f, kind);
        ok(
            f.fossil(&f.home, &["publish", &hash, "-R", &repo]),
            "publish",
        );
        f.capture(patch, &before);
        published_checks(&f, &hash);
    }
    f.push_holds_nothing_private();
}

#[test]
/// The rows of `fossil publish` of a private tag and of a private task give the checks
/// of the oracle.
fn a_stock_publish_of_a_private_tag_and_task() {
    let f = Fixture::gossil();
    for (kind, patch) in [("g", "publish-tag"), ("t", "publish-task")] {
        let hash = private_of(&f, kind);
        f.apply(patch);
        published_checks(&f, &hash);
    }
}

/// The hash of the first private file of the history that no check-in holds as a delta
/// source and that has no event, a file version and not a check-in.
fn private_file(f: &Fixture) -> String {
    one(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN private p ON p.rid=b.rid WHERE NOT EXISTS(SELECT 1 FROM event e WHERE e.objid=b.rid) AND EXISTS(SELECT 1 FROM mlink m WHERE m.fid=b.rid) AND NOT EXISTS(SELECT 1 FROM delta d WHERE d.rid=b.rid) ORDER BY b.rid LIMIT 1",
    )
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// `fossil publish --only` of a private file makes a file public that has a file link
/// and no event. `fossil publish --only` of a private task, then `fossil tag add --raw
/// cluster` on it, gives the task the tag of a cluster. Verify and each write refuse
/// both by name, so a push never sends the file or the task.
fn stock_publish_of_a_file_and_a_task_tagged_as_a_cluster_is_refused() {
    let f = Fixture::new();
    let repo = f.repo.to_str().unwrap().to_owned();
    let before = f.snapshot();
    let file = private_file(&f);
    ok(
        f.fossil(&f.home, &["publish", "--only", &file, "-R", &repo]),
        "publish the file",
    );
    f.capture("publish-file", &before);
    published_checks(&f, &file);
    let before = f.snapshot();
    let task = private_of(&f, "t");
    ok(
        f.fossil(&f.home, &["publish", "--only", &task, "-R", &repo]),
        "publish the task",
    );
    ok(
        f.fossil(
            &f.home,
            &[
                "tag",
                "add",
                "--raw",
                "cluster",
                &task,
                "-R",
                &repo,
                "--user-override",
                "me",
                "--date-override",
                "2026-12-01T10:00:00",
            ],
        ),
        "tag the task as a cluster",
    );
    assert_eq!(
        one(
            &f.repo,
            &format!(
                "SELECT count(*) FROM tagxref x JOIN blob b ON b.rid=x.rid WHERE x.tagid=7 AND b.uuid='{task}'"
            )
        ),
        "1"
    );
    f.capture("publish-cluster", &before);
    published_checks(&f, &task);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of `fossil publish --only` of a private file, and of a private task with the
/// tag of a cluster, give the checks of the oracle.
fn a_stock_publish_of_a_file_and_a_task_tagged_as_a_cluster() {
    let f = Fixture::gossil();
    for (hash, patch) in [
        (private_file(&f), "publish-file"),
        (private_of(&f, "t"), "publish-cluster"),
    ] {
        f.apply(patch);
        published_checks(&f, &hash);
    }
}

#[test]
/// A hand edit that gives the receive record of a `fossil publish` the user ID 1 of a
/// stock receive record does not hide the publish: `g_receive` still holds the record,
/// so verify and each write refuse the artifact by name.
fn a_stock_publish_whose_receive_record_names_another_user() {
    let f = Fixture::gossil();
    let hash = private_of(&f, "g");
    f.apply("publish-tag");
    exec(
        &f.repo,
        &format!(
            "UPDATE rcvfrom SET uid=1 WHERE rcvid=(SELECT rcvid FROM blob WHERE uuid='{hash}')"
        ),
    );
    published_checks(&f, &hash);
}

#[test]
/// A public check-in that names a private file, as a hand edit of `private` gives, is
/// refused by verify and by each write, by the name of the file.
fn a_public_check_in_that_names_a_private_file() {
    let f = Fixture::gossil();
    exec(&f.repo, "PRAGMA wal_checkpoint(TRUNCATE)");
    f.save_backup();
    let file = one(
        &f.repo,
        "SELECT b.uuid FROM mlink m JOIN blob b ON b.rid=m.fid WHERE m.fid>0 AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=m.mid) ORDER BY m.fid LIMIT 1",
    );
    exec(
        &f.repo,
        &format!("INSERT INTO private(rid) SELECT rid FROM blob WHERE uuid='{file}'"),
    );
    rule_refuses(&f, &format!("names the private file {file}"));
    f.restore();
    f.verified();
}

/// The hash of the leaf of the private branch `privbranch`. A publish of it leaves a
/// public check-in whose parent is private.
fn private_tip(f: &Fixture) -> String {
    one(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.comment LIKE 'Idea PRIVBRANCHCOMMENT%'",
    )
}

/// The checks after `fossil publish` of the private tip, or a stock `fossil amend` of
/// its comment: verify and each write refuse the file alike, and the backup recovers.
fn tip_checks(f: &Fixture, name: &str) {
    // The published leaf names the private check-in before it as a parent, and holds a
    // version of the private working file that no public check-in held. The rule names
    // that file first.
    let words = if name == "publish-tip" {
        "is in the private ledger, as private content that Gossil wrote, and the public check-in"
    } else {
        "which this build does not read"
    };
    let message = rule_refuses(f, words);
    assert!(
        message.contains("Do not push this file") || name != "publish-tip",
        "{message}"
    );
    f.restore();
    f.verified();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// `fossil publish` of the leaf of a private branch makes public a check-in whose
/// parent is private. A stock `fossil amend
/// --comment` of the private tip writes a private control artifact with a card that
/// this build does not read. Verify and each write refuse both by name, with the
/// recovery.
fn stock_publish_and_amend_of_the_private_tip_are_refused() {
    let f = Fixture::new();
    let repo = f.repo.to_str().unwrap().to_owned();
    for name in ["publish-tip", "amend-private"] {
        let before = f.snapshot();
        let tip = private_tip(&f);
        let args: Vec<&str> = if name == "publish-tip" {
            vec!["publish", &tip, "-R", &repo]
        } else {
            vec!["amend", &tip, "--comment", "changed", "-R", &repo]
        };
        ok(f.fossil(&f.home, &args), name);
        f.capture(name, &before);
        tip_checks(&f, name);
    }
    f.push_holds_nothing_private();
}

#[test]
/// The rows of `fossil publish` of the private tip, and of a stock `fossil amend` of
/// its comment, give the checks of the oracle.
fn a_stock_publish_and_amend_of_the_private_tip() {
    for name in ["publish-tip", "amend-private"] {
        let f = Fixture::gossil();
        f.apply(name);
        tip_checks(&f, name);
    }
}

/// The ticket ID of the private task of the fixture.
fn private_ticket(f: &Fixture) -> String {
    one(
        &f.repo,
        "SELECT substr(tagname,5) FROM tag WHERE tagname GLOB 'tkt-*' ORDER BY tagid LIMIT 1",
    )
}

/// The checks after a stock artifact names the ticket of a private task: verify and
/// each write refuse it with `Do not push this file`, and the backup recovers.
fn ticket_checks(f: &Fixture) {
    f.reads();
    let message = rule_refuses(f, "names the ticket of the private task or project");
    assert!(message.contains("Do not push this file"), "{message}");
    f.restore();
    f.verified();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock `fossil ticket change` of a private task writes a public artifact whose K
/// card holds the private ticket ID. Verify and each write refuse it as an artifact
/// that shows private data, and the backup recovers.
fn a_stock_ticket_change_of_a_private_task_is_refused() {
    let f = Fixture::new();
    let repo = f.repo.to_str().unwrap().to_owned();
    let ticket = private_ticket(&f);
    ok(
        f.fossil(
            &f.home,
            &[
                "ticket", "change", &ticket, "+comment", "hello", "-q", "-R", &repo,
            ],
        ),
        "ticket change",
    );
    ticket_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// Gest makes a new ticket ID on each run, so no recorded patch fits this fixture. The
/// `tagxref` row of the `tkt-` tag that a stock `fossil ticket change` writes for its
/// public artifact gives the checks of the oracle.
fn a_stock_ticket_change_of_a_private_task() {
    let f = Fixture::gossil();
    let ticket = private_ticket(&f);
    exec(&f.repo, "PRAGMA wal_checkpoint(TRUNCATE)");
    f.save_backup();
    exec(
        &f.repo,
        &format!(
            "INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) SELECT x.tagid,1,b.rid,b.rid,NULL,2461000.5,b.rid FROM tagxref x JOIN tag t ON t.tagid=x.tagid,(SELECT max(rid) AS rid FROM blob WHERE rid NOT IN(SELECT rid FROM private)) b WHERE t.tagname='tkt-{ticket}'"
        ),
    );
    ticket_checks(&f);
}

#[test]
/// An attachment that the web pages of stock Fossil add to a private task is a public
/// artifact whose A card holds the private ticket ID. The command line of stock Fossil
/// attaches only to a wiki page or a technote, so the test writes the `attachment` row.
/// Verify and each write refuse the file with `Do not push this file`, a read goes on,
/// and the backup recovers. An attachment on a wiki page keeps the refusal of a table that must
/// stay empty.
fn a_stock_attachment_on_a_private_task_is_refused() {
    for (target, words) in [
        ("TICKET", "names the ticket"),
        ("Page", "unsupported nonempty table: attachment"),
    ] {
        let f = Fixture::gossil();
        let ticket = private_ticket(&f);
        exec(&f.repo, "PRAGMA wal_checkpoint(TRUNCATE)");
        f.save_backup();
        let target = target.replace("TICKET", &ticket);
        exec(
            &f.repo,
            &format!(
                "INSERT INTO attachment(attachid,isLatest,mtime,src,target,filename,comment,user) VALUES((SELECT max(rid) FROM blob WHERE rid NOT IN(SELECT rid FROM private)),1,2461000.5,'','{target}','a.txt','','rahul')"
            ),
        );
        let before = std::fs::read(&f.repo).unwrap();
        let repo = f.repo.to_str().unwrap().to_owned();
        // A read goes on, as beside any other artifact that stock Fossil added.
        ok(f.v(&["status"]), "status");
        ok(f.gos(&["i", "task", "list"]), "task list");
        let commit = [
            "commit",
            "--all-tracked",
            "--user",
            "me",
            "--comment",
            "c",
            "--date-override",
            "2026-12-09T10:00:00.000",
        ];
        let task = ["i", "task", "create", "Another", "--description", "d"];
        let sites: [(&str, Output); 4] = [
            ("verify", f.gos(&["v", "verify", "--repository", &repo])),
            ("commit", f.v(&commit)),
            ("revert", f.v(&["revert"])),
            ("task create", f.gos(&task)),
        ];
        for (site, output) in sites {
            let message = String::from_utf8_lossy(&output.stderr).into_owned();
            assert!(
                !output.status.success() && message.contains(words),
                "{site}: {message}"
            );
            assert_eq!(
                message.contains("Do not push this file"),
                words == "names the ticket",
                "{site}: {message}"
            );
        }
        assert_eq!(std::fs::read(&f.repo).unwrap(), before);
        f.restore();
        f.verified();
    }
}

/// The private files of the cases of equal bytes: an empty file, and a file with bytes
/// that a stock clone also commits.
const EQUAL_BYTES: &[(&str, &str)] = &[("empty", ""), ("bytes", "the same words\n")];

/// Commit the private files of the cases of equal bytes, `notes/empty.txt` and
/// `notes/bytes.txt`, on the private branch `privbranch`, and go back to `trunk`.
fn equal_setup(f: &Fixture) {
    ok(f.v(&["update", "privbranch"]), "update privbranch");
    for (name, text) in EQUAL_BYTES {
        let path = format!("notes/{name}.txt");
        std::fs::write(f.ck.join(&path), text).unwrap();
        ok(f.v(&["add", "--path", &path]), "add");
    }
    f.commit("PRIVEQUAL", "2026-12-01T09:30:00", &[]);
    ok(f.v(&["update", "trunk"]), "update trunk");
}

/// The checks of a case of equal bytes. The empty file shows nothing, so verify and
/// each write admit it by any route, and a push from the file then sends nothing
/// private. Fossil makes public each file that a public check-in names, also when the
/// sender held only its hash, so verify and each write refuse other equal bytes by any
/// route, with `Do not push this file`. The oracle, which has stock Fossil, also
/// pushes, and runs the recovery: the backup, then a publication with gos, after which
/// a stock check-in of the same bytes is admitted.
fn equal_checks(f: &Fixture, bytes: &str, way: &str, oracle: bool) {
    f.reads();
    if bytes == "empty" {
        f.verified();
        f.owner_commits(3);
        if oracle {
            f.push_holds_nothing_private();
            let names = rows(&f.clone, "SELECT name FROM filename");
            assert!(
                names.iter().all(|name| !name.starts_with("notes/")),
                "{names:?}"
            );
        }
        return;
    }
    let message = rule_refuses(
        f,
        "is in the private ledger, as private content that Gossil wrote, and the public check-in",
    );
    // The recovery says first not to push, then that only the backup undoes the
    // check-in, then how to publish the bytes with gos.
    let order = [
        "Do not push this file",
        "restore the backup",
        "commit the working file in a working copy on a shared branch",
    ];
    let places: Vec<usize> = order
        .iter()
        .map(|words| {
            message
                .find(words)
                .unwrap_or_else(|| panic!("{words}: {message}"))
        })
        .collect();
    assert!(places.is_sorted(), "{message}");
    f.restore();
    f.verified();
    if oracle && way != "direct" {
        // The recovery: publish the bytes with a commit on `trunk`, then the clone
        // pushes the same check-in again, which Gossil now admits.
        let path = format!("notes/{bytes}.txt");
        std::fs::create_dir_all(f.ck.join("notes")).unwrap();
        std::fs::write(f.ck.join(&path), "the same words\n").unwrap();
        ok(f.v(&["add", "--path", &path]), "add");
        f.commit("publish", "2026-12-01T09:40:00.000", &[]);
        f.push_back();
        f.verified();
        f.owner_commits(3);
        f.push_holds_nothing_private();
    }
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock check-in of a file whose bytes equal those of a private file, by a push, a
/// pull or a stock commit in the file, for the empty file and for other bytes. Only the
/// empty file is admitted.
fn stock_check_ins_of_bytes_equal_to_a_private_file() {
    for (bytes, text) in EQUAL_BYTES {
        for way in ["push", "pull", "direct"] {
            let f = Fixture::new();
            equal_setup(&f);
            let before = f.snapshot();
            std::fs::copy(&before, &f.backup).unwrap();
            let path = format!("pkg/{bytes}.txt");
            if way == "direct" {
                let direct = f.home.join("direct");
                std::fs::create_dir_all(direct.join("pkg")).unwrap();
                let repo = f.repo.to_str().unwrap().to_owned();
                ok(
                    f.fossil(&direct, &["open", "--force", &repo, "trunk"]),
                    "open",
                );
                std::fs::write(direct.join(&path), text).unwrap();
                ok(f.fossil(&direct, &["add", &path]), "add");
                let commit = [
                    "commit",
                    "-m",
                    "same",
                    "--date-override",
                    "2026-12-02T09:00:00",
                ];
                ok(f.fossil(&direct, &commit), "commit");
                ok(f.fossil(&direct, &["close", "--force"]), "close");
            } else {
                std::fs::create_dir_all(f.tco.join("pkg")).unwrap();
                std::fs::write(f.tco.join(&path), text).unwrap();
                f.team(&["add", &path]);
                f.team_commit("same", "2026-12-02T09:00:00", &[]);
                if way == "push" {
                    f.push_back();
                } else {
                    let clone = f.clone.to_str().unwrap().to_owned();
                    let repo = f.repo.to_str().unwrap().to_owned();
                    ok(
                        f.fossil(&f.home, &["pull", &clone, "-R", &repo, "--once"]),
                        "pull",
                    );
                }
            }
            f.capture(&format!("equal-{bytes}-{way}"), &before);
            equal_checks(&f, bytes, way, true);
        }
    }
}

#[test]
/// The rows of the oracle of equal bytes give its checks.
fn stock_check_ins_of_equal_bytes() {
    for (bytes, _) in EQUAL_BYTES {
        for way in ["push", "pull", "direct"] {
            let f = Fixture::gossil();
            equal_setup(&f);
            f.apply(&format!("equal-{bytes}-{way}"));
            equal_checks(&f, bytes, way, false);
        }
    }
}

/// Put in the clone a check-in on the tip of `trunk` that also names `hash` as the
/// file `pkg/crafted.txt`, though the clone does not hold it, and push it into the file.
fn push_crafted_manifest(f: &Fixture, hash: &str) {
    let clone = f.clone.to_str().unwrap().to_owned();
    let tip = one(
        &f.clone,
        "SELECT b.uuid FROM blob b JOIN leaf l ON l.rid=b.rid JOIN tagxref x ON x.rid=b.rid JOIN tag t ON t.tagid=x.tagid AND t.tagname='sym-trunk' LIMIT 1",
    );
    let artifact = ok(
        f.fossil(&f.home, &["artifact", &tip, "-R", &clone]),
        "artifact",
    );
    let mut files: Vec<String> = artifact
        .lines()
        .filter(|line| line.starts_with("F "))
        .map(str::to_owned)
        .collect();
    files.push(format!("F pkg/crafted.txt {hash}"));
    files.sort_by(|a, b| a.split(' ').nth(1).cmp(&b.split(' ').nth(1)));
    let mut body = String::from("C crafted\nD 2026-12-02T10:00:00.000\n");
    for line in files {
        body.push_str(&line);
        body.push('\n');
    }
    body.push_str(&format!("P {tip}\nU me\n"));
    let digest = md5_hex(body.as_bytes());
    body.push_str(&format!("Z {digest}\n"));
    let path = f.home.join("crafted.txt");
    std::fs::write(&path, body).unwrap();
    let put = ["test-content-put", path.to_str().unwrap(), "-R", &clone];
    ok(f.fossil(&f.home, &put), "content put");
    ok(f.fossil(&f.home, &["rebuild", "-R", &clone]), "rebuild");
    f.push_back();
}

/// The checks after a crafted check-in named a private artifact: verify and each write
/// refuse it with `Do not push this file`, and the backup recovers.
fn crafted_checks(f: &Fixture) {
    crafted_refused(f);
}

/// The refusals of [`crafted_checks`], without the reads.
fn crafted_refused(f: &Fixture) {
    let message = rule_refuses(
        f,
        "is in the private ledger, as private content that Gossil wrote, and the public check-in",
    );
    assert!(message.contains("Do not push this file"), "{message}");
    f.restore();
    f.verified();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock check-in whose F card names the hash of a private file, or of the artifact
/// of a private task, which the clone that pushes it does not hold. Fossil makes the
/// artifact public when it crosslinks the check-in, so verify and each write refuse it
/// as private content made public, though a push brought it.
fn a_crafted_check_in_that_names_a_private_artifact_is_refused() {
    for name in ["file", "ticket"] {
        let f = Fixture::new();
        let before = f.snapshot();
        let hash = if name == "file" {
            one(
                &f.repo,
                "SELECT b.uuid FROM blob b JOIN private p ON p.rid=b.rid JOIN mlink m ON m.fid=b.rid JOIN filename n ON n.fnid=m.fnid WHERE n.name='notes/plan.md' LIMIT 1",
            )
        } else {
            one(
                &f.repo,
                "SELECT b.uuid FROM blob b JOIN private p ON p.rid=b.rid JOIN tagxref x ON x.rid=b.rid JOIN tag t ON t.tagid=x.tagid AND t.tagname GLOB 'tkt-*' LIMIT 1",
            )
        };
        push_crafted_manifest(&f, &hash);
        if name == "file" {
            f.capture("crafted-file", &before);
        }
        if name == "file" {
            crafted_checks(&f);
        } else {
            // The task artifact is no longer private, so `task show` refuses its rows
            // as a changed issue, with no recovery; verify and the writes say it.
            crafted_refused(&f);
        }
        // The clone wrote the hash itself, so a push from the restored file must not
        // send the bytes: the clone holds the hash as a phantom only.
        let repo = f.repo.to_str().unwrap().to_owned();
        let clone = f.clone.to_str().unwrap().to_owned();
        ok(
            f.fossil(&f.home, &["push", &clone, "-R", &repo, "--once"]),
            "push",
        );
        let held = one(
            &f.clone,
            &format!("SELECT count(*) FROM blob WHERE uuid='{hash}' AND size>=0"),
        );
        assert_eq!(held, "0", "the clone holds the bytes of {hash}");
    }
}

#[test]
/// The rows of a crafted check-in that names a private file give the checks of the
/// oracle. The artifact of a task has a new hash on each run, so only the oracle tries
/// it.
fn a_crafted_check_in_that_names_a_private_file() {
    let f = Fixture::gossil();
    f.apply("crafted-file");
    crafted_checks(&f);
}

/// The checks after a stock commit of private bytes, and its recovery.
fn exposed_checks(f: &Fixture) {
    f.reads();
    // The rule names the stock check-in that holds the file, before the rule of a
    // plain publish.
    rule_refuses(
        f,
        "is in the private ledger, as private content that Gossil wrote, and the public check-in",
    );
    f.restore();
    f.verified();
    f.owner_commits(3);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock commit in the Gossil file of the bytes of a private file makes that content
/// public. Reads work, verify and a commit name the file, and the backup recovers.
fn a_stock_commit_of_private_bytes_is_refused() {
    let f = Fixture::new();
    let before = f.snapshot();
    let direct = f.home.join("direct");
    std::fs::create_dir_all(&direct).unwrap();
    let repo = f.repo.to_str().unwrap().to_owned();
    ok(
        f.fossil(&direct, &["open", "--force", &repo, "trunk"]),
        "open the file",
    );
    std::fs::write(direct.join("copy.md"), PLAN).unwrap();
    ok(f.fossil(&direct, &["add", "copy.md"]), "add");
    ok(
        f.fossil(
            &direct,
            &[
                "commit",
                "-m",
                "copy",
                "--date-override",
                "2026-12-02T09:00:00",
            ],
        ),
        "commit",
    );
    ok(f.fossil(&direct, &["close"]), "close");
    f.capture("exposed", &before);
    exposed_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of a stock commit of private bytes give the checks of the oracle.
fn a_stock_commit_of_private_bytes() {
    let f = Fixture::gossil();
    f.apply("exposed");
    exposed_checks(&f);
}

/// The checks of a stock branch on the name of the private line, or a propagating tag.
fn private_name_checks(f: &Fixture) -> String {
    f.reads();
    let message = f.verify_refuses();
    assert!(message.contains("fossil purge"), "{message}");
    message
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock branch on the name of the private line, and a propagating tag, are refused
/// with the recovery: restore the backup, and purge the artifact in the clone.
fn a_stock_private_name_and_a_propagating_tag_are_refused() {
    for propagate in [false, true] {
        let f = Fixture::new();
        let before = f.snapshot();
        if propagate {
            f.team(&["tag", "add", "--propagate", "spread", "trunk"]);
        } else {
            f.team_edit("README.md", "z\n");
            f.team_commit(
                "bad branch",
                "2026-12-02T09:00:00",
                &["--branch", &format!("gossil-private/{SERVER}")],
            );
        }
        f.push_back();
        f.capture(&format!("private-name-{propagate}"), &before);
        private_name_checks(&f);
        let wrong = rows(
            &f.repo,
            "SELECT b.uuid FROM blob b WHERE NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid) AND b.rid=(SELECT max(objid) FROM event WHERE type IN('ci','g'))",
        );
        let hash = wrong.first().unwrap().clone();
        let artifact = f.fossil(
            &f.home,
            &["artifact", &hash, "-R", f.repo.to_str().unwrap()],
        );
        assert!(artifact.status.success());
        f.restore();
        f.team(&["update", "trunk"]);
        let kind = if propagate { "artifacts" } else { "checkins" };
        f.team(&["purge", kind, &hash]);
        f.team_edit("README.md", "fine\n");
        f.team_commit("again", "2026-12-02T09:10:00", &[]);
        f.push_back();
        f.reads();
        f.verified();
        f.owner_commits(3);
        f.push_holds_nothing_private();
    }
}

#[test]
/// The rows of a stock branch on the name of the private line, and of a propagating
/// tag, give the checks of the oracle, and a write refuses the branch too.
fn a_stock_private_name_and_a_propagating_tag() {
    for propagate in [false, true] {
        let f = Fixture::gossil();
        f.apply(&format!("private-name-{propagate}"));
        let message = private_name_checks(&f);
        if propagate {
            rule_refuses(&f, "propagating tag");
        } else {
            assert!(message.contains("gossil-private/"), "{message}");
            let update = refused(f.v(&["update"]), 1, "update");
            assert!(update.contains("fossil purge"), "{update}");
        }
        f.restore();
        f.verified();
    }
}

/// The words of a refusal of the full proof that names the artifacts that arrived.
const ARRIVED: &str = "Stock Fossil added artifacts since the last write of Gossil";

/// The stock writes that the full proof refuses, and the words of each refusal.
const ARRIVALS: [(&str, &str); 8] = [
    ("arrival-cancel-trunk", ARRIVED),
    ("arrival-raw-closed", ARRIVED),
    ("arrival-private-tag", "starts with gossil-private/"),
    ("arrival-branchcolor", "T *bgcolor"),
    ("arrival-side-rename", "is a merge that renames a file"),
    ("arrival-private-on-trunk", ARRIVED),
    ("arrival-raw-blob", ARRIVED),
    ("arrival-private-basis", ARRIVED),
];

/// Make the history that an arrival case needs before its stock write: a second
/// shared check-in, whose `trunk` a stock cancel cuts, or that a raw `closed` tag closes.
fn arrival_setup(f: &Fixture, name: &str) {
    if name == "arrival-cancel-trunk" || name == "arrival-raw-closed" {
        std::fs::write(f.ck.join("README.md"), "# Hello\nsecond\n").unwrap();
        f.commit("second shared", "2026-12-01T12:00:00.000", &[]);
    }
}

/// Make the stock write of an arrival case, in the clone with a push back, or in the
/// Gossil file itself.
fn arrival_write(f: &Fixture, name: &str) {
    let repo = f.repo.to_str().unwrap().to_owned();
    let shared = one(
        &f.repo,
        "SELECT b.uuid FROM event e JOIN blob b ON b.rid=e.objid WHERE e.type='ci' AND b.rid NOT IN(SELECT rid FROM private) ORDER BY e.mtime DESC LIMIT 1",
    );
    let direct = |args: &[&str]| {
        let mut all = args.to_vec();
        all.extend_from_slice(&["-R", &repo]);
        ok(f.fossil(&f.home, &all), name);
    };
    match name {
        "arrival-cancel-trunk" => direct(&["tag", "cancel", "trunk", &shared]),
        "arrival-raw-closed" => direct(&["tag", "add", "--raw", "closed", &shared]),
        "arrival-private-tag" => direct(&["tag", "add", "gossil-private/x", &shared]),
        "arrival-branchcolor" => {
            f.team_edit("README.md", "color\n");
            f.team_commit(
                "stock color",
                "2026-12-02T09:00:00",
                &["--branch", "side", "--branchcolor", "#00ff00"],
            );
            f.push_back();
        }
        "arrival-side-rename" => {
            f.team_edit("README.md", "side\n");
            f.team_commit("side start", "2026-12-02T09:00:00", &["--branch", "side"]);
            f.team(&[
                "branch",
                "new",
                "side2",
                "side",
                "--date-override",
                "2026-12-02T09:01:00",
            ]);
            f.team(&["update", "side2"]);
            f.team(&["mv", "--hard", "README.md", "README2.md"]);
            f.team_commit("rename", "2026-12-02T09:02:00", &[]);
            f.team(&["update", "side"]);
            f.team(&["merge", "side2"]);
            f.team_commit("merge with rename", "2026-12-02T09:03:00", &[]);
            f.push_back();
        }
        "arrival-private-on-trunk" => {
            let dir = f.home.join("stock-private");
            std::fs::create_dir_all(&dir).unwrap();
            ok(f.fossil(&dir, &["open", "--force", &repo, "trunk"]), name);
            std::fs::write(dir.join("README.md"), "# Hello\nstock private\n").unwrap();
            let commit = [
                "commit",
                "--private",
                "-m",
                "stock private",
                "--date-override",
                "2026-12-02T09:00:00",
            ];
            ok(f.fossil(&dir, &commit), name);
            ok(f.fossil(&dir, &["close", "--force"]), name);
        }
        "arrival-raw-blob" => {
            let raw = f.home.join("raw.txt");
            std::fs::write(&raw, "raw blob\n").unwrap();
            direct(&["test-content-put", raw.to_str().unwrap()]);
        }
        "arrival-private-basis" => {
            direct(&["branch", "new", "leaked", &private_tip(f)]);
        }
        _ => unreachable!("{name}"),
    }
}

/// The checks of an arrival case. Each read works in both checkouts and says that
/// stock artifacts arrived. Verify and each write refuse the file alike, from both
/// checkouts, and change no byte. The backup then verifies, and takes commits.
fn arrival_checks(f: &Fixture, two: &Path, words: &str) {
    for (id, dir) in [("work", f.ck.as_path()), ("two", two)] {
        let status = f.v_in(id, dir, &["status"]);
        let note = String::from_utf8_lossy(&status.stderr).into_owned();
        assert!(
            note.contains("NOTE: stock Fossil added artifacts"),
            "{id}: {note}"
        );
        f.vcs_reads(id, dir);
    }
    let message = rule_refuses(f, words);
    let before = std::fs::read(&f.repo).unwrap();
    std::fs::write(two.join("README.md"), "# Hello\ntwo\n").unwrap();
    for args in [
        vec![
            "commit",
            "--all-tracked",
            "--user",
            "me",
            "--comment",
            "two",
            "--date-override",
            "2026-12-02T10:00:00.000",
        ],
        vec![
            "commit",
            "--all-tracked",
            "--user",
            "me",
            "--comment",
            "two",
            "--date-override",
            "2026-12-02T10:00:00.000",
            "--branch",
            "two",
        ],
        vec!["update"],
    ] {
        let output = f.v_in("two", two, &args);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(1), "two {args:?}: {stderr}");
        assert!(stderr.contains(words), "two {args:?}: {stderr}");
    }
    assert_eq!(
        std::fs::read(&f.repo).unwrap(),
        before,
        "a refused write changed the file"
    );
    if words == ARRIVED {
        assert!(
            message.contains("a backup that gos v verify accepts"),
            "{message}"
        );
    }
    // The backup is from before the setup of the case, so the checkout drops the
    // edits that the setup committed.
    f.restore();
    ok(f.v(&["revert"]), "revert");
    f.verified();
    f.owner_commits(3);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// Stock writes that the full proof refuses: a cancel of `trunk`, a raw `closed` tag,
/// a tag of a private name, a branch color, a merge that renames a file on a side
/// branch, a private commit at `trunk`, a raw blob, and a branch from a private
/// check-in. The first write after each runs the full proof, so verify and each write
/// refuse it alike from two checkouts, and reads go on.
fn stock_writes_that_the_proof_refuses_are_refused_at_arrival() {
    for (name, words) in ARRIVALS {
        eprintln!("case {name}");
        let f = Fixture::new();
        let two = f.second();
        arrival_setup(&f, name);
        let before = f.snapshot();
        arrival_write(&f, name);
        f.capture(name, &before);
        arrival_checks(&f, &two, words);
    }
}

#[test]
/// The rows of each stock write that the full proof refuses give the checks of the
/// oracle.
fn stock_writes_that_the_proof_refuses() {
    for (name, words) in ARRIVALS {
        eprintln!("case {name}");
        let f = Fixture::gossil();
        let two = f.second();
        arrival_setup(&f, name);
        f.apply(name);
        arrival_checks(&f, &two, words);
    }
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock tag of the root is a tag of a public check-in, which Gossil admits: verify
/// passes, and commits from both checkouts go on.
fn a_stock_tag_of_the_root_is_admitted() {
    let f = Fixture::new();
    let two = f.second();
    let before = f.snapshot();
    let root = one(&f.repo, "SELECT uuid FROM blob WHERE rid=1");
    let repo = f.repo.to_str().unwrap().to_owned();
    ok(
        f.fossil(&f.home, &["tag", "add", "rootag", &root, "-R", &repo]),
        "tag the root",
    );
    f.capture("arrival-tag-root", &before);
    root_tag_checks(&f, &two);
}

#[test]
/// The rows of a stock tag of the root give the checks of the oracle.
fn a_stock_tag_of_the_root() {
    let f = Fixture::gossil();
    let two = f.second();
    f.apply("arrival-tag-root");
    root_tag_checks(&f, &two);
}

#[test]
/// A date of noon UTC is a whole Julian day, which SQLite stores as an integer. A
/// private tag at noon, written after a stock arrival, passes verify, and so does
/// each write after the next arrival, which runs the same proof.
fn a_private_tag_at_noon_after_a_stock_arrival() {
    let f = Fixture::gossil();
    f.apply("arrival-tag-root");
    // The first noon after the newest event, which a capture of the patch dates by the
    // clock. A whole Julian day is noon UTC.
    let noon = one(
        &f.repo,
        "SELECT strftime('%Y-%m-%dT%H:%M:%S', CAST(max(mtime) AS INTEGER)+1) FROM event",
    );
    let noon = noon.as_str();
    let tag = [
        "tag",
        "add",
        "--user",
        "me",
        "--date-override",
        noon,
        "noon",
        "trunk",
    ];
    ok(f.v(&tag), "a private tag at noon");
    assert_eq!(
        one(
            &f.repo,
            "SELECT typeof(x.mtime) FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE t.tagname='sym-noon'"
        ),
        "integer"
    );
    f.verified();
    f.owner_commits(3);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock tag at noon UTC, pushed back, is admitted by verify and by each write, and a
/// private tag at noon after it passes verify too.
fn stock_and_private_tags_at_noon_are_admitted() {
    let f = Fixture::new();
    let noon = "2026-12-09T12:00:00";
    f.team(&["tag", "add", "--date-override", noon, "stocknoon", "trunk"]);
    f.push_back();
    f.verified();
    let tag = [
        "tag",
        "add",
        "--user",
        "me",
        "--date-override",
        "2026-12-10T12:00:00",
        "noon",
        "trunk",
    ];
    ok(f.v(&tag), "a private tag at noon");
    f.verified();
    f.owner_commits(3);
    f.verified();
}

/// The checks of a stock tag of the root: it is admitted at verify and at the first
/// write, and a second write compares only the mark.
fn root_tag_checks(f: &Fixture, two: &Path) {
    f.vcs_reads("two", two);
    f.verified();
    f.owner_commits(3);
    assert_eq!(
        one(
            &f.repo,
            "SELECT rid=(SELECT max(rid) FROM blob) FROM g_admitted"
        ),
        "1"
    );
    f.vcs_reads("two", two);
}

/// Make a stock commit in the Gossil file itself, from a `fossil open` at `version`.
fn direct_commit(f: &Fixture, version: &str, steps: &[(&str, &str, &[&str])]) {
    let direct = f.home.join("direct");
    std::fs::create_dir_all(&direct).unwrap();
    let repo = f.repo.to_str().unwrap().to_owned();
    ok(
        f.fossil(&direct, &["open", "--force", &repo, version]),
        "open the file",
    );
    for (step, (comment, date, extra)) in steps.iter().enumerate() {
        if step == 0 {
            std::fs::write(direct.join("copy.md"), PLAN).unwrap();
            ok(f.fossil(&direct, &["add", "copy.md"]), "add");
        } else if step == 1 {
            ok(f.fossil(&direct, &["rm", "copy.md"]), "rm");
            std::fs::remove_file(direct.join("copy.md")).unwrap();
        } else {
            std::fs::write(direct.join("more.txt"), format!("{step}\n")).unwrap();
            ok(f.fossil(&direct, &["add", "more.txt"]), "add more");
        }
        let mut args = vec!["commit", "-m", comment, "--date-override", date];
        args.extend_from_slice(extra);
        ok(f.fossil(&direct, &args), "commit");
    }
    ok(f.fossil(&direct, &["close", "--force"]), "close");
}

/// The checks of private bytes that stock Fossil made public off the tip: reads work,
/// and verify, an update and a shared commit refuse them by the check-in that made
/// them public, and change no file.
fn exposed_off_tip_checks(f: &Fixture) {
    f.reads();
    let message = f.verify_refuses();
    assert!(message.contains("is in the private ledger"), "{message}");
    let checkins = one(&f.repo, "SELECT count(*) FROM event WHERE type='ci'");
    let update = refused(f.v(&["update"]), 1, "update");
    assert!(update.contains("(by rahul"), "{update}");
    assert!(update.contains("fossil purge checkins"), "{update}");
    std::fs::write(f.ck.join("hello.py"), "print('hi')\nmine\n").unwrap();
    let commit = refused(
        f.v(&[
            "commit",
            "--all-tracked",
            "--user",
            "me",
            "--comment",
            "c",
            "--date-override",
            "2026-12-03T10:00:00.000",
        ]),
        1,
        "commit",
    );
    assert!(commit.contains("is in the private ledger"), "{commit}");
    assert_eq!(
        one(&f.repo, "SELECT count(*) FROM event WHERE type='ci'"),
        checkins
    );
    // The refused update wrote no working file of a stock check-in.
    assert_eq!(
        std::fs::read_to_string(f.ck.join("README.md")).unwrap(),
        "# Hello\n"
    );
    assert!(!f.ck.join("copy.md").exists() && !f.ck.join("more.txt").exists());
    // A revert is a write too, so it refuses as well; the backup recovers.
    refused(f.v(&["revert", "--path", "hello.py"]), 1, "revert");
    f.restore();
    f.verified();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// Private bytes that a stock commit made public stay refused by each write after a
/// stock removal and a later stock commit, and on a stock fork from an older check-in.
fn stock_commits_of_private_bytes_off_the_tip_are_refused() {
    for fork in [false, true] {
        let f = Fixture::new();
        let name = if fork {
            own_commit(&f);
            "exposed-fork"
        } else {
            "exposed-old"
        };
        let before = f.snapshot();
        if fork {
            let older = f.public("Add script");
            direct_commit(
                &f,
                &older,
                &[("copy", "2026-12-02T09:00:00", &["--allow-fork"][..])],
            );
        } else {
            direct_commit(
                &f,
                "trunk",
                &[
                    ("copy", "2026-12-02T09:00:00", &[][..]),
                    ("rm", "2026-12-02T09:01:00", &[][..]),
                    ("more", "2026-12-02T09:02:00", &[][..]),
                ],
            );
        }
        f.capture(name, &before);
        exposed_off_tip_checks(&f);
    }
}

#[test]
/// The rows of stock commits of private bytes off the tip give the checks of the oracle.
fn stock_commits_of_private_bytes_off_the_tip() {
    for fork in [false, true] {
        let f = Fixture::gossil();
        let name = if fork {
            own_commit(&f);
            "exposed-fork"
        } else {
            "exposed-old"
        };
        f.apply(name);
        exposed_off_tip_checks(&f);
    }
}

/// The checks of a stock branch that grows from a stock check-in on the name of the
/// private line: the reads work, and verify and each write refuse it.
fn private_name_branch_checks(f: &Fixture) {
    f.reads();
    let message = f.verify_refuses();
    assert!(message.contains("gossil-private/"), "{message}");
    let update = refused(f.v(&["update"]), 1, "update");
    assert!(update.contains("fossil purge"), "{update}");
    std::fs::write(f.ck.join("hello.py"), "print('hi')\nmine\n").unwrap();
    let commit = refused(
        f.v(&[
            "commit",
            "--all-tracked",
            "--user",
            "me",
            "--comment",
            "c",
            "--date-override",
            "2026-12-03T10:00:00.000",
        ]),
        1,
        "commit",
    );
    assert!(commit.contains("gossil-private/"), "{commit}");
    let revert = refused(f.v(&["revert", "--path", "hello.py"]), 1, "revert");
    assert!(revert.contains("gossil-private/"), "{revert}");
    f.restore();
    ok(f.v(&["revert", "--path", "hello.py"]), "revert");
    f.verified();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock branch that grows from a stock check-in on the name of the private line
/// leaves the reads working.
fn a_stock_branch_from_a_private_name() {
    let f = Fixture::new();
    let before = f.snapshot();
    f.team_edit("README.md", "z\n");
    f.team_commit(
        "bad branch",
        "2026-12-02T09:00:00",
        &["--branch", &format!("gossil-private/{SERVER}")],
    );
    f.team_edit("README.md", "y\n");
    f.team_commit("feat2", "2026-12-02T09:01:00", &["--branch", "feat2"]);
    f.team_edit("README.md", "x\n");
    f.team_commit("feat2b", "2026-12-02T09:02:00", &[]);
    f.push_back();
    f.capture("private-name-branch", &before);
    private_name_branch_checks(&f);
}

#[test]
/// The rows of a stock branch from a check-in on the name of the private line give the
/// checks of the oracle.
fn a_stock_branch_that_grows_from_a_private_name() {
    let f = Fixture::gossil();
    f.apply("private-name-branch");
    private_name_branch_checks(&f);
}

/// The checks of a stock fork from the root with two check-ins, beside a stock
/// commit with a tag: status warns of the fork, and the owner commits on `trunk`.
fn root_fork_checks(f: &Fixture) {
    let status = ok(f.v(&["status"]), "status");
    assert!(
        status.contains("WARNING: trunk has a second open leaf"),
        "{status}"
    );
    // The stock commit with the tag follows the version of the checkout, so status
    // gives it a note, and the fork from the root a warning.
    assert!(status.contains("NOTE: trunk moved to"), "{status}");
    assert_eq!(status.matches("NOTE:").count(), 1, "{status}");
    assert_eq!(status.matches("WARNING:").count(), 1, "{status}");
    let tags = ok(f.v(&["tag", "list"]), "tag list");
    assert!(tags.contains("stocktag2"), "{tags}");
    f.admitted_here();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock commit with a tag, then a stock fork of two check-ins from the root, are
/// admitted, and the owner commits on `trunk` after them.
fn a_stock_fork_of_two_check_ins_from_the_root() {
    let f = Fixture::new();
    let before = f.snapshot();
    f.team_edit("README.md", "t\n");
    f.team_commit(
        "stock tagged",
        "2026-12-02T09:00:00",
        &["--tag", "stocktag2"],
    );
    let root = one(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.type='ci' ORDER BY e.mtime LIMIT 1",
    );
    f.team(&["update", &root]);
    std::fs::write(f.tco.join("fork.txt"), "fork\n").unwrap();
    f.team(&["add", "fork.txt"]);
    f.team_commit("root fork", "2026-12-02T09:01:00", &["--allow-fork"]);
    f.team_edit("fork.txt", "again\n");
    f.team_commit("root fork 2", "2026-12-02T09:02:00", &[]);
    f.push_back();
    f.capture("root-fork", &before);
    root_fork_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of a stock fork of two check-ins from the root give the checks of the
/// oracle.
fn a_stock_fork_from_the_root() {
    let f = Fixture::gossil();
    f.apply("root-fork");
    root_fork_checks(&f);
    // On a fork, plain update moves the working copy to the leaf of that fork, as
    // fossil update does, and not to the tip of trunk.
    let first = one(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.type='ci' AND e.comment='root fork'",
    );
    let leaf = one(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.type='ci' AND e.comment='root fork 2'",
    );
    ok(f.v(&["checkout", &first]), "checkout root fork");
    assert_eq!(
        std::fs::read_to_string(f.ck.join("fork.txt")).unwrap(),
        "fork\n"
    );
    ok(f.v(&["update"]), "plain update on the fork");
    assert_eq!(
        std::fs::read_to_string(f.ck.join("fork.txt")).unwrap(),
        "fork\nagain\n"
    );
    let info = ok(f.v(&["info"]), "info");
    assert!(info.contains(&leaf), "{info}");
}

/// The checks of an artifact that this build refuses even in a read, or in `verify`
/// alone: the refusal names it and the recovery, and the backup recovers.
fn refused_artifact_checks(f: &Fixture, read: bool, named: &str) {
    if read {
        let timeline = refused(f.v(&["timeline"]), 1, "timeline");
        assert!(timeline.contains(named), "{timeline}");
        assert!(timeline.contains("fossil purge"), "{timeline}");
    } else {
        f.reads();
    }
    // Verify and each write refuse the artifact alike.
    let message = rule_refuses(f, named);
    assert!(message.contains("fossil purge"), "{message}");
    f.restore();
    f.verified();
    f.owner_commits(3);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock delta manifest, which `fossil commit --delta` writes in a clone with the
/// setting forbid-delta-manifests off, is refused even by a read, and a stock technote by `verify`, each with the
/// recovery.
fn a_stock_delta_manifest_and_a_technote_are_refused() {
    for name in ["delta", "technote"] {
        let f = Fixture::new();
        let before = f.snapshot();
        if name == "delta" {
            // Stock Fossil refuses `commit --delta` unless the setting
            // forbid-delta-manifests is off, so the test puts the check-in that a clone
            // with that setting off could push.
            let script = f.public("Add script");
            put_checkin(&f, &format!("B {script}\n"), &script, "");
        } else {
            std::fs::write(f.tco.join("note.txt"), "note\n").unwrap();
            f.team(&[
                "wiki",
                "create",
                "Note",
                "note.txt",
                "--technote",
                "2026-12-02 09:00:00",
            ]);
        }
        f.push_back();
        f.capture(name, &before);
        refused_check(&f, name);
    }
}

/// The checks of the delta manifest or of the technote.
fn refused_check(f: &Fixture, name: &str) {
    if name == "delta" {
        // `tag list` with no version walks no line, so it lists the names.
        ok(f.v(&["tag", "list"]), "tag list");
        refused_artifact_checks(f, true, "is a delta manifest with a B card");
    } else {
        refused_artifact_checks(f, false, "is a technote");
    }
}

#[test]
/// The rows of a stock delta manifest and of a stock technote give the checks of the
/// oracle.
fn a_stock_delta_manifest_and_a_technote() {
    for name in ["delta", "technote"] {
        let f = Fixture::gossil();
        f.apply(name);
        refused_check(&f, name);
    }
    // A forum post and an event of a kind that Fossil may add later are refused by
    // verify and by each write alike. The rows of the technote stand for them.
    for (kind, words) in [
        ("f", "a forum post"),
        ("x", "of a kind that this build does not read"),
    ] {
        let f = Fixture::gossil();
        f.apply("technote");
        exec(
            &f.repo,
            &format!("UPDATE event SET type='{kind}' WHERE type='e'"),
        );
        rule_refuses(&f, words);
    }
}

/// Put a public check-in into the Gossil file with stock Fossil, as `fossil
/// test-content-put --crosslink` does, from the files of the public check-in
/// `Add script`, the cards that `head` gives before its C card, and the cards that
/// `extra` gives after its P card.
fn put_checkin(f: &Fixture, head: &str, parents: &str, extra: &str) {
    let script = f.public("Add script");
    let repo = f.repo.to_str().unwrap();
    let text = ok(
        f.fossil(&f.home, &["artifact", &script, "-R", repo]),
        "artifact",
    );
    let mut cards = format!("{head}C crafted\nD 2026-12-02T09:00:00.000\n");
    for line in text.lines().filter(|line| line.starts_with("F ")) {
        cards.push_str(line);
        cards.push('\n');
    }
    cards.push_str(&format!("P {parents}\n{extra}U rahul\n"));
    let digest = md5_hex(cards.as_bytes());
    cards.push_str(&format!("Z {digest}\n"));
    let path = f.home.join("crafted.txt");
    std::fs::write(&path, cards).unwrap();
    ok(
        f.fossil(
            &f.home,
            &[
                "test-content-put",
                "--crosslink",
                "-R",
                repo,
                path.to_str().unwrap(),
            ],
        ),
        "test-content-put",
    );
}

/// The MD5 of bytes in lowercase hex, for the Z card.
fn md5_hex(bytes: &[u8]) -> String {
    gossil::content_hash::hex(&gossil::artifact_checksum::md5(bytes))
}

/// The checks of a stock check-in that names a private check-in in a Q card or as a
/// merge parent.
fn names_private_checks(f: &Fixture, name: &str) {
    if name == "names-private-q" {
        let timeline = refused(f.v(&["timeline"]), 1, "timeline");
        assert!(timeline.contains("in a cherry-pick Q card"), "{timeline}");
        // `tag list` with no version walks no line, and still refuses the Q card.
        let tags = refused(f.v(&["tag", "list"]), 1, "tag list");
        assert!(tags.contains("in a cherry-pick Q card"), "{tags}");
        rule_refuses(f, "in a cherry-pick Q card");
    } else {
        f.vcs_reads("work", &f.ck);
        rule_refuses(f, "as a parent");
    }
    f.restore();
    f.verified();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A public check-in that names a private check-in in a Q card or as a merge parent is
/// refused, since a push would send the private hash. Stock `fossil commit` leaves a
/// private merge parent out, so the test puts the check-in with
/// `fossil test-content-put --crosslink`.
fn a_stock_check_in_that_names_a_private_check_in() {
    for name in ["names-private-q", "names-private-p"] {
        let f = Fixture::new();
        let before = f.snapshot();
        let script = f.public("Add script");
        let private = one(
            &f.repo,
            "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.comment LIKE 'Private plan%'",
        );
        if name == "names-private-q" {
            put_checkin(&f, "", &script, &format!("Q +{private}\n"));
        } else {
            put_checkin(&f, "", &format!("{script} {private}"), "");
        }
        f.capture(name, &before);
        names_private_checks(&f, name);
    }
}

#[test]
/// The rows of a public check-in that names a private check-in give the checks of the
/// oracle.
fn a_public_check_in_that_names_a_private_check_in() {
    for name in ["names-private-q", "names-private-p"] {
        let f = Fixture::gossil();
        f.apply(name);
        names_private_checks(&f, name);
    }
}

#[test]
/// `verify` refuses rows of stock artifacts that differ from what Fossil writes: a
/// rename link with no prior name, an unversioned file with a receive record that is
/// not a number, a private wiki page, and a wiki page with no receive record.
fn verify_refuses_stock_rows_that_differ() {
    for (patch, sql, named) in [
        (
            "merge",
            "UPDATE mlink SET pfnid=0 WHERE pfnid>0",
            "recording native projection differs",
        ),
        (
            "controls",
            "UPDATE unversioned SET rcvid='x'",
            "recording native projection differs",
        ),
        (
            "controls",
            "UPDATE event SET comment='+Other' WHERE type='w' AND comment='+Page'",
            "recording native projection differs",
        ),
        (
            "controls",
            "UPDATE event SET user='mallory' WHERE type='w'",
            "recording native projection differs",
        ),
        (
            "controls",
            "UPDATE tagxref SET value='99' WHERE rid IN (SELECT objid FROM event WHERE type='w')",
            "recording native projection differs",
        ),
        (
            "controls",
            "UPDATE plink SET isprim=0 WHERE cid IN (SELECT objid FROM event WHERE type='w')",
            "recording native projection differs",
        ),
        (
            "pull-order",
            "UPDATE tag SET tagname='sym-evil' WHERE tagname='sym-t9'",
            "recording native projection differs",
        ),
        (
            "pull-order",
            "UPDATE tag SET tagname='swap' WHERE tagname='sym-feat1'; UPDATE tag SET tagname='sym-feat1' WHERE tagname='sym-feat2'; UPDATE tag SET tagname='sym-feat2' WHERE tagname='swap'",
            "recording native projection differs",
        ),
        (
            "pull-order",
            "UPDATE tagxref SET tagid=(SELECT max(tagid)+1 FROM tag) WHERE tagid=21; UPDATE tag SET tagid=(SELECT max(tagid)+1 FROM tag) WHERE tagid=21",
            "recording native projection differs",
        ),
        (
            "controls",
            "INSERT INTO private SELECT objid FROM event WHERE type='w'",
            "is a private wiki page, which Gossil never writes",
        ),
        (
            "controls",
            "UPDATE blob SET rcvid=NULL WHERE rid IN (SELECT objid FROM event WHERE type='w')",
            "recording native projection differs",
        ),
    ] {
        let f = Fixture::gossil();
        f.apply(patch);
        f.verified();
        exec(&f.repo, sql);
        let message = f.verify_refuses();
        assert!(message.contains(named), "{sql}: {message}");
    }
}

/// The checks of a stock branch from the check-in that the tag `v0.1` names.
fn tagged_branch_checks(f: &Fixture) {
    let branches = ok(f.v(&["branch", "list", "-a"]), "branch list");
    assert!(branches.contains("rel"), "{branches}");
    f.admitted_here();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock `fossil branch new` from a check-in with the tag `v0.1` cancels that tag
/// too, and is admitted.
fn a_stock_branch_new_from_a_tagged_check_in() {
    let f = Fixture::new();
    let before = f.snapshot();
    f.team(&[
        "branch",
        "new",
        "rel",
        "v0.1",
        "--date-override",
        "2026-12-02T09:00:00",
    ]);
    f.push_back();
    f.capture("branch-tagged", &before);
    tagged_branch_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of a stock branch from a tagged check-in give the checks of the oracle.
fn a_stock_branch_from_a_tagged_check_in() {
    let f = Fixture::gossil();
    f.apply("branch-tagged");
    tagged_branch_checks(&f);
}

/// The checks after stock links in a comment and a wiki page, pushed with a new branch.
fn links_checks(f: &Fixture) {
    assert_eq!(one(&f.repo, "SELECT count(*) FROM backlink"), "2");
    let branches = ok(f.v(&["branch", "list", "-a"]), "branch list");
    assert!(branches.contains("linked"), "{branches}");
    f.admitted_here();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A link such as `[1234abcd]` in a stock wiki page and in the comment of a stock
/// check-in gives `backlink` rows, which Gossil admits. One push brings the page, then
/// the check-in that starts a branch, so Fossil makes the tag of the page first.
fn stock_links_in_a_comment_and_a_wiki_page() {
    let f = Fixture::new();
    let before = f.snapshot();
    let script = f.public("Add script");
    let link = format!("see [{}]\n", &script[..10]);
    std::fs::write(f.tco.join("page.txt"), &link).unwrap();
    f.team(&["wiki", "create", "Page", "page.txt"]);
    f.team_edit("README.md", "l\n");
    f.team_commit(
        &format!("follow up on [{}]", &script[..10]),
        "2026-12-02T09:00:00",
        &["--branch", "linked"],
    );
    f.push_back();
    f.capture("links", &before);
    links_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of stock links in a comment and a wiki page give the checks of the oracle.
fn stock_links_and_a_wiki_page_in_one_push() {
    let f = Fixture::gossil();
    f.apply("links");
    links_checks(&f);
}

/// The checks of a wiki page whose P card names a private file.
fn forged_wiki_checks(f: &Fixture) {
    f.reads();
    // Fossil gives the P card of a wiki artifact a `plink` row, so the rule of the
    // public artifacts names the private file as a parent.
    let message = rule_refuses(f, "as a parent");
    assert!(message.contains("fossil purge"), "{message}");
    f.restore();
    f.verified();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A wiki artifact whose P card names a private file would send that hash on a push,
/// so verify refuses it. Stock `fossil wiki` never writes one, so the test puts it with
/// `fossil test-content-put --crosslink`.
fn a_wiki_page_that_names_a_private_file() {
    let f = Fixture::new();
    let before = f.snapshot();
    let private = one(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN private p ON p.rid=b.rid WHERE b.size=23 ORDER BY b.rid LIMIT 1",
    );
    let mut text =
        format!("D 2026-12-02T09:00:00.000\nL Page\nP {private}\nU rahul\nW 6\nhello!\n");
    let digest = md5_hex(text.as_bytes());
    text.push_str(&format!("Z {digest}\n"));
    let path = f.home.join("wiki.txt");
    std::fs::write(&path, text).unwrap();
    let repo = f.repo.to_str().unwrap();
    ok(
        f.fossil(
            &f.home,
            &[
                "test-content-put",
                "--crosslink",
                "-R",
                repo,
                path.to_str().unwrap(),
            ],
        ),
        "test-content-put",
    );
    f.capture("forged-wiki", &before);
    forged_wiki_checks(&f);
}

#[test]
/// The rows of a wiki page that names a private file give the checks of the oracle.
fn a_forged_wiki_page_that_names_a_private_file() {
    let f = Fixture::gossil();
    f.apply("forged-wiki");
    forged_wiki_checks(&f);
}

#[test]
/// A wiki artifact whose P card names an artifact that is not a version of its page is
/// refused by verify by the name of the page, when the named artifact is public. The
/// test makes the file of the forged page public, and takes it out of the private
/// ledger, so that the rule of the public artifacts does not refuse it first.
fn a_forged_wiki_page_whose_p_card_names_a_public_file() {
    let f = Fixture::gossil();
    f.apply("forged-wiki");
    exec(
        &f.repo,
        "DELETE FROM g_private_ledger WHERE rid IN(SELECT l.pid FROM plink l JOIN event e ON e.objid=l.cid AND e.type='w'); DELETE FROM private WHERE rid IN(SELECT l.pid FROM plink l JOIN event e ON e.objid=l.cid AND e.type='w')",
    );
    let message = f.verify_refuses();
    assert!(
        message.contains("which is not a version of that page"),
        "{message}"
    );
    assert!(message.contains("fossil purge"), "{message}");
    f.restore();
    f.verified();
}

/// The checks after a pull of two stock branches and a tag.
fn pull_order_checks(f: &Fixture) {
    let branches = ok(f.v(&["branch", "list", "-a"]), "branch list");
    assert!(
        branches.contains("feat1") && branches.contains("feat2"),
        "{branches}"
    );
    let tags = ok(f.v(&["tag", "list"]), "tag list");
    assert!(tags.contains("t9"), "{tags}");
    f.admitted_here();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A pull of two stock branches and a tag makes their tags in the order that Fossil
/// crosslinks the artifacts, which is not the order of their RIDs, and is admitted.
fn a_stock_pull_that_makes_tags_out_of_rid_order() {
    let f = Fixture::new();
    let before = f.snapshot();
    f.team_edit("README.md", "1\n");
    f.team_commit("feat1", "2026-12-02T09:00:00", &["--branch", "feat1"]);
    f.team(&["update", "trunk"]);
    f.team_edit("README.md", "2\n");
    f.team_commit("feat2", "2026-12-02T09:01:00", &["--branch", "feat2"]);
    f.team_edit("README.md", "3\n");
    f.team_commit("t9", "2026-12-02T09:02:00", &["--tag", "t9"]);
    let repo = f.repo.to_str().unwrap().to_owned();
    let clone = f.clone.to_str().unwrap().to_owned();
    ok(
        f.fossil(&f.home, &["pull", &clone, "-R", &repo, "--once"]),
        "pull",
    );
    f.capture("pull-order", &before);
    pull_order_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of a pull that makes tags out of RID order give the checks of the oracle.
fn a_stock_pull_with_tags_out_of_rid_order() {
    let f = Fixture::gossil();
    f.apply("pull-order");
    pull_order_checks(&f);
}

/// Bytes that do not compress, from a fixed seed.
fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 56) as u8
        })
        .collect()
}

/// The checks after a push of stock check-ins that add `z.bin` and then `a.bin`, in
/// several round trips or in one.
fn round_trips_checks(f: &Fixture, several: bool) {
    let receipts: i64 = one(&f.repo, "SELECT count(*) FROM rcvfrom")
        .parse()
        .unwrap();
    assert_eq!(receipts >= 12, several, "{receipts}");
    f.reads();
    f.verified();
    let status = ok(f.v(&["status"]), "status");
    assert!(status.contains("NOTE: trunk moved to"), "{status}");
    f.admitted_here();
}

/// The name of the patch of a push in several round trips or in one.
fn round_trips_name(several: bool) -> &'static str {
    if several { "round-trips" } else { "name-order" }
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// Two stock check-ins add `z.bin` and then `a.bin`. A push in one round trip names the
/// files out of name order within one receive record. A push in several round trips,
/// with a small max-upload, gives each file a receive record before its check-in.
/// Both are admitted, and no file reads as private content.
fn a_stock_push_of_several_round_trips() {
    for several in [true, false] {
        let f = Fixture::new();
        let before = f.snapshot();
        if several {
            f.team(&["settings", "max-upload", "1000"]);
        }
        std::fs::write(f.tco.join("z.bin"), noise(1, 6000)).unwrap();
        f.team(&["add", "z.bin"]);
        f.team_commit("add z", "2026-12-02T09:00:00", &["--no-warnings"]);
        std::fs::write(f.tco.join("a.bin"), noise(2, 6000)).unwrap();
        f.team(&["add", "a.bin"]);
        f.team_commit("add a", "2026-12-02T09:01:00", &["--no-warnings"]);
        f.push_back();
        f.capture(round_trips_name(several), &before);
        round_trips_checks(&f, several);
        f.push_holds_nothing_private();
    }
}

#[test]
/// The rows of a push in several round trips, and in one, give the checks of the
/// oracle.
fn a_stock_push_with_files_before_their_check_ins() {
    for several in [true, false] {
        let f = Fixture::gossil();
        f.apply(round_trips_name(several));
        round_trips_checks(&f, several);
    }
}

/// Run the pinned Fossil in a folder, with `input` on its standard input.
fn fossil_input(f: &Fixture, dir: &Path, args: &[&str], input: &[u8]) -> Output {
    use std::io::Write;
    let mut child = Command::new("jlog")
        .arg("run")
        .arg(&f.fossil)
        .args(args)
        .current_dir(dir)
        .env("HOME", &f.home)
        .env("FOSSIL_HOME", &f.home)
        .env("USER", "rahul")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

/// End the backoffice process that `fossil test-http REPO` forks after its reply, and
/// wait until it is gone.
///
/// Fossil forks it after each web reply, with the command line of its parent. It opens
/// the file after the reply, and a later request can keep it waiting for a lease of 60
/// seconds, so a read of the test would meet a lock at random. A kill rolls back any
/// write of the process.
fn stop_backoffice(repo: &str) {
    let pattern = format!("test-http {repo}");
    for _ in 0..300 {
        let _ = Command::new("pkill")
            .args(["-KILL", "-f", &pattern])
            .status();
        let alive = Command::new("pgrep")
            .args(["-f", &pattern])
            .output()
            .unwrap();
        if alive.status.code() == Some(1) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the backoffice of fossil test-http {repo} kept running");
}

/// Encode a form value as `application/x-www-form-urlencoded` does.
fn form_value(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// The stock commands that run Fossil's `ticket_rebuild` on the Gossil file.
const TICKET_REBUILDS: &[&str] = &[
    "test-ticket-rebuild",
    "configuration pull",
    "configuration import",
    "ticket setup page",
];

/// Run one stock command of [`TICKET_REBUILDS`] on the Gossil file.
///
/// The setup page runs through `fossil test-http`, which gives the request the
/// capabilities of the setup user. After each reply, [`stop_backoffice`] ends the
/// process that Fossil forks for its backoffice, so no process of Fossil holds the file. The page needs the CSRF token of a first request.
fn ticket_rebuild(f: &Fixture, how: &str) {
    let repo = f.repo.to_str().unwrap();
    let clone = f.clone.to_str().unwrap();
    // A pull or an import takes a setting only when it is newer than the one of the
    // file, as after a change of the ticket setup in the clone.
    exec(
        &f.clone,
        "UPDATE config SET mtime=mtime+60 WHERE name GLOB 'ticket-*'",
    );
    match how {
        "test-ticket-rebuild" => {
            ok(
                f.fossil(&f.home, &["test-ticket-rebuild", "all", "-R", repo]),
                how,
            );
        }
        "configuration pull" => {
            ok(
                f.fossil(
                    &f.home,
                    &["configuration", "pull", "ticket", clone, "-R", repo],
                ),
                how,
            );
        }
        "configuration import" => {
            let file = f.home.join("ticket.cfg");
            let file = file.to_str().unwrap();
            ok(
                f.fossil(
                    &f.home,
                    &["configuration", "export", "ticket", file, "-R", clone],
                ),
                "export",
            );
            ok(
                f.fossil(&f.home, &["configuration", "import", file, "-R", repo]),
                how,
            );
        }
        _ => {
            let page = ok(
                fossil_input(
                    f,
                    &f.home,
                    &["test-http", repo],
                    b"GET /tktsetup_tab HTTP/1.0\r\nHost: localhost\r\n\r\n",
                ),
                "setup page",
            );
            stop_backoffice(repo);
            let token = page
                .split("name=\"csrf\" value=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .expect("csrf token")
                .to_owned();
            let table = one(
                &f.repo,
                "SELECT value FROM config WHERE name='ticket-table'",
            );
            let body = format!("x={}&submit=Apply+Changes&csrf={token}", form_value(&table));
            let request = format!(
                "POST /tktsetup_tab HTTP/1.0\r\nHost: localhost\r\nOrigin: http://localhost\r\nReferer: http://localhost/tktsetup_tab\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let answer = ok(
                fossil_input(f, &f.home, &["test-http", repo], request.as_bytes()),
                how,
            );
            stop_backoffice(repo);
            assert!(answer.starts_with("HTTP/1.0 302"), "{answer}");
        }
    }
}

/// Run each write site, and each read of an issue, on a file that `verify` admits.
///
/// Each one must run. A write that ran then leaves a file that `verify` admits.
fn writes_go_on(f: &Fixture, day: u32) {
    f.reads();
    f.verified();
    let repo = f.repo.to_str().unwrap().to_owned();
    let list = ok(f.gos(&["i", "task", "list", "--json"]), "task list");
    let list: serde_json::Value = serde_json::from_str(&list).unwrap();
    for task in list.as_array().unwrap() {
        let id = task["id"].as_str().unwrap();
        ok(f.gos(&["i", "task", "show", &id[..8]]), "task show");
        ok(
            f.gos(&["v", "verify", "--repository", &repo, "--issue", id]),
            "verify --issue",
        );
    }
    ok(
        f.gos(&["i", "task", "create", "After", "--description", "d"]),
        "task create",
    );
    let path = f.ck.join("hello.py");
    let kept = std::fs::read(&path).unwrap();
    std::fs::write(&path, "print('hi')\nmine\n").unwrap();
    ok(f.v(&["revert", "--path", "hello.py"]), "revert");
    assert_eq!(std::fs::read(&path).unwrap(), kept);
    std::fs::write(f.ck.join("fresh.txt"), "fresh\n").unwrap();
    ok(f.v(&["add", "--path", "fresh.txt"]), "add");
    ok(f.v(&["rm", "--path", "fresh.txt"]), "rm");
    std::fs::remove_file(f.ck.join("fresh.txt")).unwrap();
    let date = format!("2026-12-0{day}T08:00:00.000");
    ok(
        f.v(&[
            "branch",
            "new",
            "--user",
            "me",
            "--date-override",
            &date,
            "fresh",
            "trunk",
        ]),
        "branch new",
    );
    let three = f.home.join("three");
    std::fs::create_dir_all(&three).unwrap();
    ok(
        f.gos(&[
            "v",
            "open",
            "--repository",
            &repo,
            "--checkout",
            "three",
            "--root",
            three.to_str().unwrap(),
        ]),
        "open of a new checkout",
    );
    f.owner_commits(day);
    f.reads();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// Each stock command that runs Fossil's `ticket_rebuild` numbers the tickets again and
/// writes the date of each ticket event by its own sums, with no artifact. `verify` and
/// every write admit the rows, as the artifacts give them, and a push sends nothing
/// private.
fn a_stock_ticket_rebuild_is_admitted() {
    for how in TICKET_REBUILDS {
        let f = Fixture::with_fossil(Fixture::unsorted_tickets());
        let before = f.snapshot();
        ticket_rebuild(&f, how);
        exec(&f.repo, "PRAGMA wal_checkpoint(TRUNCATE)");
        let changed = diff_rows(&f.repo, &before);
        assert!(
            changed.contains("INTO \"event\"") || changed.contains("INTO \"ticket\""),
            "{how} rewrote no ticket row: {changed}"
        );
        writes_go_on(&f, 3);
        f.push_holds_nothing_private();
    }
}

/// Write the rows of a stock ticket rebuild: number the tickets again in the reverse
/// order of their creation, and move the date of each ticket event by `shift` of a day.
/// Fossil numbers them in the order of their names, which the test cannot fix.
fn rebuild_rows(f: &Fixture, shift: f64) {
    exec(&f.repo, "PRAGMA wal_checkpoint(TRUNCATE)");
    f.save_backup();
    let later = "(t.tkt_ctime>o.tkt_ctime OR (t.tkt_ctime=o.tkt_ctime AND t.tkt_uuid>=o.tkt_uuid))";
    exec(
        &f.repo,
        &format!(
            "UPDATE ticketchng SET tkt_id=(SELECT count(*) FROM ticket t, ticket o WHERE o.tkt_id=ticketchng.tkt_id AND {later});
             UPDATE ticket SET tkt_id=tkt_id+100;
             UPDATE ticket SET tkt_id=(SELECT count(*) FROM ticket t, ticket o WHERE o.tkt_id=ticket.tkt_id AND {later});
             UPDATE event SET mtime=mtime+{shift:e} WHERE type='t';"
        ),
    );
}

#[test]
/// The rows of a stock ticket rebuild give the checks of the oracle: tickets numbered
/// again, and ticket events whose dates differ from Gossil's in the last bits.
fn the_rows_of_a_stock_ticket_rebuild_are_admitted() {
    let f = Fixture::gossil();
    // Two tasks, so that the order of the names differs from the order of creation.
    ok(
        f.gos(&["i", "task", "create", "Second", "--description", "d"]),
        "task create",
    );
    rebuild_rows(&f, 4.7e-10);
    let order = rows(
        &f.repo,
        "SELECT tkt_id FROM ticket ORDER BY tkt_ctime,tkt_uuid",
    );
    // The project, the compartment agent of `gos i init` and the two tasks.
    assert_eq!(order, ["4", "3", "2", "1"]);
    writes_go_on(&f, 3);
}

#[test]
/// A ticket event whose date is a millisecond or more from its D card, and a
/// `ticketchng` row that names the `tkt_id` of another ticket, are refused, by verify
/// and by the proof of one issue.
fn a_ticket_row_that_replay_does_not_give_is_refused() {
    for (case, statements, words) in [
        (
            "a date",
            "UPDATE event SET mtime=mtime+2e-8 WHERE type='t'",
            "recording native projection differs",
        ),
        (
            "a ticketchng row",
            "UPDATE ticketchng SET tkt_id=CASE tkt_id WHEN (SELECT tkt_id FROM ticket WHERE gossil_kind='project') THEN (SELECT min(tkt_id) FROM ticket WHERE gossil_kind='task') WHEN (SELECT min(tkt_id) FROM ticket WHERE gossil_kind='task') THEN (SELECT tkt_id FROM ticket WHERE gossil_kind='project') ELSE tkt_id END",
            "stored issue rows differ from the ticket artifact",
        ),
    ] {
        let f = Fixture::gossil();
        exec(&f.repo, "PRAGMA wal_checkpoint(TRUNCATE)");
        exec(&f.repo, statements);
        let message = f.verify_refuses();
        assert!(message.contains(words), "{case}: {message}");
        let list = ok(f.gos(&["i", "task", "list", "--json"]), "task list");
        let list: serde_json::Value = serde_json::from_str(&list).unwrap();
        let id = list[0]["id"].as_str().unwrap();
        let repo = f.repo.to_str().unwrap();
        let issue = refused(
            f.gos(&["v", "verify", "--repository", repo, "--issue", id]),
            74,
            case,
        );
        assert!(
            issue.contains("differ"),
            "{case}: the proof of one issue: {issue}"
        );
    }
}

/// The checks after `fossil test-crosslink` of each artifact.
fn crosslink_checks(f: &Fixture) {
    writes_go_on(f, 3);
}

#[test]
/// `fossil test-crosslink` writes the date of each event by Fossil's own sums, which
/// can lie a few units of the last place from Gossil's, on either side. Each event of
/// Gossil, of a check-in, a control or a ticket, admits such a date, and refuses a date
/// 2e-8 of a day, about 1.7 ms, from its D card.
fn the_event_dates_of_a_stock_crosslink_are_admitted() {
    let kinds = one(
        &Fixture::gossil().repo,
        "SELECT group_concat(DISTINCT type) FROM (SELECT type FROM event ORDER BY type)",
    );
    for kind in ["ci", "g", "t"] {
        assert!(
            kinds.contains(kind),
            "the fixture has no {kind} event: {kinds}"
        );
    }
    for shift in ["4.7e-10", "-4.7e-10"] {
        let f = Fixture::gossil();
        exec(&f.repo, "PRAGMA wal_checkpoint(TRUNCATE)");
        exec(
            &f.repo,
            &format!(
                "UPDATE event SET mtime=mtime+{shift}, omtime=CASE WHEN omtime IS NULL THEN NULL ELSE omtime+{shift} END WHERE objid>1"
            ),
        );
        writes_go_on(&f, 3);
    }
    for kind in ["ci", "g"] {
        let f = Fixture::gossil();
        exec(&f.repo, "PRAGMA wal_checkpoint(TRUNCATE)");
        exec(
            &f.repo,
            &format!(
                "UPDATE event SET mtime=mtime+2e-8 WHERE objid=(SELECT max(objid) FROM event WHERE type='{kind}' AND objid>1)"
            ),
        );
        let message = f.verify_refuses();
        assert!(message.contains("differs"), "{kind}: {message}");
    }
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// `fossil test-crosslink` of each artifact writes its rows again, with the dates of
/// Fossil's own sums, which can differ from Gossil's in the last bits. `verify` and
/// every write admit the rows, and a push sends nothing private. Fossil 2.29 stops on
/// an assertion when it crosslinks a ticket change this way, so the tickets are left
/// out.
fn a_stock_crosslink_of_each_artifact_is_admitted() {
    let f = Fixture::new();
    let before = f.snapshot();
    let repo = f.repo.to_str().unwrap().to_owned();
    // Leave out each ticket, and each attachment: Fossil's crosslink of an attachment
    // inserts its row under the RID, so a second crosslink of any attachment, even one that
    // stock `fossil attachment add` wrote, fails on `attachment.attachid` and changes
    // nothing. The carrier of the compartment `agent` of `gos i init` is one.
    let others = "SELECT b.uuid FROM blob b WHERE b.size>=0 AND NOT EXISTS(SELECT 1 FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE x.rid=b.rid AND t.tagname GLOB 'tkt-*') AND NOT EXISTS(SELECT 1 FROM attachment a WHERE a.attachid=b.rid)";
    for hash in rows(&f.repo, others) {
        ok(
            f.fossil(&f.home, &["test-crosslink", &hash, "-R", &repo]),
            "test-crosslink",
        );
    }
    f.capture("crosslink", &before);
    exec(&f.repo, "PRAGMA wal_checkpoint(TRUNCATE)");
    assert!(
        diff_rows(&f.repo, &before).contains("INTO \"event\""),
        "the crosslink rewrote no event"
    );
    crosslink_checks(&f);
    f.push_holds_nothing_private();
}

#[test]
/// The rows of `fossil test-crosslink` of each artifact other than a ticket give the
/// checks of the oracle.
fn the_rows_of_a_stock_crosslink_are_admitted() {
    let f = Fixture::gossil();
    f.apply("crosslink");
    crosslink_checks(&f);
}

/// The words of the refusal of a mark past the end of the file.
const LOST_NEWEST: &str = "so the file lost its newest rows";

/// The checks after the newest artifact is gone: verify and each write refuse the file,
/// name the stock command, and the backup recovers.
fn erase_top_checks(f: &Fixture) {
    let message = rule_refuses(f, LOST_NEWEST);
    assert!(message.contains("fossil test-content-erase"), "{message}");
    assert!(message.contains("make again each gos change"), "{message}");
    f.restore();
    f.verified();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// `fossil test-content-erase` of the newest artifact leaves the mark past the end of
/// the file. Verify and each write refuse it, and name the stock command.
fn a_stock_erase_of_the_newest_artifact_is_refused() {
    let f = Fixture::new();
    std::fs::copy(f.snapshot(), &f.backup).unwrap();
    let rid = one(&f.repo, "SELECT max(rid) FROM blob");
    ok(
        fossil_input(
            &f,
            &f.home,
            &["test-content-erase", &rid, "-R", f.repo.to_str().unwrap()],
            b"y\n",
        ),
        "test-content-erase",
    );
    erase_top_checks(&f);
}

#[test]
/// The newest artifact is most often the head of a checkout, after a commit. When
/// `fossil test-content-erase` removes it, verify and each write still give the
/// refusal of the mark, before the facts of the checkout that name the lost head.
fn a_stock_erase_of_the_head_of_the_checkout() {
    for (scope, path) in [("shared", "hello.py"), ("private", "notes/plan.md")] {
        let f = Fixture::gossil();
        let branch = if scope == "shared" {
            "trunk"
        } else {
            "privbranch"
        };
        ok(f.v(&["update", branch]), "update");
        let mut text = std::fs::read_to_string(f.ck.join(path)).unwrap();
        text.push_str("head\n");
        std::fs::write(f.ck.join(path), text).unwrap();
        f.commit("head", "2026-12-03T10:00:00.000", &[]);
        exec(&f.repo, "PRAGMA wal_checkpoint(TRUNCATE)");
        f.save_backup();
        assert_eq!(
            one(
                &f.repo,
                "SELECT type FROM event WHERE objid=(SELECT max(rid) FROM blob)"
            ),
            "ci",
            "{scope}: the newest artifact is not the new check-in"
        );
        exec(
            &f.repo,
            "DELETE FROM delta WHERE rid=(SELECT max(rid) FROM blob); DELETE FROM blob WHERE rid=(SELECT max(rid) FROM blob)",
        );
        erase_top_checks(&f);
    }
}

#[test]
/// Gest makes a new task artifact on each run, so no recorded patch fits. The rows that
/// `fossil test-content-erase` deletes for the newest artifact, the task, give the
/// checks of the oracle.
fn a_stock_erase_of_the_newest_artifact() {
    let f = Fixture::gossil();
    exec(&f.repo, "PRAGMA wal_checkpoint(TRUNCATE)");
    f.save_backup();
    exec(
        &f.repo,
        "DELETE FROM delta WHERE rid=(SELECT max(rid) FROM blob); DELETE FROM blob WHERE rid=(SELECT max(rid) FROM blob)",
    );
    erase_top_checks(&f);
}

/// Check the commands after an artifact below the mark is gone. `verify` refuses the file,
/// by the row of the tag-check table that the erased control artifact left. A write does
/// not see the change and goes on, as `docs/vcs.md` states of this limit. `verify` then
/// refuses with the same message. The backup recovers, and loses the task that the
/// write made.
fn erase_below_checks(f: &Fixture) {
    let message = f.verify_refuses();
    assert!(
        message.contains("which is no control artifact of the file")
            && message.contains("fossil test-content-erase"),
        "{message}"
    );
    ok(
        f.gos(&["i", "task", "create", "Beside", "--description", "d"]),
        "task create beside the change",
    );
    assert_eq!(f.verify_refuses(), message);
    f.restore();
    f.verified();
    let list = ok(f.gos(&["i", "task", "list"]), "task list");
    assert!(!list.contains("Beside"), "{list}");
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// `fossil test-content-erase` of the public tag control, below the mark, removes an
/// artifact and adds nothing. Verify refuses it and gives the recovery from a change in
/// place; a write does not see it.
fn a_stock_erase_below_the_mark_is_seen_by_verify() {
    let f = Fixture::new();
    let before = f.snapshot();
    std::fs::copy(&before, &f.backup).unwrap();
    let rid = one(
        &f.repo,
        "SELECT objid FROM event WHERE type='g' AND objid NOT IN(SELECT rid FROM private) AND comment LIKE '%v0.1%'",
    );
    ok(
        fossil_input(
            &f,
            &f.home,
            &["test-content-erase", &rid, "-R", f.repo.to_str().unwrap()],
            b"y\n",
        ),
        "test-content-erase",
    );
    f.capture("erase-control", &before);
    erase_below_checks(&f);
}

#[test]
/// The rows of `fossil test-content-erase` of the public tag control give the checks of
/// the oracle.
fn the_rows_of_a_stock_erase_below_the_mark() {
    let f = Fixture::gossil();
    f.apply("erase-control");
    erase_below_checks(&f);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock check-in pushed less than two seconds after the root makes Fossil's
/// `time_fudge` write the `mtime` of the root again, as Fossil sums the date of its D
/// card. That sum differs from Gossil's in the last bits for some dates, so the test
/// tries several. `verify` and a write admit each.
fn a_stock_check_in_just_after_the_root_is_admitted() {
    for second in ["00", "07", "13", "21", "34", "55"] {
        let f = Fixture::with_fossil(Fixture::bare_at(&format!("2026-12-01T09:00:{second}")));
        f.team_edit("team.txt", "team\n");
        f.team(&["add", "team.txt"]);
        let child = format!("2026-12-01T09:00:{second}.900");
        f.team_commit("Team file", &child, &[]);
        f.push_back();
        f.verified();
        ok(f.v(&["status"]), "status");
    }
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock check-in dated at the second of its parent, for example by a clock that
/// runs behind, makes Fossil's `time_fudge` move the `mtime` of the parent 25 ms before it.
/// `verify` and the next write admit that, for the root and for a check-in of Gossil.
fn a_stock_check_in_dated_at_its_parent_is_admitted() {
    let root = Fixture::with_fossil(Fixture::bare());
    root.team_edit("team.txt", "team\n");
    root.team(&["add", "team.txt"]);
    root.team_commit("Team file", "2026-12-01T09:00:00", &["--allow-older"]);
    root.push_back();
    root.verified();
    let f = Fixture::with_fossil(Fixture::minimal());
    f.team_edit("hello.py", "print('team')\n");
    f.team_commit("Team edit", "2026-12-01T09:02:00", &["--allow-older"]);
    f.push_back();
    f.verified();
    ok(f.v(&["update"]), "update");
    let mut text = std::fs::read_to_string(f.ck.join("hello.py")).unwrap();
    text.push_str("x\n");
    std::fs::write(f.ck.join("hello.py"), text).unwrap();
    f.commit("after", "2026-12-01T10:00:00.000", &[]);
    f.verified();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// Two stock check-ins at one date make Fossil's `time_fudge` move the `mtime` of the
/// first, so the proof reads Fossil's sum of its date from `omtime`, which the fudge
/// never changes. The dates are ones where that sum differs from Gossil's.
fn two_stock_check_ins_at_one_date_are_admitted() {
    for second in ["07", "21", "34", "55"] {
        let f = Fixture::with_fossil(Fixture::bare());
        let date = format!("2026-12-01T09:05:{second}.900");
        f.team_edit("team.txt", "a\n");
        f.team(&["add", "team.txt"]);
        f.team_commit("one", &date, &["--allow-older"]);
        f.team_edit("team.txt", "b\n");
        f.team_commit("two", &date, &["--allow-older"]);
        f.push_back();
        f.verified();
        ok(f.v(&["status"]), "status");
    }
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock `fossil publish` of the leaf p3 of the private branch `priv` leaves its
/// ancestors p1 and p2 in Fossil's `private` table. A read goes on with a note, and
/// shows p1 and p2 as private and p3 as public. `branch list -a` lists `priv` once, as
/// stock `fossil branch list -a` does. `verify` and a write still refuse the SQLite
/// file.
fn a_read_after_a_stock_publish_of_a_private_leaf_keeps_its_ancestors_private() {
    let mut f = Fixture::bare();
    f.fossil = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let repo = f.repo.to_str().unwrap().to_owned();
    std::fs::write(f.ck.join("a.txt"), "a\n").unwrap();
    ok(f.v(&["add", "--path", "a.txt"]), "add");
    f.commit("base", "2026-12-01T09:01:00", &[]);
    for (n, (comment, extra)) in [
        ("p1", &["--branch", "priv"][..]),
        ("p2", &[][..]),
        ("p3", &[][..]),
    ]
    .into_iter()
    .enumerate()
    {
        let mut text = std::fs::read_to_string(f.ck.join("a.txt")).unwrap();
        text.push_str(comment);
        text.push('\n');
        std::fs::write(f.ck.join("a.txt"), text).unwrap();
        f.commit(comment, &format!("2026-12-01T09:0{}:00", n + 2), extra);
    }
    let p3 = one(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.comment='p3'",
    );
    ok(f.fossil(&f.home, &["publish", "-R", &repo, &p3]), "publish");
    assert_eq!(
        rows(
            &f.repo,
            "SELECT e.comment FROM event e JOIN private p ON p.rid=e.objid ORDER BY e.mtime"
        ),
        ["p1", "p2"]
    );
    let note = format!(
        "NOTE: the working copy is at the check-in {p3}, which Gossil wrote private and which is now public"
    );
    let timeline = f.v(&["timeline"]);
    let stderr = String::from_utf8_lossy(&timeline.stderr).into_owned();
    assert!(stderr.contains(&note), "{stderr}");
    let flags: Vec<(String, bool)> = ok(timeline, "timeline")
        .lines()
        .map(|line| {
            let entry: serde_json::Value = serde_json::from_str(line).unwrap();
            (
                entry["comment"].as_str().unwrap().to_owned(),
                entry["private"].as_bool().unwrap(),
            )
        })
        .collect();
    let flag = |comment: &str| flags.iter().find(|(c, _)| c == comment).unwrap().1;
    assert_eq!(
        [flag("p3"), flag("p2"), flag("p1"), flag("base")],
        [false, true, true, false],
        "{flags:?}"
    );
    let text = ok(f.v(&["timeline", "--format", "text"]), "timeline text");
    for (comment, private) in [("p3", false), ("p2", true), ("p1", true)] {
        let line = text
            .lines()
            .find(|line| line.ends_with(&format!(" {comment} (user: me tags: priv)")))
            .unwrap_or_else(|| panic!("{comment}: {text}"));
        assert_eq!(line.contains("*PRIVATE*"), private, "{line}");
    }
    let list = f.v(&["branch", "list", "-a"]);
    assert!(
        String::from_utf8_lossy(&list.stderr).contains(&note),
        "{}",
        String::from_utf8_lossy(&list.stderr)
    );
    let list = ok(list, "branch list");
    let stock = ok(
        f.fossil(&f.home, &["branch", "list", "-a", "-R", &repo]),
        "fossil branch list",
    );
    let names = |text: &str| -> Vec<String> {
        text.lines()
            .map(|line| line.get(3..).unwrap_or_default().to_owned())
            .collect()
    };
    assert_eq!(names(&list), ["priv", "trunk"], "{list}");
    assert_eq!(names(&list), names(&stock), "{list}{stock}");
    assert_eq!(list, " * priv\n   trunk\n");
    let message = f.verify_refuses();
    assert!(
        message.contains(&format!("and the public check-in {p3} (by")),
        "{message}"
    );
    let update = refused(f.v(&["update"]), 1, "update");
    assert!(update.contains("Do not push this file"), "{update}");
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock commit after `fossil hash-policy sha1` in a clone, pushed back, adds a
/// check-in with a SHA1 name. Gossil reads only SHA3-256 check-ins, so `update`,
/// `verify` and `timeline` refuse it with the message of the hash policy.
fn a_stock_sha1_check_in_is_refused_by_its_hash_policy() {
    const POLICY: &str = "recording manifest hash policy";
    let f = Fixture::with_fossil(Fixture::minimal());
    f.team(&["hash-policy", "sha1"]);
    f.team_edit("hello.py", "print('team')\n");
    f.team_commit("Team SHA1", "2026-12-01T09:03:00", &["--allow-older"]);
    f.push_back();
    let sha1 = one(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.comment='Team SHA1'",
    );
    assert_eq!(sha1.len(), 40, "{sha1}");
    let update = refused(f.v(&["update"]), 1, "update");
    assert!(update.starts_with(POLICY), "{update}");
    assert!(update.contains(&sha1), "{update}");
    let verify = f.verify_refuses();
    assert!(verify.starts_with(POLICY), "{verify}");
    let timeline = refused(f.v(&["timeline"]), 1, "timeline");
    assert!(timeline.contains(POLICY), "{timeline}");
}

/// Make a stock fork of `trunk` from the root, in a repository with no branch other than
/// `trunk`, and push it back. `newer` dates the fork after the check-in of Gossil, so
/// the fork is the tip, and otherwise before it.
fn trunk_fork(f: &Fixture, name: &str, newer: bool) {
    let before = f.snapshot();
    let root = one(&f.repo, "SELECT uuid FROM blob WHERE rid=1");
    f.team(&["update", &root]);
    std::fs::write(f.tco.join("fork.txt"), "fork\n").unwrap();
    f.team(&["add", "fork.txt"]);
    let date = if newer {
        "2026-12-02T09:00:00"
    } else {
        "2026-12-01T09:01:00"
    };
    f.team_commit("fork Y", date, &["--allow-fork"]);
    f.push_back();
    f.capture(name, &before);
}

/// The hash of the stock fork `fork Y`.
fn fork_hash(f: &Fixture) -> String {
    one(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.type='ci' AND e.comment='fork Y'",
    )
}

/// The checks after a stock fork of `trunk` in a repository with no branch other than
/// `trunk`. Each command works at the check-in X of Gossil and at the fork Y. The tip
/// of `trunk` is the newest leaf by date, plain update stays on the fork of the working
/// copy, and a commit at the leaf of a fork that is not the tip is accepted.
fn trunk_fork_checks(f: &Fixture) {
    let y = fork_hash(f);
    let status = ok(f.v(&["status"]), "status");
    assert!(
        status.contains("WARNING: trunk has a second open leaf"),
        "{status}"
    );
    f.vcs_reads("work", &f.ck);
    ok(f.v(&["cat", "--path", "hello.py"]), "cat at X");
    f.verified();
    // Plain update at X stays on its fork, which holds hello.py.
    ok(f.v(&["update"]), "plain update at X");
    assert!(f.ck.join("hello.py").exists());
    assert!(!f.ck.join("fork.txt").exists());
    // A commit at X, a leaf, starts no new fork, whether or not X is the tip.
    std::fs::write(f.ck.join("hello.py"), "print('hi')\nx\n").unwrap();
    ok(f.v(&["diff"]), "diff");
    f.commit("at X", "2026-12-04T09:00:00.000", &[]);
    f.verified();
    // `update trunk` selects the newest leaf by date, which is now the commit at X.
    ok(f.v(&["update", "trunk"]), "update trunk");
    assert!(f.ck.join("hello.py").exists());
    // Move to the fork Y, read and commit there: Y is a leaf that is not the tip.
    ok(f.v(&["checkout", &y]), "checkout Y");
    assert!(f.ck.join("fork.txt").exists());
    assert!(!f.ck.join("hello.py").exists());
    ok(f.v(&["update", &y]), "update Y");
    ok(f.v(&["cat", "--path", "fork.txt"]), "cat at Y");
    std::fs::write(f.ck.join("fork.txt"), "fork\nedit\n").unwrap();
    ok(f.v(&["revert", "--path", "fork.txt"]), "revert at Y");
    std::fs::write(f.ck.join("fork.txt"), "fork\nmine\n").unwrap();
    ok(f.v(&["diff"]), "diff at Y");
    f.commit("at Y", "2026-12-04T09:01:00.000", &[]);
    // Plain update on the fork stays at its leaf, the new commit at Y.
    ok(f.v(&["update"]), "plain update at Y");
    assert_eq!(
        std::fs::read_to_string(f.ck.join("fork.txt")).unwrap(),
        "fork\nmine\n"
    );
    assert!(!f.ck.join("hello.py").exists());
    f.verified();
    // The commit at Y is the newest leaf now, so `update trunk` stays there.
    ok(f.v(&["update", "trunk"]), "update trunk to Y");
    assert!(f.ck.join("fork.txt").exists());
}

/// Before any commit after the fork, the tip of `trunk` is the newest leaf by date: the
/// fork Y when it is newer, else the check-in X of Gossil.
fn trunk_tip_by_date(f: &Fixture, newer: bool) {
    ok(f.v(&["update", "trunk"]), "update trunk");
    assert_eq!(f.ck.join("fork.txt").exists(), newer);
    assert_eq!(f.ck.join("hello.py").exists(), !newer);
    let x = one(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.type='ci' AND e.comment='Add script'",
    );
    ok(f.v(&["update", &x]), "back to X");
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock fork of `trunk` newer than the check-in of Gossil, with no other branch, is
/// admitted, and each command works at either leaf.
fn a_newer_stock_fork_of_trunk_alone() {
    let f = Fixture::with_fossil(Fixture::minimal());
    trunk_fork(&f, "trunk-fork-newer", true);
    trunk_fork_checks(&f);
}

#[test]
/// The rows of a newer stock fork of `trunk` alone give the checks of the oracle.
fn the_rows_of_a_newer_stock_fork_of_trunk_alone() {
    let f = Fixture::minimal();
    f.apply("trunk-fork-newer");
    trunk_tip_by_date(&f, true);
    trunk_fork_checks(&f);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// A stock fork of `trunk` older than the check-in of Gossil, with no other branch, is
/// admitted, and each command works at either leaf.
fn an_older_stock_fork_of_trunk_alone() {
    let f = Fixture::with_fossil(Fixture::minimal());
    trunk_fork(&f, "trunk-fork-older", false);
    trunk_fork_checks(&f);
}

#[test]
/// The rows of an older stock fork of `trunk` alone give the checks of the oracle.
fn the_rows_of_an_older_stock_fork_of_trunk_alone() {
    let f = Fixture::minimal();
    f.apply("trunk-fork-older");
    trunk_tip_by_date(&f, false);
    trunk_fork_checks(&f);
}

#[test]
/// With a fork, a row of `leaf` for a check-in that a check-in of its branch follows is
/// refused by name, because it would take the tip.
fn a_stale_leaf_row_beside_a_fork_is_refused() {
    let f = Fixture::minimal();
    f.apply("trunk-fork-older");
    let x = one(
        &f.repo,
        "SELECT b.rid||'|'||b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.type='ci' AND e.comment='Add script'",
    );
    std::fs::write(f.ck.join("hello.py"), "print('hi')\nx\n").unwrap();
    f.commit("after X", "2026-12-04T09:00:00.000", &[]);
    let (rid, hash) = x.split_once('|').unwrap();
    exec(&f.repo, &format!("INSERT INTO leaf VALUES({rid})"));
    let message = f.verify_refuses();
    assert!(
        message.contains(&format!("the check-in {hash} is in the table leaf")),
        "{message}"
    );
}
