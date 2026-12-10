//! Check `gos v compartment new`, `list` and `show` on the real binary.
//!
//! Each test makes a scratch repository with one open checkout and, when it needs one,
//! a bound Gest project. The ignored test reads the repository with the pinned Fossil in
//! `GOSSIL_FOSSIL_REFERENCE`, which `just tutorial-fossil` runs.
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Run `gos` in `cwd`, with `input` on standard input.
/// # Arguments
/// * `home` - The fixture home.
/// * `cwd` - The folder of the command.
/// * `args` - The arguments after the executable.
/// * `input` - The bytes of standard input.
/// # Returns
/// The finished process.
fn gos_with(home: &Path, cwd: &Path, args: &[&str], input: &[u8]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gos"));
    for (key, _) in std::env::vars_os() {
        if key
            .to_str()
            .is_some_and(|key| key.starts_with("GEST_") || key.starts_with("GIT_"))
        {
            command.env_remove(key);
        }
    }
    let mut child = command
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_DATA_HOME", home)
        .env("GOSSIL_USER", "tester")
        .current_dir(cwd)
        .args(args.iter().map(OsStr::new))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

/// Run `gos` in the checkout root.
fn run(home: &Path, args: &[&str]) -> Output {
    gos_with(home, &home.join("root"), args, b"")
}

/// Run `gos` in the checkout root and require success.
/// # Returns
/// Standard output.
fn gos(home: &Path, args: &[&str]) -> String {
    let output = run(home, args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Run `gos` in the checkout root and require a failure.
/// # Returns
/// The exit status and standard error.
fn refused(home: &Path, args: &[&str]) -> (Option<i32>, String) {
    let output = run(home, args);
    assert!(!output.status.success(), "{args:?} passed");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// Make a fixture home with the repository `repo` and the open checkout `root`, with a
/// bound project when `project` is true.
/// # Returns
/// The scratch folder and the canonical home.
fn fixture(project: bool) -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::Builder::new()
        .prefix("gossil-compartment-")
        .tempdir()
        .unwrap();
    let home = temp.path().canonicalize().unwrap();
    std::fs::create_dir(home.join("root")).unwrap();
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

/// Write a working file below the checkout root, with its folders.
fn put(home: &Path, path: &str, text: &str) {
    let path = home.join("root").join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Give the registry ID that the first line of `compartment new` names.
fn id_of(made: &str) -> String {
    let first = made.lines().next().unwrap();
    let start = first.find("id ").unwrap() + 3;
    first[start..start + 32].to_owned()
}

/// `gos i init` makes `agent` with the default list, `list` and `show` print each field,
/// and `show --paths` gives a list that `--paths-from` reads back. `new` with no pattern
/// takes none of the default patterns that `agent` holds. `verify` passes, and `source
/// list` leaves out a native compartment.
#[test]
fn new_list_and_show_a_compartment() {
    let (_temp, home) = fixture(true);
    let listed = gos(&home, &["v", "compartment", "list"]);
    let lines: Vec<&str> = listed.lines().collect();
    assert_eq!(lines.len(), 3, "{listed}");
    let id = lines[2].rsplit('\t').next().unwrap().to_owned();
    assert!(
        lines[0].starts_with("main\tcode\tnative\tshared\t"),
        "{listed}"
    );
    assert!(
        lines[1].starts_with("issues\tissues\tgest\tprivate\t"),
        "{listed}"
    );
    assert_eq!(lines[2], format!("agent\tagentic\tnative\tprivate\t{id}"));
    let shown = gos(&home, &["v", "compartment", "show", "agent"]);
    assert!(shown.starts_with(&format!(
        "name: agent\nid: {id}\nrole: agentic\nstore: native\nprivacy: private\nticket: "
    )));
    assert!(shown.ends_with("path patterns: 4\n  .agents/*\n  .claude/*\n  .jlog/*\n  .agent/*\n"));
    let main = gos(&home, &["v", "compartment", "show", "main"]);
    assert!(main.contains("privacy: shared\n"), "{main}");
    assert!(main.contains("every path that no pattern of another compartment matches"));
    assert_eq!(
        gos(&home, &["v", "compartment", "show", "agent", "--paths"]),
        ".agents/*\n.claude/*\n.jlog/*\n.agent/*\n"
    );
    let made = gos(&home, &["v", "compartment", "new", "spare"]);
    let spare = id_of(&made);
    let mut expected = format!(
        "made the compartment spare: id {spare}, role agentic, store native, private\npath patterns: 0\n"
    );
    for pattern in [".agents/*", ".claude/*", ".jlog/*", ".agent/*"] {
        expected.push_str(&format!(
            "NOTE: the compartment agent holds the pattern {pattern}, so spare does not take it\n"
        ));
    }
    assert_eq!(made, expected);
    // A list in the form of `.gitignore`, from standard input, with comments and blanks.
    let made = gos_with(
        &home,
        &home.join("root"),
        &["v", "compartment", "new", "notes", "--paths-from", "-"],
        b"# notes of the agent\n\nnotes/*\n*.scratch\n",
    );
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let printed = gos(&home, &["v", "compartment", "show", "notes", "--paths"]);
    assert_eq!(printed, "notes/*\n*.scratch\n");
    std::fs::write(home.join("list"), &printed).unwrap();
    let again = gos(
        &home,
        &[
            "v",
            "compartment",
            "show",
            "notes",
            "--paths",
            "--repository",
            home.join("repo").to_str().unwrap(),
        ],
    );
    assert_eq!(again, printed);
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
    assert_eq!(gos(&home, &["v", "source", "list"]), "");
    // The task commands leave out a compartment, as they leave out a registry entry.
    let tasks = gos(&home, &["i", "task", "list", "--json"]);
    assert!(!tasks.contains(&id), "{tasks}");
}

/// Each refusal names its cause, and leaves the registry as it was.
#[test]
fn new_refuses_each_bad_request() {
    let (_temp, home) = fixture(false);
    let (code, text) = refused(&home, &["v", "compartment", "new", "agent"]);
    assert_eq!(code, Some(78));
    assert!(text.contains("run gos i init first"), "{text}");
    gos(&home, &["i", "init"]);
    for (args, status, expected) in [
        (&["new", "main"][..], 64, "fixed name"),
        (&["new", "Main"][..], 64, "fixed name"),
        (&["new", "ISSUES"][..], 64, "fixed name"),
        (&["new", " "][..], 64, "blank"),
        (&["new", " a"][..], 64, "white space"),
        (&["new", "a "][..], 64, "white space"),
        (&["new", "a", "--path", ".gossil/*"][..], 64, ".gossil"),
        (&["new", "a", "--path", ".GOSSIL"][..], 64, ".gossil"),
        (&["new", "a", "--path", "[.]gossil/*"][..], 64, ".gossil"),
        (&["new", "a", "--path", "?gossil/*"][..], 64, ".gossil"),
        (&["new", "a", "--path", "/x"][..], 64, ""),
        (&["new", "a", "--path", "#x/*"][..], 64, "--paths-from"),
        (&["new", "a", "--path", "!x/*"][..], 64, "--paths-from"),
        (&["new", "a", "--path", " x/*"][..], 64, "--paths-from"),
        (
            &["new", "a", "--role", "code"][..],
            64,
            "only --role agentic",
        ),
        (
            &["new", "a", "--paths-from", "none"][..],
            74,
            "cannot be read",
        ),
        (&["show", "ghost"][..], 78, "no compartment is named ghost"),
        (
            &["show", "main", "--paths"][..],
            69,
            "has no list of path patterns",
        ),
        (&["frob"][..], 64, "Usage:"),
    ] {
        let mut full = vec!["v", "compartment"];
        full.extend_from_slice(args);
        let (code, text) = refused(&home, &full);
        assert_eq!(code, Some(status), "{args:?}: {text}");
        assert!(text.contains(expected), "{args:?}: {text}");
    }
    gos(&home, &["v", "compartment", "new", "mine", "--path", "a/*"]);
    let before = gos(&home, &["v", "compartment", "list"]);
    for name in ["mine", "MINE", "Agent"] {
        let (code, text) = refused(&home, &["v", "compartment", "new", name, "--path", "b/*"]);
        assert_eq!(code, Some(78), "{name}");
        assert!(text.contains("already exists"), "{name}: {text}");
    }
    let (code, text) = refused(
        &home,
        &["v", "compartment", "new", "other", "--path", "a/*"],
    );
    assert_eq!(code, Some(78));
    assert!(
        text.contains("the compartments mine and other both hold the pattern \"a/*\""),
        "{text}"
    );
    assert_eq!(gos(&home, &["v", "compartment", "list"]), before);
}

/// A new pattern that meets a pattern of another compartment on a tracked path or on a
/// working file is refused. A tracked working file that one new pattern matches is listed,
/// and the default list leaves out a pattern that another compartment holds.
#[test]
fn two_compartments_may_not_claim_one_path() {
    let (_temp, home) = fixture(true);
    put(&home, "notes/plan.md", "plan\n");
    put(&home, "draft/x.txt", "x\n");
    gos(&home, &["v", "add", "--path", "notes"]);
    gos(&home, &["v", "commit", "-m", "notes"]);
    let made = gos(
        &home,
        &["v", "compartment", "new", "notes", "--path", "notes/*"],
    );
    assert!(
        made.contains("NOTE: the tracked working file notes/plan.md matches a pattern of notes; it stays on each branch that records it, and while it is a pending add, a commit refuses it"),
        "{made}"
    );
    let (code, text) = refused(&home, &["v", "compartment", "new", "md", "--path", "*.md"]);
    assert_eq!(code, Some(78));
    assert!(
        text.contains("the path notes/plan.md matches the pattern \"notes/*\" of the compartment notes and the pattern \"*.md\" of the compartment md"),
        "{text}"
    );
    gos(
        &home,
        &["v", "compartment", "new", "draft", "--path", "draft/*"],
    );
    let (code, text) = refused(
        &home,
        &["v", "compartment", "new", "text", "--path", "*.txt"],
    );
    assert_eq!(code, Some(78));
    assert!(text.contains("the path draft/x.txt"), "{text}");
    // The compartment agent of `gos i init` holds `.claude/*`.
    let (code, text) = refused(
        &home,
        &["v", "compartment", "new", "claude", "--path", ".claude/*"],
    );
    assert_eq!(code, Some(78));
    assert!(
        text.contains("the compartments agent and claude both hold the pattern \".claude/*\""),
        "{text}"
    );
    // A later working file that two older compartments match stops neither `verify` nor
    // a new compartment of other patterns.
    put(&home, "draft/y.md", "y\n");
    gos(
        &home,
        &["v", "compartment", "new", "mdnotes", "--path", "*.mdx"],
    );
    put(&home, "draft/z.mdx", "z\n");
    gos(
        &home,
        &["v", "compartment", "new", "other", "--path", "other/*"],
    );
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

/// Each executable and group name runs `compartment`, and the help names it.
#[test]
fn every_executable_and_group_name_runs_compartment() {
    let (_temp, home) = fixture(true);
    for (exe, group) in [
        ("gos", "v"),
        ("gos", "vcs"),
        ("gossil", "v"),
        ("gossil", "vcs"),
    ] {
        let binary = if exe == "gos" {
            env!("CARGO_BIN_EXE_gos")
        } else {
            env!("CARGO_BIN_EXE_gossil")
        };
        let output = Command::new(binary)
            .env("HOME", &home)
            .current_dir(home.join("root"))
            .args([group, "compartment", "list"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{exe} {group}");
        assert!(String::from_utf8_lossy(&output.stdout).starts_with("main\t"));
    }
    let help = gos(&home, &["v", "compartment", "--help"]);
    assert!(
        help.starts_with("Usage: gossil vcs compartment new NAME"),
        "{help}"
    );
    let group = gos(&home, &["v", "--help"]);
    assert!(group.contains("compartment"), "{group}");
}

/// A config row of a private compartment, which no command writes, stops `verify` and
/// `list`.
#[test]
fn a_config_row_of_a_private_compartment_is_refused() {
    let (_temp, home) = fixture(true);
    let repo = home.join("repo");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let db = libsql::Builder::new_local(&repo).build().await.unwrap();
        let conn = db.connect().unwrap();
        conn.execute(
            "INSERT INTO config(name,value,mtime) VALUES('gossil-compartment:agent','{}',0)",
            (),
        )
        .await
        .unwrap();
    });
    let (code, text) = refused(
        &home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
    assert_eq!(code, Some(74), "{text}");
    assert!(text.contains("names a private compartment"), "{text}");
    for args in [
        &["v", "compartment", "list"][..],
        &["v", "compartment", "show", "agent"],
    ] {
        let (code, text) = refused(&home, args);
        assert_eq!(code, Some(74), "{text}");
        assert!(text.contains("names a private compartment"), "{text}");
    }
}

/// Each command outside a checkout, with no `--repository`, names the way out, and `new`
/// refuses a checkout whose repository is gone.
#[test]
fn commands_outside_a_checkout_name_the_way_out() {
    let (_temp, home) = fixture(true);
    for args in [
        &["v", "compartment", "list"][..],
        &["v", "compartment", "show", "main"],
        &["v", "compartment", "new", "agent"],
    ] {
        let output = gos_with(&home, &home, args, b"");
        assert_eq!(output.status.code(), Some(78), "{args:?}");
        let text = String::from_utf8_lossy(&output.stderr);
        assert!(text.contains("no checkout holds"), "{args:?}: {text}");
    }
    std::fs::rename(home.join("repo"), home.join("moved")).unwrap();
    let (code, text) = refused(&home, &["v", "compartment", "new", "agent"]);
    assert_ne!(code, Some(0), "{text}");
    assert!(!text.is_empty());
}

#[path = "support/closed_stdout.rs"]
mod closed_stdout;

/// A closed standard output exits 74, after the write.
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
        .args(["v", "compartment", "new", "spare"]);
    let output = closed_stdout::configure(command).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(74), "{stderr}");
    assert!(stderr.starts_with("gossil: stdout failed: "), "{stderr}");
    assert!(gos(&home, &["v", "compartment", "list"]).contains("\nspare\t"));
}

/// Run the pinned Fossil.
fn fossil(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("jlog")
        .arg("run")
        .arg(std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env("FOSSIL_HOME", home)
        .env("USER", "tester")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "fossil {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Stock Fossil reads a repository with compartments. Its integrity check passes, a
/// rebuild keeps the ticket column `gossil_paths` and the config row of `main`, and
/// neither clone form, `FILE` or `file://`, holds the name, the ID, the ticket or a
/// pattern of a private compartment.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn stock_fossil_clones_hold_no_private_compartment() {
    let (_temp, home) = fixture(true);
    let name = "zqcompartmentxv";
    let pattern = "zqpatternxv/*";
    let made = gos(&home, &["v", "compartment", "new", name, "--path", pattern]);
    let id = id_of(&made);
    // The compartment agent of `gos i init` is private too.
    let listed = gos(&home, &["v", "compartment", "list"]);
    let agent = listed
        .lines()
        .find_map(|line| line.strip_prefix("agent\tagentic\tnative\tprivate\t"))
        .unwrap()
        .to_owned();
    let shown = gos(&home, &["v", "compartment", "show", name]);
    let ticket = shown
        .lines()
        .find_map(|line| line.strip_prefix("ticket: "))
        .unwrap()
        .to_owned();
    let repo = home.join("repo");
    let integrity = home.join("integrity");
    std::fs::copy(&repo, &integrity).unwrap();
    let checked = fossil(
        &home,
        &home,
        &["test-integrity", "-R", integrity.to_str().unwrap()],
    );
    assert!(checked.contains("0 errors"), "{checked}");
    let rebuilt = home.join("rebuilt");
    std::fs::copy(&repo, &rebuilt).unwrap();
    fossil(&home, &home, &["rebuild", "-R", rebuilt.to_str().unwrap()]);
    let rows = fossil(
        &home,
        &home,
        &[
            "sql",
            "-R",
            rebuilt.to_str().unwrap(),
            "SELECT name FROM config WHERE name GLOB 'gossil-compartment:*'; SELECT gossil_paths FROM ticket WHERE gossil_paths IS NOT NULL ORDER BY tkt_ctime",
        ],
    );
    assert_eq!(
        rows,
        format!(
            "gossil-compartment:main\n[\".agents/*\",\".claude/*\",\".jlog/*\",\".agent/*\"]\n[\"{pattern}\"]\n"
        ),
        "{rows}"
    );
    let url = format!("file://{}", repo.display());
    for (source, clone) in [
        (repo.to_str().unwrap(), "clone-file"),
        (url.as_str(), "clone-url"),
    ] {
        let clone = home.join(clone);
        fossil(&home, &home, &["clone", source, clone.to_str().unwrap()]);
        let bytes = std::fs::read(&clone).unwrap();
        for secret in [name, pattern, id.as_str(), ticket.as_str(), agent.as_str()] {
            assert!(
                !bytes
                    .windows(secret.len())
                    .any(|window| window == secret.as_bytes()),
                "{} holds {secret}",
                clone.display()
            );
        }
        let config = fossil(
            &home,
            &home,
            &[
                "sql",
                "-R",
                clone.to_str().unwrap(),
                "SELECT name FROM config WHERE name GLOB 'gossil-compartment:*'",
            ],
        );
        assert_eq!(config, "gossil-compartment:main\n");
    }
}

/// Say whether a SQLite file holds a run of bytes anywhere: in its raw pages, which
/// hold the names, tags and comments as text, or in the decompressed content of an
/// artifact, which stock Fossil reads with its SQL function `content`.
/// # Arguments
/// * `home` - The fixture home.
/// * `path` - The SQLite file.
/// * `secret` - The bytes.
/// # Returns
/// True when the file holds them.
fn holds(home: &Path, path: &Path, secret: &str) -> bool {
    let raw = std::fs::read(path)
        .unwrap()
        .windows(secret.len())
        .any(|window| window == secret.as_bytes());
    let found = fossil(
        home,
        home,
        &[
            "sql",
            "-R",
            path.to_str().unwrap(),
            &format!(
                "SELECT count(*) FROM blob WHERE size>=0 AND instr(CAST(content(uuid) AS BLOB),CAST('{secret}' AS BLOB))>0"
            ),
        ],
    );
    raw || found != "0\n"
}

/// Stock Fossil reads the check-ins C of a compartment branch, which a commit of the code
/// and of a compartment writes in one transaction. Its integrity check passes, a rebuild of
/// a copy keeps each C private and readable, and an open of a copy at a C gives its
/// working files. A clone in both forms, `FILE` and `file://`, and a push to a stock clone
/// hold no byte, path, branch name, hash or comment of a compartment.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn stock_fossil_reads_compartment_check_ins_and_no_clone_holds_one() {
    let (_temp, home) = fixture(true);
    let repo = home.join("repo");
    // A stock clone before the first commit, for the push.
    let pushed = home.join("pushed");
    fossil(
        &home,
        &home,
        &["clone", repo.to_str().unwrap(), pushed.to_str().unwrap()],
    );
    let listed = gos(&home, &["v", "compartment", "list"]);
    let agent = listed
        .lines()
        .find_map(|line| line.strip_prefix("agent\tagentic\tnative\tprivate\t"))
        .unwrap()
        .to_owned();
    let branch = format!("gossil-compartment/{agent}");
    let (path, bytes, comment) = (
        ".agents/zqsecretpathxv.md",
        "zqsecretbytesxv\n",
        "zqsecretcommentxv",
    );
    put(&home, "a.txt", "code\n");
    put(&home, path, bytes);
    gos(&home, &["v", "add", "--path", "a.txt", "--path", path]);
    let both = gos(&home, &["v", "commit", "-m", "both kinds"]);
    let first = both
        .lines()
        .nth(1)
        .unwrap()
        .rsplit(' ')
        .next()
        .unwrap()
        .to_owned();
    put(&home, path, "zqsecretbytesxv two\n");
    let only = gos(&home, &["v", "commit", "-m", comment]);
    let second = only
        .lines()
        .next()
        .unwrap()
        .rsplit(' ')
        .next()
        .unwrap()
        .to_owned();
    gos(
        &home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
    let secrets = [
        path,
        "zqsecretbytesxv",
        comment,
        branch.as_str(),
        first.as_str(),
        second.as_str(),
    ];
    let integrity = home.join("integrity");
    std::fs::copy(&repo, &integrity).unwrap();
    let checked = fossil(
        &home,
        &home,
        &["test-integrity", "-R", integrity.to_str().unwrap()],
    );
    assert!(checked.contains("0 errors"), "{checked}");
    let rebuilt = home.join("rebuilt");
    std::fs::copy(&repo, &rebuilt).unwrap();
    fossil(&home, &home, &["rebuild", "-R", rebuilt.to_str().unwrap()]);
    let private = fossil(
        &home,
        &home,
        &[
            "sql",
            "-R",
            rebuilt.to_str().unwrap(),
            &format!(
                "SELECT count(*) FROM private p JOIN blob b ON b.rid=p.rid WHERE b.uuid IN ('{first}','{second}')"
            ),
        ],
    );
    assert_eq!(private, "2\n");
    let artifact = fossil(
        &home,
        &home,
        &["artifact", &second, "-R", rebuilt.to_str().unwrap()],
    );
    assert!(artifact.contains(&format!("P {first}\n")), "{artifact}");
    let opened = home.join("opened");
    std::fs::create_dir(&opened).unwrap();
    fossil(
        &home,
        &opened,
        &["open", rebuilt.to_str().unwrap(), &second, "--force"],
    );
    assert_eq!(
        std::fs::read_to_string(opened.join(path)).unwrap(),
        "zqsecretbytesxv two\n"
    );
    assert!(!opened.join("a.txt").exists());
    let url = format!("file://{}", repo.display());
    for (source, clone) in [
        (repo.to_str().unwrap(), "clone-file"),
        (url.as_str(), "clone-url"),
    ] {
        let clone = home.join(clone);
        fossil(&home, &home, &["clone", source, clone.to_str().unwrap()]);
        for secret in secrets {
            assert!(
                !holds(&home, &clone, secret),
                "{} holds {secret}",
                clone.display()
            );
        }
        // The check sees the bytes of a public working file, so it would see a leak.
        assert!(holds(&home, &clone, "code"), "{}", clone.display());
    }
    fossil(
        &home,
        &home,
        &[
            "push",
            pushed.to_str().unwrap(),
            "-R",
            repo.to_str().unwrap(),
        ],
    );
    for secret in secrets {
        assert!(
            !holds(&home, &pushed, secret),
            "the pushed clone holds {secret}"
        );
    }
    assert!(holds(&home, &pushed, "code"));
    gos(
        &home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
    // A stock private branch that starts from a C breaks the proof of the compartment
    // branch, and verify names the rule.
    let forked = home.join("forked");
    std::fs::copy(&repo, &forked).unwrap();
    let work = home.join("forked-work");
    std::fs::create_dir(&work).unwrap();
    fossil(
        &home,
        &work,
        &["open", forked.to_str().unwrap(), &second, "--force"],
    );
    std::fs::write(work.join(path), "fork\n").unwrap();
    fossil(
        &home,
        &work,
        &[
            "commit",
            "--private",
            "--branch",
            "fork",
            "-m",
            "fork",
            "--no-warnings",
        ],
    );
    fossil(&home, &work, &["close", "--force"]);
    let out = gos_with(
        &home,
        &home,
        &["v", "verify", "--repository", forked.to_str().unwrap()],
        b"",
    );
    assert!(!out.status.success(), "{out:?}");
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        text.contains("no other branch starts from a check-in of it"),
        "{text}"
    );
}

/// Run `gos` in a folder and require success.
/// # Returns
/// Standard output.
fn gos_in(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let output = gos_with(home, cwd, args, b"");
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// A take-in writes no public artifact. A second working copy opens at the tip of the
/// compartment, and its commit takes in a later C of the first working copy and records
/// its own C on that tip. Stock Fossil then passes its integrity check, a rebuild of a copy
/// keeps each C private with the tip as the parent of the new C, an open of a copy at the
/// new C gives the working files of both working copies, and a clone in both forms and a
/// push hold no byte, path, branch name, hash or comment of the compartment.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn stock_fossil_reads_a_take_in_and_no_clone_holds_one() {
    let (_temp, home) = fixture(true);
    let repo = home.join("repo");
    let pushed = home.join("pushed");
    fossil(
        &home,
        &home,
        &["clone", repo.to_str().unwrap(), pushed.to_str().unwrap()],
    );
    let listed = gos(&home, &["v", "compartment", "list"]);
    let agent = listed
        .lines()
        .find_map(|line| line.strip_prefix("agent\tagentic\tnative\tprivate\t"))
        .unwrap()
        .to_owned();
    let branch = format!("gossil-compartment/{agent}");
    let (one_path, two_path) = (".agents/zqoneTakexv.md", ".agents/zqtwoTakexv.md");
    put(&home, "a.txt", "code\n");
    put(&home, one_path, "zqonebytesxv\n");
    gos(&home, &["v", "add", "--path", "a.txt", "--path", one_path]);
    let first = gos(&home, &["v", "commit", "-m", "zqfirstcommentxv"]);
    let c_of = |out: &str| {
        out.lines()
            .find(|line| line.starts_with("Recorded private check-in of the compartment agent: "))
            .unwrap()
            .rsplit(' ')
            .next()
            .unwrap()
            .to_owned()
    };
    let first = c_of(&first);
    let two = home.join("two");
    std::fs::create_dir(&two).unwrap();
    gos_in(
        &home,
        &home,
        &[
            "v",
            "open",
            "--repository",
            repo.to_str().unwrap(),
            "--checkout",
            "two",
            "--root",
            two.to_str().unwrap(),
        ],
    );
    assert_eq!(
        std::fs::read_to_string(two.join(one_path)).unwrap(),
        "zqonebytesxv\n"
    );
    put(&home, one_path, "zqonebytesxv two\n");
    let second = c_of(&gos(&home, &["v", "commit", "-m", "zqsecondcommentxv"]));
    std::fs::write(two.join("a.txt"), "code two\n").unwrap();
    std::fs::write(two.join(two_path), "zqtwobytesxv\n").unwrap();
    gos_in(&home, &two, &["v", "add", "--path", two_path]);
    let out = gos_in(&home, &two, &["v", "commit", "-m", "zqthirdcommentxv"]);
    assert!(
        out.contains(&format!(
            "Took in the check-in {second} of the compartment agent"
        )),
        "{out}"
    );
    let third = c_of(&out);
    gos(&home, &["v", "update"]);
    assert_eq!(
        std::fs::read_to_string(home.join("root").join(two_path)).unwrap(),
        "zqtwobytesxv\n"
    );
    gos(
        &home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
    let integrity = home.join("integrity");
    std::fs::copy(&repo, &integrity).unwrap();
    let checked = fossil(
        &home,
        &home,
        &["test-integrity", "-R", integrity.to_str().unwrap()],
    );
    assert!(checked.contains("0 errors"), "{checked}");
    let rebuilt = home.join("rebuilt");
    std::fs::copy(&repo, &rebuilt).unwrap();
    fossil(&home, &home, &["rebuild", "-R", rebuilt.to_str().unwrap()]);
    let private = fossil(
        &home,
        &home,
        &[
            "sql",
            "-R",
            rebuilt.to_str().unwrap(),
            &format!(
                "SELECT count(*) FROM private p JOIN blob b ON b.rid=p.rid WHERE b.uuid IN ('{first}','{second}','{third}')"
            ),
        ],
    );
    assert_eq!(private, "3\n");
    let artifact = fossil(
        &home,
        &home,
        &["artifact", &third, "-R", rebuilt.to_str().unwrap()],
    );
    assert!(artifact.contains(&format!("P {second}\n")), "{artifact}");
    let opened = home.join("opened");
    std::fs::create_dir(&opened).unwrap();
    fossil(
        &home,
        &opened,
        &["open", rebuilt.to_str().unwrap(), &third, "--force"],
    );
    assert_eq!(
        std::fs::read_to_string(opened.join(one_path)).unwrap(),
        "zqonebytesxv two\n"
    );
    assert_eq!(
        std::fs::read_to_string(opened.join(two_path)).unwrap(),
        "zqtwobytesxv\n"
    );
    let secrets = [
        one_path,
        two_path,
        "zqonebytesxv",
        "zqtwobytesxv",
        // The comments of the first and third commits are on their public check-ins too.
        "zqsecondcommentxv",
        branch.as_str(),
        first.as_str(),
        second.as_str(),
        third.as_str(),
    ];
    let url = format!("file://{}", repo.display());
    for (source, clone) in [
        (repo.to_str().unwrap(), "clone-file"),
        (url.as_str(), "clone-url"),
    ] {
        let clone = home.join(clone);
        fossil(&home, &home, &["clone", source, clone.to_str().unwrap()]);
        for secret in secrets {
            assert!(
                !holds(&home, &clone, secret),
                "{} holds {secret}",
                clone.display()
            );
        }
        assert!(holds(&home, &clone, "code two"), "{}", clone.display());
    }
    fossil(
        &home,
        &home,
        &[
            "push",
            pushed.to_str().unwrap(),
            "-R",
            repo.to_str().unwrap(),
        ],
    );
    for secret in secrets {
        assert!(
            !holds(&home, &pushed, secret),
            "the pushed clone holds {secret}"
        );
    }
    assert!(holds(&home, &pushed, "code two"));
    gos(
        &home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
}
