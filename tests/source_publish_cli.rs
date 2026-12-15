//! Check `gos v source publish` on the real binary (SRC-08, slice 5 of step 9 of the
//! compartment addressing amendment).
//!
//! A publish makes public the creation of the ticket of a Git entry, the payload of its
//! declaration and its carrier, and writes the config row of the entry. Each other part
//! stays private. The cases check the output, the rows, the refusals before any write, and
//! the rule of a published entry, which `verify` and each write run. The ignored oracle
//! checks both clone forms and a push with the pinned Fossil.
//!
//! Each test needs `git` 2.46 or later. Without it, a test fails with the status `not-run`,
//! so a missing tool never counts as a pass.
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

/// Run `gos` in the checkout root and give its status and standard error, with no output.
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

/// A fixture: a Git worktree `root` that is a working copy of the SQLite file `repo`, with a
/// project, one task, the Git entry `web` with its location, a change of the task with a
/// version and a point, and a native compartment `notes`.
struct Fixture {
    /// The scratch folder, removed on drop.
    _temp: tempfile::TempDir,
    /// The canonical home.
    home: PathBuf,
    /// The registry ID of the Git entry.
    id: String,
    /// The ID of the task.
    task: String,
    /// The key of the change.
    change: String,
}

impl Fixture {
    /// Make the fixture.
    fn new() -> Self {
        require_git();
        let temp = tempfile::Builder::new()
            .prefix("gossil-publish-")
            .tempdir()
            .unwrap();
        let home = temp.path().canonicalize().unwrap();
        let root = home.join("root");
        std::fs::create_dir_all(&root).unwrap();
        git(&home, &root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("README"), "zqreadmexv\n").unwrap();
        git(&home, &root, &["add", "README"]);
        git(&home, &root, &["commit", "-q", "-m", "zqcommitxv"]);
        let repo = home.join("repo");
        gos(&home, &["v", "init", repo.to_str().unwrap()]);
        let open = [
            "v",
            "open",
            "--repository",
            repo.to_str().unwrap(),
            "--checkout",
            "work",
            "--root",
            ".",
        ];
        gos(&home, &open);
        gos(&home, &["i", "init"]);
        gos(
            &home,
            &["i", "task", "create", "zqtaskxv parser", "-d", "zqbodyxv"],
        );
        let list = gos(&home, &["i", "task", "list", "--json"]);
        let parsed: serde_json::Value = serde_json::from_str(&list).unwrap();
        let task = parsed[0]["id"].as_str().unwrap().to_owned();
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
                "web",
            ],
        );
        let id = added.lines().next().unwrap().to_owned();
        let started = gos(&home, &["v", "change", "start", &format!("task:{task}")]);
        let change = started
            .lines()
            .find_map(|line| line.strip_prefix("current change: "))
            .unwrap()
            .to_owned();
        let head = git(&home, &root, &["rev-parse", "HEAD"]);
        gos(&home, &["v", "change", "bind", "--commit", head.trim()]);
        gos(
            &home,
            &["v", "compartment", "new", "notes", "--path", "notes/*"],
        );
        Self {
            _temp: temp,
            home,
            id,
            task,
            change,
        }
    }

    /// Give the path of the SQLite file.
    fn repo(&self) -> PathBuf {
        self.home.join("repo")
    }

    /// Run `gos` in the root and require success.
    fn gos(&self, args: &[&str]) -> String {
        gos(&self.home, args)
    }

    /// Run the full proof and give its status and standard error.
    fn verify(&self) -> (Option<i32>, String) {
        let output = gos_in(
            &self.home,
            &self.home,
            &["v", "verify", "--repository", self.repo().to_str().unwrap()],
        );
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }
}

/// Read rows of the SQLite file with libSQL, each row as its fields joined by `|`.
/// # Arguments
/// * `repo` - The SQLite file.
/// * `sql` - One query.
/// # Returns
/// The rows.
fn rows(repo: &Path, sql: &str) -> Vec<String> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut found = connection.query(sql, ()).await.unwrap();
            let mut out = Vec::new();
            while let Some(row) = found.next().await.unwrap() {
                let fields: Vec<String> = (0..row.column_count())
                    .map(|at| match row.get_value(at).unwrap() {
                        libsql::Value::Null => "NULL".to_owned(),
                        libsql::Value::Integer(value) => value.to_string(),
                        libsql::Value::Real(value) => value.to_string(),
                        libsql::Value::Text(value) => value,
                        libsql::Value::Blob(value) => String::from_utf8_lossy(&value).into(),
                    })
                    .collect();
                out.push(fields.join("|"));
            }
            out
        })
}

