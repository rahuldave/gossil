//! Compare the capacity of `gos` with stock Fossil and Git on the same generated trees.
//!
//! Each case builds one tree or one set of tasks. It runs its steps in `gos`, then in the
//! pinned Fossil reference, then in `git`, and checks the pass conditions of package 9 of
//! the limits plan. Each case writes one JSON record: the commands, the wall time and the
//! peak resident memory of each step, the size of each repository on disk, the tool
//! versions, the machine and the Gossil commit. `docs/capacity.md` says how to run the
//! suite and how to read a record.
//!
//! The tests come in two tiers:
//!
//! - **The small tier** is the ordinary tests, so `just check` runs them. They check that
//!   every command succeeds, and only the conditions that a loaded machine cannot change,
//!   such as peak memory and the count of delta rows. They write their records under
//!   `target/capacity/small/`.
//! - **The full tier** is the ignored tests whose names start with `full_`. `just capacity`
//!   runs them one at a time in a release build, and writes their records in a new folder
//!   under `evidence/capacity/`. They also check the conditions of time against Fossil and
//!   against the first commits.
//!
//! A condition that today's Gossil cannot meet is a line of [`EXPECTED_FAILURES`], with the
//! name of the missing feature. The record gives it as `fail-expected`, and the test passes.
//! If the condition starts to hold, the record gives `unexpected-pass` and the test fails,
//! so that the line is removed.
//!
//! The peak memory comes from `wait4`, on Linux and on macOS. Fossil runs with `HOME` set to
//! a scratch folder, and Git with no global or system configuration. When the pinned Fossil
//! or `git` is absent, its part of each case and each condition that needs it is `not-run`.
//! The full tier refuses a scratch folder on a memory disk. Its scratch folder is
//! `GOSSIL_CAPACITY_SCRATCH`, by default `gossil-capacity` in the cache folder, as in `just capacity`.
#![cfg(any(target_os = "macos", target_os = "linux"))]

use gossil::storage::{
    AdmissionLimits, IssueLimits, Limits, LocalOwnerRepository, PathScope, PrivateIssueRequest,
    PrivateRecordingOutcome, PrivateRecordingRequest, TrackingLimits,
};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// The commit of Gossil whose `git archive` is the tree of the case `own-source`.
const SOURCE: &str = "0d6e897";
/// The largest file that `gos` stores, the largest file that stock Fossil reads.
const CEILING: u64 = 2_147_418_109;
/// The commits after one changed line of a tree case, whose median time it compares.
const EDITS: u32 = 5;
/// The most memory that the page of the shared root in long-history may take over the
/// first page. The content cache of the chain reader keeps each manifest that the page
/// reads, about 8 KB for each of 5,000 check-ins of 100 files, so about 40 MB.
const DEEP_PAGE_BYTES: u64 = 64_000_000;
/// The most memory that `gos v verify` in long-history may take over the first page of
/// the timeline, and over the larger peak of `fossil test-integrity` and `git fsck`.
/// The proof compares each check-in as it walks, so it holds the content cache, as
/// the page of the shared root does, and the rows of one check-in.
const VERIFY_BYTES: u64 = DEEP_PAGE_BYTES;
/// The reason that the small tier gives for a tool that it does not run.
const SMALL_TIER: &str = "the small tier runs gos only, to stay within its time";

/// The conditions that today's Gossil cannot meet, as `CASE/CONDITION` and the missing
/// feature. Remove a line when its feature lands; the case then fails until it does.
///
/// A commit with no change after a touch of 20,000 files took 3.9 times the Fossil one
/// on Linux on 2026-12-04, 1.40 s against 0.36 s. In version 0.32.0 the first pass walks
/// to each directory once, and the times go through one prepared statement. The final
/// recheck still walks from the root for each file, so that it finds a replaced
/// directory. On 2026-12-05 the commit took 1.04 s against 0.32 s to 0.36 s, 2.9 to 3.3
/// times. About a quarter of the time goes to the walk of the history, which parses the
/// parent manifest and its own parent. About an eighth goes to the check of the tracked
/// rows against the parent, and about 0.2 s to the walk of the final recheck. An update
/// across the same tree spends most of its time in the parse of the manifests.
///
/// A revert of 1,000 edited files syncs each file that it writes, and the directory of
/// each, so that a crash leaves either the old or the new bytes. Fossil syncs none.
/// The tree of own-source, 2,194 files, holds the limit of a commit with no change.
///
/// In long-history-shared, 1,999 shared commits beside a private line gave a repository
/// of 12.17 MB on 2026-12-05, and Fossil, with the same 2,000 edits, 2.83 MB: 4.3 times.
/// Each manifest was stored in full and then shrunk in place to a small delta, which left
/// its page mostly empty. Since 0.56.1 a delta replaces its row, and SQLite merges the page.
/// On 2026-12-08 the case gave 6.03 MB against 2.77 MB, 2.2 times. The rest is rows. Each
/// shared commit writes two check-ins, S and L, where Fossil writes one, and two rows of
/// `g_public_receipt`, which held 0.77 MB. A smaller receipt and no L for each shared
/// commit need a new catalog.
///
/// In many-branches on 2026-12-07, with 1,000 branches and 1,000 tags, `tag list` took
/// 0.042 s against 0.003 s, and an update to a branch by its name 0.57 s against
/// 0.048 s. Each write check parsed every control artifact, and an update ran it four
/// times. Since 0.56.1 a second check in one transaction runs only after a write, and
/// `tag list` reads no tip. On 2026-12-08, under a load of 18, `tag list` took 0.011 s,
/// most of it the open and the checks of a read. The update took 0.7 s to 2.4 s, of which
/// 0.4 s to 1.2 s was the sync of each written file. The first check of a write still
/// parses every control artifact. In branch-large-tree, the
/// update from the branch to `trunk` and back took 3.2 s against 0.70 s, as the update
/// of many-files does.
const EXPECTED_FAILURES: &[(&str, &str)] = &[
    (
        "branch-large-tree/updates-between-branches-within-2x-fossil",
        "an update that does not parse the manifests of the current and the target version in full",
    ),
    (
        "long-history-shared/repository-within-1.5x-fossil",
        "a shared commit that writes one check-in and a small receipt, as a new catalog would allow",
    ),
    (
        "many-branches/tag-list-within-2x-fossil",
        "an open and the checks of a read that cost as little as the open of Fossil",
    ),
    (
        "many-branches/update-to-a-branch-within-2x-fossil",
        "an update that syncs once for the command, and a write check that does not parse every control artifact",
    ),
    (
        "many-files/touched-no-change-commit-within-2x-fossil",
        "a commit with no change that does not parse the parent manifest",
    ),
    (
        "many-files/update-within-2x-fossil",
        "an update that does not parse the manifests of the current and the target version in full",
    ),
    (
        "many-files/revert-within-2x-fossil",
        "a revert that syncs the files that it writes once for the command, and not once for each file",
    ),
];

/// The two tiers of the suite.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tier {
    /// The ordinary tests that `just check` runs.
    Small,
    /// The ignored tests that `just capacity` runs.
    Full,
}

impl Tier {
    /// Name the tier in a record.
    /// # Returns
    /// `small` or `full`.
    fn name(self) -> &'static str {
        match self {
            Tier::Small => "small",
            Tier::Full => "full",
        }
    }
}

/// One measured command.
struct Run {
    /// The exit code, when the command exited.
    code: Option<i32>,
    /// The signal that ended the command, when one did.
    signal: Option<i32>,
    /// The error of a command that did not start, such as an argument list that is too long.
    spawn_error: Option<String>,
    /// Standard output.
    stdout: Vec<u8>,
    /// Standard error.
    stderr: Vec<u8>,
    /// The time just before the command started.
    start: Instant,
    /// The wall time.
    time: Duration,
    /// The peak resident memory of the process, in bytes.
    peak: u64,
    /// The resident memory of the test process when it started the command, in bytes. On
    /// Linux the peak of a command is never lower than this, as the next function says.
    spawner: u64,
}

impl Run {
    /// Say whether the command exited with status 0.
    /// # Returns
    /// True for status 0.
    fn ok(&self) -> bool {
        self.code == Some(0)
    }
    /// Give standard output as text.
    /// # Returns
    /// The output, with each invalid byte replaced.
    fn out(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    /// Give standard error as text.
    /// # Returns
    /// The error output, with each invalid byte replaced.
    fn err(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
    /// Say how a command that failed ended.
    /// # Returns
    /// The signal, the error of the start, or the exit code.
    fn how(&self) -> String {
        match (self.code, self.signal, &self.spawn_error) {
            (_, Some(signal), _) => format!("signal {signal}"),
            (_, _, Some(error)) => error.clone(),
            (code, ..) => format!("exit {code:?}"),
        }
    }
}

/// Run a command, and read its wall time and the peak of its resident memory from `wait4`.
/// # Arguments
/// * `command` - The command, with its environment and directory.
/// # Returns
/// The outcome. A command that cannot start gives its error and no exit code.
/// # Panics
/// Panics if `wait4` fails.
///
/// On Linux, a command starts in a copy of the test process, and the kernel keeps the peak
/// of that copy as the first peak of the command. So before each command this function sets
/// the peak of the test process back to its current resident memory, through
/// `/proc/self/clear_refs`, and records that memory. The peak of a command is then never
/// lower than that memory, a few megabytes, and a record gives both.
fn measure(command: &mut Command, input: Option<&Path>) -> Run {
    use std::io::Read;
    let stdin = match input {
        Some(path) => std::process::Stdio::from(std::fs::File::open(path).unwrap()),
        None => std::process::Stdio::null(),
    };
    let spawner = reset_peak();
    let start = Instant::now();
    let spawned = command
        .stdin(stdin)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            return Run {
                code: None,
                signal: None,
                spawn_error: Some(error.to_string()),
                stdout: Vec::new(),
                stderr: Vec::new(),
                start,
                time: start.elapsed(),
                peak: 0,
                spawner,
            };
        }
    };
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let out = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        out.read_to_end(&mut bytes).unwrap();
        bytes
    });
    let err = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        err.read_to_end(&mut bytes).unwrap();
        bytes
    });
    let pid = i32::try_from(child.id()).unwrap();
    let mut status = 0;
    // SAFETY: an all-zero rusage is a valid value, and wait4 writes the whole record.
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: pid names this unreaped child, and both pointers are live and writable.
    assert_eq!(unsafe { libc::wait4(pid, &mut status, 0, &mut usage) }, pid);
    let time = start.elapsed();
    // Linux gives ru_maxrss in kilobytes, macOS in bytes.
    let unit = if cfg!(target_os = "macos") { 1 } else { 1024 };
    Run {
        code: libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status)),
        signal: libc::WIFSIGNALED(status).then(|| libc::WTERMSIG(status)),
        spawn_error: None,
        stdout: out.join().unwrap(),
        stderr: err.join().unwrap(),
        start,
        time,
        peak: u64::try_from(usage.ru_maxrss).unwrap_or(0) * unit,
        spawner,
    }
}

/// Set the peak resident memory of the test process back to its current value, on Linux.
/// # Returns
/// The current resident memory of the test process in bytes, or 0 where the system gives
/// none, such as on macOS, which starts a command in a new address space.
fn reset_peak() -> u64 {
    if !cfg!(target_os = "linux") {
        return 0;
    }
    // Writing 5 resets the peak of the process to its current resident memory.
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| {
            let line = text.lines().find(|line| line.starts_with("VmRSS:"))?;
            let kb = line.split_whitespace().nth(1)?.parse::<u64>().ok()?;
            Some(kb * 1024)
        })
        .unwrap_or(0)
}

/// What a step must give to count as met.
#[derive(Clone, Copy)]
enum Expect {
    /// Exit status 0.
    Success,
    /// One other exit status, such as a refusal.
    Exit(i32),
}

impl Expect {
    /// Say whether a run gives what is expected.
    /// # Arguments
    /// * `run` - The measured command.
    /// # Returns
    /// True when the exit status is the expected one.
    fn met(self, run: &Run) -> bool {
        run.code == Some(self.code())
    }
    /// Give the expected status for a record.
    /// # Returns
    /// The exit status.
    fn code(self) -> i32 {
        match self {
            Expect::Success => 0,
            Expect::Exit(code) => code,
        }
    }
}

/// Round seconds to the millisecond, for a record.
/// # Arguments
/// * `seconds` - Seconds.
/// # Returns
/// The seconds, rounded.
fn round(seconds: f64) -> f64 {
    (seconds * 1000.0).round() / 1000.0
}

/// Round a duration to the millisecond, for a record.
/// # Arguments
/// * `time` - A duration.
/// # Returns
/// The seconds, rounded.
fn secs(time: Duration) -> f64 {
    round(time.as_secs_f64())
}

/// Give the median of some times, or `None` for no time.
/// # Arguments
/// * `times` - Seconds.
/// # Returns
/// The median.
fn median(times: &[f64]) -> Option<f64> {
    if times.is_empty() {
        return None;
    }
    let mut sorted = times.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    Some(if sorted.len() % 2 == 1 {
        sorted[mid]
    } else {
        f64::midpoint(sorted[mid - 1], sorted[mid])
    })
}

/// Give the medians of the first 10 and the last 10 of some times.
/// # Arguments
/// * `times` - Seconds, in the order of the runs.
/// # Returns
/// The two medians, or `None` for no time.
fn ends(times: &[f64]) -> (Option<f64>, Option<f64>) {
    let first = &times[..times.len().min(10)];
    let last = &times[times.len().saturating_sub(10)..];
    (median(first), median(last))
}

/// Many runs of one step, kept as a summary rather than a record each.
struct Series {
    /// The name of the step.
    name: String,
    /// The command of the first run.
    command: Option<Json>,
    /// The wall time of each run, in seconds.
    times: Vec<f64>,
    /// The highest peak memory of a run.
    peak: u64,
    /// The highest resident memory of the test process when it started a run.
    spawner: u64,
    /// The runs that did not give the expected status.
    failures: usize,
    /// The record of the first such run.
    first_failure: Option<Json>,
}

impl Series {
    /// Start a series.
    /// # Arguments
    /// * `name` - The name of the step.
    /// # Returns
    /// An empty series.
    fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            command: None,
            times: Vec::new(),
            peak: 0,
            spawner: 0,
            failures: 0,
            first_failure: None,
        }
    }
}

/// The part of a case for one tool.
#[derive(Default)]
struct Tool {
    /// A status set by the case, such as `not-run`, and its reason.
    status: Option<(&'static str, String)>,
    /// The version that the tool prints.
    version: Option<String>,
    /// The record of each step.
    steps: Vec<Json>,
    /// The summary of each series.
    series: Vec<Json>,
    /// The steps and series runs that did not give the expected status.
    failed: Vec<String>,
    /// The size of each repository, by name.
    sizes: serde_json::Map<String, Json>,
}

impl Tool {
    /// Give the status of the tool in the record.
    /// # Returns
    /// The status that the case set, else `not-run` when no step ran, `fail` when a step
    /// did not give its expected status, and `pass` otherwise.
    fn status(&self) -> (&'static str, Option<String>) {
        if let Some((status, reason)) = &self.status {
            return (status, Some(reason.clone()));
        }
        if self.steps.is_empty() && self.series.is_empty() {
            ("not-run", Some("no step ran".to_owned()))
        } else if self.failed.is_empty() {
            ("pass", None)
        } else {
            ("fail", Some(format!("failed: {}", self.failed.join(", "))))
        }
    }
}

/// The paths to replace in the commands of a record, so that it holds no home folder.
struct Names {
    /// The scratch folder of the case.
    scratch: String,
    /// The source folder of Gossil.
    manifest: String,
    /// The executable of `gos`.
    gos: String,
    /// The executable of Fossil, when there is one.
    fossil: Option<String>,
}

/// One case of the suite: its tools, conditions and record.
struct Case {
    /// The name of the case, such as `many-files`.
    id: &'static str,
    /// The tier of the run.
    tier: Tier,
    /// What the case builds and runs.
    title: String,
    /// The sizes of the generated input.
    size: Json,
    /// The time of the start, for the total.
    started: Instant,
    /// The start, as an ISO 8601 time in UTC.
    started_at: String,
    /// The machine load before the case.
    load_before: [f64; 3],
    /// The parts of `gos`, `fossil` and `git`.
    tools: BTreeMap<&'static str, Tool>,
    /// The record of each condition.
    conditions: Vec<Json>,
    /// Free notes.
    notes: Vec<String>,
    /// The file that the next step reads as its standard input, once.
    input: Option<PathBuf>,
    /// The expected failures that [`Case::check`] uses, which are
    /// [`EXPECTED_FAILURES`] or the list of a unit test.
    expected: &'static [(&'static str, &'static str)],
    /// Whether [`Case::finish`] has written the record.
    finished: bool,
    /// The folder of the record, and whether an existing record there must be kept, as
    /// [`records`] gives them.
    records: (PathBuf, bool),
    /// The paths to replace in commands.
    names: Names,
    /// The scratch folder, removed when the case ends.
    scratch: tempfile::TempDir,
}

/// Choose the folder in which a case makes its scratch folder.
/// # Arguments
/// * `tier` - The tier.
/// * `scratch` - `GOSSIL_CAPACITY_SCRATCH`.
/// * `cache` - `XDG_CACHE_HOME`.
/// * `home` - `HOME`.
/// # Returns
/// `GOSSIL_CAPACITY_SCRATCH` when it is set. Otherwise the small tier uses the temporary
/// folder, and the full tier uses `gossil-capacity` in the cache folder, as `just capacity`
/// does, because the temporary folder is often a memory disk, which the full tier refuses.
fn scratch_base(
    tier: Tier,
    scratch: Option<std::ffi::OsString>,
    cache: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
) -> PathBuf {
    let empty = |value: &std::ffi::OsString| value.is_empty();
    if let Some(scratch) = scratch.filter(|v| !empty(v)) {
        return PathBuf::from(scratch);
    }
    if tier == Tier::Small {
        return std::env::temp_dir();
    }
    let cache = cache
        .filter(|v| !empty(v))
        .map(PathBuf::from)
        .or_else(|| {
            home.filter(|v| !empty(v))
                .map(|h| PathBuf::from(h).join(".cache"))
        })
        .unwrap_or_else(std::env::temp_dir);
    cache.join("gossil-capacity")
}

impl Case {
    /// Start a case in a new scratch folder.
    /// # Arguments
    /// * `id` - The name of the case.
    /// * `tier` - The tier of the run.
    /// * `title` - What the case builds and runs.
    /// * `size` - The sizes of the generated input.
    /// # Returns
    /// The case, with the versions of the tools that it found.
    /// # Panics
    /// Panics if the full tier would run on a memory disk.
    fn new(id: &'static str, tier: Tier, title: &str, size: Json) -> Self {
        let var = |name: &str| std::env::var_os(name);
        let base = scratch_base(
            tier,
            var("GOSSIL_CAPACITY_SCRATCH"),
            var("XDG_CACHE_HOME"),
            var("HOME"),
        );
        std::fs::create_dir_all(&base).unwrap();
        let fs = filesystem(&base);
        assert!(
            tier == Tier::Small || !["tmpfs", "ramfs"].contains(&fs.as_str()),
            "the scratch folder {} is on {fs}, a memory disk; set GOSSIL_CAPACITY_SCRATCH to a folder on a disk",
            base.display()
        );
        let scratch = tempfile::Builder::new()
            .prefix(&format!("capacity-{id}-"))
            .tempdir_in(&base)
            .unwrap();
        let mut tools = BTreeMap::new();
        let mut gos = Tool {
            version: help_version(),
            ..Tool::default()
        };
        if gos.version.is_none() {
            gos.status = Some(("blocked", "gos --help printed no version".to_owned()));
        }
        tools.insert("gos", gos);
        let mut fossil = Tool::default();
        match fossil_binary() {
            Some(path) => fossil.version = first_line(Command::new(path).arg("version")),
            None => {
                fossil.status = Some((
                    "not-run",
                    "no Fossil reference: set GOSSIL_FOSSIL_REFERENCE or run just setup".to_owned(),
                ));
            }
        }
        tools.insert("fossil", fossil);
        let mut git = Tool {
            version: first_line(Command::new("git").arg("--version")),
            ..Tool::default()
        };
        if git.version.is_none() {
            git.status = Some(("not-run", "no git on PATH".to_owned()));
        }
        tools.insert("git", git);
        let names = Names {
            scratch: scratch.path().to_string_lossy().into_owned(),
            manifest: env!("CARGO_MANIFEST_DIR").to_owned(),
            gos: env!("CARGO_BIN_EXE_gos").to_owned(),
            fossil: fossil_binary().map(|path| path.to_string_lossy().into_owned()),
        };
        Self {
            id,
            tier,
            title: title.to_owned(),
            size,
            started: Instant::now(),
            started_at: first_line(Command::new("date").args(["-u", "+%Y-%m-%dT%H:%M:%SZ"]))
                .unwrap_or_default(),
            load_before: load(),
            tools,
            conditions: Vec::new(),
            notes: Vec::new(),
            finished: false,
            records: records(tier),
            input: None,
            expected: EXPECTED_FAILURES,
            names,
            scratch,
        }
    }

    /// Give the scratch folder of the case.
    /// # Returns
    /// The folder.
    fn dir(&self) -> PathBuf {
        self.scratch.path().to_path_buf()
    }

    /// Say whether a tool can run in this case.
    /// # Arguments
    /// * `tool` - `fossil` or `git`.
    /// # Returns
    /// True when the case set no status for it.
    fn runs(&self, tool: &str) -> bool {
        self.tools[tool].status.is_none()
    }

    /// Set the status of a tool that does not run, or stops, in this case.
    /// # Arguments
    /// * `tool` - The tool.
    /// * `status` - `not-run`, `blocked` or `not-applicable`.
    /// * `reason` - Why.
    fn set(&mut self, tool: &str, status: &'static str, reason: &str) {
        self.tools.get_mut(tool).unwrap().status = Some((status, reason.to_owned()));
    }

    /// Write a command as a list of words, with the scratch folder, the source folder and
    /// the executables named, each long word cut, and only the first 30 words of a long command.
    /// # Arguments
    /// * `command` - The command.
    /// # Returns
    /// The words.
    fn words(&self, command: &Command) -> Json {
        let mut words = vec![command.get_program().to_string_lossy().into_owned()];
        words.extend(command.get_args().map(|a| a.to_string_lossy().into_owned()));
        let words: Vec<String> = words
            .into_iter()
            .map(|word| {
                let mut word = word
                    .replace(&self.names.gos, "gos")
                    .replace(&self.names.scratch, "$SCRATCH")
                    .replace(&self.names.manifest, "$GOSSIL");
                if let Some(fossil) = &self.names.fossil {
                    word = word.replace(fossil.as_str(), "fossil");
                }
                if word.len() > 200 {
                    let head: String = word.chars().take(60).collect();
                    format!("{head}... ({} bytes)", word.len())
                } else {
                    word
                }
            })
            .collect();
        // A step that names thousands of paths keeps the first ones and their count, so that
        // a record stays small.
        if words.len() > 40 {
            let more = words.len() - 30;
            let mut kept = words[..30].to_vec();
            kept.push(format!("... ({more} more arguments)"));
            return json!(kept);
        }
        json!(words)
    }

    /// Run and record one step.
    /// # Arguments
    /// * `tool` - The tool.
    /// * `name` - The name of the step.
    /// * `command` - The command.
    /// * `expect` - The status that the step must give.
    /// # Returns
    /// The measured command.
    fn step(&mut self, tool: &str, name: &str, command: &mut Command, expect: Expect) -> Run {
        let words = self.words(command);
        let input = self.input.take();
        let run = measure(command, input.as_deref());
        let met = expect.met(&run);
        let mut record = json!({
            "name": name,
            "command": words,
            "expected_exit": expect.code(),
            "exit": run.code,
            "signal": run.signal,
            "spawn_error": run.spawn_error,
            "met": met,
            "wall_s": secs(run.time),
            "peak_rss_bytes": run.peak,
            "spawner_rss_bytes": run.spawner,
        });
        if !met {
            let text = String::from_utf8_lossy(&run.stderr);
            let head: String = text.chars().take(300).collect();
            record["stderr_head"] = json!(head);
        }
        let part = self.tools.get_mut(tool).unwrap();
        if !met {
            part.failed.push(name.to_owned());
        }
        part.steps.push(record);
        run
    }

    /// Run one more step of a series, and record it in the series.
    /// # Arguments
    /// * `series` - The series.
    /// * `command` - The command.
    /// * `expect` - The status that the step must give.
    /// # Returns
    /// The measured command.
    fn series_step(&self, series: &mut Series, command: &mut Command, expect: Expect) -> Run {
        let words = self.words(command);
        let run = measure(command, None);
        if series.command.is_none() {
            series.command = Some(words.clone());
        }
        series.times.push(run.time.as_secs_f64());
        series.peak = series.peak.max(run.peak);
        series.spawner = series.spawner.max(run.spawner);
        if !expect.met(&run) {
            series.failures += 1;
            if series.first_failure.is_none() {
                let text = String::from_utf8_lossy(&run.stderr);
                series.first_failure = Some(json!({
                    "run": series.times.len(),
                    "command": words,
                    "exit": run.code,
                    "signal": run.signal,
                    "spawn_error": run.spawn_error,
                    "stderr_head": text.chars().take(300).collect::<String>(),
                }));
            }
        }
        run
    }

    /// Record a finished series.
    /// # Arguments
    /// * `tool` - The tool.
    /// * `series` - The series.
    fn series(&mut self, tool: &str, series: Series) {
        let (first, last) = ends(&series.times);
        let record = json!({
            "name": series.name,
            "command_of_first_run": series.command,
            "runs": series.times.len(),
            "failures": series.failures,
            "first_failure": series.first_failure,
            "total_s": round(series.times.iter().sum()),
            "first_10_median_s": first.map(round),
            "last_10_median_s": last.map(round),
            "max_s": series.times.iter().copied().reduce(f64::max).map(round),
            "peak_rss_bytes": series.peak,
            "spawner_rss_bytes": series.spawner,
        });
        let part = self.tools.get_mut(tool).unwrap();
        if series.failures > 0 {
            part.failed
                .push(format!("{} ({} runs)", series.name, series.failures));
        }
        part.series.push(record);
    }

    /// Record the size of a repository.
    /// # Arguments
    /// * `tool` - The tool.
    /// * `name` - The name of the size, such as `repository`.
    /// * `path` - The repository file, or the `.git` folder.
    fn size(&mut self, tool: &str, name: &str, path: &Path) {
        let (apparent, allocated) = repository_bytes(path);
        self.tools.get_mut(tool).unwrap().sizes.insert(
            name.to_owned(),
            json!({"bytes": apparent, "allocated_bytes": allocated}),
        );
    }

