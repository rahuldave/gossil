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
        (&["new", "a:b"][..], 64, "which a wikilink reads as syntax"),
        (&["new", "a|b"][..], 64, "which a wikilink reads as syntax"),
        (&["new", "a#b"][..], 64, "which a wikilink reads as syntax"),
        (&["new", "a/b"][..], 64, "which a wikilink reads as syntax"),
        (&["new", "[a"][..], 64, "the start of a link"),
        (&["new", "a[[b"][..], 64, "the start of a link"),
        (&["new", "a]]"][..], 64, "ends a wikilink"),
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
    // A lone bracket is no syntax of a link, so a link can name such a compartment.
    gos(
        &home,
        &["v", "compartment", "new", "a]b[c", "--path", "c/*"],
    );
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
        text.contains("no branch other than a branch of a compartment starts from a check-in C"),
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

/// Give a field that `compartment show` prints, such as `ticket` or `id`.
fn field_of(home: &Path, name: &str, field: &str) -> String {
    gos(home, &["v", "compartment", "show", name])
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{field}: ")))
        .unwrap()
        .to_owned()
}

/// Run `verify` on the repository of the fixture, with the extra arguments, and require
/// a pass.
fn verified(home: &Path, extra: &[&str]) -> String {
    let repo = home.join("repo");
    let mut args = vec!["v", "verify", "--repository", repo.to_str().unwrap()];
    args.extend_from_slice(extra);
    let text = gos(home, &args);
    assert!(text.starts_with("verified"), "{text}");
    text
}

/// `edit` adds and removes patterns with a ticket change, and `--paths-from` replaces the
/// whole list. `show`, `add` and `verify` read the list after
/// each change. An edit that changes nothing writes nothing.
#[test]
fn edit_adds_removes_and_replaces_patterns() {
    let (_temp, home) = fixture(true);
    let edited = gos(
        &home,
        &[
            "v",
            "compartment",
            "edit",
            "agent",
            "--add-path",
            "notes/*",
            "--remove-path",
            ".jlog/*",
        ],
    );
    assert_eq!(
        edited,
        "changed the path patterns of the compartment agent\nadded: notes/*\nremoved: .jlog/*\npath patterns: 4\n  .agents/*\n  .claude/*\n  .agent/*\n  notes/*\n"
    );
    assert_eq!(
        gos(&home, &["v", "compartment", "show", "agent", "--paths"]),
        ".agents/*\n.claude/*\n.agent/*\nnotes/*\n"
    );
    verified(&home, &[]);
    // Add reads the new list: notes/plan.md goes to the compartment.
    put(&home, "notes/plan.md", "plan\n");
    put(&home, "code.txt", "code\n");
    gos(&home, &["v", "add", "--path", "."]);
    let committed = gos(&home, &["v", "commit", "-m", "one"]);
    assert!(
        committed.contains("private check-in of the compartment agent"),
        "{committed}"
    );
    // The same list again writes nothing.
    let same = gos_with(
        &home,
        &home.join("root"),
        &["v", "compartment", "edit", "agent", "--paths-from", "-"],
        b".agents/*\n.claude/*\n.agent/*\nnotes/*\n",
    );
    assert!(same.status.success(), "{same:?}");
    assert!(
        String::from_utf8_lossy(&same.stdout)
            .starts_with("NOTE: the compartment agent already has this list of path patterns, so nothing changed\n"),
        "{same:?}"
    );
    // A replacement keeps notes/*, which a tracked working file needs.
    let file = home.join("list");
    std::fs::write(&file, "# agent files\nnotes/*\n.claude/*\n").unwrap();
    let replaced = gos(
        &home,
        &[
            "v",
            "compartment",
            "edit",
            "agent",
            "--paths-from",
            file.to_str().unwrap(),
        ],
    );
    assert!(
        replaced.contains(
            "removed: .agents/*\nremoved: .agent/*\npath patterns: 2\n  notes/*\n  .claude/*\n"
        ),
        "{replaced}"
    );
    verified(&home, &[]);
    // A later commit admits the ticket changes.
    put(&home, "notes/plan.md", "plan two\n");
    gos(&home, &["v", "commit", "-m", "two"]);
    verified(&home, &[]);
}