/// Run one statement batch on the SQLite file with libSQL, as a stock edit would.
/// # Arguments
/// * `repo` - The SQLite file.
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

/// The hash of the creation of the ticket, of the payload and of the carrier of the entry
/// `web`, in that order.
const ENTRY_HASHES: &str = "SELECT (SELECT b.uuid FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN blob b ON b.rid=x.rid WHERE t.tagname='tkt-'||c.registry_ticket),c.declaration_payload,(SELECT b.uuid FROM attachment a JOIN blob b ON b.rid=a.attachid WHERE a.target=c.registry_ticket) FROM g_compartment c WHERE c.name='web'";

/// The hash of each artifact that is not private, in hash order.
const PUBLIC_HASHES: &str =
    "SELECT uuid FROM blob WHERE rid NOT IN (SELECT rid FROM private) ORDER BY uuid";

/// Give the bytes of a file.
fn bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

/// SRC-08: a dry run lists what a publish makes public and writes nothing. The publish
/// makes the three artifacts of the entry public, writes its config row, and keeps every
/// other artifact private. `source list` and `compartment list` show the entry as shared,
/// `verify` passes, and a second publish writes nothing.
#[test]
fn publish_makes_the_three_artifacts_of_the_entry_public() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    let [hashes] = rows(&repo, ENTRY_HASHES).try_into().unwrap();
    let hashes: Vec<String> = hashes.split('|').map(str::to_owned).collect();
    let before_public = rows(&repo, PUBLIC_HASHES);
    assert_eq!(
        before_public.len(),
        1,
        "only the shared root: {before_public:?}"
    );
    let private_before = rows(&repo, "SELECT count(*) FROM private");
    assert!(
        fixture
            .gos(&["v", "source", "list"])
            .contains("\tweb\tgit\tsha1\tprivate\n")
    );
    let before = bytes(&repo);
    let dry = fixture.gos(&["v", "source", "publish", &fixture.id, "--dry-run"]);
    assert_eq!(bytes(&repo), before, "a dry run writes nothing");
    assert!(dry.starts_with(&format!(
        "source publish would make these public, for the registry entry {} (web):\n",
        fixture.id
    )));
    for hash in &hashes {
        assert!(dry.contains(&format!("the artifact {hash}:\n")), "{dry}");
    }
    assert!(dry.contains("    J title \"web\"\n"), "{dry}");
    assert!(dry.contains("\"record_kind\":\"compartment\""), "{dry}");
    assert!(dry.contains(&format!(
        "  the config row gossil-compartment:web, with the value {{\"id\":\"{}\",\"privacy\":\"shared\",\"role\":\"code\",\"store\":\"git\"}}\n",
        fixture.id
    )));
    assert!(dry.ends_with("Dry run: nothing was written.\n"), "{dry}");
    assert!(!dry.contains("Z "), "no Z card: {dry}");
    // `-n` is the same dry run.
    assert_eq!(
        fixture.gos(&["v", "source", "publish", "-n", &fixture.id]),
        dry
    );
    let done = fixture.gos(&["v", "source", "publish", &fixture.id]);
    assert_eq!(
        done,
        dry.replace(
            "source publish would make these public",
            "source publish made these public"
        )
        .replace(
            "Dry run: nothing was written.\n",
            "A stock clone, pull or push now gets these artifacts. No gos command makes them private again, and each clone that holds them keeps them.\n"
        )
    );
    let mut expected: Vec<String> = before_public.clone();
    expected.extend(hashes.iter().cloned());
    expected.sort();
    assert_eq!(rows(&repo, PUBLIC_HASHES), expected);
    let private_after: i64 = rows(&repo, "SELECT count(*) FROM private")[0]
        .parse()
        .unwrap();
    assert_eq!(private_after, private_before[0].parse::<i64>().unwrap() - 3);
    assert_eq!(
        rows(
            &repo,
            "SELECT count(*) FROM g_private_ledger WHERE rid NOT IN (SELECT rid FROM private)"
        ),
        ["0"]
    );
    // Each artifact is in `unclustered`, so a stock push offers it with an `igot` card and
    // sends it only when the remote asks. The publish adds no row of `unsent`, which would send
    // it unasked. Fossil 2.29 fails a whole push that sends an attachment to a clone that
    // already holds it.
    let unclustered = rows(
        &repo,
        "SELECT b.uuid FROM unclustered u JOIN blob b ON b.rid=u.rid",
    );
    for hash in &hashes {
        assert!(unclustered.contains(hash), "{hash} {unclustered:?}");
    }
    assert_eq!(rows(&repo, "SELECT count(*) FROM unsent"), ["0"]);
    assert!(
        fixture
            .gos(&["v", "source", "list"])
            .contains("\tweb\tgit\tsha1\tshared\n")
    );
    let listed = fixture.gos(&["v", "compartment", "list"]);
    let web = listed.lines().find(|line| line.contains("web")).unwrap();
    assert!(web.contains("shared"), "{listed}");
    let notes = listed.lines().find(|line| line.contains("notes")).unwrap();
    assert!(notes.contains("private"), "{listed}");
    assert_eq!(fixture.verify(), (Some(0), String::new()));
    let before = bytes(&repo);
    assert_eq!(
        fixture.gos(&["v", "source", "publish", &fixture.id]),
        format!(
            "the registry entry {} (web) is public already; nothing to write\n",
            fixture.id
        )
    );
    assert_eq!(bytes(&repo), before);
    // Each other command still runs, and a write keeps the entry public.
    fixture.gos(&["v", "status"]);
    fixture.gos(&["v", "change", "show", &fixture.change]);
    fixture.gos(&["i", "task", "show", &fixture.task]);
    fixture.gos(&["v", "change", "describe", &fixture.change, "-m", "zqdescxv"]);
    assert_eq!(fixture.verify(), (Some(0), String::new()));
    assert!(fixture.gos(&["v", "source", "list"]).contains("\tshared\n"));
}