    /// Give a size that [`Case::size`] recorded.
    /// # Arguments
    /// * `tool` - The tool.
    /// * `name` - The name of the size.
    /// # Returns
    /// The apparent bytes.
    fn size_of(&self, tool: &str, name: &str) -> Option<u64> {
        self.tools[tool].sizes.get(name)?["bytes"].as_u64()
    }

    /// Record a condition that was checked.
    /// # Arguments
    /// * `id` - The name of the condition within the case.
    /// * `text` - What the condition requires.
    /// * `holds` - Whether it holds.
    /// * `values` - The values that it compared.
    fn check(&mut self, id: &str, text: &str, holds: bool, values: Json) {
        let key = format!("{}/{id}", self.id);
        let expected = self
            .expected
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, feature)| *feature);
        let status = match (holds, expected) {
            (true, None) => "pass",
            (false, None) => "fail",
            (false, Some(_)) => "fail-expected",
            (true, Some(_)) => "unexpected-pass",
        };
        self.conditions.push(json!({
            "id": id,
            "text": text,
            "status": status,
            "missing_feature": expected,
            "values": values,
        }));
    }

    /// Record a condition that was not checked.
    /// # Arguments
    /// * `id` - The name of the condition within the case.
    /// * `text` - What the condition requires.
    /// * `status` - `not-run`, or `not-in-tier` for a condition of the full tier only.
    /// * `reason` - Why it was not checked.
    fn unchecked(&mut self, id: &str, text: &str, status: &str, reason: &str) {
        self.conditions.push(json!({
            "id": id,
            "text": text,
            "status": status,
            "reason": reason,
        }));
    }

    /// Check a condition of time, which only the full tier checks.
    /// # Arguments
    /// * `id` - The name of the condition.
    /// * `text` - What it requires.
    /// * `measured` - The measured value and its limit, or `None` when one is missing.
    /// * `missing` - Why a value is missing.
    /// * `values` - The values that it compared.
    fn check_time(
        &mut self,
        id: &str,
        text: &str,
        measured: Option<(f64, f64)>,
        missing: &str,
        values: Json,
    ) {
        if self.tier == Tier::Small {
            self.unchecked(
                id,
                text,
                "not-in-tier",
                "the small tier checks no time, so that a loaded machine cannot fail it",
            );
        } else if let Some((value, limit)) = measured {
            self.check(id, text, value <= limit, values);
        } else {
            self.unchecked(id, text, "not-run", missing);
        }
    }

    /// Give the result of the case from its conditions.
    /// # Returns
    /// `fail` for a case that stopped early or a failed or unexpectedly passed condition,
    /// else `incomplete` for a condition that did not run, else `fail-expected` for an
    /// expected failure, else `pass`. A condition that did not run ranks above an expected
    /// failure, because it may hide a failure that nobody expects.
    fn result(&self) -> &'static str {
        let statuses: Vec<&str> = self
            .conditions
            .iter()
            .map(|c| c["status"].as_str().unwrap_or("fail"))
            .collect();
        if !self.finished
            || statuses
                .iter()
                .any(|s| ["fail", "unexpected-pass"].contains(s))
        {
            "fail"
        } else if statuses.contains(&"not-run") {
            "incomplete"
        } else if statuses.contains(&"fail-expected") {
            "fail-expected"
        } else {
            "pass"
        }
    }

    /// Build the record of the case.
    /// # Returns
    /// The JSON record.
    fn record(&self) -> Json {
        let tools: serde_json::Map<String, Json> = self
            .tools
            .iter()
            .map(|(name, tool)| {
                let (status, reason) = tool.status();
                (
                    (*name).to_owned(),
                    json!({
                        "status": status,
                        "reason": reason,
                        "version": tool.version,
                        "steps": tool.steps,
                        "series": tool.series,
                        "sizes": tool.sizes,
                    }),
                )
            })
            .collect();
        json!({
            "schema": "gossil.capacity.v1",
            "case": self.id,
            "tier": self.tier.name(),
            "title": self.title,
            "size": self.size,
            "result": self.result(),
            "finished": self.finished,
            "started_at": self.started_at,
            "wall_s": secs(self.started.elapsed()),
            "machine": machine(&self.dir(), self.load_before),
            "gossil": gossil_commit(),
            "tools": tools,
            "conditions": self.conditions,
            "notes": self.notes,
        })
    }

    /// Add a condition for Fossil and for Git: it holds when each of its commands gave its
    /// expected status, fails when one did not, and is `not-run` when the tool is absent,
    /// blocked or ran no step, so that the case is at least `incomplete`. A tool that the case
    /// does not apply to, or that the small tier leaves out, has no condition.
    fn reference_conditions(&mut self) {
        for tool in ["fossil", "git"] {
            let id = format!("{tool}-steps-succeed");
            let text = format!("every {tool} command gives its expected status");
            match self.tools[tool].status() {
                ("pass", _) => self.check(&id, &text, true, json!({"failed": []})),
                ("fail", reason) => self.check(&id, &text, false, json!({"failed": reason})),
                ("not-applicable", _) => {}
                ("not-run", Some(reason)) if reason == SMALL_TIER => {}
                (status, reason) => {
                    let reason = reason.unwrap_or_default();
                    self.unchecked(&id, &text, "not-run", &format!("{status}: {reason}"));
                }
            }
        }
    }

    /// Check that every `gos` step gave its expected status, write the record, print a
    /// table, and fail the test on a failed condition.
    /// # Panics
    /// Panics if the case failed.
    fn finish(mut self) {
        let failed = self.tools["gos"].failed.clone();
        let ran = !self.tools["gos"].steps.is_empty();
        self.check(
            "gos-commands-succeed",
            "every gos command gives its expected status",
            ran && failed.is_empty(),
            json!({"failed": failed}),
        );
        self.reference_conditions();
        self.finished = true;
        let record = self.record();
        write_record(&self.records, self.id, &record);
        print_table(&record);
        assert_ne!(
            self.result(),
            "fail",
            "{}: {}",
            self.id,
            serde_json::to_string_pretty(&record["conditions"]).unwrap()
        );
    }
}

impl Drop for Case {
    /// Write the record of a case that stopped before its end, so that no failure is lost.
    fn drop(&mut self) {
        if !self.finished {
            self.notes
                .push("the case stopped before its end, so its record is a failure".to_owned());
            let record = self.record();
            write_record(&self.records, self.id, &record);
        }
    }
}

/// Give the folder of the records: the evidence folder of the run, or `target/capacity/TIER/`.
/// # Arguments
/// * `tier` - The tier.
/// # Returns
/// The folder, and true for an evidence folder, whose records are never replaced.
fn records(tier: Tier) -> (PathBuf, bool) {
    match std::env::var_os("GOSSIL_CAPACITY_EVIDENCE") {
        Some(dir) => (PathBuf::from(dir), true),
        None => (
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("target/capacity")
                .join(tier.name()),
            false,
        ),
    }
}

/// Write a record as `ID.json` in its folder.
///
/// In an evidence folder, an existing record is never replaced; the new one is printed instead.
/// # Arguments
/// * `place` - The folder, and whether an existing record there must be kept.
/// * `id` - The name of the case.
/// * `record` - The record.
fn write_record(place: &(PathBuf, bool), id: &str, record: &Json) {
    use std::io::Write;
    let text = format!("{}\n", serde_json::to_string_pretty(record).unwrap());
    let (dir, keep) = place;
    let path = dir.join(format!("{id}.json"));
    let written = std::fs::create_dir_all(dir).and_then(|()| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true);
        if *keep {
            options.create_new(true);
        } else {
            options.create(true).truncate(true);
        }
        options.open(&path)?.write_all(text.as_bytes())
    });
    match written {
        Ok(()) => println!("record: {}", path.display()),
        Err(error) => eprintln!("cannot write {}: {error}\n{text}", path.display()),
    }
}

/// Print the steps and conditions of a record as Markdown tables.
/// # Arguments
/// * `record` - The record.
fn print_table(record: &Json) {
    println!(
        "\n## {} ({} tier): {}\n",
        record["case"].as_str().unwrap_or(""),
        record["tier"].as_str().unwrap_or(""),
        record["result"].as_str().unwrap_or("")
    );
    println!("| Tool | Step | Runs | Exit | Met | Time (s) | Peak memory (MB) |");
    println!("|---|---|---|---|---|---|---|");
    for (tool, part) in record["tools"].as_object().unwrap() {
        if part["status"] != "pass" && part["status"] != "fail" {
            let text = format!("{}: {}", part["status"], part["reason"]).replace('|', "/");
            println!("| {tool} | {text} | | | | | |");
        }
        for step in part["steps"].as_array().unwrap() {
            println!(
                "| {tool} | {} | 1 | {} | {} | {} | {} |",
                step["name"].as_str().unwrap_or(""),
                step["exit"],
                step["met"],
                step["wall_s"],
                step["peak_rss_bytes"].as_u64().unwrap_or(0) / 1_000_000
            );
        }
        for series in part["series"].as_array().unwrap() {
            println!(
                "| {tool} | {} | {} | {} failed | | total {}, first 10 median {}, last 10 median {} | {} |",
                series["name"].as_str().unwrap_or(""),
                series["runs"],
                series["failures"],
                series["total_s"],
                series["first_10_median_s"],
                series["last_10_median_s"],
                series["peak_rss_bytes"].as_u64().unwrap_or(0) / 1_000_000
            );
        }
        for (name, size) in part["sizes"].as_object().unwrap() {
            println!(
                "| {tool} | {name} on disk | | | | {} bytes | |",
                size["bytes"]
            );
        }
    }
    println!("\n| Condition | Status | Values |\n|---|---|---|");
    for condition in record["conditions"].as_array().unwrap() {
        let values = if condition["values"].is_null() {
            condition["reason"].to_string()
        } else {
            condition["values"].to_string()
        };
        println!(
            "| {} | {} | {} |",
            condition["id"].as_str().unwrap_or(""),
            condition["status"].as_str().unwrap_or(""),
            values.replace('|', "/")
        );
    }
}

/// Read the result of `fossil test-integrity --parse`.
/// # Arguments
/// * `run` - The command.
/// # Returns
/// True when it exited with 0 and reported no blob error and an integrity check of `ok`,
/// and its output without the progress lines, for the record. The count of control
/// artifacts that failed to parse is not checked: Fossil counts there each ordinary file
/// that only looks like an artifact, such as the malformed fixtures of the Gossil tree, and
/// it counts a real artifact that fails to parse among the blob errors.
fn integrity(run: &Run) -> (bool, String) {
    let text = format!("{}{}", run.out(), String::from_utf8_lossy(&run.stderr));
    let lines: Vec<&str> = text
        .split(['\r', '\n'])
        .filter(|line| {
            !line.trim().is_empty() && !line.trim().split('/').all(|n| n.parse::<u64>().is_ok())
        })
        .collect();
    let clean = run.ok()
        && lines
            .iter()
            .any(|line| line.ends_with("blobs checked: 0 errors"))
        && lines.contains(&"low-level database integrity-check: ok");
    // The record keeps the last lines, which hold the counts; --parse names each blob that is
    // not an artifact before them.
    let tail = lines[lines.len().saturating_sub(12)..].join("\n");
    (clean, tail)
}

/// Run `fossil test-integrity --parse` on the `gos` repository of a place, as one Fossil step.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of `gos`.
/// # Returns
/// What [`integrity`] gives.
fn fossil_checks_gos(case: &mut Case, place: &Place) -> (bool, String) {
    let repo = place.repo.to_str().unwrap().to_owned();
    let mut command = fossil(place, &["test-integrity", "--parse", "-R", &repo]);
    let name = "test-integrity of the gos repository";
    let run = case.step("fossil", name, &mut command, Expect::Success);
    integrity(&run)
}

/// Give the first line of the standard output of a command that succeeds.
/// # Arguments
/// * `command` - The command.
/// # Returns
/// The line, or `None` when the command fails.
fn first_line(command: &mut Command) -> Option<String> {
    let output = command.output().ok()?;
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .to_owned()
    })
}

/// Give the version line of `gos --help`, such as `gossil 0.21.0`.
/// # Returns
/// The line before its first colon, or `None`.
fn help_version() -> Option<String> {
    let line = first_line(Command::new(env!("CARGO_BIN_EXE_gos")).arg("--help"))?;
    line.split(':').next().map(str::to_owned)
}

/// Give the three load averages of the machine.
/// # Returns
/// The averages over 1, 5 and 15 minutes, or zeros when the system gives none.
fn load() -> [f64; 3] {
    let mut loads = [0.0; 3];
    // SAFETY: the pointer names a live array of three doubles.
    let got = unsafe { libc::getloadavg(loads.as_mut_ptr(), 3) };
    if got == 3 { loads } else { [0.0; 3] }
}

/// Name the filesystem of a folder.
/// # Arguments
/// * `path` - The folder.
/// # Returns
/// A name such as `btrfs`, `ext4`, `apfs` or `tmpfs`, or the magic number in hex.
fn filesystem(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return "unknown".to_owned();
    };
    // SAFETY: an all-zero statfs is a valid value, and statfs writes the whole record.
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: the name is a live C string and the record is writable.
    if unsafe { libc::statfs(name.as_ptr(), &mut stat) } != 0 {
        return "unknown".to_owned();
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: statfs writes a NUL-terminated name into f_fstypename.
        unsafe { std::ffi::CStr::from_ptr(stat.f_fstypename.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    }
    #[cfg(target_os = "linux")]
    {
        match u64::try_from(stat.f_type).unwrap_or(0) {
            0x0102_1994 => "tmpfs".to_owned(),
            0x8584_58f6 => "ramfs".to_owned(),
            0x9123_683e => "btrfs".to_owned(),
            0xef53 => "ext4".to_owned(),
            0x5846_5342 => "xfs".to_owned(),
            0x2fc1_2fc1 => "zfs".to_owned(),
            0x794c_7630 => "overlayfs".to_owned(),
            0xf2f5_2010 => "f2fs".to_owned(),
            0x6969 => "nfs".to_owned(),
            other => format!("{other:#x}"),
        }
    }
}

/// Describe the machine.
/// # Arguments
/// * `scratch` - The scratch folder of the case.
/// * `load_before` - The load averages before the case.
/// # Returns
/// The system, CPU count and model, memory, filesystem of the scratch folder and loads.
fn machine(scratch: &Path, load_before: [f64; 3]) -> Json {
    let (memory, cpu) = if cfg!(target_os = "macos") {
        let sysctl = |key: &str| first_line(Command::new("sysctl").args(["-n", key]));
        (
            sysctl("hw.memsize").and_then(|v| v.trim().parse::<u64>().ok()),
            sysctl("machdep.cpu.brand_string"),
        )
    } else {
        let read = |path: &str, key: &str| {
            std::fs::read_to_string(path).ok().and_then(|text| {
                text.lines()
                    .find(|line| line.starts_with(key))
                    .and_then(|line| line.split(':').nth(1))
                    .map(|value| value.trim().to_owned())
            })
        };
        (
            read("/proc/meminfo", "MemTotal").and_then(|v| {
                v.trim_end_matches(" kB")
                    .parse::<u64>()
                    .ok()
                    .map(|kb| kb * 1024)
            }),
            read("/proc/cpuinfo", "model name"),
        )
    };
    json!({
        "os": first_line(Command::new("uname").args(["-srm"])),
        "cpus": std::thread::available_parallelism().map(std::num::NonZero::get).ok(),
        "cpu_model": cpu,
        "memory_bytes": memory,
        "scratch_filesystem": filesystem(scratch),
        "load_before": load_before,
        "load_after": load(),
    })
}

/// Give the Gossil commit of the source, and whether the product source differs from it.
/// # Returns
/// The commit, a flag that is true when `src`, the manifests or `vendor` changed, and the
/// build profile of the test.
fn gossil_commit() -> Json {
    let dir = env!("CARGO_MANIFEST_DIR");
    let commit = first_line(Command::new("git").args(["-C", dir, "rev-parse", "HEAD"]));
    let changed = Command::new("git")
        .args(["-C", dir, "status", "--porcelain", "--"])
        .args(["src", "Cargo.toml", "Cargo.lock", "vendor", "build.rs"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| !o.stdout.is_empty());
    json!({
        "commit": commit,
        "product_source_changed_since_commit": changed,
        "build": if cfg!(debug_assertions) { "debug" } else { "release" },
    })
}

/// Give the apparent and allocated size of a file or folder, with the sidecars of a
/// SQLite file.
/// # Arguments
/// * `path` - A repository file, or a `.git` folder.
/// # Returns
/// The sum of the lengths, and the sum of the allocated blocks as `du` counts them.
fn repository_bytes(path: &Path) -> (u64, u64) {
    /// Sum one path, recursing into folders.
    /// # Arguments
    /// * `path` - A path, which may be absent.
    /// # Returns
    /// The lengths and the allocated bytes.
    fn sum(path: &Path) -> (u64, u64) {
        use std::os::unix::fs::MetadataExt;
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return (0, 0);
        };
        if meta.is_dir() {
            std::fs::read_dir(path)
                .unwrap()
                .map(|entry| sum(&entry.unwrap().path()))
                .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
        } else {
            (meta.len(), meta.blocks() * 512)
        }
    }
    let mut total = sum(path);
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut side = path.as_os_str().to_owned();
        side.push(suffix);
        let more = sum(Path::new(&side));
        total = (total.0 + more.0, total.1 + more.1);
    }
    total
}

/// Read the bytes of a SQLite file, its write-ahead log and its journal.
/// # Arguments
/// * `path` - The repository file.
/// # Returns
/// The bytes of each, or `None` for each that is absent. The shared-memory index is left
/// out, because a read may change it.
fn repository_contents(path: &Path) -> [Option<Vec<u8>>; 3] {
    ["", "-wal", "-journal"].map(|suffix| {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        std::fs::read(Path::new(&file)).ok()
    })
}

/// Give the pinned Fossil reference, if it exists.
/// # Returns
/// The path of the executable.
fn fossil_binary() -> Option<PathBuf> {
    let path = std::env::var_os("GOSSIL_FOSSIL_REFERENCE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join(".jlog/bin/fossil"));
    path.exists().then_some(path)
}

/// The scratch folders of one tool in one case.
struct Place {
    /// The home of the tool.
    home: PathBuf,
    /// The checkout root, a copy of the tree.
    root: PathBuf,
    /// The repository file, or `.git` for Git.
    repo: PathBuf,
}

/// Copy a tree for one tool, as a clone where the file system allows it.
/// # Arguments
/// * `base` - The folder of the case.
/// * `tool` - The tool.
/// * `tree` - The tree to copy, or `None` for an empty root.
/// # Returns
/// The folders of the tool.
fn place(base: &Path, tool: &str, tree: Option<&Path>) -> Place {
    let home = base.join(tool);
    std::fs::create_dir_all(&home).unwrap();
    let root = home.join("root");
    match tree {
        Some(tree) => assert!(
            Command::new("cp")
                .arg(if cfg!(target_os = "macos") {
                    "-c"
                } else {
                    "--reflink=auto"
                })
                .arg("-R")
                .arg(tree)
                .arg(&root)
                .status()
                .unwrap()
                .success()
        ),
        None => std::fs::create_dir(&root).unwrap(),
    }
    let root = root.canonicalize().unwrap();
    let repo = if tool == "git" {
        root.join(".git")
    } else {
        home.join("repo")
    };
    Place { home, root, repo }
}

/// List the regular files below a root, relative to it, in byte order.
/// # Arguments
/// * `root` - The root.
/// # Returns
/// The paths.
fn files(root: &Path) -> Vec<String> {
    let mut all = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                pending.push(path);
            } else if meta.is_file() {
                let relative = path.strip_prefix(root).unwrap();
                all.push(relative.to_str().unwrap().to_owned());
            }
        }
    }
    all.sort();
    all
}

/// Make a `gos` command in a place.
/// # Arguments
/// * `place` - The folders of the tool.
/// * `args` - The arguments after the executable.
/// # Returns
/// The command.
fn gos(place: &Place, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gos"));
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(|key| key.starts_with("GEST_")) {
            command.env_remove(key);
        }
    }
    command
        .env("HOME", &place.home)
        .env("XDG_CONFIG_HOME", &place.home)
        .env("XDG_DATA_HOME", &place.home)
        .env("GOSSIL_USER", "tester")
        .current_dir(&place.root)
        .args(args);
    command
}

/// Make a `gos v VERB` command on the repository and checkout `work` of a place.
/// # Arguments
/// * `place` - The folders of the tool.
/// * `verb` - The verb and its flags.
/// # Returns
/// The command.
fn gos_v(place: &Place, verb: &[&str]) -> Command {
    let repo = place.repo.to_str().unwrap();
    let mut args = vec!["v", verb[0], "--repository", repo, "--checkout", "work"];
    args.extend_from_slice(&verb[1..]);
    gos(place, &args)
}

/// Make a `gos v verify` command on the repository of a place.
/// # Arguments
/// * `place` - The folders of the tool.
/// # Returns
/// The command.
fn gos_verify(place: &Place) -> Command {
    gos(
        place,
        &["v", "verify", "--repository", place.repo.to_str().unwrap()],
    )
}

/// Make a Fossil command in a place, with a scratch `HOME`.
/// # Arguments
/// * `place` - The folders of the tool.
/// * `args` - The arguments.
/// # Returns
/// The command.
/// # Panics
/// Panics if there is no Fossil reference; call it only where [`Case::runs`] is true.
fn fossil(place: &Place, args: &[&str]) -> Command {
    let mut command = Command::new(fossil_binary().expect("a Fossil reference"));
    command
        .env("HOME", &place.home)
        .env("FOSSIL_HOME", &place.home)
        .env("USER", "tester")
        .current_dir(&place.root)
        .args(args);
    command
}

/// Make a Git command in a place, with no global or system configuration.
/// # Arguments
/// * `place` - The folders of the tool.
/// * `args` - The arguments.
/// # Returns
/// The command.
fn git(place: &Place, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .env("HOME", &place.home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "tester")
        .env("GIT_AUTHOR_EMAIL", "tester@example.invalid")
        .env("GIT_COMMITTER_NAME", "tester")
        .env("GIT_COMMITTER_EMAIL", "tester@example.invalid")
        .current_dir(&place.root)
        // No automatic gc or maintenance: a detached gc runs beside the next step, and
        // writes into the repository while the case removes it. A case runs `git gc` itself.
        .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
        .args(args);
    command
}

/// Give the verb and flags of a private `gos` commit at a date of November 2026.
/// # Arguments
/// * `seconds` - Seconds after 2026-11-21T00:00:00, below one day.
/// # Returns
/// The verb and its flags; the last one is the date.
fn commit_verb(seconds: u32) -> Vec<String> {
    commit_verb_in(seconds, "private")
}

