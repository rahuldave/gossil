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
//! The full tier refuses a scratch folder on a memory disk; set `GOSSIL_CAPACITY_SCRATCH`.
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
/// Today every condition must hold, so the list is empty.
const EXPECTED_FAILURES: &[(&str, &str)] = &[];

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
    /// The paths to replace in commands.
    names: Names,
    /// The scratch folder, removed when the case ends.
    scratch: tempfile::TempDir,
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
        let base = std::env::var_os("GOSSIL_CAPACITY_SCRATCH")
            .map_or_else(std::env::temp_dir, PathBuf::from);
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
        self.step_judged(tool, name, command, expect, None)
    }

    /// Run and record one step. When `judge` names a condition, that condition judges the
    /// step, and a failure of the step does not fail the tool.
    /// # Arguments
    /// * `tool` - The tool.
    /// * `name` - The name of the step.
    /// * `command` - The command.
    /// * `expect` - The status that the step must give.
    /// * `judge` - The condition that judges the step.
    /// # Returns
    /// The measured command.
    fn step_judged(
        &mut self,
        tool: &str,
        name: &str,
        command: &mut Command,
        expect: Expect,
        judge: Option<&str>,
    ) -> Run {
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
        if let Some(judge) = judge {
            record["judged_by"] = json!(judge);
        }
        let part = self.tools.get_mut(tool).unwrap();
        if !met && judge.is_none() {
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
    /// else `fail-expected` for an expected failure, else `incomplete` for a condition that
    /// did not run, else `pass`.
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
        } else if statuses.contains(&"fail-expected") {
            "fail-expected"
        } else if statuses.contains(&"not-run") {
            "incomplete"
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
        write_record(self.id, self.tier, &record);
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
            write_record(self.id, self.tier, &record);
        }
    }
}