/// Each refusal names its cause and leaves the list as it was.
#[test]
fn edit_refuses_each_bad_request() {
    let (_temp, home) = fixture(true);
    gos(
        &home,
        &["v", "compartment", "new", "mine", "--path", "mine/*"],
    );
    put(&home, "code/a.md", "a\n");
    gos(&home, &["v", "add", "--path", "code"]);
    put(&home, "mine/x.md", "x\n");
    gos(&home, &["v", "add", "--path", "mine"]);
    gos(&home, &["v", "commit", "-m", "one"]);
    let before = gos(&home, &["v", "compartment", "show", "agent", "--paths"]);
    let mine = gos(&home, &["v", "compartment", "show", "mine", "--paths"]);
    for (args, status, expected) in [
        (&["edit", "agent"][..], 64, "needs --add-path"),
        (&["edit"][..], 64, "needs NAME"),
        (&["edit", "agent", "--path", "x"][..], 64, "unknown"),
        (
            &["edit", "agent", "--add-path", "x", "--remove-path", "x"][..],
            64,
            "both --add-path and --remove-path",
        ),
        (
            &["edit", "agent", "--add-path", "x", "--paths-from", "f"][..],
            64,
            "not both",
        ),
        (
            &["edit", "agent", "--add-path", ".gossil/*"][..],
            64,
            ".gossil",
        ),
        (&["edit", "agent", "--add-path", "/x"][..], 64, ""),
        (
            &["edit", "agent", "--remove-path", ".gossil/*"][..],
            64,
            ".gossil",
        ),
        (
            &["edit", "agent", "--add-path", "x", "--add-path", "x"][..],
            64,
            "",
        ),
        (
            &["edit", "agent", "--remove-path", "x", "--remove-path", "x"][..],
            64,
            "twice",
        ),
        (
            &["edit", "agent", "--paths-from", "none"][..],
            74,
            "cannot be read",
        ),
        (
            &["edit", "ghost", "--add-path", "x"][..],
            78,
            "no compartment is named ghost",
        ),
        (
            &["edit", "Agent", "--add-path", "x"][..],
            78,
            "no compartment is named Agent",
        ),
        (
            &["edit", "main", "--add-path", "x"][..],
            69,
            "has no list of path patterns",
        ),
        (
            &["edit", "issues", "--add-path", "x"][..],
            69,
            "has no list of path patterns",
        ),
        (
            &["edit", "agent", "--add-path", ".claude/*"][..],
            78,
            "already holds the path pattern",
        ),
        (
            &["edit", "agent", "--remove-path", "x/*"][..],
            78,
            "holds no path pattern \"x/*\"",
        ),
        (
            &["edit", "agent", "--add-path", "MINE/*"][..],
            78,
            "differ only in letter case",
        ),
        (
            &["edit", "agent", "--add-path", "*.md"][..],
            78,
            "the path mine/x.md matches",
        ),
        (
            &["edit", "mine", "--remove-path", "mine/*"][..],
            78,
            "of a branch of mine holds it for the compartment mine",
        ),
        (&["edit", "agent", "--add-path", "mine/x.md"][..], 78, ""),
    ] {
        let mut full = vec!["v", "compartment"];
        full.extend_from_slice(args);
        let (code, text) = refused(&home, &full);
        assert_eq!(code, Some(status), "{args:?}: {text}");
        assert!(text.contains(expected), "{args:?}: {text}");
    }
    // An empty list from --paths-from frees mine/x.md, so it is refused too.
    let out = gos_with(
        &home,
        &home.join("root"),
        &["v", "compartment", "edit", "mine", "--paths-from", "-"],
        b"",
    );
    assert_eq!(out.status.code(), Some(78), "{out:?}");
    assert_eq!(
        gos(&home, &["v", "compartment", "show", "agent", "--paths"]),
        before
    );
    assert_eq!(
        gos(&home, &["v", "compartment", "show", "mine", "--paths"]),
        mine
    );
    verified(&home, &[]);
}