/// Give the verb and flags of a `gos` commit of one scope at a date of November 2026.
/// # Arguments
/// * `seconds` - Seconds after 2026-11-21T00:00:00, below one day.
/// * `scope` - `private` or `shared`.
/// # Returns
/// The verb and its flags; the last one is the date.
fn commit_verb_in(seconds: u32, scope: &str) -> Vec<String> {
    [
        "commit",
        "--scope",
        scope,
        "--all-tracked",
        "--user",
        "tester",
        "--comment",
        "save",
        "--date-override",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .chain([format!(
        "2026-11-21T{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )])
    .collect()
}

/// Make a `gos v commit` command.
/// # Arguments
/// * `place` - The folders of `gos`.
/// * `seconds` - The date, in seconds after 2026-11-21T00:00:00.
/// # Returns
/// The command.
fn gos_commit_command(place: &Place, seconds: u32) -> Command {
    gos_commit_command_in(place, seconds, "private")
}

/// Make a `gos v commit` command of one scope.
/// # Arguments
/// * `place` - The folders of `gos`.
/// * `seconds` - The date, in seconds after 2026-11-21T00:00:00.
/// * `scope` - `private` or `shared`.
/// # Returns
/// The command.
fn gos_commit_command_in(place: &Place, seconds: u32, scope: &str) -> Command {
    let verb = commit_verb_in(seconds, scope);
    let verb: Vec<&str> = verb.iter().map(String::as_str).collect();
    gos_v(place, &verb)
}

/// Run a `gos` commit as one step.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of `gos`.
/// * `name` - The name of the step.
/// * `seconds` - The date, in seconds after 2026-11-21T00:00:00.
/// # Returns
/// The measured command.
fn gos_commit(case: &mut Case, place: &Place, name: &str, seconds: u32) -> Run {
    let mut command = gos_commit_command(place, seconds);
    case.step("gos", name, &mut command, Expect::Success)
}

/// The refusal of a commit that has nothing to record, as `fossil commit` refuses it.
const NO_CHANGE: &str =
    "No changes: no tracked file of the commit has changed, so it records nothing\n";

/// Run a `gos` commit with no change as one step, which exits with status 1.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of `gos`.
/// * `name` - The name of the step.
/// * `seconds` - The date, in seconds after 2026-11-21T00:00:00.
/// # Returns
/// The measured command.
fn gos_no_change(case: &mut Case, place: &Place, name: &str, seconds: u32) -> Run {
    let mut command = gos_commit_command(place, seconds);
    case.step("gos", name, &mut command, Expect::Exit(1))
}

/// Run a `gos` commit of one scope as one step.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of `gos`.
/// * `name` - The name of the step.
/// * `seconds` - The date, in seconds after 2026-11-21T00:00:00.
/// * `scope` - `private` or `shared`.
/// # Returns
/// The measured command.
fn gos_commit_in(case: &mut Case, place: &Place, name: &str, seconds: u32, scope: &str) -> Run {
    let mut command = gos_commit_command_in(place, seconds, scope);
    case.step("gos", name, &mut command, Expect::Success)
}

/// Say whether the output of a shared commit beside a private line names both check-ins.
/// # Arguments
/// * `run` - The commit.
/// # Returns
/// True when the output is the line of the shared check-in, then the line of the private
/// check-in, and nothing else.
fn records_both(run: &Run) -> bool {
    let out = run.out();
    let lines: Vec<&str> = out.lines().collect();
    run.ok()
        && lines.len() == 2
        && lines[0].starts_with("Recorded shared check-in: ")
        && lines[1].starts_with("Recorded private check-in: ")
}

/// Give the hash of a check-in from the output of `gos v commit`.
/// # Arguments
/// * `run` - The commit.
/// # Returns
/// The hash, or `None` when the output has none.
fn checkin(run: &Run) -> Option<String> {
    run.out()
        .trim_end()
        .strip_prefix("Recorded private check-in: ")
        .map(str::to_owned)
}

/// Make a new `gos` repository with the checkout `work` at a place's root.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of `gos`.
/// # Returns
/// True when both steps succeeded.
fn gos_init(case: &mut Case, place: &Place) -> bool {
    let repo = place.repo.to_str().unwrap();
    let args = ["v", "init", "--date-override", "2026-11-20T00:00:00", repo];
    let init = case.step("gos", "init", &mut gos(place, &args), Expect::Success);
    let root = place.root.to_str().unwrap();
    let open = case.step(
        "gos",
        "open",
        &mut gos_v(place, &["open", "--root", root]),
        Expect::Success,
    );
    init.ok() && open.ok()
}

/// Track every file of a place with one add of the root, and select the shared scope of
/// each file below `shared` and the private scope of each file below `private`.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of `gos`.
/// # Returns
/// True when every step succeeded.
fn gos_track_both(case: &mut Case, place: &Place) -> bool {
    let mut command = gos_v(place, &["add", "--dotfiles", "--path", "."]);
    if !case.step("gos", "add", &mut command, Expect::Success).ok() {
        return false;
    }
    let mut command = gos_v(place, &["scope", "--scope", "shared", "--path", "shared"]);
    if !case
        .step(
            "gos",
            "scope of the shared files",
            &mut command,
            Expect::Success,
        )
        .ok()
    {
        return false;
    }
    let mut command = gos_v(place, &["scope", "--scope", "private", "--path", "private"]);
    case.step(
        "gos",
        "scope of the private files",
        &mut command,
        Expect::Success,
    )
    .ok()
}

/// Track every file of a place with one add of the root, as `fossil add --dotfiles .`
/// does, and select the private scope of every tracked file with one scope of the root.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of `gos`.
/// # Returns
/// True when every step succeeded.
fn gos_track(case: &mut Case, place: &Place) -> bool {
    gos_track_in(case, place, "private")
}

/// Track every file of a place with one add of the root, and select one scope for
/// every tracked file with one scope of the root.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of `gos`.
/// * `scope` - `private` or `shared`.
/// # Returns
/// True when every step succeeded.
fn gos_track_in(case: &mut Case, place: &Place, scope: &str) -> bool {
    let mut command = gos_v(place, &["add", "--dotfiles", "--path", "."]);
    if !case.step("gos", "add", &mut command, Expect::Success).ok() {
        return false;
    }
    let mut command = gos_v(place, &["scope", "--scope", scope, "--path", "."]);
    case.step("gos", "scope", &mut command, Expect::Success)
        .ok()
}

/// Make a new Fossil repository at a place's root and open it there.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of Fossil.
/// # Returns
/// True when both steps succeeded.
fn fossil_init(case: &mut Case, place: &Place) -> bool {
    let repo = place.repo.to_str().unwrap();
    let mut command = fossil(place, &["init", repo]);
    let init = case.step("fossil", "init", &mut command, Expect::Success);
    let mut command = fossil(place, &["open", "--force", repo]);
    let open = case.step("fossil", "open", &mut command, Expect::Success);
    init.ok() && open.ok()
}

/// Make a new Git repository at a place's root.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of Git.
/// # Returns
/// True when the step succeeded.
fn git_init(case: &mut Case, place: &Place) -> bool {
    let mut command = git(place, &["init", "-q"]);
    case.step("git", "init", &mut command, Expect::Success).ok()
}

/// Append one line to a file.
/// # Arguments
/// * `path` - The file.
/// * `line` - The line, without its LF.
fn append(path: &Path, line: &str) {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    writeln!(file, "{line}").unwrap();
}

/// Write `size` bytes of numbered text lines to a file.
/// # Arguments
/// * `path` - The file.
/// * `size` - The length.
/// * `seed` - A word that makes the content differ between files.
fn text_file(path: &Path, size: usize, seed: &str) {
    let mut bytes = Vec::with_capacity(size + 64);
    let mut n = 0;
    while bytes.len() < size {
        bytes.extend_from_slice(format!("line {n:07} of {seed}\n").as_bytes());
        n += 1;
    }
    bytes.truncate(size);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// Write `size` random bytes to a file.
/// # Arguments
/// * `path` - The file.
/// * `size` - The length.
fn random_file(path: &Path, size: u64) {
    let mut source = std::io::Read::take(std::fs::File::open("/dev/urandom").unwrap(), size);
    let mut target = std::fs::File::create(path).unwrap();
    assert_eq!(std::io::copy(&mut source, &mut target).unwrap(), size);
}

/// The ceilings of one `gos` command, as `vcs_open::limits` sets them.
/// # Returns
/// The content and parser ceilings of the CLI, with no total.
fn cli_limits() -> AdmissionLimits {
    let file = usize::try_from(CEILING).unwrap();
    AdmissionLimits {
        content: Limits {
            max_stored_bytes: 1_000_000_000 - 1024,
            max_output_bytes: u32::try_from(CEILING).unwrap(),
            max_total_stored_bytes: 1 << 60,
            max_total_decoded_bytes: 1 << 60,
        },
        parser: gossil::artifact::ParseLimits {
            input_bytes: file,
            cards: file / 2,
            owned_bytes: 4 * file,
            entries: file / 2,
        },
    }
}

/// The ceilings of one `gos i` command, as `issue::limits` sets them.
/// # Returns
/// The admission ceilings and the SQL ceilings of a write.
fn issue_limits() -> IssueLimits {
    IssueLimits {
        admission: cli_limits(),
        sql_rows: 100_000,
        sql_bytes: 64 << 20,
    }
}

/// The tracking ceilings of `gos v commit`.
/// # Returns
/// The path and read ceilings of the CLI.
fn tracking_limits() -> TrackingLimits {
    TrackingLimits {
        paths: usize::try_from(CEILING).unwrap() / 2,
        path_bytes: 4096,
        components: 128,
        retained_bytes: CEILING,
        io_buffer_bytes: 65536,
    }
}

/// Make a runtime for the library calls of a case.
/// # Returns
/// A runtime on the current thread.
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
}

/// Commit through the public library writer, which is faster than one process for each
/// check-in. The small tier uses it to build a history before it runs the CLI.
/// # Arguments
/// * `place` - The folders of `gos`.
/// * `names` - Every tracked file.
/// * `changes` - The check-ins to make: the file to change and the date in seconds.
/// * `scope` - The scope that each commit records.
fn library_commits(place: &Place, names: &[String], changes: &[(usize, u32)], scope: PathScope) {
    runtime().block_on(async {
        let mut owner = LocalOwnerRepository::open(&place.repo, cli_limits())
            .await
            .unwrap();
        let paths: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut view = owner.checkout_view("work", cli_limits()).await.unwrap();
        for &(file, seconds) in changes {
            append(&place.root.join(&names[file]), &format!("change {seconds}"));
            let date = commit_verb(seconds).pop().unwrap();
            let outcome = owner
                .commit_private_tracked_files(
                    "work",
                    PrivateRecordingRequest {
                        clock: None,
                        hash_every_file: false,
                        expected: &view,
                        paths: &paths,
                        scope,
                        actor: b"tester",
                        comment: format!("change {seconds}").as_bytes(),
                        date: date.as_bytes(),
                    },
                    cli_limits(),
                    tracking_limits(),
                )
                .await
                .unwrap_or_else(|e| panic!("check-in at {seconds}: {e:?}"));
            let PrivateRecordingOutcome::Recorded { view: next, .. } = outcome else {
                panic!("check-in at {seconds} recorded nothing");
            };
            view = next;
        }
    });
}

/// Spell a number as 32 Gest ID letters.
/// # Arguments
/// * `n` - The number.
/// # Returns
/// A valid Gest ID, unique for each number.
fn gest_id(n: u32) -> String {
    format!("{n:032x}")
        .bytes()
        .map(|b| match b {
            b'0'..=b'9' => char::from(b'k' + (b - b'0')),
            _ => char::from(b'u' + (b - b'a')),
        })
        .collect()
}

/// Store tasks through the public library writer.
/// # Arguments
/// * `place` - The folders of `gos`.
/// * `numbers` - The numbers of the tasks, which give their Gest IDs.
/// * `description` - The description of each task.
fn library_tasks(place: &Place, numbers: std::ops::Range<u32>, description: &str) {
    use gossil::gest_task_values::{TaskValueInputs, task_from_values};
    runtime().block_on(async {
        let mut owner = LocalOwnerRepository::open(&place.repo, cli_limits())
            .await
            .unwrap();
        let project = owner
            .bound_project("work", issue_limits())
            .await
            .unwrap()
            .unwrap();
        let date = gossil::native_date::NativeDate::parse(b"2026-11-18T12:00:00Z").unwrap();
        for n in numbers {
            let task = task_from_values(TaskValueInputs {
                gest_id: json!(gest_id(n)),
                project_id: json!(project),
                title: json!(format!("Task {n}")),
                priority: Json::Null,
                status: json!("open"),
                description: json!(description),
                assigned_to: Json::Null,
                metadata: json!({}),
                resolved_at: Json::Null,
                created_at: json!("2026-11-18T12:00:00Z"),
                updated_at: json!("2026-11-18T12:00:00Z"),
            })
            .unwrap();
            let k = format!("{n:040x}");
            let artifact = gossil::task_ticket::task_creation_bytes(
                &task,
                k.as_bytes(),
                b"tester",
                date,
                usize::try_from(CEILING).unwrap(),
            )
            .unwrap();
            let request = PrivateIssueRequest {
                artifact: &artifact,
                scope: PathScope::Private,
            };
            owner
                .create_private_issue(request, issue_limits())
                .await
                .unwrap();
        }
    });
}

/// Run the steps of a tree case in all three tools: track and commit, five commits, each
/// after one changed line, a commit with no change, status and the full check. With
/// `edits`, the case also updates to the previous version and back, edits that many
/// files and reverts them. The small tier runs `gos` only.
/// # Arguments
/// * `case` - The case.
/// * `tree` - The tree.
/// * `changed` - The path of the file to change, relative to the tree.
/// * `edits` - The count of files to edit and revert, or `None` for no update and revert.
/// # Returns
/// The `gos` place, its tracked names and the hashes of its first and second check-ins,
/// each when it exists.
fn tree_case(
    case: &mut Case,
    tree: &Path,
    changed: &str,
    edits: Option<usize>,
) -> (Place, Vec<String>, Vec<Option<String>>) {
    let base = case.dir().join("run");
    let names = files(tree);
    let g = place(&base, "gos", Some(tree));
    let mut hashes = vec![None, None];
    let mut second = None;
    let mut gos_touched = None;
    let mut fossil_touched = None;
    let mut gos_moves = Moves::default();
    let mut fossil_moves = Moves::default();
    if gos_init(case, &g) && gos_track(case, &g) {
        let run = gos_commit(case, &g, "commit", 1);
        hashes[0] = checkin(&run);
        let mut times = Vec::new();
        for n in 0..EDITS {
            append(&g.root.join(changed), "changed line");
            let name = format!("commit after one changed line, {} of {EDITS}", n + 1);
            let run = gos_commit(case, &g, &name, 2 + n);
            if n == 0 {
                hashes[1] = checkin(&run);
            }
            times.extend(run.ok().then_some(run.time.as_secs_f64()));
        }
        second = (times.len() == EDITS as usize)
            .then(|| median(&times))
            .flatten();
        let run = gos_no_change(case, &g, "commit with no change", 2 + EDITS);
        case.check(
            "no-change-commit-records-nothing",
            "a commit with no change exits 1 and prints No changes",
            run.err() == NO_CHANGE,
            json!({"stderr": run.err()}),
        );
        // Touch every file, then commit with no change: the commit reads each file once
        // and stores its new time, so the second commit reads none.
        touch(&g.root, &names);
        let run = gos_no_change(case, &g, "commit with no change after a touch", 3 + EDITS);
        gos_touched = (run.code == Some(1)).then_some(run.time.as_secs_f64());
        let again = gos_no_change(
            case,
            &g,
            "second commit with no change after a touch",
            4 + EDITS,
        );
        case.check(
            "touched-no-change-commit-records-nothing",
            "both commits with no change after a touch exit 1 and print No changes",
            run.err() == NO_CHANGE && again.err() == NO_CHANGE,
            json!({"stderr": run.err(), "again": again.err()}),
        );
        let mut command = gos_v(&g, &["status"]);
        let run = case.step("gos", "status", &mut command, Expect::Success);
        // After the heading, status gives one line for each tracked file, in path order,
        // and the tracked files are every file of the tree, dot files too.
        let out = run.out();
        let listed: Vec<&str> = out.lines().skip(1).collect();
        let expected: Vec<String> = names
            .iter()
            .map(|name| format!("R\tprivate\t{name:?}"))
            .collect();
        let recorded = listed
            .iter()
            .filter(|line| line.starts_with("R\tprivate\t"))
            .count();
        let first_difference = listed
            .iter()
            .zip(&expected)
            .position(|(line, wanted)| line != wanted)
            .or((listed.len() != expected.len()).then(|| listed.len().min(expected.len())));
        case.check(
            "status-lists-every-file-as-recorded",
            "status lists each file of the tree, by its path, as recorded and private, and nothing else",
            run.ok() && first_difference.is_none(),
            json!({
                "recorded": recorded,
                "lines": listed.len(),
                "tracked": names.len(),
                "first_difference": first_difference.map(|index| json!({
                    "index": index,
                    "listed": listed.get(index),
                    "expected": expected.get(index),
                })),
            }),
        );
        if let Some(edits) = edits {
            gos_moves = gos_update_and_revert(case, &g, &names, changed, edits);
        }
        let run = case.step("gos", "verify", &mut gos_verify(&g), Expect::Success);
        // The first commit and the commits after one changed line; the commit with no change
        // records nothing.
        let expected = format!("verified: {} check-ins, ", 1 + EDITS);
        case.check(
            "verify-counts-every-check-in",
            "verify proves every check-in",
            run.out().starts_with(&expected),
            json!({"stdout": run.out(), "expected_start": expected}),
        );
        case.size("gos", "repository", &g.repo);
    }
    let mut fossil_second = None;
    if case.tier == Tier::Small {
        case.set("fossil", "not-run", SMALL_TIER);
        case.set("git", "not-run", SMALL_TIER);
    }
    if case.runs("fossil") {
        let f = place(&base, "fossil", Some(tree));
        if fossil_init(case, &f) {
            let mut command = fossil(&f, &["add", "--dotfiles", "."]);
            case.step("fossil", "add", &mut command, Expect::Success);
            let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "save"]);
            case.step("fossil", "commit", &mut command, Expect::Success);
            let mut times = Vec::new();
            for n in 0..EDITS {
                append(&f.root.join(changed), "changed line");
                let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "again"]);
                let name = format!("commit after one changed line, {} of {EDITS}", n + 1);
                let run = case.step("fossil", &name, &mut command, Expect::Success);
                times.extend(run.ok().then_some(run.time.as_secs_f64()));
            }
            fossil_second = (times.len() == EDITS as usize)
                .then(|| median(&times))
                .flatten();
            // Fossil refuses a commit with no change, "nothing has changed", with status 1.
            let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "none"]);
            let name = "commit with no change";
            case.step("fossil", name, &mut command, Expect::Exit(1));
            touch(&f.root, &names);
            let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "none"]);
            let name = "commit with no change after a touch";
            let run = case.step("fossil", name, &mut command, Expect::Exit(1));
            // Fossil refuses it with status 1, "nothing has changed", after it reads each file.
            fossil_touched = (run.code == Some(1)).then_some(run.time.as_secs_f64());
            let mut command = fossil(&f, &["status"]);
            case.step("fossil", "status", &mut command, Expect::Success);
            if let Some(edits) = edits {
                let tool = Tool3::Fossil;
                fossil_moves = moves(case, &f, tool, &names, edits);
            }
            let mut command = fossil(&f, &["test-integrity"]);
            case.step("fossil", "test-integrity", &mut command, Expect::Success);
            case.size("fossil", "repository", &f.repo);
        }
        std::fs::remove_dir_all(&f.home).unwrap();
    }
    if case.runs("git") {
        let p = place(&base, "git", Some(tree));
        if git_init(case, &p) {
            let mut command = git(&p, &["add", "-A"]);
            case.step("git", "add", &mut command, Expect::Success);
            let mut command = git(&p, &["commit", "-q", "-m", "save"]);
            case.step("git", "commit", &mut command, Expect::Success);
            for n in 0..EDITS {
                append(&p.root.join(changed), "changed line");
                let mut command = git(&p, &["commit", "-q", "-a", "-m", "again"]);
                let name = format!("commit after one changed line, {} of {EDITS}", n + 1);
                case.step("git", &name, &mut command, Expect::Success);
            }
            // Git refuses a commit with no change, "nothing to commit", with status 1.
            let mut command = git(&p, &["commit", "-q", "-a", "-m", "none"]);
            case.step(
                "git",
                "commit with no change",
                &mut command,
                Expect::Exit(1),
            );
            // Git reads each touched file too, then refuses with status 1.
            touch(&p.root, &names);
            let mut command = git(&p, &["commit", "-q", "-a", "-m", "none"]);
            let name = "commit with no change after a touch";
            case.step("git", name, &mut command, Expect::Exit(1));
            let mut command = git(&p, &["status", "--porcelain"]);
            case.step("git", "status", &mut command, Expect::Success);
            if let Some(edits) = edits {
                moves(case, &p, Tool3::Git, &names, edits);
            }
            let mut command = git(&p, &["fsck", "--no-progress"]);
            case.step("git", "fsck", &mut command, Expect::Success);
            case.size("git", "repository", &p.repo);
        }
        std::fs::remove_dir_all(&p.home).unwrap();
    }
    if edits.is_some() {
        moves_conditions(case, &gos_moves, &fossil_moves);
    }
    case.check_time(
        "second-commit-within-2x-fossil",
        "the median gos commit after one changed line takes no longer than 2 times the median Fossil one",
        second.zip(fossil_second).map(|(g, f)| (g, 2.0 * f)),
        "a commit of gos or of Fossil after one changed line did not run or failed",
        json!({
            "gos_median_s": second.map(round),
            "fossil_median_s": fossil_second.map(round),
            "commits": EDITS,
            "ratio": second.zip(fossil_second).map(|(g, f)| g / f),
            "limit": 2.0,
        }),
    );
    case.check_time(
        "touched-no-change-commit-within-2x-fossil",
        "a gos commit with no change after a touch of every file takes no longer than 2 times the Fossil one",
        gos_touched.zip(fossil_touched).map(|(g, f)| (g, 2.0 * f)),
        "a commit with no change after a touch, of gos or of Fossil, did not run or failed",
        json!({
            "gos_s": gos_touched.map(round),
            "fossil_s": fossil_touched.map(round),
            "files": names.len(),
            "ratio": gos_touched.zip(fossil_touched).map(|(g, f)| g / f),
            "limit": 2.0,
        }),
    );
    (g, names, hashes)
}

/// The name of the step that diffs the working files against the version before.
const DIFF_STEP: &str = "diff from the version before";

/// The times of the update, the diff and the revert of one tool, each when its step
/// succeeded.
#[derive(Default)]
struct Moves {
    /// The update to the previous version, which changes one file.
    update: Option<f64>,
    /// The diff of the working files against the version before the tip.
    diff: Option<f64>,
    /// The revert of the edited files.
    revert: Option<f64>,
}

/// The two reference tools, which [`moves`] runs.
#[derive(Clone, Copy)]
enum Tool3 {
    /// The pinned Fossil.
    Fossil,
    /// Git.
    Git,
}

/// Give the identity and time of each file of a tree, which a write of the file changes.
/// # Arguments
/// * `root` - The root of the tree.
/// * `names` - The files, relative to the root.
/// # Returns
/// The inode and the time in nanoseconds of each file, in the order of `names`.
fn stamps(root: &Path, names: &[String]) -> Vec<(u64, i64, i64)> {
    use std::os::unix::fs::MetadataExt;
    names
        .iter()
        .map(|name| {
            let meta = std::fs::symlink_metadata(root.join(name)).unwrap();
            (meta.ino(), meta.mtime(), meta.mtime_nsec())
        })
        .collect()
}

/// Append one line to each of the first `edits` files of a tree, and give their bytes
/// before the edit.
/// # Arguments
/// * `root` - The root of the tree.
/// * `names` - The files, relative to the root, in path order.
/// * `edits` - The count of files to edit.
/// # Returns
/// The bytes of each edited file before the edit.
fn edit_files(root: &Path, names: &[String], edits: usize) -> Vec<Vec<u8>> {
    names[..edits]
        .iter()
        .map(|name| {
            let path = root.join(name);
            let before = std::fs::read(&path).unwrap();
            append(&path, "edited line");
            before
        })
        .collect()
}

/// In `gos`: update to the previous version, which changes one file, then back to the
/// tip, then to `trunk`, then edit `edits` files and revert them. It checks that the
/// update writes only the changed file, that the update to `trunk` keeps each private
/// file, and that the revert brings back each edited file.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of `gos`.
/// * `names` - The tracked files, in path order.
/// * `changed` - The file that the last check-ins changed.
/// * `edits` - The count of files to edit and revert.
/// # Returns
/// The times of the update and the revert.
fn gos_update_and_revert(
    case: &mut Case,
    place: &Place,
    names: &[String],
    changed: &str,
    edits: usize,
) -> Moves {
    let mut moves = Moves::default();
    let before = stamps(&place.root, names);
    let bytes = std::fs::read(place.root.join(changed)).unwrap();
    let mut command = gos_v(place, &["update", "prev"]);
    let run = case.step(
        "gos",
        "update to the previous version",
        &mut command,
        Expect::Success,
    );
    moves.update = run.ok().then_some(run.time.as_secs_f64());
    let after = stamps(&place.root, names);
    let written: Vec<&str> = names
        .iter()
        .zip(before.iter().zip(&after))
        .filter(|(_, (old, new))| old != new)
        .map(|(name, _)| name.as_str())
        .collect();
    let out = run.out();
    let lines: Vec<&str> = out
        .lines()
        .take_while(|line| !line.starts_with("---"))
        .collect();
    let wanted = format!("UPDATE {changed}");
    case.check(
        "update-writes-only-the-changed-file",
        "an update to the previous version prints one UPDATE line and writes only the file that the version changes",
        run.ok() && written == [changed] && lines == [wanted.as_str()],
        json!({"written": written.iter().take(10).collect::<Vec<_>>(), "written_count": written.len(), "lines": lines.iter().take(10).collect::<Vec<_>>()}),
    );
    let mut command = gos_v(place, &["update"]);
    let run = case.step(
        "gos",
        "update back to the tip",
        &mut command,
        Expect::Success,
    );
    let back = std::fs::read(place.root.join(changed)).unwrap();
    case.check(
        "update-back-restores-the-tip",
        "an update back to the tip writes the bytes of the tip again",
        run.ok() && back == bytes,
        json!({"same": back == bytes, "stdout_tail": run.out().lines().last()}),
    );
    // Each file is private, and an update to `trunk` keeps each private file, so it
    // writes no file.
    let before = stamps(&place.root, names);
    let mut command = gos_v(place, &["update", "trunk"]);
    let run = case.step("gos", "update to trunk", &mut command, Expect::Success);
    let after = stamps(&place.root, names);
    let written = before
        .iter()
        .zip(&after)
        .filter(|(old, new)| old != new)
        .count();
    case.check(
        "update-to-trunk-keeps-the-private-files",
        "an update to trunk keeps each private file and writes no file",
        run.ok() && written == 0 && run.out().contains("Already up-to-date"),
        json!({"written_count": written, "stdout_tail": run.out().lines().last()}),
    );
    // The diff from the version before joins every tracked file of both versions with
    // the working files, and only the changed file differs.
    let mut command = gos_v(place, &["diff", "-r", "prev"]);
    let run = case.step("gos", DIFF_STEP, &mut command, Expect::Success);
    moves.diff = run.ok().then_some(run.time.as_secs_f64());
    let out = run.out();
    let indexes: Vec<&str> = out
        .lines()
        .filter(|line| line.starts_with("Index: "))
        .collect();
    let wanted = format!("Index: {changed}");
    case.check(
        "diff-from-the-version-before-shows-the-changed-file",
        "a diff from the version before to the working files shows the changed file and no other",
        run.ok() && indexes == [wanted.as_str()],
        json!({"indexes": indexes.iter().take(10).collect::<Vec<_>>(), "index_count": indexes.len()}),
    );
    let old = edit_files(&place.root, names, edits);
    let mut command = gos_v(place, &["revert"]);
    let name = format!("revert of {edits} edited files");
    let run = case.step("gos", &name, &mut command, Expect::Success);
    moves.revert = run.ok().then_some(run.time.as_secs_f64());
    let restored = names[..edits]
        .iter()
        .zip(&old)
        .filter(|(name, bytes)| std::fs::read(place.root.join(name)).unwrap() == **bytes)
        .count();
    let reverted = run
        .out()
        .lines()
        .filter(|line| line.starts_with("REVERT "))
        .count();
    case.check(
        "revert-restores-every-edited-file",
        "a revert prints one REVERT line for each edited file, and brings back the bytes of each",
        run.ok() && restored == edits && reverted == edits,
        json!({"edited": edits, "restored": restored, "revert_lines": reverted}),
    );
    moves
}

/// In Fossil or Git: update to the previous version and back, then edit `edits` files and
/// revert them, as [`gos_update_and_revert`] does in `gos`.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of the tool.
/// * `tool` - The tool.
/// * `names` - The tracked files, in path order.
/// * `edits` - The count of files to edit and revert.
/// # Returns
/// The times of the update and the revert.
fn moves(case: &mut Case, place: &Place, tool: Tool3, names: &[String], edits: usize) -> Moves {
    /// The builder of a command of one tool.
    type Builder = fn(&Place, &[&str]) -> Command;
    let (name, command): (&str, Builder) = match tool {
        Tool3::Fossil => ("fossil", fossil),
        Tool3::Git => ("git", git),
    };
    let [previous, back, diff, revert]: [&[&str]; 4] = match tool {
        Tool3::Fossil => [
            &["update", "prev"],
            &["update"],
            &["diff", "-i", "--from", "prev"],
            &["revert"],
        ],
        // Git leaves the branch for the previous commit, and `-` comes back to it.
        Tool3::Git => [
            &["checkout", "-q", "HEAD~1"],
            &["checkout", "-q", "-"],
            &["diff", "HEAD~1"],
            &["checkout", "-q", "--", "."],
        ],
    };
    let mut moves = Moves::default();
    let run = case.step(
        name,
        "update to the previous version",
        &mut command(place, previous),
        Expect::Success,
    );
    moves.update = run.ok().then_some(run.time.as_secs_f64());
    case.step(
        name,
        "update back to the tip",
        &mut command(place, back),
        Expect::Success,
    );
    let run = case.step(name, DIFF_STEP, &mut command(place, diff), Expect::Success);
    moves.diff = run.ok().then_some(run.time.as_secs_f64());
    edit_files(&place.root, names, edits);
    let step = format!("revert of {edits} edited files");
    let run = case.step(name, &step, &mut command(place, revert), Expect::Success);
    moves.revert = run.ok().then_some(run.time.as_secs_f64());
    moves
}

