//! Store issue text and check-in comments that hold `[`, through the real executables.
//!
//! Fossil reads `[` in a ticket field or a check-in comment as the start of a link,
//! and fills its `backlink` table from links whose target looks like a hash. Gossil
//! stores such text as written and writes no `backlink` row, since backlinks are not
//! ported. The fixture `tests/fixtures/bracket-text/tasks.json` holds the 30 tasks of
//! Gossil's own Gest project that hold `[`, with each home folder written as `~`. An
//! ignored test, the oracle, reads such a repository with stock Fossil 2.29.
//!
//! ## Recommendations
//! Run the oracle with `just issue-ticket-interop`, which names the pinned Fossil reference.
use serde_json::Value;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Output;

/// The 30 tasks of Gossil's Gest project that hold `[`: title, description, priority,
/// status and metadata.
const TASKS: &str = include_str!("fixtures/bracket-text/tasks.json");

/// The checkout root. Its name holds `[`, and `gos i init` binds a project to it.
const ROOT: &str = "proj [x]";

/// A check-in comment with each link form of Fossil: a hash, a wiki page, a URL with a
/// label, a Markdown link, a hash after `/info/` and unbalanced brackets.
const COMMENT: &str =
    "Fix [abcdef1234] see [wiki page] and [https://x|label] [x](0123456789ab) [/info/abcd] ]][[";

/// A task title with a hash link and a wiki link.
const TITLE: &str = "See [abcdef1234] and [wiki page]";

/// A task description with a Markdown link, a labelled URL, a hash after `/info/` and a
/// Markdown check box.
const DESCRIPTION: &str = "[x](0123456789abcdef) [https://x|label] [/info/abcd]\n- [ ] item";

/// The eleven fields of the Gest task model, which `create`, `list` and `show` all print.
const FIELDS: [&str; 11] = [
    "assigned_to",
    "created_at",
    "description",
    "id",
    "metadata",
    "priority",
    "project_id",
    "resolved_at",
    "status",
    "title",
    "updated_at",
];

/// Run `gos` in a directory of a fixture home, with an isolated environment.
/// # Arguments
/// * `home` - The fixture home, which is also the configuration and data directory.
/// * `cwd` - The working directory.
/// * `args` - The arguments after the executable.
/// # Returns
/// The finished process output.
fn gos_in(home: &Path, cwd: &Path, args: &[&str]) -> Output {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_gos"));
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(|key| key.starts_with("GEST_")) {
            command.env_remove(key);
        }
    }
    command
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_DATA_HOME", home)
        .env("GOSSIL_USER", "tester")
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap()
}

/// Run `gos` in the checkout root, and require status 0 and an empty stderr.
/// # Arguments
/// * `home` - The fixture home, which holds the root [`ROOT`].
/// * `args` - The arguments after the executable.
/// # Returns
/// Standard output.
fn ok(home: &Path, args: &[&str]) -> String {
    let output = gos_in(home, &home.join(ROOT), args);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty(), "{args:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// Run one `vcs` verb on the fixture repository and checkout, and require success.
/// # Arguments
/// * `home` - The fixture home.
/// * `verb` - The verb and its own flags.
/// # Returns
/// Standard output.
fn vcs(home: &Path, verb: &[&str]) -> String {
    let repo = home.join("repo.gossil");
    let mut args = vec![
        "v",
        verb[0],
        "--repository",
        repo.to_str().unwrap(),
        "--checkout",
        "work",
    ];
    args.extend(&verb[1..]);
    ok(home, &args)
}

/// Make a repository, open a checkout at [`ROOT`] and bind a project to it.
/// # Returns
/// The fixture home.
fn project() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let root = home.join(ROOT);
    std::fs::create_dir(&root).unwrap();
    let repo = home.join("repo.gossil");
    ok(home, &["v", "init", repo.to_str().unwrap()]);
    vcs(home, &["open", "--root", root.to_str().unwrap()]);
    let made = ok(home, &["i", "init"]);
    assert!(made.ends_with(&format!(
        "  root  {}\n",
        root.canonicalize().unwrap().display()
    )));
    temp
}