/// A pattern added over a tracked path of the code leaves that path on the code branch
/// and names it. A removal that frees an untracked working file names it, unless a default
/// pattern claims it again. A path that a check-in of the compartment holds keeps its
/// pattern, even after a commit removes it, because an update to that check-in would write
/// it again. A pending add leaves with `rm`.
#[test]
fn edit_names_the_paths_that_it_leaves_and_frees() {
    let (_temp, home) = fixture(true);
    let edit = |args: &[&str]| {
        let mut full = vec!["v", "compartment", "edit", "agent"];
        full.extend_from_slice(args);
        full.iter()
            .map(|arg| (*arg).to_owned())
            .collect::<Vec<String>>()
    };
    let run_edit = |args: &[&str]| {
        let full = edit(args);
        let refs: Vec<&str> = full.iter().map(String::as_str).collect();
        gos(&home, &refs)
    };
    let refuse_edit = |args: &[&str]| {
        let full = edit(args);
        let refs: Vec<&str> = full.iter().map(String::as_str).collect();
        refused(&home, &refs)
    };
    put(&home, "docs/a.md", "a\n");
    gos(&home, &["v", "add", "--path", "docs"]);
    gos(&home, &["v", "commit", "-m", "docs"]);
    let edited = run_edit(&["--add-path", "docs/*"]);
    assert!(
        edited.contains("NOTE: the tracked working file docs/a.md matches a pattern of agent; it stays on each branch that records it"),
        "{edited}"
    );
    // A default pattern claims .jlog/* again, so the working file is not freed.
    put(&home, ".jlog/run.log", "log\n");
    let kept = run_edit(&["--remove-path", ".jlog/*"]);
    assert!(!kept.contains("NOTE: no pattern"), "{kept}");
    run_edit(&["--add-path", "scratch/*"]);
    put(&home, "scratch/s.txt", "s\n");
    let freed = run_edit(&["--remove-path", "scratch/*"]);
    assert!(
        freed.contains(
            "NOTE: no pattern of agent claims the untracked working file scratch/s.txt any more"
        ),
        "{freed}"
    );
    // A pending add leaves with rm, and the pattern can then go.
    run_edit(&["--add-path", "draft/*"]);
    put(&home, "draft/d.md", "d\n");
    gos(&home, &["v", "add", "--path", "draft/d.md"]);
    let (code, text) = refuse_edit(&["--remove-path", "draft/*"]);
    assert_eq!(code, Some(78), "{text}");
    assert!(
        text.contains("first drop it with gos v rm --path draft/d.md"),
        "{text}"
    );
    gos(&home, &["v", "rm", "--path", "draft/d.md"]);
    run_edit(&["--remove-path", "draft/*"]);
    // A committed working file of the compartment keeps its pattern for good.
    put(&home, ".claude/notes.md", "n\n");
    gos(&home, &["v", "add", "--path", ".claude/notes.md"]);
    gos(&home, &["v", "commit", "-m", "notes"]);
    gos(&home, &["v", "rm", "--path", ".claude/notes.md"]);
    gos(&home, &["v", "commit", "-m", "drop notes"]);
    let (code, text) = refuse_edit(&["--remove-path", ".claude/*"]);
    assert_eq!(code, Some(78), "{text}");
    assert!(
        text.contains("of a branch of agent holds it for the compartment agent"),
        "{text}"
    );
    verified(&home, &[]);
}

/// An edit may not free a path of an older check-in of the compartment, so `update` to that
/// check-in cannot leave a working file that no pattern of the compartment claims.
#[test]
fn edit_keeps_the_paths_of_older_check_ins() {
    let (_temp, home) = fixture(true);
    gos(
        &home,
        &["v", "compartment", "edit", "agent", "--add-path", "notes/*"],
    );
    put(&home, "notes/a.txt", "a\n");
    gos(&home, &["v", "add", "--path", "notes/a.txt"]);
    let first = gos(&home, &["v", "commit", "-m", "one"]);
    assert!(first.contains("compartment agent"), "{first}");
    gos(&home, &["v", "rm", "--path", "notes/a.txt"]);
    gos(
        &home,
        &["v", "commit", "-m", "two", "--compartment", "agent"],
    );
    let before = gos(&home, &["v", "compartment", "show", "agent", "--paths"]);
    let (code, text) = refused(
        &home,
        &[
            "v",
            "compartment",
            "edit",
            "agent",
            "--remove-path",
            "notes/*",
        ],
    );
    assert_eq!(code, Some(78), "{text}");
    assert!(text.contains("\"notes/a.txt\""), "{text}");
    // Neither may another compartment take the path.
    let (code, _) = refused(
        &home,
        &["v", "compartment", "new", "bee", "--path", "notes/*"],
    );
    assert_eq!(code, Some(78));
    assert_eq!(
        gos(&home, &["v", "compartment", "show", "agent", "--paths"]),
        before
    );
    verified(&home, &[]);
}