/// Check the times of the update, the revert and the diff of `gos` against those of Fossil.
/// # Arguments
/// * `case` - The case.
/// * `gos` - The times of `gos`.
/// * `fossil` - The times of Fossil.
fn moves_conditions(case: &mut Case, gos: &Moves, fossil: &Moves) {
    for (id, text, g, f) in [
        (
            "update-within-2x-fossil",
            "a gos update to the previous version, which changes one file, takes no longer than 2 times the Fossil one",
            gos.update,
            fossil.update,
        ),
        (
            "revert-within-2x-fossil",
            "a gos revert of the edited files takes no longer than 2 times the Fossil one",
            gos.revert,
            fossil.revert,
        ),
    ] {
        moves_condition(case, id, text, g, f, 2.0);
    }
    // The diff checks each tracked file as status does, which takes about 3 times as long
    // as in Fossil, because gos opens each file to read its facts. The limit of 5 still
    // finds a join of the files that grows with the square of their count: the diff of
    // version 0.38.0 took 12 times as long as Fossil's on 20,000 files.
    moves_condition(
        case,
        "diff-within-5x-fossil",
        "a gos diff of the working files against the version before takes no longer than 5 times the Fossil one",
        gos.diff,
        fossil.diff,
        5.0,
    );
}

/// Check the time of one step of `gos` against that of Fossil.
/// # Arguments
/// * `case` - The case.
/// * `id` - The name of the condition.
/// * `text` - The text of the condition.
/// * `gos` - The time of `gos`, when its step succeeded.
/// * `fossil` - The time of Fossil, when its step succeeded.
/// * `limit` - The largest ratio of the two times.
fn moves_condition(
    case: &mut Case,
    id: &str,
    text: &str,
    gos: Option<f64>,
    fossil: Option<f64>,
    limit: f64,
) {
    case.check_time(
        id,
        text,
        gos.zip(fossil).map(|(g, f)| (g, limit * f)),
        "the step of gos or of Fossil did not run or failed",
        json!({
            "gos_s": gos.map(round),
            "fossil_s": fossil.map(round),
            "ratio": gos.zip(fossil).map(|(g, f)| g / f),
            "limit": limit,
        }),
    );
}

/// Set the modification time of each file of a tree to 30 seconds ago, a time that no
/// record holds, as a `touch` of every file does.
/// # Arguments
/// * `root` - The root of the tree.
/// * `names` - The files, relative to the root.
fn touch(root: &Path, names: &[String]) {
    let time = std::time::SystemTime::now() - Duration::from_secs(30);
    for name in names {
        std::fs::File::options()
            .write(true)
            .open(root.join(name))
            .unwrap()
            .set_modified(time)
            .unwrap();
    }
}

/// The source tree of Gossil at [`SOURCE`] commits, changes and verifies in `gos`, and stock
/// Fossil reads the result.
/// # Arguments
/// * `tier` - The tier.
fn own_source(tier: Tier) {
    let mut case = Case::new(
        "own-source",
        tier,
        "git archive of Gossil: add, scope, commit, one edit, commit, status, verify",
        json!({"commit": SOURCE}),
    );
    let tree = case.dir().join("tree");
    std::fs::create_dir(&tree).unwrap();
    let archive = Command::new("sh")
        .arg("-c")
        .arg("git -C \"$1\" archive \"$2\" | tar -x -C \"$3\"")
        .arg("sh")
        .arg(env!("CARGO_MANIFEST_DIR"))
        .arg(SOURCE)
        .arg(&tree)
        .status()
        .unwrap();
    assert!(archive.success(), "git archive {SOURCE}");
    // gos tracks regular files only, so the symbolic links go for all three tools.
    let mut links = 0;
    let mut pending = vec![tree.clone()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.file_type().is_symlink() {
                std::fs::remove_file(&path).unwrap();
                links += 1;
            } else if meta.is_dir() {
                pending.push(path);
            }
        }
    }
    case.size["files"] = json!(files(&tree).len());
    case.notes.push(format!(
        "{links} symbolic links removed for all three tools"
    ));
    let (g, names, hashes) = tree_case(&mut case, &tree, "src/lib.rs", None);
    let id = "stock-fossil-reads-gos";
    let text = "stock Fossil checks the gos repository with no error, and lists the tracked set in both check-ins";
    if !case.runs("fossil") {
        case.unchecked(id, text, "not-run", "no Fossil reference");
    } else if hashes.iter().any(Option::is_none) {
        case.unchecked(id, text, "not-run", "gos did not make both check-ins");
    } else {
        let repo = g.repo.to_str().unwrap().to_owned();
        let (integrity, output) = fossil_checks_gos(&mut case, &g);
        let mut lists = Vec::new();
        for (n, hash) in hashes.iter().flatten().enumerate() {
            let mut command = fossil(&g, &["ls", "-r", hash, "-R", &repo]);
            let name = format!("ls of gos check-in {}", n + 1);
            let run = case.step("fossil", &name, &mut command, Expect::Success);
            // Fossil lists in its own order, so both lists are compared sorted.
            let mut listed: Vec<String> = run.out().lines().map(str::to_owned).collect();
            listed.sort();
            lists.push(run.ok() && listed == names);
        }
        case.check(
            id,
            text,
            integrity && lists.iter().all(|same| *same),
            json!({"integrity": integrity, "output": output, "lists_match": lists, "tracked": names.len()}),
        );
    }
    case.finish();
}

/// Files of 1 KB in nested directories commit, change and verify.
/// # Arguments
/// * `tier` - The tier: 2,000 files in the small tier and 20,000 in the full tier.
fn many_files(tier: Tier) {
    let count = if tier == Tier::Small { 2_000 } else { 20_000 };
    let mut case = Case::new(
        "many-files",
        tier,
        "files of 1 KB: add, scope, commit, one change, commit, status, update, revert, verify",
        json!({"files": count, "file_bytes": 1024}),
    );
    let tree = case.dir().join("tree");
    for n in 0..count {
        let path = tree.join(format!(
            "a{:02}/b{:02}/f{n:05}.txt",
            n / 1000,
            (n / 50) % 20
        ));
        text_file(&path, 1024, &format!("file {n}"));
    }
    let middle = count / 2;
    let changed = format!(
        "a{:02}/b{:02}/f{middle:05}.txt",
        middle / 1000,
        (middle / 50) % 20
    );
    // The small tier reverts fewer files, because each write of a revert syncs the file.
    let edits = if tier == Tier::Small { 100 } else { 1_000 };
    tree_case(&mut case, &tree, &changed, Some(edits));
    case.finish();
}

/// Shared files of 1 KB beside private ones: a shared commit of one changed line writes
/// the shared check-in and the private check-in that includes it.
///
/// `gos` records every shared file in a shared commit, then every private file in a
/// private commit, and then makes five shared commits, each after one changed line of
/// a shared file. Fossil and Git track the same tree as one set of files, and commit the
/// same change. The full tier compares the median shared commit with the median Fossil
/// commit.
/// # Arguments
/// * `tier` - The tier: 2,000 shared and 100 private files in the small tier, and 20,000
///   and 1,000 in the full tier.
fn shared_commit(tier: Tier) {
    let (shared, private) = if tier == Tier::Small {
        (2_000, 100)
    } else {
        (20_000, 1_000)
    };
    let mut case = Case::new(
        "shared-commit",
        tier,
        "shared files of 1 KB beside private ones: add, scope, a shared and a private commit, shared commits after one changed line, status, verify",
        json!({"shared_files": shared, "private_files": private, "file_bytes": 1024}),
    );
    let tree = case.dir().join("tree");
    let shared_name = |n: u32| format!("shared/a{:02}/b{:02}/f{n:05}.txt", n / 1000, (n / 50) % 20);
    for n in 0..shared {
        text_file(&tree.join(shared_name(n)), 1024, &format!("file {n}"));
    }
    for n in 0..private {
        let path = tree.join(format!("private/b{:02}/p{n:05}.txt", (n / 50) % 20));
        text_file(&path, 1024, &format!("private file {n}"));
    }
    let changed = shared_name(shared / 2);
    let base = case.dir().join("run");
    let names = files(&tree);
    let g = place(&base, "gos", Some(&tree));
    let mut gos_median = None;
    let mut gos_ok = false;
    if gos_init(&mut case, &g) && gos_track_both(&mut case, &g) {
        let first = gos_commit_in(
            &mut case,
            &g,
            "shared commit of every shared file",
            1,
            "shared",
        );
        let second = gos_commit_in(
            &mut case,
            &g,
            "private commit of every private file",
            2,
            "private",
        );
        let mut times = Vec::new();
        let mut both = 0;
        for n in 0..EDITS {
            append(&g.root.join(&changed), "changed line");
            let name = format!("shared commit after one changed line, {} of {EDITS}", n + 1);
            let run = gos_commit_in(&mut case, &g, &name, 3 + n, "shared");
            both += usize::from(records_both(&run));
            times.extend(run.ok().then_some(run.time.as_secs_f64()));
        }
        gos_median = (times.len() == EDITS as usize)
            .then(|| median(&times))
            .flatten();
        case.check(
            "each-shared-commit-writes-both-check-ins",
            "the first shared commit records one shared check-in, the private commit one private check-in, and each later shared commit both",
            first.out().starts_with("Recorded shared check-in: ")
                && first.out().lines().count() == 1
                && second.out().starts_with("Recorded private check-in: ")
                && second.out().lines().count() == 1
                && both == EDITS as usize,
            json!({"first": first.out(), "second": second.out(), "with_both": both, "commits": EDITS}),
        );
        let mut command = gos_v(&g, &["status"]);
        let run = case.step("gos", "status", &mut command, Expect::Success);
        // Each tracked file is recorded, with the scope of its folder.
        let out = run.out();
        let listed: Vec<&str> = out.lines().skip(1).collect();
        let expected: Vec<String> = names
            .iter()
            .map(|name| {
                let scope = if name.starts_with("shared/") {
                    "shared"
                } else {
                    "private"
                };
                format!("R\t{scope}\t{name:?}")
            })
            .collect();
        let first_difference = listed
            .iter()
            .zip(&expected)
            .position(|(line, wanted)| line != wanted)
            .or((listed.len() != expected.len()).then(|| listed.len().min(expected.len())));
        case.check(
            "status-lists-every-file-in-its-scope",
            "status lists each file of the tree as recorded, with the shared or the private scope of its folder, and nothing else",
            run.ok() && first_difference.is_none(),
            json!({
                "lines": listed.len(),
                "tracked": names.len(),
                "first_difference": first_difference.map(|index| json!({
                    "index": index,
                    "listed": listed.get(index),
                    "expected": expected.get(index),
                })),
            }),
        );
        let run = case.step("gos", "verify", &mut gos_verify(&g), Expect::Success);
        // The first shared and the first private commit record one check-in each, and each
        // later shared commit two.
        let expected = format!("verified: {} check-ins, ", 2 + 2 * EDITS);
        case.check(
            "verify-counts-every-check-in",
            "verify proves every check-in of both lines",
            run.out().starts_with(&expected),
            json!({"stdout": run.out(), "expected_start": expected}),
        );
        gos_ok = run.ok();
        case.size("gos", "repository", &g.repo);
    }
    let id = "stock-fossil-checks-gos";
    let text = "stock Fossil checks the gos repository with no error";
    if tier == Tier::Small {
        case.unchecked(id, text, "not-in-tier", SMALL_TIER);
        case.set("fossil", "not-run", SMALL_TIER);
        case.set("git", "not-run", SMALL_TIER);
    } else if !case.runs("fossil") {
        case.unchecked(id, text, "not-run", "no Fossil reference");
    } else if !gos_ok {
        case.unchecked(
            id,
            text,
            "not-run",
            "gos did not make and verify its history",
        );
    } else {
        let (integrity, output) = fossil_checks_gos(&mut case, &g);
        case.check(id, text, integrity, json!({"output": output}));
    }
    std::fs::remove_dir_all(&g.home).unwrap();
    let mut fossil_median = None;
    if case.runs("fossil") {
        let f = place(&base, "fossil", Some(&tree));
        if fossil_init(&mut case, &f) {
            let mut command = fossil(&f, &["add", "--dotfiles", "."]);
            case.step("fossil", "add", &mut command, Expect::Success);
            let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "save"]);
            case.step("fossil", "commit", &mut command, Expect::Success);
            let mut times = Vec::new();
            for n in 0..EDITS {
                append(&f.root.join(&changed), "changed line");
                let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "again"]);
                let name = format!("commit after one changed line, {} of {EDITS}", n + 1);
                let run = case.step("fossil", &name, &mut command, Expect::Success);
                times.extend(run.ok().then_some(run.time.as_secs_f64()));
            }
            fossil_median = (times.len() == EDITS as usize)
                .then(|| median(&times))
                .flatten();
            let mut command = fossil(&f, &["test-integrity"]);
            case.step("fossil", "test-integrity", &mut command, Expect::Success);
            case.size("fossil", "repository", &f.repo);
        }
        std::fs::remove_dir_all(&f.home).unwrap();
    }
    if case.runs("git") {
        let p = place(&base, "git", Some(&tree));
        if git_init(&mut case, &p) {
            let mut command = git(&p, &["add", "-A"]);
            case.step("git", "add", &mut command, Expect::Success);
            let mut command = git(&p, &["commit", "-q", "-m", "save"]);
            case.step("git", "commit", &mut command, Expect::Success);
            for n in 0..EDITS {
                append(&p.root.join(&changed), "changed line");
                let mut command = git(&p, &["commit", "-q", "-a", "-m", "again"]);
                let name = format!("commit after one changed line, {} of {EDITS}", n + 1);
                case.step("git", &name, &mut command, Expect::Success);
            }
            let mut command = git(&p, &["fsck", "--no-progress"]);
            case.step("git", "fsck", &mut command, Expect::Success);
            case.size("git", "repository", &p.repo);
        }
        std::fs::remove_dir_all(&p.home).unwrap();
    }
    case.check_time(
        "shared-commit-within-3x-fossil",
        "the median gos shared commit after one changed line takes no longer than 3 times the median Fossil commit of the same change",
        gos_median.zip(fossil_median).map(|(g, f)| (g, 3.0 * f)),
        "a shared commit of gos or a commit of Fossil after one changed line did not run or failed",
        json!({
            "gos_median_s": gos_median.map(round),
            "fossil_median_s": fossil_median.map(round),
            "commits": EDITS,
            "ratio": gos_median.zip(fossil_median).map(|(g, f)| g / f),
            "limit": 3.0,
        }),
    );
    case.finish();
}

/// Read how a repository stores one artifact, by its hash.
/// # Arguments
/// * `repo` - A `gos` or Fossil repository.
/// * `hash` - The hash of the artifact.
/// # Returns
/// The source of its delta, if any, and whether `private` lists it, or `None` when the
/// artifact is absent.
fn blob_state(repo: &Path, hash: &str) -> Option<(Option<i64>, bool)> {
    use libsql::Value;
    runtime().block_on(async {
        let db = libsql::Builder::new_local(repo).build().await.unwrap();
        let conn = db.connect().unwrap();
        let mut rows = conn
            .query(
                "SELECT d.srcid, EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid) FROM blob b \
                 LEFT JOIN delta d ON d.rid=b.rid WHERE b.uuid=?1",
                vec![Value::Text(hash.to_owned())],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap()?;
        let source = match row.get_value(0).unwrap() {
            Value::Integer(source) => Some(source),
            _ => None,
        };
        let Value::Integer(private) = row.get_value(1).unwrap() else {
            panic!("an integer flag");
        };
        Some((source, private != 0))
    })
}

/// A large private file, stored as a delta of its next version, moves to the shared
/// scope. The shared commit publishes it, and stores it in full first, so that no public
/// artifact is a delta of a private one.
///
/// `gos` commits the random file privately, then the file with one more line, so the
/// first version becomes a delta of the second. It then writes the first version back,
/// moves the file to the shared scope and makes a shared commit. Fossil makes the first
/// two commits on its private branch, updates to trunk and commits the first version
/// there, which makes the stored version public as `content_make_public` does. Fossil
/// leaves that version a delta of the private one, so its own `test-integrity` refuses
/// the repository, with status 1. Git commits the same three versions.
/// # Arguments
/// * `tier` - The tier: a file of 10,000,000 bytes in the small tier, and 100,000,000 in
///   the full tier.
fn publication(tier: Tier) {
    let size: u64 = if tier == Tier::Small {
        10_000_000
    } else {
        100_000_000
    };
    let mut case = Case::new(
        "publication",
        tier,
        "a random private file stored as a delta of its next version: write the old version back, move it to the shared scope and publish it with a shared commit",
        json!({"file_bytes": size}),
    );
    let tree = case.dir().join("tree");
    std::fs::create_dir(&tree).unwrap();
    random_file(&tree.join("data.bin"), size);
    // The hash of the version to publish. The test process frees the bytes before the
    // first step, so that its memory does not hide the peak of a step.
    let hash = {
        let bytes = std::fs::read(tree.join("data.bin")).unwrap();
        hashes(&bytes)[0].clone()
    };
    let base = case.dir().join("run");
    let g = place(&base, "gos", Some(&tree));
    let mut published = false;
    if gos_init(&mut case, &g) && gos_track(&mut case, &g) {
        let one = gos_commit(&mut case, &g, "commit of version 1", 1);
        append(&g.root.join("data.bin"), "one more line");
        let two = gos_commit(&mut case, &g, "commit of version 2", 2);
        let before = blob_state(&g.repo, &hash);
        case.check(
            "version-1-is-a-private-delta",
            "before the move, version 1 is private and stored as a delta",
            one.ok() && two.ok() && matches!(before, Some((Some(_), true))),
            json!({"delta_source": before.map(|b| b.0), "private": before.map(|b| b.1)}),
        );
        // Write version 1 back: version 2 is version 1 with one more line.
        std::fs::File::options()
            .write(true)
            .open(g.root.join("data.bin"))
            .unwrap()
            .set_len(size)
            .unwrap();
        let mut command = gos_v(&g, &["scope", "--scope", "shared", "--path", "data.bin"]);
        case.step(
            "gos",
            "scope of the file to shared",
            &mut command,
            Expect::Success,
        );
        let run = gos_commit_in(
            &mut case,
            &g,
            "shared commit that publishes version 1",
            3,
            "shared",
        );
        let after = blob_state(&g.repo, &hash);
        let verify = case.step("gos", "verify", &mut gos_verify(&g), Expect::Success);
        published = run.ok() && verify.ok();
        case.check(
            "published-version-is-public-and-whole",
            "the shared commit makes version 1 public and stores it in full, and verify passes",
            records_both(&run) && verify.ok() && after == Some((None, false)),
            json!({"delta_source": after.map(|a| a.0), "private": after.map(|a| a.1), "verify": verify.out()}),
        );
        case.size("gos", "repository", &g.repo);
    }
    let id = "publication-peak-under-4x-file";
    let text = "the peak resident memory of the shared commit that publishes the file is under 4 times the file";
    match (
        tier,
        file_memory_of(tier, &case.tools["gos"].steps, size, &["shared commit"]),
    ) {
        // On 5 December 2026 the publication took 5.4 times a file of 10 MB above open in
        // the debug build, and 3.1 times a file of 100 MB in the release build. As for
        // the update of large-file, the memory that does not grow with the file is too
        // large a part of the small file. The small tier runs the steps and checks the rows.
        (Tier::Small, _) => case.unchecked(
            id,
            text,
            "not-in-tier",
            "the debug build holds memory that does not grow with the file, too large a part of a file of 10 MB; the full tier judges the memory",
        ),
        (Tier::Full, (Some(holds), values)) => case.check(id, text, holds, values),
        (Tier::Full, (None, values)) => {
            let reason =
                format!("the memory of the test process hides the peak of a gos step: {values}");
            case.unchecked(id, text, "not-run", &reason);
        }
    }
    let id = "stock-fossil-checks-gos";
    let text = "stock Fossil checks the gos repository with no error after the publication";
    if !case.runs("fossil") {
        case.unchecked(id, text, "not-run", "no Fossil reference");
    } else if !published {
        case.unchecked(id, text, "not-run", "gos did not publish the file");
    } else {
        let (integrity, output) = fossil_checks_gos(&mut case, &g);
        case.check(id, text, integrity, json!({"output": output}));
    }
    std::fs::remove_dir_all(&g.home).unwrap();
    if tier == Tier::Small {
        case.set("git", "not-run", SMALL_TIER);
    }
    if tier == Tier::Full && case.runs("fossil") {
        let f = place(&base, "fossil", Some(&tree));
        if fossil_init(&mut case, &f) {
            let mut command = fossil(&f, &["add", "data.bin"]);
            case.step("fossil", "add", &mut command, Expect::Success);
            let mut command = fossil(&f, &["commit", "--no-warnings", "--private", "-m", "one"]);
            let name = "commit of version 1 on the private branch";
            case.step("fossil", name, &mut command, Expect::Success);
            append(&f.root.join("data.bin"), "one more line");
            let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "two"]);
            let name = "commit of version 2 on the private branch";
            case.step("fossil", name, &mut command, Expect::Success);
            let mut command = fossil(&f, &["update", "trunk"]);
            case.step("fossil", "update to trunk", &mut command, Expect::Success);
            std::fs::copy(tree.join("data.bin"), f.root.join("data.bin")).unwrap();
            let mut command = fossil(&f, &["add", "data.bin"]);
            case.step(
                "fossil",
                "add of version 1 on trunk",
                &mut command,
                Expect::Success,
            );
            let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "publish"]);
            let name = "commit on trunk that publishes version 1";
            case.step("fossil", name, &mut command, Expect::Success);
            let state = blob_state(&f.repo, &hash);
            case.notes.push(format!(
                "after its trunk commit, Fossil stores version 1 with delta source {:?} and private {:?}",
                state.and_then(|s| s.0),
                state.map(|s| s.1)
            ));
            // Fossil leaves the published version a delta of the private one, and its own
            // check refuses that, with status 1.
            let mut command = fossil(&f, &["test-integrity"]);
            let name = "test-integrity, which refuses the public delta of a private version";
            case.step("fossil", name, &mut command, Expect::Exit(1));
            case.size("fossil", "repository", &f.repo);
        }
        std::fs::remove_dir_all(&f.home).unwrap();
    }
    if case.runs("git") {
        let p = place(&base, "git", Some(&tree));
        if git_init(&mut case, &p) {
            let mut command = git(&p, &["add", "-A"]);
            case.step("git", "add", &mut command, Expect::Success);
            let mut command = git(&p, &["commit", "-q", "-m", "one"]);
            case.step("git", "commit of version 1", &mut command, Expect::Success);
            append(&p.root.join("data.bin"), "one more line");
            let mut command = git(&p, &["commit", "-q", "-a", "-m", "two"]);
            case.step("git", "commit of version 2", &mut command, Expect::Success);
            std::fs::File::options()
                .write(true)
                .open(p.root.join("data.bin"))
                .unwrap()
                .set_len(size)
                .unwrap();
            let mut command = git(&p, &["commit", "-q", "-a", "-m", "publish"]);
            case.step(
                "git",
                "commit of version 1 again",
                &mut command,
                Expect::Success,
            );
            let mut command = git(&p, &["fsck", "--no-progress"]);
            case.step("git", "fsck", &mut command, Expect::Success);
            case.size("git", "repository", &p.repo);
        }
        std::fs::remove_dir_all(&p.home).unwrap();
    }
    case.finish();
}