/// Write a record to the evidence folder of the run, or to `target/capacity/TIER/`.
///
/// In an evidence folder, an existing record is never replaced; the new one is printed instead.
/// # Arguments
/// * `id` - The name of the case.
/// * `tier` - The tier.
/// * `record` - The record.
fn write_record(id: &str, tier: Tier, record: &Json) {
    use std::io::Write;
    let text = format!("{}\n", serde_json::to_string_pretty(record).unwrap());
    let (dir, keep) = match std::env::var_os("GOSSIL_CAPACITY_EVIDENCE") {
        Some(dir) => (PathBuf::from(dir), true),
        None => (
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("target/capacity")
                .join(tier.name()),
            false,
        ),
    };
    let path = dir.join(format!("{id}.json"));
    let written = std::fs::create_dir_all(&dir).and_then(|()| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true);
        if keep {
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

/// Read the result of `fossil test-integrity`.
/// # Arguments
/// * `run` - The command.
/// # Returns
/// True when it exited with 0 and reported no blob error and an integrity check of `ok`,
/// and its output without the progress lines, for the record.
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

/// Give the verb and flags of a `gos` commit at a date of November 2026.
/// # Arguments
/// * `seconds` - Seconds after 2026-11-21T00:00:00, below one day.
/// # Returns
/// The verb and its flags; the last one is the date.
fn commit_verb(seconds: u32) -> Vec<String> {
    [
        "commit",
        "--scope",
        "private",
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
    let verb = commit_verb(seconds);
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

/// Track every file of a place with one add of the root, as `fossil add --dotfiles .`
/// does, and select the private scope of every tracked file with one scope of the root.
/// # Arguments
/// * `case` - The case.
/// * `place` - The folders of `gos`.
/// # Returns
/// True when every step succeeded.
fn gos_track(case: &mut Case, place: &Place) -> bool {
    let mut command = gos_v(place, &["add", "--dotfiles", "--path", "."]);
    if !case.step("gos", "add", &mut command, Expect::Success).ok() {
        return false;
    }
    let mut command = gos_v(place, &["scope", "--scope", "private", "--path", "."]);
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
fn library_commits(place: &Place, names: &[String], changes: &[(usize, u32)]) {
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
                        hash_every_file: false,
                        expected: &view,
                        paths: &paths,
                        scope: PathScope::Private,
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
/// after one changed line, a commit with no change, status and the full check. The small
/// tier runs `gos` only.
/// # Arguments
/// * `case` - The case.
/// * `tree` - The tree.
/// * `changed` - The path of the file to change, relative to the tree.
/// # Returns
/// The `gos` place, its tracked names and the hashes of its first and second check-ins,
/// each when it exists.
fn tree_case(
    case: &mut Case,
    tree: &Path,
    changed: &str,
) -> (Place, Vec<String>, Vec<Option<String>>) {
    let base = case.dir().join("run");
    let names = files(tree);
    let g = place(&base, "gos", Some(tree));
    let mut hashes = vec![None, None];
    let mut second = None;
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
        let run = gos_commit(case, &g, "commit with no change", 2 + EDITS);
        case.check(
            "no-change-commit-records-nothing",
            "a commit with no change prints No changes",
            run.out() == "No changes\n",
            json!({"stdout": run.out()}),
        );
        let mut command = gos_v(&g, &["status"]);
        case.step("gos", "status", &mut command, Expect::Success);
        case.step("gos", "verify", &mut gos_verify(&g), Expect::Success);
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
            let mut command = fossil(&f, &["status"]);
            case.step("fossil", "status", &mut command, Expect::Success);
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
            let mut command = git(&p, &["status", "--porcelain"]);
            case.step("git", "status", &mut command, Expect::Success);
            let mut command = git(&p, &["fsck", "--no-progress"]);
            case.step("git", "fsck", &mut command, Expect::Success);
            case.size("git", "repository", &p.repo);
        }
        std::fs::remove_dir_all(&p.home).unwrap();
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
    (g, names, hashes)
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
    let (g, names, hashes) = tree_case(&mut case, &tree, "src/lib.rs");
    let id = "stock-fossil-reads-gos";
    let text = "stock Fossil checks the gos repository with no error, and lists the tracked set in both check-ins";
    if !case.runs("fossil") {
        case.unchecked(id, text, "not-run", "no Fossil reference");
    } else if hashes.iter().any(Option::is_none) {
        case.unchecked(id, text, "not-run", "gos did not make both check-ins");
    } else {
        let repo = g.repo.to_str().unwrap().to_owned();
        let mut command = fossil(&g, &["test-integrity", "-R", &repo]);
        let name = "test-integrity of the gos repository";
        let run = case.step("fossil", name, &mut command, Expect::Success);
        let (integrity, output) = integrity(&run);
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
        "files of 1 KB: add, scope, commit, one change, commit, status, verify",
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
    tree_case(&mut case, &tree, &changed);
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
        "large files: add, scope, commit, verify",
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
    if gos_init(&mut case, &g) && gos_track(&mut case, &g) {
        gos_commit(&mut case, &g, "commit", 1);
        case.step("gos", "verify", &mut gos_verify(&g), Expect::Success);
        case.size("gos", "repository", &g.repo);
    }
    // The full tier compares the whole peak, as the plan says. A file of 10 MB is too small
    // for that: a debug gos holds about 11 MB before it reads a byte, and on Linux the peak
    // of a command is never lower than the memory of the test process that starts it, which
    // grows when other tests run in the same process. So the small tier subtracts from the
    // peak of each step the larger of the two: the peak of `open`, a command that reads no
    // file, and the memory of the test process when it started that step.
    let open = case.tools["gos"]
        .steps
        .iter()
        .find(|s| s["name"] == "open")
        .and_then(|s| s["peak_rss_bytes"].as_u64())
        .unwrap_or(0);
    let measured: Vec<(String, u64, u64)> = case.tools["gos"]
        .steps
        .iter()
        .map(|s| {
            let name = s["name"].as_str().unwrap_or("").to_owned();
            let peak = s["peak_rss_bytes"].as_u64().unwrap_or(0);
            let spawner = s["spawner_rss_bytes"].as_u64().unwrap_or(0);
            let baseline = match tier {
                Tier::Full => 0,
                Tier::Small => open.max(spawner),
            };
            (name, peak, baseline)
        })
        .filter(|(name, _, _)| {
            ["add", "scope", "commit", "verify"]
                .iter()
                .any(|verb| name.starts_with(verb))
        })
        .collect();
    let peak = measured.iter().map(|(_, p, _)| *p).max().unwrap_or(0);
    let above = measured
        .iter()
        .map(|(_, p, b)| p.saturating_sub(*b))
        .max()
        .unwrap_or(0);
    let (id, text) = match tier {
        Tier::Full => (
            "peak-under-4x-largest-file",
            "the peak resident memory of each gos add, scope, commit and verify is under 4 times the largest file",
        ),
        Tier::Small => (
            "peak-above-baseline-under-4x-largest-file",
            "the peak resident memory of each gos add, scope, commit and verify, less the larger of the peak of gos open and the memory of the test process, is under 4 times the largest file",
        ),
    };
    case.check(
        id,
        text,
        !measured.is_empty() && above < 4 * largest,
        json!({
            "peak_rss_bytes": peak,
            "open_rss_bytes": open,
            "above_baseline_bytes": above,
            "largest_file_bytes": largest,
            "ratio": above as f64 / largest as f64,
            "limit": 4.0,
            "steps": measured,
        }),
    );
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
            let mut command = git(&p, &["fsck", "--no-progress"]);
            case.step("git", "fsck", &mut command, Expect::Success);
            case.size("git", "repository", &p.repo);
        }
        std::fs::remove_dir_all(&p.home).unwrap();
    }
    case.finish();
}

/// A history of one-file check-ins on a tree of 100 files.
///
/// The full tier makes every check-in through the CLI of each tool. It compares the median
/// time of the last 10 commits with that of the first 10 one-file commits, and the size of
/// the repository with Fossil's. The small tier makes the history through the library
/// writer, then runs one commit, `timeline -n 0` and `verify` through the CLI. Both tiers
/// compare the memory of the page of the shared root, which walks every check-in, with
/// that of the first page.
/// # Arguments
/// * `tier` - The tier: 200 check-ins in the small tier and 5,000 in the full tier.
fn long_history(tier: Tier) {
    let checkins: u32 = if tier == Tier::Small { 200 } else { 5_000 };
    let mut case = Case::new(
        "long-history",
        tier,
        "one-file check-ins on a tree of 100 files of 2,000 bytes, then timeline -n 0 and verify",
        json!({"checkins": checkins, "files": 100, "file_bytes": 2000}),
    );
    let tree = case.dir().join("tree");
    let names: Vec<String> = (0..100).map(|n| format!("f{n:03}.txt")).collect();
    for name in &names {
        text_file(&tree.join(name), 2000, name);
    }
    let base = case.dir().join("run");
    let changed = |k: u32| usize::try_from(k % 100).unwrap();
    let g = place(&base, "gos", Some(&tree));
    let mut gos_ends = (None, None);
    // The peak of `gos v verify`, and the larger peak of the full checks of Fossil and Git.
    let (mut verify_peak, mut reference_peak) = (None, None::<u64>);
    if gos_init(&mut case, &g) && gos_track(&mut case, &g) {
        gos_commit(&mut case, &g, "commit 1, every file", 1);
        if tier == Tier::Full {
            let mut series = Series::new("commits 2 to the last, one file each");
            for k in 2..=checkins {
                append(&g.root.join(&names[changed(k)]), &format!("change {k}"));
                let mut command = gos_commit_command(&g, k);
                case.series_step(&mut series, &mut command, Expect::Success);
            }
            gos_ends = ends(&series.times);
            case.series("gos", series);
        } else {
            let changes: Vec<(usize, u32)> = (2..checkins).map(|k| (changed(k), k)).collect();
            library_commits(&g, &names, &changes);
            case.notes.push(format!(
                "gos made check-ins 2 to {} through the library writer",
                checkins - 1
            ));
            append(&g.root.join(&names[changed(checkins)]), "the last change");
            let name = format!("commit {checkins}, one file");
            gos_commit(&mut case, &g, &name, checkins);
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
        case.check(
            "deep-page-memory-follows-the-page",
            "the page of the shared root, which walks every check-in, takes at most 64 MB more memory than the first page",
            deep.out().lines().count() == 1 && deep.peak <= first.peak + DEEP_PAGE_BYTES,
            json!({"first_peak_bytes": first.peak, "deep_peak_bytes": deep.peak, "lines": deep.out().lines().count(), "limit_bytes": DEEP_PAGE_BYTES}),
        );
        let run = case.step("gos", "verify", &mut gos_verify(&g), Expect::Success);
        let expected = format!("verified: {checkins} check-ins, ");
        case.check(
            "verify-counts-every-check-in",
            "verify proves every check-in",
            run.out().starts_with(&expected),
            json!({"stdout": run.out(), "expected_start": expected}),
        );
        case.check(
            "verify-memory-follows-the-page",
            "verify, which compares every check-in, takes at most 64 MB more memory than the first page of the timeline",
            run.ok() && run.peak <= first.peak + VERIFY_BYTES,
            json!({"first_peak_bytes": first.peak, "verify_peak_bytes": run.peak, "limit_bytes": VERIFY_BYTES}),
        );
        verify_peak = run.ok().then_some(run.peak);
        case.size("gos", "repository", &g.repo);
    }
    std::fs::remove_dir_all(&g.home).unwrap();
    if tier == Tier::Small {
        case.set("fossil", "not-run", SMALL_TIER);
        case.set("git", "not-run", SMALL_TIER);
    }
    if case.runs("fossil") {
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
            let mut series = Series::new("commits 2 to the last, one file each");
            for k in 2..=checkins {
                append(&f.root.join(&names[changed(k)]), &format!("change {k}"));
                let message = format!("change {k}");
                let mut command = fossil(&f, &["commit", "--no-warnings", "-m", &message]);
                case.series_step(&mut series, &mut command, Expect::Success);
            }
            case.series("fossil", series);
            let mut command = fossil(&f, &["timeline", "-n", "0", "-t", "ci"]);
            case.step("fossil", "timeline -n 0", &mut command, Expect::Success);
            let offset = checkins.to_string();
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
            if run.ok() {
                reference_peak = Some(reference_peak.unwrap_or(0).max(run.peak));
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
            let mut series = Series::new("commits 2 to the last, one file each");
            for k in 2..=checkins {
                append(&p.root.join(&names[changed(k)]), &format!("change {k}"));
                let message = format!("change {k}");
                let mut command = git(&p, &["commit", "-q", "-a", "-m", &message]);
                case.series_step(&mut series, &mut command, Expect::Success);
            }
            case.series("git", series);
            let mut command = git(&p, &["log", "--oneline"]);
            case.step("git", "log", &mut command, Expect::Success);
            let skip = format!("--skip={}", checkins - 1);
            let mut command = git(&p, &["log", "--oneline", &skip, "-n", "1"]);
            case.step(
                "git",
                "log of the first commit",
                &mut command,
                Expect::Success,
            );
            let mut command = git(&p, &["fsck", "--no-progress"]);
            let run = case.step("git", "fsck", &mut command, Expect::Success);
            if run.ok() {
                reference_peak = Some(reference_peak.unwrap_or(0).max(run.peak));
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
        (Some(g), Some(r)) => case.check(
            id,
            text,
            g <= r + VERIFY_BYTES,
            json!({"verify_peak_bytes": g, "reference_peak_bytes": r, "limit_bytes": VERIFY_BYTES}),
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
        let mut command = fossil(&g, &["test-integrity", "-R", &repo]);
        let name = "test-integrity of the gos repository";
        let run = case.step("fossil", name, &mut command, Expect::Success);
        let (mut every, output) = integrity(&run);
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
        let repo = place.repo.to_str().unwrap().to_owned();
        let mut command = fossil(place, &["test-integrity", "-R", &repo]);
        let name = "test-integrity of the gos repository";
        let run = case.step("fossil", name, &mut command, Expect::Success);
        let (clean, output) = integrity(&run);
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

/// Hold the write lock of a SQLite repository from another connection, until the caller
/// signals or the cap ends.
/// # Arguments
/// * `repo` - The repository file.
/// * `cap` - The longest time to hold it.
/// # Returns
/// The sender of the signal, and the thread that holds the lock, once it holds it. The
/// thread gives true when the signal released the lock, and false when the cap did.
fn hold_lock(
    repo: &Path,
    cap: Duration,
) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<bool>) {
    let repo = repo.to_owned();
    let (ready, wait) = std::sync::mpsc::channel();
    let (release, signal) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let runtime = runtime();
        let database = runtime
            .block_on(libsql::Builder::new_local(&repo).build())
            .unwrap();
        let holder = database.connect().unwrap();
        runtime
            .block_on(holder.execute("BEGIN IMMEDIATE", ()))
            .unwrap();
        ready.send(()).unwrap();
        // The caller keeps the sender until it joins, so only a signal or the cap ends the wait.
        let signalled = signal.recv_timeout(cap).is_ok();
        runtime.block_on(holder.execute("ROLLBACK", ())).unwrap();
        signalled
    });
    wait.recv().unwrap();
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
    // A command that waited for the lock ends at least this long after it started.
    let waited = hold.as_secs_f64() - 0.5;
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
            let signalled = holder.join().unwrap();
            if commit {
                let values = json!({"wall_s": secs(run.time), "lock_s": hold.as_secs(), "least_wait_s": waited});
                let text = "the command waits for the lock to go, then succeeds";
                let held = run.ok() && run.time.as_secs_f64() >= waited;
                case.check("commit-waits-and-succeeds", text, held, values);
            } else {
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
        let before = std::fs::read(&g.repo).unwrap();
        let mut command = gos_v(&g, &["add", "--path", "big.bin"]);
        let run = case.step("gos", "add of the file", &mut command, Expect::Exit(1));
        let message = "the file \"big.bin\" has 2147418110 bytes, more than the 2147418109 bytes that one file may have";
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        case.check(
            "add-refuses-and-changes-no-byte",
            "add refuses the file with its size and the ceiling, and changes no byte of the repository",
            stderr.trim_end() == message && std::fs::read(&g.repo).unwrap() == before,
            json!({"stderr": stderr}),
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
        let repo = g.repo.to_str().unwrap().to_owned();
        let mut command = fossil(&g, &["test-integrity", "-R", &repo]);
        let name = "test-integrity of the gos repository";
        let run = case.step("fossil", name, &mut command, Expect::Success);
        let (clean, output) = integrity(&run);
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
/// The small tier: 200 check-ins in `gos`, the last one through the CLI.
fn small_long_history() {
    long_history(Tier::Small);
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
    long_history(Tier::Full);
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
    let mut case = Case::new("large-issue", Tier::Small, "classification", json!({}));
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
    let mut case = Case::new("deltas", Tier::Small, "classification", json!({}));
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
        let mut case = Case::new("busy-writer", Tier::Small, "classification", json!({}));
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
    let mut case = Case::new("busy-writer", Tier::Small, "classification", json!({}));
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