/// CMP-T23 and the refusals before any write: `main`, `issues`, `agent`, a native
/// compartment, an unknown ID, the label of a Git entry, an argument that is no ID, a
/// missing ID and the restore guard. None changes a byte of the SQLite file.
#[test]
fn publish_refuses_before_any_write() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    let before = bytes(&repo);
    let notes = fixture
        .gos(&["v", "compartment", "list"])
        .lines()
        .find(|line| line.contains("notes"))
        .unwrap()
        .split_whitespace()
        .find(|field| field.len() == 32)
        .map(str::to_owned);
    let mut names = vec!["main", "issues", "agent", "notes", "MAIN", "Notes"];
    if let Some(id) = notes.as_deref() {
        names.push(id);
    }
    for name in names {
        let (code, stderr) = refused(&fixture.home, &["v", "source", "publish", name]);
        assert_eq!(code, Some(78), "{name}: {stderr}");
        assert!(stderr.contains("Nothing was written"), "{name}: {stderr}");
        assert_eq!(bytes(&repo), before, "{name}");
    }
    let (code, stderr) = refused(&fixture.home, &["v", "source", "publish", "notes"]);
    assert!(stderr.contains("CMP-T23"), "{code:?} {stderr}");
    let unknown = "k".repeat(32);
    let (code, stderr) = refused(&fixture.home, &["v", "source", "publish", &unknown]);
    assert_eq!(code, Some(78), "{stderr}");
    assert!(stderr.contains(&format!("no registry entry has the ID {unknown}")));
    for (args, words) in [
        (vec!["v", "source", "publish", "web"], "has the ID"),
        (vec!["v", "source", "publish", "zz"], "is not 32 letters"),
        (vec!["v", "source", "publish"], "needs REG_ID"),
        (
            vec!["v", "source", "publish", &fixture.id, "-n", "--dry-run"],
            "given twice",
        ),
        (
            vec!["v", "source", "publish", &fixture.id, "--path", "."],
            "",
        ),
    ] {
        let (code, stderr) = refused(&fixture.home, &args);
        assert_eq!(code, Some(64), "{args:?}: {stderr}");
        assert!(stderr.contains(words), "{args:?}: {stderr}");
    }
    assert_eq!(bytes(&repo), before);
    // A restore writes the restore guard, which refuses the publish and its dry run.
    let backup = fixture.home.join("b1");
    let repo_arg = repo.to_str().unwrap();
    fixture.gos(&[
        "v",
        "backup",
        "--repository",
        repo_arg,
        backup.to_str().unwrap(),
    ]);
    fixture.gos(&[
        "v",
        "backup",
        "--repository",
        repo_arg,
        "--restore",
        backup.to_str().unwrap(),
    ]);
    let guarded = bytes(&repo);
    for dry in [false, true] {
        let mut args = vec!["v", "source", "publish", fixture.id.as_str()];
        if dry {
            args.push("-n");
        }
        let (code, stderr) = refused(&fixture.home, &args);
        assert_eq!(code, Some(74), "{stderr}");
        assert!(stderr.contains("restore guard"), "{stderr}");
        assert_eq!(bytes(&repo), guarded);
    }
    assert!(
        fixture
            .gos(&["v", "source", "list"])
            .contains("\tprivate\n")
    );
}