/// A random file, and in the full tier a text file, go through add, commit and the full
/// check in all three tools. The peak memory of each `gos` step stays under 4 times the
/// largest file.
/// # Arguments
/// * `tier` - The tier.
/// * `id` - The name of the case.
/// * `random` - The size of the random file.
/// * `text` - The size of the text file, or 0 for none.
fn large_file(tier: Tier, id: &'static str, random: u64, text: u64) {
    let mut case = Case::new(
        id,
        tier,
        "large files: add, scope, commit, verify, cat, diff, update to the shared root and back",
        json!({"random_bytes": random, "text_bytes": text}),
    );
    let tree = case.dir().join("tree");
    std::fs::create_dir(&tree).unwrap();
    random_file(&tree.join("data.bin"), random);
    if text > 0 {
        let size = usize::try_from(text).unwrap();
        text_file(&tree.join("text.txt"), size, "the large text file");
    }
    let largest = random.max(text);
    let base = case.dir().join("run");
    let names = files(&tree);
    let g = place(&base, "gos", Some(&tree));
    // The files are shared. An update to a shared version keeps each private file, so
    // only shared files leave the checkout in an update to the shared root.
    if gos_init(&mut case, &g) && gos_track_in(&mut case, &g, "shared") {
        gos_commit_in(&mut case, &g, "commit", 1, "shared");
        case.step("gos", "verify", &mut gos_verify(&g), Expect::Success);
        case.size("gos", "repository", &g.repo);
        // cat prints the largest file of the check-in through the chain reader.
        let largest_name = if text > random {
            "text.txt"
        } else {
            "data.bin"
        };
        let mut command = gos_v(&g, &["cat", "--path", largest_name]);
        let printed = case.step(
            "gos",
            "cat of the largest file",
            &mut command,
            Expect::Success,
        );
        let same = printed.ok() && same_bytes(&tree.join(largest_name), &printed.stdout);
        drop(printed);
        case.check(
            "cat-prints-the-file",
            "gos v cat prints the bytes of the largest file of the check-in",
            same,
            json!({"file": largest_name, "same": same}),
        );
        // diff holds the version of the largest file and its working bytes. A line
        // added at the end gives a hunk, or the binary text for random bytes.
        let shown = diff_of_an_edit(&mut case, &g, largest_name);
        case.check(
            "diff-shows-the-edit",
            "gos v diff of the largest file after an edit shows the edit, or that the file is binary",
            shown,
            json!({"file": largest_name, "shown": shown}),
        );
        if text > 0 && largest_name != "text.txt" {
            let shown = diff_of_an_edit(&mut case, &g, "text.txt");
            case.check(
                "diff-shows-the-text-edit",
                "gos v diff of the large text file after an edit shows the added line in a hunk",
                shown,
                json!({"file": "text.txt", "shown": shown}),
            );
        }
        // The version before the first check-in is the shared root, which holds no file.
        let mut command = gos_v(&g, &["update", "prev"]);
        let to_root = case.step(
            "gos",
            "update to the shared root",
            &mut command,
            Expect::Success,
        );
        // The locator of the checkout stays in `.gossil`.
        let gone = files(&g.root)
            .iter()
            .all(|name| name.starts_with(".gossil/"));
        let mut command = gos_v(&g, &["update"]);
        let back = case.step(
            "gos",
            "update back to the tip",
            &mut command,
            Expect::Success,
        );
        let same = names
            .iter()
            .all(|name| same_file(&tree.join(name), &g.root.join(name)));
        case.check(
            "update-to-the-root-and-back-restores-the-files",
            "an update to the shared root removes every file, and an update back writes each file again with the same bytes",
            to_root.ok() && back.ok() && gone && same,
            json!({"root_empty": gone, "files_same": same}),
        );
    }
    let (id, text) = match tier {
        Tier::Full => (
            "peak-under-4x-largest-file",
            "the peak resident memory of each gos add, scope, commit, verify, cat and diff is under 4 times the largest file",
        ),
        Tier::Small => (
            "peak-above-open-under-4x-largest-file",
            "the peak resident memory of each gos add, scope, commit, verify, cat and diff, less the peak of gos open, is under 4 times the largest file",
        ),
    };
    match file_memory(tier, &case.tools["gos"].steps, largest) {
        (Some(holds), values) => case.check(id, text, holds, values),
        (None, values) => {
            let reason =
                format!("the memory of the test process hides the peak of a gos step: {values}");
            case.unchecked(id, text, "not-run", &reason);
        }
    }
    let id = "update-peak-under-4x-largest-file";
    let text = "the peak resident memory of the gos update to the shared root and of the update back is under 4 times the largest file";
    match (tier, file_memory_of(tier, &case.tools["gos"].steps, largest, &["update"])) {
        // On 5 December 2026 the update to the shared root took 4.3 times a file of
        // 10 MB above open in the debug build, and 3.1 times a file of 100 MB in the
        // release build. The memory that does not grow with the file is too large a
        // part of the small file. The small tier runs the steps and checks the files.
        (Tier::Small, _) => case.unchecked(
            id,
            text,
            "not-in-tier",
            "the debug build holds memory that does not grow with the file, too large a part of a file of 10 MB; the full tier judges the memory",
        ),
        (Tier::Full, (Some(holds), values)) => case.check(id, text, holds, values),
        (Tier::Full, (None, values)) => {
            let reason =
                format!("the memory of the test process hides the peak of a gos step: {values}");
            case.unchecked(id, text, "not-run", &reason);
        }
    }
    std::fs::remove_dir_all(&g.home).unwrap();
    if tier == Tier::Small {
        case.set("fossil", "not-run", SMALL_TIER);
        case.set("git", "not-run", SMALL_TIER);
    }
    if case.runs("fossil") {
        let f = place(&base, "fossil", Some(&tree));
        if fossil_init(&mut case, &f) {
            let mut args = vec!["add"];
            args.extend(names.iter().map(String::as_str));
            case.step("fossil", "add", &mut fossil(&f, &args), Expect::Success);
            let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "save"]);
            case.step("fossil", "commit", &mut command, Expect::Success);
            // The version before is the initial empty check-in of `fossil init`.
            let mut command = fossil(&f, &["update", "prev"]);
            let name = "update to the initial empty check-in";
            case.step("fossil", name, &mut command, Expect::Success);
            let mut command = fossil(&f, &["update"]);
            case.step(
                "fossil",
                "update back to the tip",
                &mut command,
                Expect::Success,
            );
            let mut command = fossil(&f, &["test-integrity"]);
            case.step("fossil", "test-integrity", &mut command, Expect::Success);
            case.size("fossil", "repository", &f.repo);
        }
        std::fs::remove_dir_all(&f.home).unwrap();
    }
    if case.runs("git") {
        let p = place(&base, "git", Some(&tree));
        if git_init(&mut case, &p) {
            // An empty first commit, as the shared root of gos and the first check-in
            // of Fossil are, gives the update a version with no file.
            let mut command = git(&p, &["commit", "-q", "--allow-empty", "-m", "root"]);
            case.step(
                "git",
                "commit of an empty root",
                &mut command,
                Expect::Success,
            );
            let mut command = git(&p, &["add", "-A"]);
            case.step("git", "add", &mut command, Expect::Success);
            let mut command = git(&p, &["commit", "-q", "-m", "save"]);
            case.step("git", "commit", &mut command, Expect::Success);
            let mut command = git(&p, &["checkout", "-q", "HEAD~1"]);
            case.step(
                "git",
                "update to the empty root",
                &mut command,
                Expect::Success,
            );
            let mut command = git(&p, &["checkout", "-q", "-"]);
            case.step(
                "git",
                "update back to the tip",
                &mut command,
                Expect::Success,
            );
            let mut command = git(&p, &["fsck", "--no-progress"]);
            case.step("git", "fsck", &mut command, Expect::Success);
            case.size("git", "repository", &p.repo);
        }
        std::fs::remove_dir_all(&p.home).unwrap();
    }
    case.finish();
}

/// Say whether two files hold the same bytes, reading each in pieces.
/// # Arguments
/// * `a` - One file.
/// * `b` - The other.
/// # Returns
/// Whether both exist and hold the same bytes.
fn same_file(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(mut a), Ok(mut b)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let mut x = vec![0u8; 1 << 20];
    let mut y = vec![0u8; 1 << 20];
    loop {
        let n = a.read(&mut x).unwrap();
        if n == 0 {
            return b.read(&mut y).unwrap() == 0;
        }
        if b.read_exact(&mut y[..n]).is_err() || x[..n] != y[..n] {
            return false;
        }
    }
}

/// Say whether a file holds exactly the given bytes, reading the file in pieces.
/// # Arguments
/// * `path` - The file.
/// * `bytes` - The bytes.
/// # Returns
/// Whether the file exists and holds the same bytes.
fn same_bytes(path: &Path, bytes: &[u8]) -> bool {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut piece = vec![0u8; 1 << 20];
    let mut at = 0;
    loop {
        let n = file.read(&mut piece).unwrap();
        if n == 0 {
            return at == bytes.len();
        }
        if bytes.get(at..at + n) != Some(&piece[..n]) {
            return false;
        }
        at += n;
    }
}

/// Add a line to the end of a file of the checkout, run `gos v diff` on it as a step,
/// and cut the file back to its recorded bytes.
/// # Arguments
/// * `case` - The case, which records the step.
/// * `g` - The checkout.
/// * `name` - The path of the file.
/// # Returns
/// Whether the diff succeeded and printed the hunk of the line, or the binary text.
fn diff_of_an_edit(case: &mut Case, g: &Place, name: &str) -> bool {
    use std::io::Write;
    let path = g.root.join(name);
    let length = std::fs::metadata(&path).unwrap().len();
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    file.write_all(b"\nthe added line\n").unwrap();
    drop(file);
    let mut command = gos_v(g, &["diff", "--path", name]);
    let step = format!("diff of {name} after an edit");
    let run = case.step("gos", &step, &mut command, Expect::Success);
    let text = String::from_utf8_lossy(&run.stdout);
    let shown = run.ok()
        && text.starts_with(&format!("Index: {name}\n"))
        && (text.contains("\n+the added line\n")
            || text.contains("cannot compute difference between binary files\n"));
    drop(run);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(length)
        .unwrap();
    shown
}

/// The most that the peak of a command may exceed the memory of the test process that
/// started it, and still be taken for that memory rather than the command's own peak.
const MASK_BYTES: u64 = 1 << 20;

/// Judge the memory of the `gos` steps of large-file.
///
/// The full tier compares the whole peak of each add, scope, commit, verify, cat and diff, as the plan
/// says. A file of 10 MB is too small for that, because a debug `gos` holds about 11 MB
/// before it reads a byte. So the small tier subtracts the peak of `open`, a command that
/// reads no file. On Linux the peak of a command is never lower than the memory of the test
/// process that starts it. A peak within [`MASK_BYTES`] of that memory may be the memory of
/// the test process and not the peak of the command. The peak of `open` must be its own,
/// or the subtraction would hide memory. A peak of a step that is not its own can only make
/// the step look larger. So such a step can pass the condition rightly, but its failure
/// may be wrong.
/// # Arguments
/// * `tier` - The tier.
/// * `steps` - The records of the `gos` steps.
/// * `largest` - The size of the largest file.
/// # Returns
/// Whether the condition holds, or `None` when the memory of the test process hides the
/// peak of `open`, or hides the peak of a step and the condition would fail. Also the
/// values of the record.
fn file_memory(tier: Tier, steps: &[Json], largest: u64) -> (Option<bool>, Json) {
    file_memory_of(
        tier,
        steps,
        largest,
        &["add", "scope", "commit", "verify", "cat", "diff"],
    )
}

/// Judge the memory of the `gos` steps whose names start with one of `verbs`, as
/// [`file_memory`] judges add, scope, commit, verify, cat and diff.
/// # Arguments
/// * `tier` - The tier.
/// * `steps` - The records of the `gos` steps.
/// * `largest` - The size of the largest file.
/// * `verbs` - The first words of the names of the steps to judge.
/// # Returns
/// As for [`file_memory`].
fn file_memory_of(
    tier: Tier,
    steps: &[Json],
    largest: u64,
    verbs: &[&str],
) -> (Option<bool>, Json) {
    let field = |step: &Json, key: &str| step[key].as_u64().unwrap_or(0);
    let hidden = |step: &Json| {
        field(step, "peak_rss_bytes") <= field(step, "spawner_rss_bytes") + MASK_BYTES
    };
    let open = steps.iter().find(|s| s["name"] == "open");
    let measured: Vec<&Json> = steps
        .iter()
        .filter(|s| {
            let name = s["name"].as_str().unwrap_or("");
            verbs.iter().any(|verb| name.starts_with(verb))
        })
        .collect();
    let baseline = match tier {
        Tier::Full => 0,
        Tier::Small => open.map_or(0, |s| field(s, "peak_rss_bytes")),
    };
    let peak = measured
        .iter()
        .map(|s| field(s, "peak_rss_bytes"))
        .max()
        .unwrap_or(0);
    let above = peak.saturating_sub(baseline);
    let holds = !measured.is_empty() && above < 4 * largest;
    // A step over the limit whose peak is its own fails the condition, whatever other steps show.
    let over_and_own = measured
        .iter()
        .any(|s| field(s, "peak_rss_bytes").saturating_sub(baseline) >= 4 * largest && !hidden(s));
    let hidden_steps: Vec<&str> = measured
        .iter()
        .filter(|s| hidden(s))
        .map(|s| s["name"].as_str().unwrap_or(""))
        .collect();
    let open_hidden = tier == Tier::Small && open.is_none_or(hidden);
    let values = json!({
        "peak_rss_bytes": peak,
        "open_rss_bytes": open.map_or(0, |s| field(s, "peak_rss_bytes")),
        "baseline_bytes": baseline,
        "above_baseline_bytes": above,
        "largest_file_bytes": largest,
        "ratio": above as f64 / largest as f64,
        "limit": 4.0,
        "open_hidden": open_hidden,
        "hidden_steps": hidden_steps,
        "steps": measured
            .iter()
            .map(|s| json!([s["name"], s["peak_rss_bytes"], s["spawner_rss_bytes"]]))
            .collect::<Vec<_>>(),
    });
    let hidden = tier == Tier::Small && (open_hidden || (!holds && !over_and_own));
    (if hidden { None } else { Some(holds) }, values)
}

/// The two forms of the case long-history.
#[derive(Clone, Copy, PartialEq, Eq)]
enum History {
    /// One private line: every commit is private.
    Private,
    /// Two lines: a shared commit of every shared file, a private commit of every
    /// private file, then shared commits, each of which writes a shared check-in and the
    /// private check-in that includes it.
    Shared,
}

/// A history of one-file check-ins on a tree of 100 files.
///
/// The full tier makes every check-in through the CLI of each tool. It compares the median
/// time of the last 10 commits with that of the first 10 one-file commits, and the size of
/// the repository with Fossil's. The small tier makes the history through the library
/// writer, then runs one commit, `timeline -n 0` and `verify` through the CLI. Both tiers
/// compare the memory of the page of the shared root, which walks every check-in, with
/// that of the first page.
///
/// The shared form, long-history-shared, tracks 50 shared and 50 private files. Its
/// commits after the first two are shared commits of one changed shared file, so half of
/// its check-ins are shared and half are private. Fossil and Git make the same edits, one
/// commit for each, so their histories have half as many check-ins. A stock clone of the
/// `gos` repository must pass `fossil test-integrity`, and hold the shared check-ins and
/// no private artifact.
/// # Arguments
/// * `tier` - The tier: 200 check-ins in the small tier, and 5,000 in the full tier, or
///   4,000 in the shared form.
/// * `history` - The form of the case.
fn long_history(tier: Tier, history: History) {
    let shared = history == History::Shared;
    let checkins: u32 = match (tier, history) {
        (Tier::Small, _) => 200,
        (Tier::Full, History::Private) => 5_000,
        (Tier::Full, History::Shared) => 4_000,
    };
    let (id, title, size) = if shared {
        (
            "long-history-shared",
            "a shared commit of 50 files of 2,000 bytes, a private commit of 50 more, then shared commits of one changed shared file each, which write a shared and a private check-in; then timeline -n 0, verify and a stock clone",
            json!({"checkins": checkins, "shared_checkins": checkins / 2, "private_checkins": checkins / 2, "files": 100, "shared_files": 50, "file_bytes": 2000}),
        )
    } else {
        (
            "long-history",
            "one-file check-ins on a tree of 100 files of 2,000 bytes, then timeline -n 0 and verify",
            json!({"checkins": checkins, "files": 100, "file_bytes": 2000}),
        )
    };
    let mut case = Case::new(id, tier, title, size);
    let tree = case.dir().join("tree");
    let names: Vec<String> = (0..100)
        .map(|n| match (shared, n < 50) {
            (false, _) => format!("f{n:03}.txt"),
            (true, true) => format!("shared/f{n:03}.txt"),
            (true, false) => format!("private/f{n:03}.txt"),
        })
        .collect();
    for name in &names {
        text_file(&tree.join(name), 2000, name);
    }
    let base = case.dir().join("run");
    // The shared form changes the shared files only, the first 50 names.
    let modulus = if shared { 50 } else { 100 };
    let changed = |k: u32| usize::try_from(k % modulus).unwrap();
    // The date of each one-file commit, in seconds. The shared form makes its first two
    // commits of every file, so its one-file commits start at 3, and each writes two
    // check-ins.
    let edits: Vec<u32> = if shared {
        (3..=checkins / 2 + 1).collect()
    } else {
        (2..=checkins).collect()
    };
    let last = *edits.last().unwrap();
    let scope = if shared { "shared" } else { "private" };
    let g = place(&base, "gos", Some(&tree));
    let mut gos_ends = (None, None);
    // The peak of `gos v verify`, and the larger peak of the full checks of Fossil and Git
    // with the memory of the test process when it started that check.
    let (mut verify_peak, mut reference_peak) = (None, None::<(u64, u64)>);
    let mut gos_ok = false;
    let tracked = if shared {
        gos_init(&mut case, &g) && gos_track_both(&mut case, &g)
    } else {
        gos_init(&mut case, &g) && gos_track(&mut case, &g)
    };
    if tracked {
        if shared {
            let first = gos_commit_in(
                &mut case,
                &g,
                "shared commit 1, every shared file",
                1,
                "shared",
            );
            let second = gos_commit_in(
                &mut case,
                &g,
                "private commit 2, every private file",
                2,
                "private",
            );
            case.check(
                "first-commits-start-both-lines",
                "the first shared commit records one shared check-in, and the first private commit one private check-in",
                first.out().starts_with("Recorded shared check-in: ")
                    && first.out().lines().count() == 1
                    && second.out().starts_with("Recorded private check-in: ")
                    && second.out().lines().count() == 1,
                json!({"first": first.out(), "second": second.out()}),
            );
        } else {
            gos_commit(&mut case, &g, "commit 1, every file", 1);
        }
        let series_name = if shared {
            "shared commits 3 to the last, one shared file each"
        } else {
            "commits 2 to the last, one file each"
        };
        if tier == Tier::Full {
            let mut series = Series::new(series_name);
            let mut pairs = 0;
            for &k in &edits {
                append(&g.root.join(&names[changed(k)]), &format!("change {k}"));
                let mut command = gos_commit_command_in(&g, k, scope);
                let run = case.series_step(&mut series, &mut command, Expect::Success);
                pairs += usize::from(records_both(&run));
            }
            gos_ends = ends(&series.times);
            case.series("gos", series);
            if shared {
                case.check(
                    "each-shared-commit-writes-both-check-ins",
                    "each shared commit after the first private commit prints a shared and a private check-in",
                    pairs == edits.len(),
                    json!({"commits": edits.len(), "with_both": pairs}),
                );
            }
        } else {
            let changes: Vec<(usize, u32)> = edits[..edits.len() - 1]
                .iter()
                .map(|&k| (changed(k), k))
                .collect();
            let library_scope = if shared {
                PathScope::Shared
            } else {
                PathScope::Private
            };
            library_commits(&g, &names, &changes, library_scope);
            case.notes.push(format!(
                "gos made the {scope} commits {} to {} through the library writer",
                edits[0],
                last - 1
            ));
            append(&g.root.join(&names[changed(last)]), "the last change");
            let name = format!("{scope} commit {last}, one file");
            let run = gos_commit_in(&mut case, &g, &name, last, scope);
            if shared {
                case.check(
                    "each-shared-commit-writes-both-check-ins",
                    "the last shared commit, through the CLI, prints a shared and a private check-in",
                    records_both(&run),
                    json!({"stdout": run.out()}),
                );
            }
        }
        let mut command = gos_v(&g, &["timeline", "-n", "0"]);
        let run = case.step("gos", "timeline -n 0", &mut command, Expect::Success);
        let lines = run.out().lines().count();
        case.check(
            "timeline-lists-every-check-in",
            "timeline -n 0 lists every check-in and the shared root",
            lines == checkins as usize + 1,
            json!({"lines": lines, "expected": checkins + 1}),
        );
        let mut command = gos_v(&g, &["timeline"]);
        let first = case.step("gos", "timeline", &mut command, Expect::Success);
        // A page past every check-in walks every manifest, and prints the shared root.
        let offset = checkins.to_string();
        let mut command = gos_v(&g, &["timeline", "--offset", &offset, "-n", "1"]);
        let deep = case.step("gos", "timeline of the root", &mut command, Expect::Success);
        check_above_baseline(
            &mut case,
            "deep-page-memory-follows-the-page",
            "the page of the shared root, which walks every check-in, takes at most 64 MB more memory than the first page",
            deep.out().lines().count() == 1,
            within_baseline(deep.peak, (first.peak, first.spawner), DEEP_PAGE_BYTES),
            json!({"first_peak_bytes": first.peak, "first_spawner_rss_bytes": first.spawner, "deep_peak_bytes": deep.peak, "lines": deep.out().lines().count(), "limit_bytes": DEEP_PAGE_BYTES}),
        );
        let run = case.step("gos", "verify", &mut gos_verify(&g), Expect::Success);
        let expected = format!("verified: {checkins} check-ins, ");
        case.check(
            "verify-counts-every-check-in",
            "verify proves every check-in",
            run.out().starts_with(&expected),
            json!({"stdout": run.out(), "expected_start": expected}),
        );
        check_above_baseline(
            &mut case,
            "verify-memory-follows-the-page",
            "verify, which compares every check-in, takes at most 64 MB more memory than the first page of the timeline",
            run.ok(),
            within_baseline(run.peak, (first.peak, first.spawner), VERIFY_BYTES),
            json!({"first_peak_bytes": first.peak, "first_spawner_rss_bytes": first.spawner, "verify_peak_bytes": run.peak, "limit_bytes": VERIFY_BYTES}),
        );
        verify_peak = run.ok().then_some(run.peak);
        gos_ok = run.ok();
        case.size("gos", "repository", &g.repo);
    }
    if shared {
        stock_clone_of_the_shared_line(&mut case, &g, gos_ok, checkins / 2);
    }
    std::fs::remove_dir_all(&g.home).unwrap();
    if tier == Tier::Small {
        if !shared || !case.runs("fossil") {
            case.set("fossil", "not-run", SMALL_TIER);
        }
        case.set("git", "not-run", SMALL_TIER);
    }
    if tier == Tier::Full && case.runs("fossil") {
        let f = place(&base, "fossil", Some(&tree));
        if fossil_init(&mut case, &f) {
            let mut command = fossil(&f, &["add", "."]);
            case.step("fossil", "add", &mut command, Expect::Success);
            let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "save"]);
            case.step(
                "fossil",
                "commit 1, every file",
                &mut command,
                Expect::Success,
            );
            let mut series = Series::new(series_name_of(shared));
            for &k in &edits {
                append(&f.root.join(&names[changed(k)]), &format!("change {k}"));
                let message = format!("change {k}");
                let mut command = fossil(&f, &["commit", "--no-warnings", "-m", &message]);
                case.series_step(&mut series, &mut command, Expect::Success);
            }
            case.series("fossil", series);
            let mut command = fossil(&f, &["timeline", "-n", "0", "-t", "ci"]);
            case.step("fossil", "timeline -n 0", &mut command, Expect::Success);
            let offset = (edits.len() + 1).to_string();
            let mut command = fossil(
                &f,
                &["timeline", "--offset", &offset, "-n", "1", "-t", "ci"],
            );
            case.step(
                "fossil",
                "timeline of the root",
                &mut command,
                Expect::Success,
            );
            let mut command = fossil(&f, &["test-integrity"]);
            let run = case.step("fossil", "test-integrity", &mut command, Expect::Success);
            if run.ok() && reference_peak.is_none_or(|(peak, _)| run.peak > peak) {
                reference_peak = Some((run.peak, run.spawner));
            }
            case.size("fossil", "repository", &f.repo);
        }
        std::fs::remove_dir_all(&f.home).unwrap();
    }
    if case.runs("git") {
        let p = place(&base, "git", Some(&tree));
        if git_init(&mut case, &p) {
            let mut command = git(&p, &["add", "-A"]);
            case.step("git", "add", &mut command, Expect::Success);
            let mut command = git(&p, &["commit", "-q", "-m", "save"]);
            case.step("git", "commit 1, every file", &mut command, Expect::Success);
            let mut series = Series::new(series_name_of(shared));
            for &k in &edits {
                append(&p.root.join(&names[changed(k)]), &format!("change {k}"));
                let message = format!("change {k}");
                let mut command = git(&p, &["commit", "-q", "-a", "-m", &message]);
                case.series_step(&mut series, &mut command, Expect::Success);
            }
            case.series("git", series);
            let mut command = git(&p, &["log", "--oneline"]);
            case.step("git", "log", &mut command, Expect::Success);
            let skip = format!("--skip={}", edits.len());
            let mut command = git(&p, &["log", "--oneline", &skip, "-n", "1"]);
            case.step(
                "git",
                "log of the first commit",
                &mut command,
                Expect::Success,
            );
            let mut command = git(&p, &["fsck", "--no-progress"]);
            let run = case.step("git", "fsck", &mut command, Expect::Success);
            if run.ok() && reference_peak.is_none_or(|(peak, _)| run.peak > peak) {
                reference_peak = Some((run.peak, run.spawner));
            }
            case.size("git", "repository", &p.repo);
            let mut command = git(&p, &["gc", "--quiet"]);
            case.step("git", "gc", &mut command, Expect::Success);
            case.size("git", "repository after gc", &p.repo);
        }
        std::fs::remove_dir_all(&p.home).unwrap();
    }
    let (early, late) = gos_ends;
    case.check_time(
        "last-commits-within-2x-first",
        "the median of the last 10 gos commits takes no longer than 2 times the median of the first 10 one-file commits",
        early.zip(late).map(|(e, l)| (l, 2.0 * e)),
        "the gos commits did not run",
        json!({
            "first_10_median_s": early.map(round),
            "last_10_median_s": late.map(round),
            "limit": 2.0,
        }),
    );
    let text = "verify takes at most 64 MB more memory than the larger of fossil test-integrity and git fsck";
    let id = "verify-memory-within-64mb-of-fossil-and-git";
    match (verify_peak, reference_peak) {
        (Some(g), Some((r, spawner))) => check_above_baseline(
            &mut case,
            id,
            text,
            true,
            within_baseline(g, (r, spawner), VERIFY_BYTES),
            json!({"verify_peak_bytes": g, "reference_peak_bytes": r, "reference_spawner_rss_bytes": spawner, "limit_bytes": VERIFY_BYTES}),
        ),
        _ if tier == Tier::Small => case.unchecked(
            id,
            text,
            "not-in-tier",
            "the small tier makes no Fossil or Git history, to stay within its time",
        ),
        _ => case.unchecked(
            id,
            text,
            "not-run",
            "verify, fossil test-integrity or git fsck did not run",
        ),
    }
    let text = "the gos repository on disk is no larger than 1.5 times Fossil's";
    let id = "repository-within-1.5x-fossil";
    match (
        case.size_of("gos", "repository"),
        case.size_of("fossil", "repository"),
    ) {
        (Some(g), Some(f)) => case.check(
            id,
            text,
            g as f64 <= 1.5 * f as f64,
            json!({"gos_bytes": g, "fossil_bytes": f, "ratio": g as f64 / f as f64, "limit": 1.5}),
        ),
        _ if tier == Tier::Small => case.unchecked(
            id,
            text,
            "not-in-tier",
            "the small tier makes no Fossil history, to stay within its time",
        ),
        _ => case.unchecked(
            id,
            text,
            "not-run",
            "a repository of gos or of Fossil is missing",
        ),
    }
    case.finish();
}

/// Judge a peak against the peak of a baseline step and a limit above it.
///
/// On Linux the peak of a step is about the memory of the test process that started it,
/// or more, as [`measure`] says. A baseline whose peak is no more than [`MASK_BYTES`]
/// above that memory may be the memory of the test process, and its own peak may be anything from 0
/// to that value. So the condition holds for certain only when the peak is within the
/// limit above 0, and fails for certain only when it is over the limit above the measured
/// baseline.
/// # Arguments
/// * `peak` - The peak of the step to judge.
/// * `baseline` - The peak of the baseline step, and the memory of the test process when
///   it started that step.
/// * `limit` - The most that `peak` may exceed the baseline.
/// # Returns
/// Whether the condition holds, or `None` when the memory of the test process hides the
/// peak of the baseline and the answer depends on it.
fn within_baseline(peak: u64, baseline: (u64, u64), limit: u64) -> Option<bool> {
    let (base, spawner) = baseline;
    if base > spawner + MASK_BYTES {
        Some(peak <= base + limit)
    } else if peak <= limit {
        Some(true)
    } else if peak > base + limit {
        Some(false)
    } else {
        None
    }
}