/// Record one new working file with a comment on the private branch `notes`. A commit
/// from `trunk` starts the branch.
/// # Arguments
/// * `home` - The fixture home.
/// * `file` - The new file in the checkout root.
/// * `comment` - The check-in comment.
/// * `date` - The check-in date.
/// # Returns
/// The full hash of the new check-in.
fn record(home: &Path, file: &str, comment: &str, date: &str) -> String {
    std::fs::write(home.join(ROOT).join(file), b"text\n").unwrap();
    vcs(home, &["add", "--path", file]);
    let start: &[&str] = if vcs(home, &["branch", "current"]) == "trunk\n" {
        &["--branch", "notes"]
    } else {
        &[]
    };
    let mut args = vec![
        "commit",
        "--all-tracked",
        "--user",
        "tester",
        "--comment",
        comment,
        "--date-override",
        date,
        "--allow-future",
    ];
    args.extend_from_slice(start);
    let out = vcs(home, &args);
    out.strip_prefix("Recorded private check-in: ")
        .and_then(|rest| rest.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("{out}"))
        .to_owned()
}

/// Create one task with `--json`, giving each value in the `--NAME=VALUE` form, so
/// that a value that starts with `-` stays a value.
/// # Arguments
/// * `home` - The fixture home.
/// * `task` - The title, description, status, priority and metadata.
/// # Returns
/// The JSON of the created task.
fn create(home: &Path, task: &Value) -> Value {
    let mut args = vec![
        "i".to_owned(),
        "task".to_owned(),
        "create".to_owned(),
        task["title"].as_str().unwrap().to_owned(),
        format!("--description={}", task["description"].as_str().unwrap()),
        format!("--status={}", task["status"].as_str().unwrap()),
        format!("--metadata-json={}", task["metadata"]),
        "--json".to_owned(),
    ];
    if let Some(priority) = task["priority"].as_u64() {
        args.push(format!("--priority={priority}"));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    serde_json::from_str(&ok(home, &args)).unwrap()
}

/// Keep the eleven model fields of a task.
/// # Arguments
/// * `task` - One task of the JSON output.
/// # Returns
/// The values of [`FIELDS`], in order.
fn model(task: &Value) -> Vec<Value> {
    FIELDS.iter().map(|field| task[field].clone()).collect()
}

/// Find the value of one labelled line of the text of `task show`.
/// # Arguments
/// * `text` - The output.
/// * `label` - The label, with its first space.
/// # Returns
/// The value after the label.
fn line(text: &str, label: &str) -> String {
    text.lines()
        .find_map(|line| line.strip_prefix(label))
        .map(|rest| rest.trim_start().to_owned())
        .unwrap_or_else(|| panic!("{label}: {text}"))
}

/// Each task of Gossil's Gest project that holds `[` is created, listed, shown and
/// verified, and every command gives back each byte of its title, description and
/// metadata.
#[test]
fn gossil_tasks_with_brackets_round_trip() {
    let tasks: Vec<Value> = serde_json::from_str(TASKS).unwrap();
    assert_eq!(tasks.len(), 30);
    let temp = project();
    let home = temp.path();
    let mut created = Vec::new();
    for task in &tasks {
        let made = create(home, task);
        for field in ["title", "description", "metadata", "priority"] {
            assert_eq!(made[field], task[field], "{field}: {}", task["title"]);
        }
        // The JSON of Gest spells the status `in-progress` as `inprogress`.
        let status = |task: &Value| task["status"].as_str().unwrap().replace('-', "");
        assert_eq!(status(&made), status(task));
        created.push(made);
    }
    let listed: Vec<Value> =
        serde_json::from_str(&ok(home, &["i", "task", "list", "--all", "--json"])).unwrap();
    assert_eq!(listed.len(), tasks.len());
    let text = ok(home, &["i", "task", "list", "--all"]);
    assert_eq!(text.lines().count(), tasks.len());
    for made in &created {
        let id = made["id"].as_str().unwrap();
        let found = listed.iter().find(|task| task["id"] == id).unwrap();
        assert_eq!(model(found), model(made), "{id}");
        let title = made["title"].as_str().unwrap();
        let row = text.lines().find(|row| row.starts_with(&id[..8])).unwrap();
        assert!(row.ends_with(&format!("  {title}")), "{row}");

        let shown: Value =
            serde_json::from_str(&ok(home, &["i", "task", "show", id, "--json"])).unwrap();
        assert_eq!(model(&shown), model(made), "{id}");
        let shown = ok(home, &["i", "task", "show", id]);
        assert_eq!(line(&shown, "title "), title);
        assert_eq!(line(&shown, "metadata "), made["metadata"].to_string());
        let description: String = made["description"]
            .as_str()
            .unwrap()
            .lines()
            .map(|line| format!("    {line}\n"))
            .collect();
        assert!(
            shown.ends_with(&format!("description\n{description}")),
            "{shown}"
        );
        let ticket = line(&shown, "ticket ");
        assert_eq!(
            ok(
                home,
                &[
                    "v",
                    "verify",
                    "--repository",
                    home.join("repo.gossil").to_str().unwrap(),
                    "--issue",
                    id
                ]
            ),
            format!("verified issue {id}: ticket {ticket}\n")
        );
    }
    assert_eq!(
        ok(
            home,
            &[
                "v",
                "verify",
                "--repository",
                home.join("repo.gossil").to_str().unwrap()
            ]
        ),
        "verified: 0 check-ins, 31 issues, 15 tables compared\n"
    );
}

/// A check-in comment with each Fossil link form is committed, `timeline` gives it back
/// as written, and `verify` admits it beside a task with link forms.
#[test]
fn a_comment_with_link_forms_is_committed_and_read_back() {
    let temp = project();
    let home = temp.path();
    let first = record(home, "a.txt", COMMENT, "2099-01-01T00:00:01");
    let second = record(home, "b.txt", "[", "2099-01-01T00:00:02");
    let made = create(
        home,
        &serde_json::json!({"title": TITLE, "description": DESCRIPTION, "status": "open",
            "metadata": {"tags": ["a", "[b]"]}, "priority": null}),
    );
    assert_eq!(made["title"], TITLE);
    assert_eq!(made["description"], DESCRIPTION);
    let rows: Vec<Value> = vcs(home, &["timeline"])
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    assert_eq!(rows[0]["hash"], second.as_str());
    assert_eq!(rows[0]["comment"], "[");
    assert_eq!(rows[1]["hash"], first.as_str());
    assert_eq!(rows[1]["comment"], COMMENT);
    assert_eq!(
        ok(
            home,
            &[
                "v",
                "verify",
                "--repository",
                home.join("repo.gossil").to_str().unwrap()
            ]
        ),
        "verified: 2 check-ins, 2 issues, 15 tables compared\n"
    );
}

/// Run the pinned stock Fossil, and require status 0.
/// # Arguments
/// * `fossil` - The reference executable.
/// * `home` - The fixture home, set as `HOME` and `FOSSIL_HOME`, so that Fossil reads no
///   user configuration. `USER` is `tester`, the admin user, which `fossil push` needs.
/// * `args` - The arguments.
/// # Returns
/// Standard output.
fn fossil(fossil: &OsStr, home: &Path, args: &[&OsStr]) -> String {
    let output = std::process::Command::new("jlog")
        .arg("run")
        .arg(fossil)
        .args(args)
        .env("HOME", home)
        .env("FOSSIL_HOME", home)
        .env("USER", "tester")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "fossil {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Stock Fossil reads a repository whose comment and task hold link forms, and the
/// repository keeps an empty `backlink` table through each read and a push. A clone with
/// the private artifacts, a `fossil rebuild` of a copy and a ticket configuration import
/// into a copy each fill `backlink`, as Fossil's crosslink does, and Gossil refuses
/// each copy that holds such rows.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just issue-ticket-interop"]
fn stock_fossil_reads_bracket_text() {
    let reference =
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable");
    let temp = project();
    let home = temp.path();
    let repo = home.join("repo.gossil");
    let hash = record(home, "a.txt", COMMENT, "2099-01-01T00:00:01");
    let made = create(
        home,
        &serde_json::json!({"title": TITLE, "description": DESCRIPTION, "status": "open",
            "metadata": {"tags": ["a", "[b]"]}, "priority": null}),
    );
    let run = |args: &[&str], path: &PathBuf| {
        let mut all: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        all.extend([OsStr::new("-R"), path.as_os_str()]);
        fossil(&reference, home, &all)
    };
    let backlinks = |path: &PathBuf| {
        run(
            &[
                "sql",
                "SELECT target||' '||srctype FROM backlink ORDER BY 1",
            ],
            path,
        )
    };
    let verify = |path: &Path| {
        gos_in(
            home,
            home,
            &["v", "verify", "--repository", path.to_str().unwrap()],
        )
    };

    let integrity = run(&["test-integrity", "--parse"], &repo);
    assert!(integrity.contains(" 0 errors\n"), "{integrity}");
    assert!(integrity.contains("  2 manifests\n"), "{integrity}");
    // Three tickets: the project, the task and the registry entry of the compartment
    // `agent` that `issue init` writes, whose carrier is the one attachment.
    assert!(integrity.contains("  3 tickets\n"), "{integrity}");
    assert!(integrity.contains("  1 attachments\n"), "{integrity}");
    // The timeline of Fossil renders the comment as wiki text, so `[URL|label]` shows
    // as its label. The stored C card keeps every byte.
    let timeline = run(&["timeline"], &repo);
    let row = timeline
        .lines()
        .find(|row| row.contains(&format!("[{}]", &hash[..10])))
        .unwrap_or_else(|| panic!("{timeline}"));
    assert!(
        row.contains("*UNPUBLISHED* Fix [abcdef1234] see [wiki page] and label [x](0123456789ab)"),
        "{row}"
    );
    assert!(timeline.contains(&format!("\"{TITLE}\".")), "{timeline}");
    let shown = run(
        &[
            "ticket",
            "show",
            "0",
            "gossil_kind='task'",
            "--user",
            "tester",
        ],
        &repo,
    );
    let mut lines = shown.lines();
    let header: Vec<&str> = lines.next().unwrap().split('\t').collect();
    let values: Vec<&str> = lines.next().unwrap().split('\t').collect();
    let column = |name: &str| values[header.iter().position(|h| *h == name).unwrap()];
    for field in ["title", "description", "metadata", "gest_id"] {
        assert_eq!(
            column(field),
            serde_json::to_string(&made[if field == "gest_id" { "id" } else { field }]).unwrap()
        );
    }
    assert_eq!(backlinks(&repo), "");

    // A clone with the private artifacts crosslinks them: Fossil reads each hash link
    // of the comment and of the ticket text, and no other form.
    let filled = "abcd 0\nabcd 1\nabcdef1234 0\nabcdef1234 1\n";
    let private = home.join("private.fossil");
    fossil(
        &reference,
        home,
        &[
            OsStr::new("clone"),
            OsStr::new("--no-open"),
            OsStr::new("--private"),
            repo.as_os_str(),
            private.as_os_str(),
        ],
    );
    assert_eq!(backlinks(&private), filled);
    assert!(run(&["test-integrity", "--parse"], &private).contains(" 0 errors\n"));

    // A push sends nothing private, and the repository keeps an empty `backlink`.
    let remote = home.join("remote.fossil");
    fossil(
        &reference,
        home,
        &[
            OsStr::new("clone"),
            OsStr::new("--no-open"),
            repo.as_os_str(),
            remote.as_os_str(),
        ],
    );
    let pushed = run(&["push", remote.to_str().unwrap()], &repo);
    assert!(pushed.contains("Artifacts sent: 0"), "{pushed}");
    assert_eq!(backlinks(&repo), "");
    assert_eq!(backlinks(&remote), "");
    let verified = verify(&repo);
    assert_eq!(
        String::from_utf8(verified.stdout).unwrap(),
        "verified: 1 check-ins, 2 issues, 15 tables compared\n"
    );

    // `fossil rebuild` of a copy fills `backlink` and drops the Gossil tables.
    let rebuilt = home.join("rebuilt.gossil");
    std::fs::copy(&repo, &rebuilt).unwrap();
    fossil(
        &reference,
        home,
        &[OsStr::new("rebuild"), rebuilt.as_os_str()],
    );
    assert_eq!(backlinks(&rebuilt), filled);
    let refused = verify(&rebuilt);
    assert_eq!(refused.status.code(), Some(78));
    assert_eq!(
        String::from_utf8(refused.stderr).unwrap(),
        "this repository has lost its Gossil tables (was `fossil rebuild` run on it?); restore a backup with gos v backup --repository REPO --restore BACKUP\n"
    );

    // A ticket configuration import rebuilds the ticket tables and fills `backlink` from
    // the ticket text. Gossil refuses the copy, and its own repository is unchanged.
    let imported = home.join("imported.gossil");
    std::fs::copy(&repo, &imported).unwrap();
    let settings = home.join("ticket.cfg");
    run(
        &[
            "configuration",
            "export",
            "ticket",
            settings.to_str().unwrap(),
        ],
        &imported,
    );
    run(
        &["configuration", "import", settings.to_str().unwrap()],
        &imported,
    );
    assert_eq!(backlinks(&imported), "abcd 1\nabcdef1234 1\n");
    let refused = verify(&imported);
    assert_eq!(refused.status.code(), Some(74));
    assert_eq!(
        String::from_utf8(refused.stderr).unwrap(),
        "unsupported table: backlink holds a row whose source is not a public check-in or a wiki page, which neither Gossil nor stock Fossil writes\n"
    );
    assert_eq!(backlinks(&repo), "");
}