/// The rule of a published entry: `verify` and a record write refuse a half-published
/// entry, a published artifact with a ledger row, a public ticket of a task or a native
/// compartment, and an entry whose config row is gone, each by name.
#[test]
fn the_rule_of_a_published_entry_refuses_each_other_state() {
    let ticket_of = |name: &str| {
        format!(
            "(SELECT x.rid FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN g_compartment c ON t.tagname='tkt-'||c.registry_ticket WHERE c.name='{name}')"
        )
    };
    let carrier = "(SELECT a.attachid FROM attachment a JOIN g_compartment c ON a.target=c.registry_ticket WHERE c.name='web')";
    let payload = "(SELECT b.rid FROM blob b JOIN g_compartment c ON b.uuid=c.declaration_payload WHERE c.name='web')";
    let web = ticket_of("web");
    let notes = ticket_of("notes");
    let task = "(SELECT x.rid FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN ticket k ON t.tagname='tkt-'||k.tkt_uuid WHERE k.gossil_kind='task')".to_owned();
    let project = "(SELECT x.rid FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN ticket k ON t.tagname='tkt-'||k.tkt_uuid WHERE k.gossil_kind='project')".to_owned();
    // The creation of the ticket of the change, which has neither a declaration nor paths.
    let change = "(SELECT min(x.rid) FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN ticket k ON t.tagname='tkt-'||k.tkt_uuid WHERE k.gossil_kind='artifact' AND k.gossil_declaration IS NULL AND k.gossil_paths IS NULL)".to_owned();
    // Each case: published first, the statements, and words of the refusal.
    let cases: Vec<(bool, String, &str)> = vec![
        (true, format!("INSERT INTO private VALUES({carrier})"), "half published"),
        (true, format!("INSERT INTO private VALUES({web})"), "half published"),
        (true, format!("INSERT INTO private VALUES({payload})"), "half published"),
        (false, format!("DELETE FROM private WHERE rid={carrier}"), "half published"),
        (false, format!("DELETE FROM private WHERE rid={payload}"), "half published"),
        (false, format!("DELETE FROM private WHERE rid={web}"), "is public"),
        (true, format!("INSERT INTO g_private_ledger VALUES({web})"), "private ledger"),
        // A stock `fossil publish` leaves the row of the ledger, which rule 5 refuses.
        (false, format!("DELETE FROM private WHERE rid={task}"), "private ledger"),
        // An edit by hand that also drops the row of the ledger meets the rule of a
        // published entry.
        (
            false,
            format!("DELETE FROM g_private_ledger WHERE rid={task};DELETE FROM private WHERE rid={task}"),
            "of a task is public",
        ),
        (
            false,
            format!("DELETE FROM g_private_ledger WHERE rid={notes};DELETE FROM private WHERE rid={notes}"),
            "of a native compartment is public",
        ),
        (
            false,
            format!("DELETE FROM g_private_ledger WHERE rid={project};DELETE FROM private WHERE rid={project}"),
            "of a project is public",
        ),
        (
            false,
            format!("DELETE FROM g_private_ledger WHERE rid={change};DELETE FROM private WHERE rid={change}"),
            "of a change is public",
        ),
        (
            true,
            "DELETE FROM config WHERE name='gossil-compartment:web'".to_owned(),
            "gossil-compartment:web",
        ),
        // A public attachment on the published entry that is not its carrier, as the web
        // pages of stock Fossil write.
        (
            true,
            "INSERT INTO attachment(attachid,isLatest,mtime,src,target,filename,comment,user) SELECT 1,1,0,NULL,registry_ticket,'note.txt','c','u' FROM g_compartment WHERE name='web'".to_owned(),
            "not the carrier of its declaration",
        ),
        // A second artifact on the ticket of the published entry, as a stock ticket change
        // gives.
        (
            true,
            format!("INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) SELECT tagid,1,1,1,NULL,mtime+1,1 FROM tagxref WHERE rid={web}"),
            "second artifact",
        ),
    ];
    for (published, sql, words) in cases {
        let fixture = Fixture::new();
        if published {
            fixture.gos(&["v", "source", "publish", &fixture.id]);
        }
        edit(&fixture.repo(), &sql);
        let (code, stderr) = fixture.verify();
        assert_ne!(code, Some(0), "{sql}");
        assert!(stderr.contains(words), "{sql}: {stderr}");
        let before = bytes(&fixture.repo());
        let output = gos_in(
            &fixture.home,
            &fixture.home.join("root"),
            &["v", "compartment", "new", "zz", "--path", "zz/*"],
        );
        assert_ne!(output.status.code(), Some(0), "{sql}");
        assert!(output.stdout.is_empty(), "{sql}");
        assert_eq!(bytes(&fixture.repo()), before, "{sql}");
    }
    // A row of `unsent` would make a stock push send the carrier unasked, and Fossil 2.29
    // fails the whole push to a clone that already holds it. No stock command adds one. Only
    // the full proof compares `unsent`, as for every other artifact.
    let fixture = Fixture::new();
    fixture.gos(&["v", "source", "publish", &fixture.id]);
    edit(
        &fixture.repo(),
        &format!("INSERT INTO unsent VALUES({carrier})"),
    );
    let (code, stderr) = fixture.verify();
    assert_ne!(code, Some(0));
    assert!(stderr.contains("projection differs"), "{stderr}");
    // The proof of one task refuses a public creation that is no Git entry.
    let fixture = Fixture::new();
    edit(
        &fixture.repo(),
        &format!(
            "DELETE FROM g_private_ledger WHERE rid={task};DELETE FROM private WHERE rid={task}"
        ),
    );
    let output = gos_in(
        &fixture.home,
        &fixture.home,
        &[
            "v",
            "verify",
            "--repository",
            fixture.repo().to_str().unwrap(),
            "--issue",
            &fixture.task,
        ],
    );
    assert_ne!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty());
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
        "fossil {args:?}: {}{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Say whether `haystack` holds `needle`.