/// Record a condition of memory above a baseline step, as [`within_baseline`] judges it.
/// # Arguments
/// * `case` - The case.
/// * `id` - The name of the condition.
/// * `text` - What it requires.
/// * `other` - Whether the other parts of the condition hold, such as the exit status.
/// * `within` - The judgement of the memory.
/// * `values` - The values that it compared.
fn check_above_baseline(
    case: &mut Case,
    id: &str,
    text: &str,
    other: bool,
    within: Option<bool>,
    values: Json,
) {
    match within {
        Some(holds) => case.check(id, text, other && holds, values),
        None if !other => case.check(id, text, false, values),
        None => case.unchecked(
            id,
            text,
            "not-run",
            &format!(
                "the memory of the test process hides the peak of the baseline step: {values}"
            ),
        ),
    }
}

/// Name the series of one-file commits of Fossil and Git in long-history.
/// # Arguments
/// * `shared` - Whether the case is the shared form.
/// # Returns
/// The name of the series.
fn series_name_of(shared: bool) -> &'static str {
    if shared {
        "commits of one changed shared file each, the same edits as the shared commits of gos"
    } else {
        "commits 2 to the last, one file each"
    }
}

/// Make a stock Fossil clone of a `gos` repository with a shared line, and check it.
///
/// The clone must pass `fossil test-integrity`, and hold each shared check-in and the
/// shared root, and no private artifact.
/// # Arguments
/// * `case` - The case.
/// * `g` - The folders of `gos`.
/// * `ready` - Whether `gos` made its history and verified it.
/// * `shared` - The count of shared check-ins, without the root.
fn stock_clone_of_the_shared_line(case: &mut Case, g: &Place, ready: bool, shared: u32) {
    let id = "stock-clone-passes-test-integrity";
    let text = "a stock Fossil clone of the gos repository passes fossil test-integrity, and holds each shared check-in and the root, and no private artifact";
    if !case.runs("fossil") {
        case.unchecked(id, text, "not-run", "no Fossil reference");
        return;
    }
    if !ready {
        case.unchecked(
            id,
            text,
            "not-run",
            "gos did not make and verify its history",
        );
        return;
    }
    let repo = g.repo.to_str().unwrap().to_owned();
    let clone = g.home.join("clone.fossil");
    let clone = clone.to_str().unwrap().to_owned();
    let mut command = fossil(g, &["clone", &repo, &clone]);
    let cloned = case.step(
        "fossil",
        "clone of the gos repository",
        &mut command,
        Expect::Success,
    );
    let mut command = fossil(g, &["test-integrity", "-R", &clone]);
    let checked = case.step(
        "fossil",
        "test-integrity of the clone",
        &mut command,
        Expect::Success,
    );
    let query = "SELECT count(*) FROM event WHERE type='ci'";
    let mut command = fossil(g, &["sql", "-R", &clone, query]);
    let counted = case.step(
        "fossil",
        "check-ins of the clone",
        &mut command,
        Expect::Success,
    );
    let expected = (shared + 1).to_string();
    let counts = counted.out().trim().to_owned();
    // A stock clone writes no row of its own private table, so a private blob that
    // leaked would be a public blob of the clone. Look for each private hash of `gos`.
    let leaked = if cloned.ok() {
        leaked_private_blobs(&g.repo, Path::new(&clone))
    } else {
        Vec::new()
    };
    case.check(
        id,
        text,
        cloned.ok() && checked.ok() && counts == expected && leaked.is_empty(),
        json!({"test_integrity": checked.ok(), "checkins": counts, "expected_checkins": expected, "leaked_private_blobs": leaked}),
    );
}

/// Find each blob of a clone that the source repository holds as private.
/// # Arguments
/// * `source` - The repository that the clone came from.
/// * `clone` - The clone.
/// # Returns
/// The hash of each private blob of `source` that `clone` holds, in order.
/// # Panics
/// Panics when a repository cannot be read.
fn leaked_private_blobs(source: &Path, clone: &Path) -> Vec<String> {
    use std::collections::BTreeSet;
    let hashes = |repo: &Path, sql: &'static str| {
        runtime().block_on(async {
            let db = libsql::Builder::new_local(repo).build().await.unwrap();
            let conn = db.connect().unwrap();
            let mut rows = conn.query(sql, ()).await.unwrap();
            let mut out = BTreeSet::new();
            while let Some(row) = rows.next().await.unwrap() {
                out.insert(row.get::<String>(0).unwrap());
            }
            out
        })
    };
    let private = hashes(
        source,
        "SELECT b.uuid FROM blob b JOIN private p ON p.rid=b.rid",
    );
    let cloned = hashes(clone, "SELECT uuid FROM blob");
    private.intersection(&cloned).cloned().collect()
}

/// Give the Fossil names of the hash of some bytes: SHA3-256 and SHA1, in lowercase hex.
/// # Arguments
/// * `bytes` - The content.
/// # Returns
/// The two hashes.
fn hashes(bytes: &[u8]) -> [String; 2] {
    let hex = |digest: &[u8]| {
        digest
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    [
        hex(&gossil::content_hash::sha3(bytes, 256).unwrap()),
        hex(&gossil::content_hash::sha1(bytes)),
    ]
}

/// Read how a repository stores one content: its hash, the length of its stored form and
/// the source of its delta.
/// # Arguments
/// * `repo` - A `gos` or Fossil repository.
/// * `content` - The content.
/// # Returns
/// The hash, the stored length and the delta source, or `None` when the content is absent.
fn stored(repo: &Path, content: &[u8]) -> Option<(String, i64, Option<i64>)> {
    use libsql::Value;
    let [sha3, sha1] = hashes(content);
    runtime().block_on(async {
        let db = libsql::Builder::new_local(repo).build().await.unwrap();
        let conn = db.connect().unwrap();
        let mut rows = conn
            .query(
                "SELECT b.uuid, length(b.content), d.srcid FROM blob b \
                 LEFT JOIN delta d ON d.rid=b.rid WHERE b.uuid IN (?1, ?2)",
                vec![Value::Text(sha3), Value::Text(sha1)],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap()?;
        let Value::Text(hash) = row.get_value(0).unwrap() else {
            panic!("a text hash");
        };
        let Value::Integer(length) = row.get_value(1).unwrap() else {
            panic!("an integer length");
        };
        let source = match row.get_value(2).unwrap() {
            Value::Integer(source) => Some(source),
            _ => None,
        };
        Some((hash, length, source))
    })
}

/// Count the rows of `delta` in a repository.
/// # Arguments
/// * `repo` - A `gos` or Fossil repository.
/// # Returns
/// The count.
fn delta_rows(repo: &Path) -> i64 {
    runtime().block_on(async {
        let db = libsql::Builder::new_local(repo).build().await.unwrap();
        let conn = db.connect().unwrap();
        let mut rows = conn.query("SELECT count(*) FROM delta", ()).await.unwrap();
        let row = rows.next().await.unwrap().unwrap();
        match row.get_value(0).unwrap() {
            libsql::Value::Integer(count) => count,
            other => panic!("count {other:?}"),
        }
    })
}

/// Two versions of a text file of 200,000 bytes, the second with one added line. The old
/// version must be a delta of less than 100 bytes, and stock Fossil must read every version.
/// # Arguments
/// * `tier` - The tier. The small tier runs `gos` and the Fossil read of its repository.
fn deltas(tier: Tier) {
    let mut case = Case::new(
        "deltas",
        tier,
        "two versions of a text file of 200,000 bytes, one line added: commit twice",
        json!({"file_bytes": 200_000, "added_line": true}),
    );
    let tree = case.dir().join("tree");
    std::fs::create_dir(&tree).unwrap();
    text_file(&tree.join("text.txt"), 200_000, "the delta case");
    let first = std::fs::read(tree.join("text.txt")).unwrap();
    let mut second = first.clone();
    second.extend_from_slice(b"one added line\n");
    let base = case.dir().join("run");
    let g = place(&base, "gos", Some(&tree));
    let mut gos_ok = false;
    if gos_init(&mut case, &g) && gos_track(&mut case, &g) {
        let one = gos_commit(&mut case, &g, "commit of version 1", 1);
        std::fs::write(g.root.join("text.txt"), &second).unwrap();
        let two = gos_commit(&mut case, &g, "commit of version 2", 2);
        let verify = case.step("gos", "verify", &mut gos_verify(&g), Expect::Success);
        case.size("gos", "repository", &g.repo);
        gos_ok = one.ok() && two.ok() && verify.ok();
    }
    let id = "old-version-is-a-small-delta";
    let text = "the old version is a delta of less than 100 bytes against the new one";
    if gos_ok {
        let old = stored(&g.repo, &first);
        let new = stored(&g.repo, &second);
        let small = old
            .as_ref()
            .is_some_and(|(_, length, source)| source.is_some() && *length < 100);
        case.check(
            id,
            text,
            small,
            json!({
                "old_stored_bytes": old.as_ref().map(|o| o.1),
                "old_delta_source": old.as_ref().map(|o| o.2),
                "new_stored_bytes": new.as_ref().map(|n| n.1),
                "delta_rows": delta_rows(&g.repo),
                "limit_bytes": 100,
            }),
        );
    } else {
        case.unchecked(id, text, "not-run", "gos did not commit both versions");
    }
    let id = "stock-fossil-reads-every-version";
    let text = "stock Fossil checks the gos repository with no error, and gives back both versions";
    if case.runs("fossil") && gos_ok {
        let repo = g.repo.to_str().unwrap().to_owned();
        let (mut every, output) = fossil_checks_gos(&mut case, &g);
        for (n, version) in [&first, &second].into_iter().enumerate() {
            let hash = stored(&g.repo, version).map(|s| s.0).unwrap_or_default();
            let mut command = fossil(&g, &["artifact", &hash, "-R", &repo]);
            let name = format!("artifact of version {} from the gos repository", n + 1);
            let run = case.step("fossil", &name, &mut command, Expect::Success);
            every &= run.ok() && run.stdout == *version;
        }
        case.check(
            id,
            text,
            every,
            json!({"every_version": every, "output": output}),
        );
    } else if gos_ok {
        case.unchecked(id, text, "not-run", "no Fossil reference");
    } else {
        case.unchecked(id, text, "not-run", "gos did not commit both versions");
    }
    if tier == Tier::Small {
        if case.runs("fossil") {
            case.notes.push(
                "the small tier makes no Fossil history; Fossil only reads the gos repository"
                    .to_owned(),
            );
        }
        case.set("git", "not-run", SMALL_TIER);
    }
    if tier == Tier::Full && case.runs("fossil") {
        let f = place(&base, "fossil", Some(&tree));
        if fossil_init(&mut case, &f) {
            let mut command = fossil(&f, &["add", "text.txt"]);
            case.step("fossil", "add", &mut command, Expect::Success);
            let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "one"]);
            case.step(
                "fossil",
                "commit of version 1",
                &mut command,
                Expect::Success,
            );
            std::fs::write(f.root.join("text.txt"), &second).unwrap();
            let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "two"]);
            case.step(
                "fossil",
                "commit of version 2",
                &mut command,
                Expect::Success,
            );
            case.size("fossil", "repository", &f.repo);
            let old = stored(&f.repo, &first);
            case.notes.push(format!(
                "fossil stores version 1 in {:?} bytes with delta source {:?}, and has {} delta rows",
                old.as_ref().map(|o| o.1),
                old.as_ref().map(|o| o.2),
                delta_rows(&f.repo)
            ));
        }
    }
    if case.runs("git") {
        let p = place(&base, "git", Some(&tree));
        if git_init(&mut case, &p) {
            let mut command = git(&p, &["add", "-A"]);
            case.step("git", "add", &mut command, Expect::Success);
            let mut command = git(&p, &["commit", "-q", "-m", "one"]);
            case.step("git", "commit of version 1", &mut command, Expect::Success);
            std::fs::write(p.root.join("text.txt"), &second).unwrap();
            let mut command = git(&p, &["commit", "-q", "-a", "-m", "two"]);
            case.step("git", "commit of version 2", &mut command, Expect::Success);
            case.size("git", "repository", &p.repo);
            let mut command = git(&p, &["gc", "--quiet"]);
            case.step("git", "gc", &mut command, Expect::Success);
            case.size("git", "repository after gc", &p.repo);
        }
    }
    case.finish();
}

/// Make a `gos` repository with a bound Gest project and one tracked file.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of `gos`.
/// # Returns
/// True when every step succeeded.
fn gos_issue_repository(case: &mut Case, place: &Place) -> bool {
    std::fs::write(place.root.join("a.txt"), b"a\n").unwrap();
    if !(gos_init(case, place) && gos_track(case, place)) {
        return false;
    }
    let mut command = gos(place, &["i", "init"]);
    case.step("gos", "issue init", &mut command, Expect::Success)
        .ok()
}

/// Run `task list`, `task show` and `verify` of `gos`, and check that they see every task.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of `gos`.
/// * `tasks` - The count of tasks.
/// * `id` - The Gest ID, or a prefix of it, of one task to show.
/// * `description` - Its description.
fn gos_read_tasks(case: &mut Case, place: &Place, tasks: usize, id: &str, description: &str) {
    let mut command = gos(place, &["i", "task", "list", "--json"]);
    let run = case.step("gos", "task list --json", &mut command, Expect::Success);
    let listed = serde_json::from_slice::<Vec<Json>>(&run.stdout).map_or(0, |v| v.len());
    case.check(
        "list-shows-every-task",
        "task list --json lists every task",
        listed == tasks,
        json!({"listed": listed, "expected": tasks}),
    );
    let mut command = gos(place, &["i", "task", "show", id, "--json"]);
    let run = case.step("gos", "task show --json", &mut command, Expect::Success);
    let shown = serde_json::from_slice::<Json>(&run.stdout).ok();
    let same = shown.as_ref().is_some_and(|s| {
        s["id"].as_str().is_some_and(|full| full.starts_with(id))
            && s["description"] == json!(description)
    });
    case.check(
        "show-gives-the-task",
        "task show --json gives the ID and the whole description",
        same,
        json!({"id": id, "description_bytes": description.len()}),
    );
    let run = case.step("gos", "verify", &mut gos_verify(place), Expect::Success);
    // verify counts the project and each task.
    let expected = format!(", {} issues, ", tasks + 1);
    case.check(
        "verify-counts-every-task",
        "verify proves every task and the project",
        run.out().contains(&expected),
        json!({"stdout": run.out(), "expected": expected}),
    );
    case.size("gos", "repository", &place.repo);
}

/// Record that Git has no issue tracker, and check that stock Fossil reads the `gos`
/// repository with its tasks.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of `gos`.
/// * `ready` - Whether `gos` stored the tasks.
fn fossil_reads_tasks(case: &mut Case, place: &Place, ready: bool) {
    case.set("git", "not-applicable", "Git has no issue tracker");
    let id = "stock-fossil-reads-gos";
    let text = "stock Fossil checks the gos repository with its tasks with no error";
    if case.runs("fossil") && ready {
        let (clean, output) = fossil_checks_gos(case, place);
        case.check(
            id,
            text,
            clean,
            json!({"integrity": clean, "output": output}),
        );
    } else if ready {
        case.unchecked(id, text, "not-run", "no Fossil reference");
    } else {
        case.unchecked(id, text, "not-run", "gos stored no tasks");
    }
}

/// Add tickets in a new Fossil repository, as the Fossil side of an issue case. The first
/// `fossil ticket add` runs as one step, and the rest run only if it succeeds.
/// # Arguments
/// * `case` - The case.
/// * `count` - The count of tickets to add.
/// * `comment` - The comment of each ticket.
fn fossil_tickets(case: &mut Case, count: u32, comment: &str) {
    if !case.runs("fossil") {
        return;
    }
    let f = place(&case.dir().join("run"), "fossil", None);
    if !fossil_init(case, &f) {
        return;
    }
    let mut command = fossil(
        &f,
        &["ticket", "add", "title", "Task 0", "comment", comment],
    );
    let run = case.step("fossil", "ticket add 1", &mut command, Expect::Success);
    if !run.ok() {
        let reason = format!(
            "the first fossil ticket add failed ({}), so no other ticket was added",
            run.how()
        );
        case.set("fossil", "blocked", &reason);
        return;
    }
    let mut series = Series::new("ticket add 2 to the last");
    for n in 1..count {
        let title = format!("Task {n}");
        let args = ["ticket", "add", "title", &title, "comment", comment];
        case.series_step(&mut series, &mut fossil(&f, &args), Expect::Success);
    }
    case.series("fossil", series);
    case.size("fossil", "repository", &f.repo);
}

/// Many tasks of 2 KB: create, list, show and verify.
///
/// The full tier creates every task through the CLI. The small tier stores all but the
/// last through the library writer, then creates the last through the CLI.
/// # Arguments
/// * `tier` - The tier: 1,000 tasks in the small tier and 10,000 in the full tier.
fn many_issues(tier: Tier) {
    let count: u32 = if tier == Tier::Small { 1_000 } else { 10_000 };
    let mut case = Case::new(
        "many-issues",
        tier,
        "tasks with a description of 2 KB: task create, task list, task show, verify",
        json!({"tasks": count, "description_bytes": 2048}),
    );
    let description: String = "word ".repeat(410)[..2048].to_owned();
    let g = place(&case.dir().join("run"), "gos", None);
    let mut created = None;
    if gos_issue_repository(&mut case, &g) {
        if tier == Tier::Full {
            let mut series = Series::new("task create 1 to the last but one");
            for n in 0..count - 1 {
                let title = format!("Task {n}");
                let args = ["i", "task", "create", &title, "-d", &description, "-q"];
                case.series_step(&mut series, &mut gos(&g, &args), Expect::Success);
            }
            case.series("gos", series);
        } else {
            library_tasks(&g, 0..count - 1, &description);
            case.notes.push(format!(
                "gos stored tasks 1 to {} through the library writer",
                count - 1
            ));
        }
        let title = format!("Task {}", count - 1);
        let args = ["i", "task", "create", &title, "-d", &description, "-q"];
        let mut command = gos(&g, &args);
        let run = case.step(
            "gos",
            "task create, the last",
            &mut command,
            Expect::Success,
        );
        created = run.ok().then(|| run.out().trim().to_owned());
    }
    let ready = created.is_some();
    match created {
        Some(id) => gos_read_tasks(&mut case, &g, count as usize, &id, &description),
        None => case.unchecked(
            "list-shows-every-task",
            "task list, task show and verify see every task",
            "not-run",
            "gos did not create the tasks",
        ),
    }
    fossil_reads_tasks(&mut case, &g, ready);
    // The pinned Fossil crashes on every ticket add, so the small tier, which every
    // just check runs, does not try one and leaves no core dump.
    if tier == Tier::Small {
        case.notes
            .push("the small tier adds no Fossil ticket".to_owned());
    } else {
        fossil_tickets(&mut case, count, &description);
    }
    case.finish();
}

/// One task with a description of 1 MiB: create, show, list and verify.
///
/// The operating system refuses one argument of 1 MiB, so `task create` reads the
/// description from stdin, as Gest does when `-d` is absent. If the CLI fails, the
/// condition fails, and the case stores the task through the library writer so that
/// it still checks the reads.
/// # Arguments
/// * `tier` - The tier.
fn large_issue(tier: Tier) {
    let mut case = Case::new(
        "large-issue",
        tier,
        "one task with a description of 1 MiB: task create, task show, task list, verify",
        json!({"description_bytes": 1 << 20}),
    );
    let description: String = "word ".repeat(1 << 18)[..1 << 20].to_owned();
    let g = place(&case.dir().join("run"), "gos", None);
    let mut id = None;
    let mut count = 1;
    if gos_issue_repository(&mut case, &g) {
        // The operating system refuses one argument of 1 MiB, so the step gives the
        // description on stdin, with no -d, as for Gest.
        let input = case.dir().join("description.txt");
        std::fs::write(&input, &description).unwrap();
        case.input = Some(input);
        let args = ["i", "task", "create", "Large", "-q"];
        let condition = "cli-creates-the-task";
        // The step must succeed in any case, so that a crash fails gos-commands-succeed;
        // the condition judges only the description that comes back.
        let run = case.step(
            "gos",
            "task create through the CLI, the description on stdin",
            &mut gos(&g, &args),
            Expect::Success,
        );
        let created = run.ok().then(|| run.out().trim().to_owned());
        let mut shown = None;
        if let Some(created) = &created {
            let mut command = gos(&g, &["i", "task", "show", created, "--json"]);
            let show = case.step(
                "gos",
                "task show of the CLI task",
                &mut command,
                Expect::Success,
            );
            shown = serde_json::from_slice::<Json>(&show.stdout)
                .ok()
                .and_then(|task| task["description"].as_str().map(str::to_owned));
        }
        let whole = shown.as_deref() == Some(description.as_str());
        let shown = shown.map(|text| text.len());
        case.check(
            condition,
            "task create of the CLI reads a description of 1 MiB from stdin, and task show gives it back whole",
            whole,
            json!({"exit": run.code, "spawn_error": run.spawn_error, "shown_description_bytes": shown}),
        );
        if whole {
            id = created;
        } else {
            let start = Instant::now();
            library_tasks(&g, 0..1, &description);
            case.notes.push(format!(
                "gos stored the task through the library writer in {:.3} s",
                start.elapsed().as_secs_f64()
            ));
            id = Some(gest_id(0));
            // A CLI task with another description stays in the repository.
            count += usize::from(created.is_some());
        }
    }
    let ready = id.is_some();
    match id {
        Some(id) => gos_read_tasks(&mut case, &g, count, &id, &description),
        None => case.unchecked(
            "list-shows-every-task",
            "task list, task show and verify see the task",
            "not-run",
            "gos made no repository",
        ),
    }
    fossil_reads_tasks(&mut case, &g, ready);
    fossil_tickets(&mut case, 1, &description);
    case.finish();
}

/// How the thread of [`hold_lock`] ended.
struct Held {
    /// True when the signal released the lock, and false when the cap did.
    signalled: bool,
    /// A time at which the lock was still held: the time just before the release.
    until: Instant,
}

/// Hold the write lock of a SQLite repository from another connection, until the caller
/// signals or the cap ends.
/// # Arguments
/// * `repo` - The repository file.
/// * `cap` - The longest time to hold it.
/// # Returns
/// The sender of the signal, and the thread that holds the lock, once it holds it.
/// # Panics
/// Panics with the message of the thread if the thread fails before it holds the lock.
fn hold_lock(
    repo: &Path,
    cap: Duration,
) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<Held>) {
    let repo = repo.to_owned();
    let (ready, wait) = std::sync::mpsc::channel();
    let (release, signal) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let runtime = runtime();
        let database = runtime
            .block_on(libsql::Builder::new_local(&repo).build())
            .unwrap_or_else(|e| panic!("lock holder: cannot open {}: {e}", repo.display()));
        let holder = database
            .connect()
            .unwrap_or_else(|e| panic!("lock holder: cannot connect: {e}"));
        runtime
            .block_on(holder.execute("BEGIN IMMEDIATE", ()))
            .unwrap_or_else(|e| panic!("lock holder: cannot take the lock: {e}"));
        ready.send(()).unwrap();
        // The caller keeps the sender until it joins, so only a signal or the cap ends the wait.
        let signalled = signal.recv_timeout(cap).is_ok();
        let until = Instant::now();
        runtime.block_on(holder.execute("ROLLBACK", ())).unwrap();
        Held { signalled, until }
    });
    if wait.recv().is_err() {
        // The thread ended without the lock. Its own panic says why.
        match holder.join() {
            Err(panic) => std::panic::resume_unwind(panic),
            Ok(_) => panic!("lock holder: ended without the lock"),
        }
    }
    (release, holder)
}

/// The longest time that busy-writer holds the lock while `task list` runs. The lock ends
/// sooner, when `task list` has ended. The cap only stops a hang.
const LIST_LOCK_CAP: Duration = Duration::from_secs(60);

/// A commit that starts while another connection holds the write lock must wait and
/// succeed. A `task list` takes no write lock, so it must succeed without waiting. Fossil
/// meets the same held lock, and Git meets a held `index.lock`.
/// # Arguments
/// * `tier` - The tier: a lock of 3 s in the small tier and 20 s in the full tier.
fn busy_writer(tier: Tier) {
    let hold = Duration::from_secs(if tier == Tier::Small { 3 } else { 20 });
    let mut case = Case::new(
        "busy-writer",
        tier,
        "a write lock held by another connection: commit and task list from a second process",
        json!({"lock_s": hold.as_secs()}),
    );
    let base = case.dir().join("run");
    let g = place(&base, "gos", None);
    if gos_issue_repository(&mut case, &g) {
        for commit in [true, false] {
            let mut command = if commit {
                append(&g.root.join("a.txt"), "changed");
                gos_commit_command(&g, 1)
            } else {
                gos(&g, &["i", "task", "list"])
            };
            let step = if commit {
                "commit behind the lock"
            } else {
                "task list behind the lock"
            };
            // The commit meets a lock that its cap ends. Task list meets a lock that ends only
            // after task list has ended, so it can succeed only if it takes no write lock.
            let cap = if commit { hold } else { LIST_LOCK_CAP };
            let (release, holder) = hold_lock(&g.repo, cap);
            let run = case.step("gos", step, &mut command, Expect::Success);
            // The holder may have ended at its cap already, so a failed send is no error.
            let _ = release.send(());
            let held = holder.join().unwrap();
            if commit {
                // The commit started while the lock was held, and ended after the last time at
                // which it was still held, so it waited. The times come from the start of the
                // commit and the release, so a slow test thread cannot make the wait look short.
                let end = run.start + run.time;
                let spans = run.start <= held.until && end >= held.until;
                let hash = checkin(&run);
                let values = json!({
                    "wall_s": secs(run.time),
                    "lock_s": hold.as_secs(),
                    "started_before_release": run.start <= held.until,
                    "ended_after_release": end >= held.until,
                    "checkin": hash,
                });
                let text =
                    "the command waits for the lock to go, then succeeds and records a check-in";
                let waited = run.ok() && spans && hash.is_some();
                case.check("commit-waits-and-succeeds", text, waited, values);
            } else {
                let signalled = held.signalled;
                let values = json!({"wall_s": secs(run.time), "lock_cap_s": LIST_LOCK_CAP.as_secs(), "lock_held_to_end": signalled});
                let text =
                    "the command takes no write lock, so it succeeds while the lock is still held";
                let free = run.ok() && signalled;
                case.check("task-list-reads-without-waiting", text, free, values);
            }
        }
    }
    if tier == Tier::Small {
        case.set("fossil", "not-run", SMALL_TIER);
        case.set("git", "not-run", SMALL_TIER);
    }
    if case.runs("fossil") {
        let f = place(&base, "fossil", None);
        std::fs::write(f.root.join("a.txt"), b"a\n").unwrap();
        if fossil_init(&mut case, &f) {
            let mut command = fossil(&f, &["add", "a.txt"]);
            case.step("fossil", "add", &mut command, Expect::Success);
            let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "save"]);
            // The sender stays alive and sends nothing, so the cap ends the lock.
            let (_release, holder) = hold_lock(&f.repo, hold);
            // Fossil does not wait for a held lock. It refuses with status 1.
            let name = "commit behind the lock";
            let run = case.step("fossil", name, &mut command, Expect::Exit(1));
            holder.join().unwrap();
            case.notes.push(format!(
                "fossil commit behind the lock: {} after {:.3} s",
                run.how(),
                run.time.as_secs_f64()
            ));
        }
    }
    if case.runs("git") {
        let p = place(&base, "git", None);
        std::fs::write(p.root.join("a.txt"), b"a\n").unwrap();
        if git_init(&mut case, &p) {
            let mut command = git(&p, &["add", "-A"]);
            case.step("git", "add", &mut command, Expect::Success);
            let lock = p.repo.join("index.lock");
            std::fs::write(&lock, b"").unwrap();
            let mut command = git(&p, &["commit", "-q", "-m", "save"]);
            // Git does not wait for `index.lock`. It refuses with status 128.
            let name = "commit with index.lock present";
            let run = case.step("git", name, &mut command, Expect::Exit(128));
            std::fs::remove_file(&lock).unwrap();
            case.notes.push(format!(
                "git commit with index.lock present: {} after {:.3} s",
                run.how(),
                run.time.as_secs_f64()
            ));
        }
    }
    case.finish();
}