/// Stock Fossil reads a repository after an edit. Its integrity check passes, its ticket
/// rebuild gives the rows that `verify` admits, a rebuild keeps the list after the change,
/// an open works, and neither clone form nor a push holds the ticket, the change or a
/// pattern.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn stock_fossil_reads_an_edit_and_no_clone_holds_one() {
    let (_temp, home) = fixture(true);
    let repo = home.join("repo");
    let pushed = home.join("pushed");
    fossil(
        &home,
        &home,
        &["clone", repo.to_str().unwrap(), pushed.to_str().unwrap()],
    );
    let pattern = "zqeditpatternxv/*";
    gos(
        &home,
        &["v", "compartment", "edit", "agent", "--add-path", pattern],
    );
    let ticket = field_of(&home, "agent", "ticket");
    put(&home, "a.txt", "code\n");
    gos(&home, &["v", "add", "--path", "a.txt"]);
    gos(&home, &["v", "commit", "-m", "code"]);
    let integrity = home.join("integrity");
    std::fs::copy(&repo, &integrity).unwrap();
    let checked = fossil(
        &home,
        &home,
        &["test-integrity", "-R", integrity.to_str().unwrap()],
    );
    assert!(checked.contains("0 errors"), "{checked}");
    // A stock ticket rebuild writes the rows again, and verify admits them.
    let replayed = home.join("replayed");
    std::fs::copy(&repo, &replayed).unwrap();
    fossil(
        &home,
        &home,
        &[
            "test-ticket-rebuild",
            "all",
            "-R",
            replayed.to_str().unwrap(),
        ],
    );
    let out = gos_with(
        &home,
        &home,
        &["v", "verify", "--repository", replayed.to_str().unwrap()],
        b"",
    );
    assert!(out.status.success(), "{out:?}");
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
            &format!(
                "SELECT gossil_paths FROM ticket WHERE tkt_uuid='{ticket}'; SELECT count(*) FROM ticketchng t JOIN private p ON p.rid=t.tkt_rid WHERE t.tkt_id=(SELECT tkt_id FROM ticket WHERE tkt_uuid='{ticket}')"
            ),
        ],
    );
    assert_eq!(
        rows,
        format!("[\".agents/*\",\".claude/*\",\".jlog/*\",\".agent/*\",\"{pattern}\"]\n2\n"),
        "{rows}"
    );
    let opened = home.join("opened");
    std::fs::create_dir(&opened).unwrap();
    fossil(
        &home,
        &opened,
        &["open", rebuilt.to_str().unwrap(), "trunk", "--force"],
    );
    assert_eq!(
        std::fs::read_to_string(opened.join("a.txt")).unwrap(),
        "code\n"
    );
    let secrets = [pattern, ticket.as_str()];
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
    verified(&home, &[]);
}