fn holds(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Give the lowercase hex of the bytes of a text.
fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

/// Give the date one hour after the clock, for a stock commit.
fn later() -> String {
    let later = Command::new("date")
        .args(["-u", "-d", "+1 hour", "+%Y-%m-%dT%H:%M:%S"])
        .output()
        .unwrap();
    String::from_utf8(later.stdout).unwrap().trim().to_owned()
}

/// SRC-T05 with the pinned Fossil. Before the publish, no clone holds the entry. After it,
/// both clone forms hold exactly the shared root and the three artifacts of the entry, and
/// no byte of a location, a change, a point, a task, a C or a native compartment, as text
/// or as hex. A stock commit in a clone, pushed back, keeps `verify` passing. A stock
/// ticket change of the published entry, pushed back, is refused by name, and a rebuild is
/// refused as before. The stock command line cannot attach a file to a ticket, so the
/// rule test makes that attachment row by hand.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just record-oracle"]
fn stock_fossil_clones_a_published_entry_and_nothing_private() {
    let fixture = Fixture::new();
    let home = &fixture.home;
    let repo = fixture.repo();
    let repo_arg = repo.to_str().unwrap().to_owned();
    // A check-in of the compartment notes, so a C exists.
    std::fs::create_dir_all(home.join("root/notes")).unwrap();
    std::fs::write(home.join("root/notes/zqnotexv.md"), "zqnotebodyxv\n").unwrap();
    fixture.gos(&["v", "add", "--path", "notes/zqnotexv.md"]);
    fixture.gos(&["v", "commit", "-m", "zqcmsgxv"]);
    let [hashes] = rows(&repo, ENTRY_HASHES).try_into().unwrap();
    let hashes: Vec<String> = hashes.split('|').map(str::to_owned).collect();
    let root_dir = home.join("root");
    let root_text = root_dir.to_str().unwrap().to_owned();
    let private_facts = rows(
        &repo,
        "SELECT location_id FROM g_source_location UNION ALL SELECT change_key FROM g_change UNION ALL SELECT relation_id FROM g_change_point UNION ALL SELECT tkt_uuid FROM ticket WHERE gossil_kind<>'artifact' OR gossil_paths IS NOT NULL OR gossil_declaration IS NULL UNION ALL SELECT b.uuid FROM blob b JOIN private p ON p.rid=b.rid",
    );
    assert!(private_facts.len() > 8, "{private_facts:?}");
    let mut secrets: Vec<String> = private_facts;
    secrets.extend(
        [
            "zqtaskxv",
            "zqbodyxv",
            "zqnotexv",
            "zqnotebodyxv",
            "zqcmsgxv",
            "notes",
            fixture.change.as_str(),
            fixture.task.as_str(),
        ]
        .map(str::to_owned),
    );
    secrets.push(hex(&root_text));
    // The three artifacts of the entry are private before the publish, and public after it.
    secrets.retain(|secret| !hashes.contains(secret));
    let url = format!("file://{}", repo.display());
    let clone = |name: &str, source: &str| {
        let path = home.join(name);
        let _ = std::fs::remove_file(&path);
        fossil_ok(home, home, &["clone", source, path.to_str().unwrap()]);
        path
    };
    // Before the publish, neither clone form holds a byte of the entry.
    for (source, name) in [
        (repo_arg.as_str(), "before-file"),
        (url.as_str(), "before-url"),
    ] {
        let bytes = bytes(&clone(name, source));
        for hash in &hashes {
            assert!(!holds(&bytes, hash.as_bytes()), "{name} holds {hash}");
        }
        assert!(!holds(&bytes, fixture.id.as_bytes()), "{name}");
    }
    fixture.gos(&["v", "source", "publish", &fixture.id]);
    let integrity = home.join("integrity");
    std::fs::copy(&repo, &integrity).unwrap();
    let checked = fossil_ok(
        home,
        home,
        &["test-integrity", "-R", integrity.to_str().unwrap()],
    );
    assert!(checked.contains("0 errors"), "{checked}");
    let mut expected: Vec<String> = hashes.clone();
    expected.push(rows(&repo, "SELECT uuid FROM blob WHERE rid=1")[0].clone());
    expected.sort();
    for (source, name) in [
        (repo_arg.as_str(), "after-file"),
        (url.as_str(), "after-url"),
    ] {
        let path = clone(name, source);
        assert_eq!(
            rows(&path, "SELECT uuid FROM blob ORDER BY uuid"),
            expected,
            "{name}"
        );
        assert_eq!(
            rows(&path, "SELECT tkt_uuid FROM ticket"),
            rows(
                &repo,
                "SELECT registry_ticket FROM g_compartment WHERE name='web'"
            ),
            "{name}"
        );
        assert_eq!(
            rows(&path, "SELECT count(*) FROM attachment"),
            ["1"],
            "{name}"
        );
        let bytes = bytes(&path);
        for secret in &secrets {
            assert!(!holds(&bytes, secret.as_bytes()), "{name} holds {secret}");
        }
        // A clone names the SQLite file that it came from, so the folder of the fixture
        // is in it, and the root of the working copy is not.
        assert!(
            !holds(&bytes, root_text.as_bytes()),
            "{name} holds the root"
        );
    }
    // The first push to a clone made before the publish, or after it, succeeds, and the
    // second push sends nothing. Fossil 2.29 fails a whole push that sends an attachment to a
    // clone that already holds it, so the publish leaves no row of `unsent`.
    for name in ["after-file", "after-url", "before-file", "before-url"] {
        let target = format!("file://{}", home.join(name).display());
        for round in [1, 2] {
            let output = fossil(home, home, &["push", "-R", &repo_arg, &target]);
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(output.status.success(), "{name} push {round}: {text}");
            assert!(!text.contains("rror"), "{name} push {round}: {text}");
            let sent = if round == 2 || name.starts_with("after") {
                "Artifacts sent: 0 "
            } else {
                "Artifacts sent: 3 "
            };
            assert!(text.contains(sent), "{name} push {round}: {text}");
            assert_eq!(fixture.verify(), (Some(0), String::new()), "{name}");
        }
        let path = home.join(name);
        for hash in &hashes {
            assert_eq!(
                rows(
                    &path,
                    &format!("SELECT count(*) FROM blob WHERE uuid='{hash}' AND size>=0")
                ),
                ["1"],
                "{name} {hash}"
            );
        }
        assert_eq!(
            rows(&path, "SELECT count(*) FROM attachment"),
            ["1"],
            "{name}"
        );
        let output = fossil(home, home, &["pull", "-R", &repo_arg, &target]);
        assert!(output.status.success(), "{name} pull");
        assert_eq!(fixture.verify(), (Some(0), String::new()), "{name}");
    }
    // A stock commit in a checkout of the clone, pushed back, keeps verify passing.
    let team = home.join("team");
    std::fs::create_dir(&team).unwrap();
    let after_file = home.join("after-file");
    fossil_ok(home, &team, &["open", after_file.to_str().unwrap()]);
    std::fs::write(team.join("stock.txt"), "stock\n").unwrap();
    fossil_ok(home, &team, &["add", "stock.txt"]);
    let date = later();
    fossil_ok(
        home,
        &team,
        &[
            "commit",
            "-m",
            "stock",
            "--user",
            "tester",
            "--no-warnings",
            "--date-override",
            &date,
        ],
    );
    fossil_ok(home, &team, &["push", &repo_arg]);
    assert_eq!(fixture.verify(), (Some(0), String::new()));
    assert!(fixture.gos(&["v", "source", "list"]).contains("\tshared\n"));
    // A push from the published file sends nothing private to a third clone.
    let third = home.join("third");
    fossil_ok(home, home, &["clone", &url, third.to_str().unwrap()]);
    let bytes_third = bytes(&third);
    for secret in &secrets {
        assert!(
            !holds(&bytes_third, secret.as_bytes()),
            "third holds {secret}"
        );
    }
    // A rebuild drops every g_ table, and Gossil refuses the copy as before.
    let rebuilt = home.join("rebuilt");
    std::fs::copy(&repo, &rebuilt).unwrap();
    fossil_ok(home, home, &["rebuild", "-R", rebuilt.to_str().unwrap()]);
    let output = gos_in(
        home,
        home,
        &["v", "verify", "--repository", rebuilt.to_str().unwrap()],
    );
    assert_eq!(output.status.code(), Some(78));
    // A stock ticket change of the published entry, pushed back, is refused by its hash.
    let k = rows(
        &repo,
        "SELECT registry_ticket FROM g_compartment WHERE name='web'",
    )[0]
    .clone();
    // Fossil 2.29 often stops this command with a segmentation fault before it writes, as
    // `docs/fossil.md` says. Then it wrote nothing, and the push sends nothing new.
    let count = |path: &Path| rows(path, "SELECT count(*) FROM blob")[0].clone();
    let before = count(&after_file);
    let changed = fossil(home, &team, &["ticket", "change", &k, "title", "\"stock\""]);
    let wrote = count(&after_file) != before;
    fossil_ok(home, &team, &["push", &repo_arg]);
    let (code, stderr) = fixture.verify();
    if wrote {
        assert_ne!(code, Some(0));
        assert!(stderr.contains("second artifact"), "{stderr}");
    } else {
        eprintln!(
            "not-run: stock fossil ticket change wrote nothing ({:?})",
            changed.status
        );
        assert_eq!(code, Some(0), "{stderr}");
    }
}