/// A sparse file one byte over the ceiling is refused by `add`, which changes no byte.
/// Fossil and Git have no ceiling of their own, so they do not run.
fn file_over_the_ceiling() {
    let mut case = Case::new(
        "file-over-ceiling",
        Tier::Full,
        "a sparse file of 2,147,418,110 bytes: add",
        json!({"file_bytes": CEILING + 1}),
    );
    case.set(
        "fossil",
        "not-applicable",
        "the case checks the ceiling of gos; docs/cli.md gives Fossil's",
    );
    case.set(
        "git",
        "not-applicable",
        "Git has no ceiling on the size of a file",
    );
    let g = place(&case.dir().join("run"), "gos", None);
    std::fs::File::create(g.root.join("big.bin"))
        .unwrap()
        .set_len(CEILING + 1)
        .unwrap();
    if gos_init(&mut case, &g) {
        let before = repository_contents(&g.repo);
        let mut command = gos_v(&g, &["add", "--path", "big.bin"]);
        let run = case.step("gos", "add of the file", &mut command, Expect::Exit(1));
        let message = "the file \"big.bin\" has 2147418110 bytes, more than the 2147418109 bytes that one file may have";
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        let same = repository_contents(&g.repo) == before;
        case.check(
            "add-refuses-and-changes-no-byte",
            "add refuses the file with its size and the ceiling, and changes no byte of the repository, its write-ahead log or its journal",
            stderr.trim_end() == message && same,
            json!({"stderr": stderr, "unchanged": same}),
        );
    }
    case.finish();
}

/// A sparse file of exactly the ceiling commits and verifies in `gos`, and stock Fossil
/// reads it back.
fn file_at_the_ceiling() {
    let mut case = Case::new(
        "file-at-ceiling",
        Tier::Full,
        "a sparse file of 2,147,418,109 bytes: add, scope, commit, verify, and fossil test-integrity",
        json!({"file_bytes": CEILING}),
    );
    case.set(
        "git",
        "not-applicable",
        "Git has no ceiling on the size of a file",
    );
    let tree = case.dir().join("tree");
    std::fs::create_dir(&tree).unwrap();
    std::fs::File::create(tree.join("big.bin"))
        .unwrap()
        .set_len(CEILING)
        .unwrap();
    let g = place(&case.dir().join("run"), "gos", Some(&tree));
    let mut kept = false;
    if gos_init(&mut case, &g) && gos_track(&mut case, &g) {
        let commit = gos_commit(&mut case, &g, "commit", 1);
        let verify = case.step("gos", "verify", &mut gos_verify(&g), Expect::Success);
        kept = commit.ok() && verify.ok();
    }
    let id = "stock-fossil-reads-gos";
    let text = "stock Fossil checks the gos repository with the file at the ceiling with no error";
    if case.runs("fossil") && kept {
        let (clean, output) = fossil_checks_gos(&mut case, &g);
        case.check(
            id,
            text,
            clean,
            json!({"integrity": clean, "output": output}),
        );
    } else if kept {
        case.unchecked(id, text, "not-run", "no Fossil reference");
    } else {
        case.unchecked(id, text, "not-run", "gos did not store the file");
    }
    case.finish();
}

/// Give the date of a `gos` command, as `--date-override` reads it.
/// # Arguments
/// * `seconds` - Seconds after 2026-11-21T00:00:00, below one day.
/// # Returns
/// The date.
fn gos_date(seconds: u32) -> String {
    commit_verb(seconds).pop().unwrap()
}

/// Count the rows that one query gives in a repository.
/// # Arguments
/// * `repo` - A `gos` or Fossil repository.
/// * `query` - A query that gives one integer.
/// # Returns
/// The integer.
fn count_of(repo: &Path, query: &str) -> i64 {
    runtime().block_on(async {
        let db = libsql::Builder::new_local(repo).build().await.unwrap();
        let conn = db.connect().unwrap();
        let mut rows = conn.query(query, ()).await.unwrap();
        let row = rows.next().await.unwrap().unwrap();
        match row.get_value(0).unwrap() {
            libsql::Value::Integer(count) => count,
            other => panic!("count {other:?}"),
        }
    })
}

/// Give the name of the branch or the tag of one round of many-branches.
/// # Arguments
/// * `kind` - `br` for a branch, `tg` for a tag.
/// * `round` - The round, from 1.
/// # Returns
/// The name, such as `br-0001`.
fn round_name(kind: &str, round: u32) -> String {
    format!("{kind}-{round:04}")
}

/// Compare the time of one `gos` step with 2 times the time of the same Fossil step.
/// # Arguments
/// * `case` - The case.
/// * `id` - The name of the condition.
/// * `what` - What the step does, for the text of the condition.
/// * `times` - The time of the gos step and of the Fossil step, when each ran.
fn within_2x_fossil(case: &mut Case, id: &str, what: &str, times: (Option<f64>, Option<f64>)) {
    let (g, f) = times;
    case.check_time(
        id,
        &format!("{what} in gos takes no longer than 2 times the same step in Fossil"),
        g.zip(f).map(|(g, f)| (g, 2.0 * f)),
        "the step of gos or of Fossil did not run or failed",
        json!({
            "gos_s": g.map(round),
            "fossil_s": f.map(round),
            "ratio": g.zip(f).map(|(g, f)| g / f),
            "limit": 2.0,
        }),
    );
}

/// The time of a step that succeeded.
/// # Arguments
/// * `run` - The step.
/// # Returns
/// The seconds, or `None` for a step that failed.
fn time_of(run: &Run) -> Option<f64> {
    run.ok().then_some(run.time.as_secs_f64())
}

/// Many branches and tags on a history of one-file check-ins, against the same history in
/// Fossil and against one line of the same length in `gos`.
///
/// Each round makes a check-in on `trunk`, a new branch from the tip of `trunk` with
/// `branch new`, and a tag on that tip. The branch of an odd round is private, and of an
/// even round shared, and every tag is shared. The first round commits every file. So
/// the history holds 2 check-ins for each round. The case then lists the branches and the
/// tags, updates to a shared branch from the middle of the history, makes five commits
/// on it, goes back one version and returns with a plain update, and verifies.
///
/// A second `gos` repository holds the same count of check-ins on one line, from the
/// library writer, and then five commits through the CLI. The full tier compares the
/// commits on the branch with those on the one line, and `verify` of both. Fossil makes
/// the same rounds with `commit`, `branch new` and `tag add`. Git has no part.
/// # Arguments
/// * `tier` - The tier: 25 rounds in the small tier, and 1,000 in the full tier.
#[allow(
    clippy::too_many_lines,
    reason = "one case runs both gos repositories and Fossil, in the order of its record"
)]
fn many_branches(tier: Tier) {
    let rounds: u32 = if tier == Tier::Small { 25 } else { 1_000 };
    let checkins = 2 * rounds;
    let mut case = Case::new(
        "many-branches",
        tier,
        "rounds of a one-file commit on trunk, a branch new from its tip and a tag on it, on a tree of 100 files of 2,000 bytes; then branch list -a, tag list, an update to a branch, five commits on it, a plain update and verify, beside one line of as many check-ins",
        json!({"rounds": rounds, "checkins": checkins, "branches": rounds, "tags": rounds, "files": 100, "file_bytes": 2000}),
    );
    case.set(
        "git",
        "not-applicable",
        "the case compares branches and tags with Fossil",
    );
    let tree = case.dir().join("tree");
    let names: Vec<String> = (0..100).map(|n| format!("f{n:03}.txt")).collect();
    for name in &names {
        text_file(&tree.join(name), 2000, name);
    }
    let base = case.dir().join("run");
    // A shared branch from the middle of the history.
    let middle = rounds / 2 / 2 * 2;
    let branch = round_name("br", middle);
    // The seconds of the five commits on the branch, after every round.
    let after = 3 * rounds + 10;
    let changed = |k: u32| &names[usize::try_from(k % 100).unwrap()];
    let (mut list_g, mut tags_g, mut update_g, mut plain_g) = (None, None, None, None);
    let (mut branch_commits, mut line_commits) = (None, None);
    let (mut verify_g, mut verify_line) = (None, None);
    let (mut branch_lines, mut tag_lines) = (None, None);
    let g = place(&base, "gos", Some(&tree));
    if gos_init(&mut case, &g) && gos_track_in(&mut case, &g, "shared") {
        gos_commit_in(&mut case, &g, "round 1 commit, every file", 3, "shared");
        let mut commits = Series::new("commit on trunk of rounds 2 to the last, one file each");
        let mut branches = Series::new("branch new of each round, private when odd");
        let mut tags = Series::new("tag add --scope shared of each round");
        for k in 1..=rounds {
            if k > 1 {
                append(&g.root.join(changed(k)), &format!("round {k}"));
                let mut command = gos_commit_command_in(&g, 3 * k, "shared");
                case.series_step(&mut commits, &mut command, Expect::Success);
            }
            let name = round_name("br", k);
            let date = gos_date(3 * k + 1);
            let scope = if k % 2 == 1 { "private" } else { "shared" };
            let mut command = gos_v(
                &g,
                &[
                    "branch",
                    "new",
                    "--user",
                    "tester",
                    "--date-override",
                    &date,
                    "--scope",
                    scope,
                    &name,
                    "trunk",
                ],
            );
            case.series_step(&mut branches, &mut command, Expect::Success);
            let tag = round_name("tg", k);
            let date = gos_date(3 * k + 2);
            let mut command = gos_v(
                &g,
                &[
                    "tag",
                    "add",
                    "--user",
                    "tester",
                    "--date-override",
                    &date,
                    "--scope",
                    "shared",
                    &tag,
                    "trunk",
                ],
            );
            case.series_step(&mut tags, &mut command, Expect::Success);
        }
        case.series("gos", commits);
        case.series("gos", branches);
        case.series("gos", tags);
        let run = case.step(
            "gos",
            "branch list -a",
            &mut gos_v(&g, &["branch", "list", "-a"]),
            Expect::Success,
        );
        list_g = time_of(&run);
        branch_lines = Some(run.out().lines().count());
        let run = case.step(
            "gos",
            "tag list",
            &mut gos_v(&g, &["tag", "list"]),
            Expect::Success,
        );
        tags_g = time_of(&run);
        tag_lines = Some(run.out().lines().count());
        let run = case.step(
            "gos",
            "update to a shared branch from the middle",
            &mut gos_v(&g, &["update", &branch]),
            Expect::Success,
        );
        update_g = time_of(&run);
        let mut times = Vec::new();
        for n in 0..EDITS {
            append(&g.root.join(&names[0]), "on the branch");
            let name = format!("commit on the branch, {} of {EDITS}", n + 1);
            let run = gos_commit_in(&mut case, &g, &name, after + n, "shared");
            times.extend(time_of(&run));
        }
        branch_commits = (times.len() == EDITS as usize)
            .then(|| median(&times))
            .flatten();
        case.step(
            "gos",
            "update prev",
            &mut gos_v(&g, &["update", "prev"]),
            Expect::Success,
        );
        let run = case.step(
            "gos",
            "plain update",
            &mut gos_v(&g, &["update"]),
            Expect::Success,
        );
        plain_g = time_of(&run);
        let run = case.step(
            "gos",
            "branch current",
            &mut gos_v(&g, &["branch", "current"]),
            Expect::Success,
        );
        let tip = count_of(
            &g.repo,
            &format!(
                "SELECT count(*) FROM g_checkout c JOIN blob b ON b.uuid=c.shared_head JOIN leaf l ON l.rid=b.rid JOIN tagxref x ON x.rid=b.rid AND x.tagtype>0 AND x.value='{branch}' JOIN tag t ON t.tagid=x.tagid AND t.tagname='branch'"
            ),
        );
        case.check(
            "plain-update-returns-to-the-tip-of-the-branch",
            "after the update to the branch, five commits and an update to prev, a plain update stays on the branch and returns to its leaf",
            run.out().trim_end() == branch && tip == 1,
            json!({"branch_current": run.out(), "expected": branch, "at_the_leaf": tip == 1}),
        );
        let run = case.step("gos", "verify", &mut gos_verify(&g), Expect::Success);
        verify_g = time_of(&run);
        let expected = format!("verified: {} check-ins, ", checkins + EDITS);
        case.check(
            "verify-counts-every-check-in",
            "verify proves every check-in of the branches and of trunk",
            run.out().starts_with(&expected),
            json!({"stdout": run.out(), "expected_start": expected}),
        );
        case.size("gos", "repository", &g.repo);
    }
    std::fs::remove_dir_all(&g.home).unwrap();
    // One line of as many check-ins, from the library writer, then five CLI commits.
    let l = place(&base, "gos-line", Some(&tree));
    if gos_init(&mut case, &l) && gos_track_in(&mut case, &l, "shared") {
        gos_commit_in(&mut case, &l, "one line: commit 1, every file", 1, "shared");
        let changes: Vec<(usize, u32)> = (2..=checkins)
            .map(|k| (usize::try_from(k % 100).unwrap(), k))
            .collect();
        library_commits(&l, &names, &changes, PathScope::Shared);
        case.notes.push(format!(
            "gos made the check-ins 2 to {checkins} of the one line through the library writer"
        ));
        let mut times = Vec::new();
        for n in 0..EDITS {
            append(&l.root.join(&names[0]), "on the line");
            let name = format!("one line: commit, {} of {EDITS}", n + 1);
            let run = gos_commit_in(&mut case, &l, &name, after + n, "shared");
            times.extend(time_of(&run));
        }
        line_commits = (times.len() == EDITS as usize)
            .then(|| median(&times))
            .flatten();
        let run = case.step(
            "gos",
            "one line: verify",
            &mut gos_verify(&l),
            Expect::Success,
        );
        verify_line = time_of(&run);
        let expected = format!("verified: {} check-ins, ", checkins + EDITS);
        case.check(
            "one-line-verify-counts-every-check-in",
            "verify proves every check-in of the one line",
            run.out().starts_with(&expected),
            json!({"stdout": run.out(), "expected_start": expected}),
        );
        case.size("gos", "one-line repository", &l.repo);
    }
    std::fs::remove_dir_all(&l.home).unwrap();
    let (mut list_f, mut tags_f, mut update_f, mut plain_f) = (None, None, None, None);
    let (mut branch_lines_f, mut tag_lines_f) = (None, None);
    if tier == Tier::Small {
        case.set("fossil", "not-run", SMALL_TIER);
    }
    if case.runs("fossil") {
        let f = place(&base, "fossil", Some(&tree));
        if fossil_init(&mut case, &f) {
            case.step(
                "fossil",
                "add",
                &mut fossil(&f, &["add", "."]),
                Expect::Success,
            );
            let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "save"]);
            case.step(
                "fossil",
                "round 1 commit, every file",
                &mut command,
                Expect::Success,
            );
            let mut commits = Series::new("commit on trunk of rounds 2 to the last, one file each");
            let mut branches = Series::new("branch new of each round, private when odd");
            let mut tags = Series::new("tag add of each round");
            for k in 1..=rounds {
                if k > 1 {
                    append(&f.root.join(changed(k)), &format!("round {k}"));
                    let message = format!("round {k}");
                    let mut command = fossil(&f, &["commit", "--no-warnings", "-m", &message]);
                    case.series_step(&mut commits, &mut command, Expect::Success);
                }
                let name = round_name("br", k);
                let mut args = vec!["branch", "new", &name, "trunk"];
                if k % 2 == 1 {
                    args.push("--private");
                }
                case.series_step(&mut branches, &mut fossil(&f, &args), Expect::Success);
                let tag = round_name("tg", k);
                let mut command = fossil(&f, &["tag", "add", &tag, "trunk"]);
                case.series_step(&mut tags, &mut command, Expect::Success);
            }
            case.series("fossil", commits);
            case.series("fossil", branches);
            case.series("fossil", tags);
            let mut command = fossil(&f, &["branch", "list", "-a"]);
            let run = case.step("fossil", "branch list -a", &mut command, Expect::Success);
            list_f = time_of(&run);
            branch_lines_f = Some(run.out().lines().count());
            let run = case.step(
                "fossil",
                "tag list",
                &mut fossil(&f, &["tag", "list"]),
                Expect::Success,
            );
            tags_f = time_of(&run);
            tag_lines_f = Some(run.out().lines().count());
            let mut command = fossil(&f, &["update", &branch]);
            let run = case.step(
                "fossil",
                "update to a shared branch from the middle",
                &mut command,
                Expect::Success,
            );
            update_f = time_of(&run);
            for n in 0..EDITS {
                append(&f.root.join(&names[0]), "on the branch");
                let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "branch"]);
                let name = format!("commit on the branch, {} of {EDITS}", n + 1);
                case.step("fossil", &name, &mut command, Expect::Success);
            }
            case.step(
                "fossil",
                "update prev",
                &mut fossil(&f, &["update", "prev"]),
                Expect::Success,
            );
            let run = case.step(
                "fossil",
                "plain update",
                &mut fossil(&f, &["update"]),
                Expect::Success,
            );
            plain_f = time_of(&run);
            let mut command = fossil(&f, &["test-integrity"]);
            case.step("fossil", "test-integrity", &mut command, Expect::Success);
            case.size("fossil", "repository", &f.repo);
        }
        std::fs::remove_dir_all(&f.home).unwrap();
    }
    // trunk and each branch, and in tag list also each tag.
    let wanted = (rounds as usize + 1, 2 * rounds as usize + 1);
    case.check(
        "lists-name-every-branch-and-tag",
        "branch list -a lists trunk and each branch, and tag list each branch and tag name, as many lines as in Fossil when it ran",
        branch_lines == Some(wanted.0)
            && tag_lines == Some(wanted.1)
            && branch_lines_f.is_none_or(|n| n == wanted.0)
            && tag_lines_f.is_none_or(|n| n == wanted.1),
        json!({
            "gos_branch_lines": branch_lines,
            "gos_tag_lines": tag_lines,
            "fossil_branch_lines": branch_lines_f,
            "fossil_tag_lines": tag_lines_f,
            "expected": [wanted.0, wanted.1],
        }),
    );
    within_2x_fossil(
        &mut case,
        "branch-list-within-2x-fossil",
        "branch list -a",
        (list_g, list_f),
    );
    within_2x_fossil(
        &mut case,
        "tag-list-within-2x-fossil",
        "tag list",
        (tags_g, tags_f),
    );
    within_2x_fossil(
        &mut case,
        "update-to-a-branch-within-2x-fossil",
        "the update to a branch by its name",
        (update_g, update_f),
    );
    within_2x_fossil(
        &mut case,
        "plain-update-within-2x-fossil",
        "the plain update back to the leaf of the branch",
        (plain_g, plain_f),
    );
    case.check_time(
        "branch-commit-within-1.2x-one-line",
        "the median gos commit on a branch among the others takes no longer than 1.2 times the median gos commit on one line of as many check-ins",
        branch_commits.zip(line_commits).map(|(b, l)| (b, 1.2 * l)),
        "the commits on the branch or on the one line did not run or failed",
        json!({
            "branch_median_s": branch_commits.map(round),
            "one_line_median_s": line_commits.map(round),
            "ratio": branch_commits.zip(line_commits).map(|(b, l)| b / l),
            "limit": 1.2,
        }),
    );
    case.check_time(
        "verify-within-2x-one-line",
        "verify of the history with the branches and tags takes no longer than 2 times verify of the one line",
        verify_g.zip(verify_line).map(|(g, l)| (g, 2.0 * l)),
        "a verify did not run or failed",
        json!({
            "verify_s": verify_g.map(round),
            "one_line_verify_s": verify_line.map(round),
            "ratio": verify_g.zip(verify_line).map(|(g, l)| g / l),
            "limit": 2.0,
        }),
    );
    case.finish();
}

/// A branch of a large tree: `branch new` from a shared check-in of many files, a commit
/// on the branch, and the updates between the branch and `trunk`.
///
/// `gos` tracks every file in the shared scope and records them in one shared commit. It
/// then makes the shared branch `big` from the tip of `trunk`, updates to it, changes one
/// line, commits on the branch, updates to `trunk` and back to `big`. Fossil runs the same
/// steps. Git has no part.
/// # Arguments
/// * `tier` - The tier: 2,000 files in the small tier, and 20,000 in the full tier.
#[allow(
    clippy::too_many_lines,
    reason = "one case runs gos and Fossil, in the order of its record"
)]
fn branch_of_a_large_tree(tier: Tier) {
    let count = if tier == Tier::Small { 2_000 } else { 20_000 };
    let mut case = Case::new(
        "branch-large-tree",
        tier,
        "files of 1 KB in one shared commit, then branch new from it, an update to the branch, a commit of one changed line on it, an update to trunk and back, and verify",
        json!({"files": count, "file_bytes": 1024}),
    );
    case.set(
        "git",
        "not-applicable",
        "the case compares branches with Fossil",
    );
    let tree = case.dir().join("tree");
    let path = |n: usize| format!("a{:02}/b{:02}/f{n:05}.txt", n / 1000, (n / 50) % 20);
    for n in 0..count {
        text_file(&tree.join(path(n)), 1024, &format!("file {n}"));
    }
    let changed = path(count / 2);
    let base = case.dir().join("run");
    let (mut new_g, mut new_f) = (None, None);
    let (mut moves_g, mut moves_f) = (None, None);
    let g = place(&base, "gos", Some(&tree));
    if gos_init(&mut case, &g) && gos_track_in(&mut case, &g, "shared") {
        gos_commit_in(&mut case, &g, "shared commit of every file", 1, "shared");
        let before = count_of(&g.repo, "SELECT count(*) FROM blob");
        let date = gos_date(2);
        let mut command = gos_v(
            &g,
            &[
                "branch",
                "new",
                "--user",
                "tester",
                "--date-override",
                &date,
                "--scope",
                "shared",
                "big",
                "trunk",
            ],
        );
        let run = case.step("gos", "branch new", &mut command, Expect::Success);
        new_g = time_of(&run);
        let hash = run
            .out()
            .trim_end()
            .strip_prefix("New branch: ")
            .map(str::to_owned);
        let after = count_of(&g.repo, "SELECT count(*) FROM blob");
        let state = hash.as_deref().and_then(|hash| blob_state(&g.repo, hash));
        case.check(
            "branch-new-holds-one-manifest",
            "branch new adds one artifact, the manifest of the branch, public and stored in full",
            after - before == 1 && state == Some((None, false)),
            json!({"new_blobs": after - before, "hash": hash, "delta_source_and_private": state}),
        );
        let mut command = gos_v(&g, &["update", "big"]);
        case.step("gos", "update to the branch", &mut command, Expect::Success);
        append(&g.root.join(&changed), "on the branch");
        let edited = std::fs::read(g.root.join(&changed)).unwrap();
        gos_commit_in(&mut case, &g, "commit on the branch", 3, "shared");
        let mut command = gos_v(&g, &["update", "trunk"]);
        let back = case.step("gos", "update to trunk", &mut command, Expect::Success);
        let on_trunk = std::fs::read(g.root.join(&changed)).unwrap();
        let mut command = gos_v(&g, &["update", "big"]);
        let again = case.step(
            "gos",
            "update to the branch again",
            &mut command,
            Expect::Success,
        );
        let on_branch = std::fs::read(g.root.join(&changed)).unwrap();
        moves_g = time_of(&back).zip(time_of(&again)).map(|(a, b)| a + b);
        case.check(
            "updates-write-the-file-of-each-branch",
            "the update to trunk takes the changed line out of the file, and the update to the branch puts it back",
            on_branch == edited && on_trunk.len() + "on the branch\n".len() == edited.len(),
            json!({"edited_bytes": edited.len(), "on_trunk_bytes": on_trunk.len(), "on_branch_bytes": on_branch.len()}),
        );
        let run = case.step("gos", "verify", &mut gos_verify(&g), Expect::Success);
        case.check(
            "verify-counts-every-check-in",
            "verify proves the commit, the branch and the commit on it",
            run.out().starts_with("verified: 3 check-ins, "),
            json!({"stdout": run.out()}),
        );
        case.size("gos", "repository", &g.repo);
    }
    std::fs::remove_dir_all(&g.home).unwrap();
    if tier == Tier::Small {
        case.set("fossil", "not-run", SMALL_TIER);
    }
    if case.runs("fossil") {
        let f = place(&base, "fossil", Some(&tree));
        if fossil_init(&mut case, &f) {
            case.step(
                "fossil",
                "add",
                &mut fossil(&f, &["add", "."]),
                Expect::Success,
            );
            let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "save"]);
            case.step(
                "fossil",
                "commit of every file",
                &mut command,
                Expect::Success,
            );
            let mut command = fossil(&f, &["branch", "new", "big", "trunk"]);
            let run = case.step("fossil", "branch new", &mut command, Expect::Success);
            new_f = time_of(&run);
            let mut command = fossil(&f, &["update", "big"]);
            case.step(
                "fossil",
                "update to the branch",
                &mut command,
                Expect::Success,
            );
            append(&f.root.join(&changed), "on the branch");
            let mut command = fossil(&f, &["commit", "--no-warnings", "-m", "branch"]);
            case.step(
                "fossil",
                "commit on the branch",
                &mut command,
                Expect::Success,
            );
            let mut command = fossil(&f, &["update", "trunk"]);
            let back = case.step("fossil", "update to trunk", &mut command, Expect::Success);
            let mut command = fossil(&f, &["update", "big"]);
            let again = case.step(
                "fossil",
                "update to the branch again",
                &mut command,
                Expect::Success,
            );
            moves_f = time_of(&back).zip(time_of(&again)).map(|(a, b)| a + b);
            let mut command = fossil(&f, &["test-integrity"]);
            case.step("fossil", "test-integrity", &mut command, Expect::Success);
            case.size("fossil", "repository", &f.repo);
        }
        std::fs::remove_dir_all(&f.home).unwrap();
    }
    within_2x_fossil(
        &mut case,
        "branch-new-within-2x-fossil",
        "branch new",
        (new_g, new_f),
    );
    within_2x_fossil(
        &mut case,
        "updates-between-branches-within-2x-fossil",
        "the update to trunk and the update back to the branch",
        (moves_g, moves_f),
    );
    case.finish();
}