/// Run one statement batch on a SQLite file with libSQL, as a stock edit would.
fn sql_edit(repo: &Path, sql: &str) {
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

/// `verify` and a write refuse each row of a ticket change that differs from its replay,
/// and a change that is no longer private.
#[test]
fn the_proof_refuses_each_edited_row_of_a_ticket_change() {
    let (_temp, home) = fixture(true);
    gos(
        &home,
        &["v", "compartment", "edit", "agent", "--add-path", "notes/*"],
    );
    let ticket = field_of(&home, "agent", "ticket");
    let change = format!(
        "(SELECT max(x.rid) FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE t.tagname='tkt-{ticket}')"
    );
    let repo = home.join("repo");
    for (case, sql) in [
        (
            "the ticket row",
            format!("UPDATE ticket SET gossil_paths='[\".agents/*\"]' WHERE tkt_uuid='{ticket}'"),
        ),
        (
            "the change row",
            format!("UPDATE ticketchng SET gossil_paths='[]' WHERE tkt_rid={change}"),
        ),
        (
            "a missing change row",
            format!("DELETE FROM ticketchng WHERE tkt_rid={change}"),
        ),
        (
            "the event comment",
            format!("UPDATE event SET comment='x' WHERE objid={change}"),
        ),
        (
            "the event date",
            format!("UPDATE event SET mtime=mtime-1 WHERE objid={change}"),
        ),
        (
            "the tag row",
            format!("UPDATE tagxref SET mtime=mtime-1 WHERE rid={change}"),
        ),
        (
            "the typed row",
            "UPDATE g_gest_artifacts SET updated_at='2020-01-01T00:00:00+00:00' WHERE title='agent'".to_owned(),
        ),
        (
            "a public change",
            format!("DELETE FROM private WHERE rid={change}"),
        ),
        (
            "a missing ledger row",
            format!("DELETE FROM g_private_ledger WHERE rid={change}"),
        ),
    ] {
        let copy = home.join("tampered");
        std::fs::copy(&repo, &copy).unwrap();
        sql_edit(&copy, &sql);
        let out = gos_with(
            &home,
            &home,
            &["v", "verify", "--repository", copy.to_str().unwrap()],
            b"",
        );
        assert!(!out.status.success(), "{case}: {out:?}");
        std::fs::remove_file(&copy).unwrap();
    }
    verified(&home, &[]);
}

/// An edit refuses to give a path of a check-in of the compartment to another compartment,
/// and to free a path that a working copy keeps for an undo.
#[test]
fn edit_refuses_to_give_a_path_away_or_drop_an_undo_state() {
    // Take a fixture whose agent ID sorts before "s", so that each new compartment
    // below sorts after it with a chance of at least one half.
    let (_temp, home) = (0..64)
        .map(|_| fixture(true))
        .find(|(_, home)| field_of(home, "agent", "id").as_str() < "s")
        .unwrap();
    gos(
        &home,
        &["v", "compartment", "edit", "agent", "--add-path", "k/*"],
    );
    put(&home, "k/a", "a\n");
    gos(&home, &["v", "add", "--path", "k/a"]);
    gos(&home, &["v", "commit", "-m", "one"]);
    gos(&home, &["v", "rm", "--path", "k/a"]);
    gos(
        &home,
        &["v", "commit", "-m", "two", "--compartment", "agent"],
    );
    std::fs::remove_file(home.join("root/k/a")).unwrap();
    // The compartment of the lower registry ID claims a path that two compartments match,
    // so take a compartment whose ID sorts after that of agent.
    let id = |name: &str| field_of(&home, name, "id");
    let agent = id("agent");
    let bee = (0..64)
        .map(|at| format!("bee{at}"))
        .find(|name| {
            let made = gos_with(
                &home,
                &home.join("root"),
                &["v", "compartment", "new", name, "--paths-from", "-"],
                b"",
            );
            assert!(made.status.success(), "{made:?}");
            id(name) > agent
        })
        .unwrap();
    gos(
        &home,
        &["v", "compartment", "edit", &bee, "--add-path", "k/a"],
    );
    let (code, text) = refused(
        &home,
        &["v", "compartment", "edit", "agent", "--remove-path", "k/*"],
    );
    assert_eq!(code, Some(78), "{text}");
    assert!(
        text.contains(&format!(
            "the new list would give \"k/a\" to the compartment {bee}, but the check-in "
        )) && text.contains(" of a branch of agent holds it"),
        "{text}"
    );
    // A revert of a pending add keeps the add for an undo.
    gos(
        &home,
        &["v", "compartment", "edit", "agent", "--add-path", "d/*"],
    );
    put(&home, "d/x", "x\n");
    gos(&home, &["v", "add", "--path", "d/x"]);
    gos(&home, &["v", "revert"]);
    let (code, text) = refused(
        &home,
        &["v", "compartment", "edit", "agent", "--remove-path", "d/*"],
    );
    assert_eq!(code, Some(78), "{text}");
    assert!(
        text.contains("a working copy can undo to it for the compartment agent")
            && text.contains("first clear the saved state with a commit or a gos v checkout"),
        "{text}"
    );
    verified(&home, &[]);
}

/// Stock Fossil reads the check-ins C that `gos v capture` writes. Its integrity check
/// passes, a rebuild of a copy keeps each C private with the first as the parent of the
/// second, and an open of a copy at a C gives the captured file. A clone in both forms,
/// `FILE` and `file://`, and a push to a stock clone hold no byte, name, branch name, hash
/// or comment of a capture.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn stock_fossil_reads_a_capture_and_no_clone_holds_one() {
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
    put(&home, "a.txt", "code\n");
    gos(&home, &["v", "add", "--path", "a.txt"]);
    gos(&home, &["v", "commit", "-m", "code"]);
    let source = home.join("zqsourcexv");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("zqfilexv.jsonl"), "zqcapturedbytesxv one\n").unwrap();
    let from = source.to_str().unwrap();
    let hash = |out: &str| {
        out.lines()
            .find(|line| line.starts_with("Captured "))
            .unwrap()
            .rsplit(' ')
            .next()
            .unwrap()
            .to_owned()
    };
    let first = hash(&gos(
        &home,
        &["v", "capture", "--from", from, "--as", "zqnamexv"],
    ));
    std::fs::write(
        source.join("zqfilexv.jsonl"),
        "zqcapturedbytesxv one\nzqcapturedbytesxv two\n",
    )
    .unwrap();
    let second = hash(&gos(
        &home,
        &[
            "v",
            "capture",
            "--from",
            from,
            "--as",
            "zqnamexv",
            "-m",
            "zqcommentxv",
        ],
    ));
    // A commit of the code after the captures writes a public check-in beside them.
    put(&home, "a.txt", "code two\n");
    gos(&home, &["v", "commit", "-m", "code two"]);
    gos(
        &home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
    let secrets = [
        "zqnamexv",
        "zqfilexv",
        "zqcapturedbytesxv",
        "zqcommentxv",
        "zqsourcexv",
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
    assert!(
        artifact.contains("F .gossil/capture/zqnamexv/zqfilexv.jsonl "),
        "{artifact}"
    );
    let opened = home.join("opened");
    std::fs::create_dir(&opened).unwrap();
    fossil(
        &home,
        &opened,
        &["open", rebuilt.to_str().unwrap(), &second, "--force"],
    );
    assert_eq!(
        std::fs::read_to_string(opened.join(".gossil/capture/zqnamexv/zqfilexv.jsonl")).unwrap(),
        "zqcapturedbytesxv one\nzqcapturedbytesxv two\n"
    );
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

/// A stock commit on `trunk` of a path below `.gossil/capture/` is refused, as Gossil
/// 0.69.0 refused it. Only a private check-in C of a compartment may hold a captured
/// path. `verify` exits 74, and a write refuses too. Each message names the arrived
/// artifacts and the recovery by a restore. Before the stock commit, the capture of
/// Gossil passes `verify`.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn a_stock_commit_of_a_captured_path_on_trunk_is_refused() {
    let (_temp, home) = fixture(true);
    let repo = home.join("repo");
    let repo_text = repo.to_str().unwrap();
    put(&home, "a.txt", "code\n");
    gos(&home, &["v", "add", "--path", "a.txt"]);
    gos(&home, &["v", "commit", "-m", "code"]);
    let source = home.join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("t.txt"), "captured\n").unwrap();
    gos(
        &home,
        &[
            "v",
            "capture",
            "--from",
            source.to_str().unwrap(),
            "--as",
            "s",
        ],
    );
    gos(&home, &["v", "verify", "--repository", repo_text]);
    let stock = home.join("stock");
    std::fs::create_dir(&stock).unwrap();
    fossil(&home, &stock, &["open", repo_text]);
    std::fs::create_dir_all(stock.join(".gossil/capture/x")).unwrap();
    std::fs::write(stock.join(".gossil/capture/x/e.txt"), "e\n").unwrap();
    fossil(
        &home,
        &stock,
        &["add", "--dotfiles", ".gossil/capture/x/e.txt"],
    );
    let committed = fossil(&home, &stock, &["commit", "-m", "stock", "--no-warnings"]);
    let new = committed
        .lines()
        .find_map(|line| line.strip_prefix("New_Version: "))
        .unwrap()
        .to_owned();
    fossil(&home, &stock, &["close", "--force"]);
    let recovery = "Restore a backup that gos v verify accepts with gos v backup --repository REPO --restore BACKUP";
    let (status, error) = refused(&home, &["v", "verify", "--repository", repo_text]);
    assert_eq!(status, Some(74), "{error}");
    for refusal in [error, {
        put(&home, "b.txt", "b\n");
        refused(&home, &["v", "add", "--path", "b.txt"]).1
    }] {
        assert!(refusal.starts_with("invalid tracking path. "), "{refusal}");
        assert!(refusal.contains(&new), "{refusal}");
        assert!(refusal.contains(recovery), "{refusal}");
    }
}