#[test]
/// The small tier: 2,000 files of 1 KB in `gos`.
fn small_many_files() {
    many_files(Tier::Small);
}

#[test]
/// The small tier: one random file of 10,000,000 bytes in `gos`, with its peak memory.
fn small_large_file() {
    large_file(Tier::Small, "large-file", 10_000_000, 0);
}

#[test]
/// The small tier: 2,000 shared files beside 100 private ones in `gos`.
fn small_shared_commit() {
    shared_commit(Tier::Small);
}

#[test]
/// The small tier: the publication of a private file of 10,000,000 bytes in `gos`, and the
/// Fossil read of its repository.
fn small_publication() {
    publication(Tier::Small);
}

#[test]
/// The small tier: 100 shared and 100 private check-ins in `gos`, the last ones through the
/// CLI, and a stock clone.
fn small_long_history_shared() {
    long_history(Tier::Small, History::Shared);
}

#[test]
/// The small tier: 200 check-ins in `gos`, the last one through the CLI.
fn small_long_history() {
    long_history(Tier::Small, History::Private);
}

#[test]
/// The small tier: the delta case in `gos`, and the Fossil read of its repository.
fn small_deltas() {
    deltas(Tier::Small);
}

#[test]
/// The small tier: 1,000 tasks in `gos`, the last one through the CLI.
fn small_many_issues() {
    many_issues(Tier::Small);
}

#[test]
/// The small tier: a lock held for 3 s.
fn small_busy_writer() {
    busy_writer(Tier::Small);
}

#[test]
#[ignore = "capacity run; run just capacity"]
/// The full tier: the source tree of Gossil.
fn full_own_source() {
    own_source(Tier::Full);
}

#[test]
/// The small tier: 25 rounds of a commit, a branch and a tag in `gos`.
fn small_many_branches() {
    many_branches(Tier::Small);
}

#[test]
/// The small tier: a branch of 2,000 files in `gos`.
fn small_branch_of_a_large_tree() {
    branch_of_a_large_tree(Tier::Small);
}

#[test]
#[ignore = "capacity run; run just capacity"]
/// The full tier: 1,000 rounds of a commit, a branch and a tag.
fn full_many_branches() {
    many_branches(Tier::Full);
}

#[test]
#[ignore = "capacity run; run just capacity"]
/// The full tier: a branch of 20,000 files.
fn full_branch_of_a_large_tree() {
    branch_of_a_large_tree(Tier::Full);
}

#[test]
#[ignore = "capacity run; run just capacity"]
/// The full tier: 20,000 files of 1 KB.
fn full_many_files() {
    many_files(Tier::Full);
}

#[test]
#[ignore = "capacity run; run just capacity"]
/// The full tier: 100,000,000 random bytes and a text file of 10,000,000 bytes.
fn full_large_file() {
    large_file(Tier::Full, "large-file", 100_000_000, 10_000_000);
}

#[test]
#[ignore = "capacity run; run just capacity"]
/// The full tier: 5,000 check-ins of a tree of 100 files.
fn full_long_history() {
    long_history(Tier::Full, History::Private);
}

#[test]
#[ignore = "capacity run; run just capacity"]
/// The full tier: 20,000 shared files beside 1,000 private ones.
fn full_shared_commit() {
    shared_commit(Tier::Full);
}

#[test]
#[ignore = "capacity run; run just capacity"]
/// The full tier: the publication of a private file of 100,000,000 bytes.
fn full_publication() {
    publication(Tier::Full);
}

#[test]
#[ignore = "capacity run; run just capacity"]
/// The full tier: 2,000 shared and 2,000 private check-ins of a tree of 100 files.
fn full_long_history_shared() {
    long_history(Tier::Full, History::Shared);
}

#[test]
#[ignore = "capacity run; run just capacity"]
/// The full tier: two versions of 200,000 bytes.
fn full_deltas() {
    deltas(Tier::Full);
}

#[test]
#[ignore = "capacity run; run just capacity"]
/// The full tier: 10,000 tasks of 2 KB.
fn full_many_issues() {
    many_issues(Tier::Full);
}

#[test]
#[ignore = "capacity run; run just capacity"]
/// The full tier: one task of 1 MiB.
fn full_large_issue() {
    large_issue(Tier::Full);
}

#[test]
#[ignore = "capacity run; run just capacity"]
/// The full tier: a lock held for 20 s.
fn full_busy_writer() {
    busy_writer(Tier::Full);
}

#[test]
#[ignore = "capacity run; run just capacity"]
/// The full tier: a file one byte over the ceiling.
fn full_file_over_the_ceiling() {
    file_over_the_ceiling();
}

#[test]
#[ignore = "capacity run of a minute and 3 GB of memory; run just capacity"]
/// The full tier: a file at the ceiling, which stock Fossil reads.
fn full_file_at_the_ceiling() {
    file_at_the_ceiling();
}

#[test]
#[ignore = "capacity run of several minutes and gigabytes of memory; run by hand"]
/// By hand: a random file of 999,000,000 bytes, whose envelope is just under the stored ceiling.
fn by_hand_random_file_of_999_mb() {
    large_file(Tier::Full, "large-file-999mb", 999_000_000, 0);
}

#[test]
/// A condition that the expected failures of a case list gives `fail-expected` when it
/// fails, and `unexpected-pass`, which fails the case, when it holds. A condition that
/// the list does not name gives `fail`. The test gives the case its own list, so it
/// does not depend on a line of [`EXPECTED_FAILURES`]. It also checks that a new case
/// starts from that list.
fn expected_failures_flip_to_unexpected_pass() {
    let status = |case: &Case| case.conditions.last().unwrap()["status"].clone();
    let (mut case, _records) = harness_case("large-issue");
    assert!(std::ptr::eq(case.expected, EXPECTED_FAILURES));
    case.expected = &[("large-issue/listed", "a feature of this test")];
    case.finished = true;
    case.check("listed", "listed", false, json!({}));
    assert_eq!(status(&case), "fail-expected");
    assert_eq!(
        case.conditions.last().unwrap()["missing_feature"],
        "a feature of this test"
    );
    assert_eq!(case.result(), "fail-expected");
    case.check("listed", "listed", true, json!({}));
    assert_eq!(status(&case), "unexpected-pass");
    assert_eq!(case.result(), "fail");
    // The list names a condition of one case only.
    let (mut case, _records) = harness_case("deltas");
    case.expected = &[("large-issue/listed", "a feature of this test")];
    case.finished = true;
    case.check("listed", "same name, other case", false, json!({}));
    assert_eq!(status(&case), "fail");
    case.conditions.clear();
    case.check("not-listed", "unlisted", false, json!({}));
    assert_eq!(status(&case), "fail");
    assert_eq!(case.result(), "fail");
    case.conditions.clear();
    case.check("not-listed", "unlisted", true, json!({}));
    assert_eq!(case.result(), "pass");
}

#[test]
/// An absent or blocked Fossil makes a case `incomplete`, and a Fossil that the small tier
/// leaves out, or that does not apply, adds no condition.
fn an_absent_reference_tool_makes_the_case_incomplete() {
    for (status, reason, result) in [
        ("not-run", "no Fossil reference", "incomplete"),
        (
            "blocked",
            "the first fossil ticket add failed",
            "incomplete",
        ),
        ("not-run", SMALL_TIER, "pass"),
        ("not-applicable", "Fossil has no such limit", "pass"),
    ] {
        let (mut case, _records) = harness_case("busy-writer");
        case.finished = true;
        case.set("fossil", status, reason);
        case.set("git", "not-applicable", "not used");
        case.reference_conditions();
        assert_eq!(case.result(), result, "{status}: {reason}");
    }
}

#[test]
/// A record keeps a command of at most 40 words whole, and keeps the first 30 words of a
/// longer one, with a last word that counts the rest.
fn a_long_command_keeps_its_first_30_words() {
    let (mut case, _records) = harness_case("busy-writer");
    case.finished = true;
    let words = |count: usize| {
        let mut command = Command::new("prog");
        command.args((1..count).map(|n| format!("w{n}")));
        case.words(&command).as_array().unwrap().clone()
    };
    assert_eq!(words(40).len(), 40);
    assert_eq!(words(40)[39], "w39");
    let cut = words(41);
    assert_eq!(cut.len(), 31);
    assert_eq!(cut[30], "... (11 more arguments)");
    let cut = words(45);
    assert_eq!(cut.len(), 31);
    assert_eq!(cut[0], "prog");
    assert_eq!(cut[29], "w29");
    assert_eq!(cut[30], "... (15 more arguments)");
}

/// Start a case of the harness tests, whose record goes to a folder of its own.
/// # Arguments
/// * `id` - The name of the case.
/// # Returns
/// The case and the folder of its record.
fn harness_case(id: &'static str) -> (Case, tempfile::TempDir) {
    let records = tempfile::tempdir().unwrap();
    let mut case = Case::new(id, Tier::Small, "harness", json!({}));
    case.records = (records.path().to_path_buf(), true);
    (case, records)
}

/// Read the record that a harness case wrote.
/// # Arguments
/// * `records` - The folder of the record.
/// * `id` - The name of the case.
/// # Returns
/// The record.
fn read_record(records: &tempfile::TempDir, id: &str) -> Json {
    let text = std::fs::read_to_string(records.path().join(format!("{id}.json"))).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Give the status of one condition of a record.
/// # Arguments
/// * `record` - The record.
/// * `id` - The name of the condition.
/// # Returns
/// The status.
fn condition_status(record: &Json, id: &str) -> String {
    record["conditions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .and_then(|c| c["status"].as_str())
        .unwrap_or("absent")
        .to_owned()
}

#[test]
/// A condition that did not run makes the case `incomplete`, even beside an expected failure,
/// because it may hide a failure that nobody expects.
fn incomplete_ranks_above_an_expected_failure() {
    let (mut case, _records) = harness_case("harness-order");
    case.expected = &[("harness-order/listed", "a feature of this test")];
    case.finished = true;
    case.check("listed", "listed", false, json!({}));
    assert_eq!(case.result(), "fail-expected");
    case.unchecked("other", "other", "not-run", "no Fossil reference");
    assert_eq!(case.result(), "incomplete");
    case.check("failed", "failed", false, json!({}));
    assert_eq!(case.result(), "fail");
}

#[test]
/// A `gos` step, or a run of a `gos` series, that misses its expected status fails
/// `gos-commands-succeed` and the tool, and [`Case::finish`] writes the failed record and
/// panics.
fn finish_fails_a_gos_step_or_series_that_misses_its_status() {
    for series in [false, true] {
        let id = if series {
            "harness-series"
        } else {
            "harness-step"
        };
        let (mut case, records) = harness_case(id);
        let mut command = Command::new(env!("CARGO_BIN_EXE_gos"));
        command.arg("no-such-command");
        if series {
            let mut runs = Series::new("unknown command");
            case.series_step(&mut runs, &mut command, Expect::Success);
            case.series("gos", runs);
            // A step that succeeds, so that the gos part ran a step.
            let mut help = Command::new(env!("CARGO_BIN_EXE_gos"));
            case.step("gos", "help", help.arg("--help"), Expect::Success);
        } else {
            case.step("gos", "unknown command", &mut command, Expect::Success);
        }
        let finish = std::panic::AssertUnwindSafe(move || case.finish());
        let panic = std::panic::catch_unwind(finish).unwrap_err();
        let message = panic.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(message.contains("gos-commands-succeed"), "{message}");
        let record = read_record(&records, id);
        assert_eq!(record["result"], "fail");
        assert_eq!(record["finished"], true);
        assert_eq!(record["tools"]["gos"]["status"], "fail");
        assert_eq!(condition_status(&record, "gos-commands-succeed"), "fail");
        let reason = record["tools"]["gos"]["reason"].as_str().unwrap();
        let named = if series {
            "unknown command (1 runs)"
        } else {
            "unknown command"
        };
        assert_eq!(reason, format!("failed: {named}"));
    }
}

#[test]
#[should_panic(expected = "harness-panic")]
/// [`Case::finish`] panics, with the name of the case, when a condition fails.
fn finish_panics_on_a_failed_condition() {
    let (mut case, _records) = harness_case("harness-panic");
    let mut help = Command::new(env!("CARGO_BIN_EXE_gos"));
    case.step("gos", "help", help.arg("--help"), Expect::Success);
    case.check("failed", "a condition that fails", false, json!({}));
    case.finish();
}

#[test]
/// A case that ends without [`Case::finish`], such as one that panics, still writes its
/// record, as a failure.
fn a_case_that_stops_early_writes_a_failed_record() {
    let (case, records) = harness_case("harness-drop");
    drop(case);
    let record = read_record(&records, "harness-drop");
    assert_eq!(record["result"], "fail");
    assert_eq!(record["finished"], false);
    assert_eq!(
        record["notes"][0],
        "the case stopped before its end, so its record is a failure"
    );
}

#[test]
/// A record in an evidence folder is never replaced, and a record under `target/` is.
fn an_evidence_record_is_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("case.json");
    let evidence = (dir.path().to_path_buf(), true);
    write_record(&evidence, "case", &json!({"n": 1}));
    write_record(&evidence, "case", &json!({"n": 2}));
    let read = || serde_json::from_str::<Json>(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(read()["n"], 1);
    write_record(&(dir.path().to_path_buf(), false), "case", &json!({"n": 3}));
    assert_eq!(read()["n"], 3);
}

#[test]
/// A Fossil step that misses its expected status fails `fossil-steps-succeed`, and the case.
fn a_failed_reference_step_fails_the_case() {
    let (mut case, _records) = harness_case("harness-reference");
    case.finished = true;
    let fossil = case.tools.get_mut("fossil").unwrap();
    fossil.status = None;
    fossil.steps.push(json!({"name": "commit", "met": false}));
    fossil.failed.push("commit".to_owned());
    case.set("git", "not-applicable", "not used");
    case.reference_conditions();
    let condition = case.conditions.last().unwrap();
    assert_eq!(condition["id"], "fossil-steps-succeed");
    assert_eq!(condition["status"], "fail");
    assert_eq!(condition["values"]["failed"], "failed: commit");
    assert_eq!(case.result(), "fail");
}

#[test]
/// With no `GOSSIL_CAPACITY_SCRATCH`, the full tier makes its scratch folders where
/// `just capacity` does, and the small tier in the temporary folder.
fn the_full_tier_scratch_defaults_to_the_cache() {
    let os = |s: &str| Some(std::ffi::OsString::from(s));
    assert_eq!(
        scratch_base(Tier::Full, os("/s"), os("/c"), os("/h")),
        Path::new("/s")
    );
    assert_eq!(
        scratch_base(Tier::Small, os("/s"), None, None),
        Path::new("/s")
    );
    assert_eq!(
        scratch_base(Tier::Full, None, os("/c"), os("/h")),
        Path::new("/c/gossil-capacity")
    );
    assert_eq!(
        scratch_base(Tier::Full, os(""), os(""), os("/h")),
        Path::new("/h/.cache/gossil-capacity")
    );
    assert_eq!(
        scratch_base(Tier::Small, None, os("/c"), os("/h")),
        std::env::temp_dir()
    );
}

#[test]
#[should_panic(expected = "lock holder: cannot")]
/// A lock holder that fails before it holds the lock gives its own message, not an error of
/// the channel.
fn a_lock_holder_that_fails_gives_its_own_message() {
    let dir = tempfile::tempdir().unwrap();
    let _ = hold_lock(
        &dir.path().join("absent/folder/repo"),
        Duration::from_secs(1),
    );
}

#[test]
/// The small tier subtracts the peak of `open`. It refuses to judge when the memory of the
/// test process hides that peak, and does not fail a step whose peak that memory may hide.
fn file_memory_needs_the_own_peak_of_open() {
    let mb = 1_000_000;
    let step = |name: &str, peak: u64, spawner: u64| json!({"name": name, "peak_rss_bytes": peak * mb, "spawner_rss_bytes": spawner * mb});
    let largest = 10 * mb;
    // The peaks are their own: commit takes 32 MB over open, under 40 MB.
    let steps = [step("open", 11, 7), step("commit", 43, 7)];
    assert_eq!(file_memory(Tier::Small, &steps, largest).0, Some(true));
    let steps = [step("open", 11, 7), step("commit", 52, 7)];
    assert_eq!(file_memory(Tier::Small, &steps, largest).0, Some(false));
    // The test process holds 100 MB, so open shows 100 MB, and a commit of 130 MB would
    // seem to take only 30 MB more. The condition is not judged.
    let steps = [step("open", 100, 100), step("commit", 130, 100)];
    let (holds, values) = file_memory(Tier::Small, &steps, largest);
    assert_eq!(holds, None);
    assert_eq!(values["open_hidden"], true);
    // A step whose peak may be the test process's cannot fail the condition.
    let steps = [step("open", 11, 7), step("verify", 60, 60)];
    assert_eq!(file_memory(Tier::Small, &steps, largest).0, None);
    // But a hidden step does not hide another step over the limit.
    let steps = [
        step("open", 11, 7),
        step("commit", 60, 7),
        step("verify", 8, 8),
    ];
    assert_eq!(file_memory(Tier::Small, &steps, largest).0, Some(false));
    // It can pass it, because its own peak is no larger.
    let steps = [step("open", 11, 7), step("verify", 30, 30)];
    assert_eq!(file_memory(Tier::Small, &steps, largest).0, Some(true));
    // The full tier compares the whole peak.
    let steps = [step("open", 100, 100), step("commit", 39, 7)];
    assert_eq!(file_memory(Tier::Full, &steps, largest).0, Some(true));
    let steps = [step("open", 11, 7), step("commit", 40, 7)];
    assert_eq!(file_memory(Tier::Full, &steps, largest).0, Some(false));
    // The record keeps the peak of open in both tiers, and the baseline that the tier
    // subtracts.
    for (tier, baseline) in [(Tier::Full, 0), (Tier::Small, 11 * mb)] {
        let values = file_memory(tier, &steps, largest).1;
        assert_eq!(values["open_rss_bytes"], 11 * mb);
        assert_eq!(values["baseline_bytes"], baseline);
        assert_eq!(values["above_baseline_bytes"], 40 * mb - baseline);
    }
}

#[test]
/// The memory of the updates of large-file judges the update steps only, and the memory
/// of add, scope, commit, verify, cat and diff judges no update step.
fn the_update_memory_judges_the_update_steps_only() {
    let mb = 1_000_000;
    let step = |name: &str, peak: u64| json!({"name": name, "peak_rss_bytes": peak * mb, "spawner_rss_bytes": 7 * mb});
    let largest = 10 * mb;
    let steps = [
        step("open", 11),
        step("commit", 30),
        step("update to the shared root", 60),
        step("update back to the tip", 20),
    ];
    let update = ["update"];
    assert_eq!(file_memory(Tier::Full, &steps, largest).0, Some(true));
    let (holds, values) = file_memory_of(Tier::Full, &steps, largest, &update);
    assert_eq!(holds, Some(false));
    assert_eq!(values["peak_rss_bytes"], 60 * mb);
    assert_eq!(values["steps"].as_array().unwrap().len(), 2);
    let steps = [
        step("open", 11),
        step("commit", 60),
        step("update back", 20),
    ];
    assert_eq!(
        file_memory_of(Tier::Full, &steps, largest, &update).0,
        Some(true)
    );
    assert_eq!(file_memory(Tier::Full, &steps, largest).0, Some(false));
}

#[test]
/// [`same_file`] compares the whole bytes of two files, and fails an absent one.
fn same_file_compares_every_byte() {
    let temp = tempfile::tempdir().unwrap();
    let path = |name: &str| temp.path().join(name);
    let big: Vec<u8> = (0..3_000_000u32).map(|n| (n % 251) as u8).collect();
    std::fs::write(path("a"), &big).unwrap();
    std::fs::write(path("b"), &big).unwrap();
    assert!(same_file(&path("a"), &path("b")));
    let mut other = big.clone();
    *other.last_mut().unwrap() ^= 1;
    std::fs::write(path("c"), &other).unwrap();
    assert!(!same_file(&path("a"), &path("c")));
    std::fs::write(path("d"), &big[..big.len() - 1]).unwrap();
    assert!(!same_file(&path("a"), &path("d")));
    assert!(!same_file(&path("d"), &path("a")));
    assert!(!same_file(&path("a"), &path("absent")));
}

#[test]
/// [`integrity`] passes the output of a clean `fossil test-integrity --parse` and drops
/// its progress lines. It fails a blob error, a failed integrity check and a nonzero exit.
fn integrity_reads_the_counts_of_fossil() {
    let run = |code: i32, stdout: &str| Run {
        code: Some(code),
        signal: None,
        spawn_error: None,
        stdout: stdout.as_bytes().to_vec(),
        stderr: Vec::new(),
        start: Instant::now(),
        time: Duration::ZERO,
        peak: 0,
        spawner: 0,
    };
    let clean = "  1/3\r  3/3\rall 3 blobs checked: 0 errors\n0 control artifacts failed to parse\n2 total control artifacts\n  2 manifests\nlow-level database integrity-check: ok\n";
    assert_eq!(
        integrity(&run(0, clean)),
        (
            true,
            "all 3 blobs checked: 0 errors\n0 control artifacts failed to parse\n2 total control artifacts\n  2 manifests\nlow-level database integrity-check: ok".to_owned()
        )
    );
    let blob = "wrong hash on artifact 2\nall 3 blobs checked: 1 errors\n0 control artifacts failed to parse\nlow-level database integrity-check: ok\n";
    assert!(!integrity(&run(0, blob)).0);
    assert!(!integrity(&run(1, blob)).0);
    let damaged = clean.replace(
        "integrity-check: ok",
        "integrity-check: *** in database main ***",
    );
    assert!(!integrity(&run(0, &damaged)).0);
    assert!(!integrity(&run(1, clean)).0);
}

#[test]
/// [`leaked_private_blobs`] finds a private blob of the source that a clone holds as a
/// public blob, and nothing when the clone holds only the public blobs.
fn leaked_private_blobs_finds_a_private_blob_of_the_clone() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    let clean = temp.path().join("clean");
    let leaky = temp.path().join("leaky");
    runtime().block_on(async {
        for (path, sql) in [
            (
                &source,
                "CREATE TABLE blob(rid INTEGER PRIMARY KEY, uuid TEXT); CREATE TABLE private(rid INTEGER PRIMARY KEY); \
                 INSERT INTO blob VALUES(1,'aaaa'),(2,'bbbb'),(3,'cccc'); INSERT INTO private VALUES(2),(3);",
            ),
            (
                &clean,
                "CREATE TABLE blob(rid INTEGER PRIMARY KEY, uuid TEXT); CREATE TABLE private(rid INTEGER PRIMARY KEY); \
                 INSERT INTO blob VALUES(1,'aaaa');",
            ),
            (
                &leaky,
                "CREATE TABLE blob(rid INTEGER PRIMARY KEY, uuid TEXT); CREATE TABLE private(rid INTEGER PRIMARY KEY); \
                 INSERT INTO blob VALUES(1,'aaaa'),(7,'cccc');",
            ),
        ] {
            let db = libsql::Builder::new_local(path).build().await.unwrap();
            db.connect().unwrap().execute_batch(sql).await.unwrap();
        }
    });
    assert!(leaked_private_blobs(&source, &clean).is_empty());
    assert_eq!(leaked_private_blobs(&source, &leaky), ["cccc"]);
}

#[test]
/// [`within_baseline`] compares with a baseline whose peak is its own. With a baseline at
/// the memory of the test process, it passes only a peak within the limit above 0, fails
/// only a peak over the limit above the measured baseline, and gives no answer between.
/// [`check_above_baseline`] records that answer, and a failure of another part.
fn a_baseline_at_the_test_process_floor_is_hidden() {
    let mb = 1_000_000;
    let limit = 64 * mb;
    // The baseline of 30 MB is its own, since the test process held 16 MB.
    assert_eq!(
        within_baseline(94 * mb, (30 * mb, 16 * mb), limit),
        Some(true)
    );
    assert_eq!(
        within_baseline(95 * mb, (30 * mb, 16 * mb), limit),
        Some(false)
    );
    // The baseline of 16 MB is the floor of the test process.
    let floor = (16 * mb, 16 * mb);
    assert_eq!(within_baseline(64 * mb, floor, limit), Some(true));
    assert_eq!(within_baseline(70 * mb, floor, limit), None);
    assert_eq!(within_baseline(80 * mb, floor, limit), None);
    assert_eq!(within_baseline(81 * mb, floor, limit), Some(false));
    let (mut case, records) = harness_case("harness-baseline");
    let values = json!({"peak": 1});
    check_above_baseline(&mut case, "held", "t", true, Some(true), values.clone());
    check_above_baseline(&mut case, "hidden", "t", true, None, values.clone());
    check_above_baseline(&mut case, "other-failed", "t", false, None, values.clone());
    check_above_baseline(&mut case, "over", "t", true, Some(false), values);
    drop(case);
    let record = read_record(&records, "harness-baseline");
    assert_eq!(condition_status(&record, "held"), "pass");
    assert_eq!(condition_status(&record, "hidden"), "not-run");
    assert_eq!(condition_status(&record, "other-failed"), "fail");
    assert_eq!(condition_status(&record, "over"), "fail");
}
