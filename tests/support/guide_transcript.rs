//! Run the transcript of a user guide on the real executables, and compare its output.
//!
//! A guide shows each command after `$ ` in a `text` block, with its output under it.
//! [`steps`] reads those commands. [`run`] runs each one in order with `sh -c`, in a
//! fixture home with the user name `me`, and compares the output with the guide. A
//! command that ends with `# exit status N` must exit with that status, and every other
//! command with status 0. A command `cd DIR` changes the folder of the commands after it.
//! A relative `DIR` starts at the folder of the commands before it. Each command reads an
//! empty stdin, and gets the `TMPDIR` of the test, if it has one.
//!
//! The output of a run differs from the guide in some values, and [`Masker`] hides only
//! those values:
//!
//! - The project ID and the server ID of `gos v init` are new in each run, and so is the
//!   hash of each artifact that names one of them, such as a ticket. Each run of 10 or
//!   more hexadecimal digits gets a name, `H1`, `H2` and so on, in the order in which a
//!   transcript first shows it, with its length. A hash and its first 10 digits get the
//!   same name.
//! - The Gest IDs of `gos i` are random. Each word of exactly 8 or 32 letters from `k` to
//!   `z` gets a name, `G1`, `G2` and so on. A full ID and its first 8 letters get the same
//!   name.
//! - The times of Gest, such as `2026-11-25T12:21:52.339358Z`, are the times of the run.
//!   Each becomes `TIME`.
//! - The passwords of `gos v init` and `fossil clone` are masked.
//! - The version in `gossil 0.34.0:` becomes `VERSION`, so a release does not change the
//!   guide.
//! - The byte counts of `fossil push` and of `gos v backup` are masked.
//! - The time in the name of the copy that `gos v backup --restore` keeps, such as
//!   `.before-restore-20261207T101500Z`, becomes `.before-restore-TIME`.
//! - The time of a purge, such as `2026-12-09 14:01:32`, after `purged on ` and after the
//!   hash that starts a line of `gos v purge list`, becomes `TIME`.
//!
//! So a hash or an ID that a run prints in the place of another still fails the
//! comparison. Each line keeps only its last text that a carriage return ends or starts,
//! as a terminal shows it, and loses its trailing spaces. The fixture home stands for `~`.
//!
//! A command can name an ID that an earlier output printed, such as
//! `gos i task show lpswtmum`. Before the command runs, each such ID of the guide is
//! replaced by the ID of the run that has the same name.
//!
//! ## Recommendations
//! Show only values that these rules mask, or values that are the same in each run, such
//! as dates from `--date-override`.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// One command of the guide, with its expected output and exit status.
pub struct Step {
    /// The command line, without the `$ ` and the status comment.
    pub command: String,
    /// The output lines under it.
    pub output: String,
    /// The exit status that it must give.
    pub status: i32,
}

/// Read the commands of the `text` blocks of a guide.
/// # Arguments
/// * `guide` - The Markdown text.
/// # Returns
/// Each command, in order.
/// # Panics
/// Panics when a `text` block has an output line before its first command, or a status
/// that is not a number.
pub fn steps(guide: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    let mut inside = false;
    for line in guide.lines() {
        if line.starts_with("```") {
            inside = line == "```text";
            continue;
        }
        if !inside {
            continue;
        }
        if let Some(command) = line.strip_prefix("$ ") {
            let (command, status) = match command.split_once("  # exit status ") {
                Some((command, status)) => (command, status.parse().unwrap()),
                None => (command, 0),
            };
            steps.push(Step {
                command: command.to_owned(),
                output: String::new(),
                status,
            });
        } else {
            let step = steps.last_mut().expect("output before a command");
            step.output.push_str(line);
            step.output.push('\n');
        }
    }
    steps
}

/// The names that one transcript gives to the values that differ in each run.
#[derive(Default)]
pub struct Masker {
    /// The name of each hash, by its first 10 digits.
    hashes: HashMap<String, usize>,
    /// The first hash of each name, the full run of digits, by name.
    hash_values: HashMap<usize, String>,
    /// The name of each Gest ID, by its first 8 letters.
    ids: HashMap<String, usize>,
    /// The first ID of each name, by name.
    id_values: HashMap<usize, String>,
}

/// Tell whether a byte is a letter of a Gest ID.
/// # Arguments
/// * `byte` - The byte.
/// # Returns
/// Whether it is a lowercase letter from `k` to `z`.
fn id_letter(byte: u8) -> bool {
    (b'k'..=b'z').contains(&byte)
}

/// Replace each Gest time, such as `2026-11-25T12:21:52.339358Z`, with `TIME`.
///
/// A time with a fraction of nine digits and no `Z`, such as the D card
/// `2026-11-25T12:21:52.339358064` of an artifact, or a time with the offset `+00:00`, such
/// as `2026-11-25T12:21:52.339358064+00:00`, is a time too.
/// # Arguments
/// * `text` - The text.
/// # Returns
/// The text with each time replaced.
fn mask_times(text: &str) -> String {
    // The shape of a time up to its seconds; `9` stands for a digit.
    const SHAPE: &[u8] = b"9999-99-99T99:99:99";
    let bytes = text.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < bytes.len() {
        let head = bytes.len() - i >= SHAPE.len()
            && SHAPE.iter().zip(&bytes[i..]).all(|(shape, byte)| {
                if *shape == b'9' {
                    byte.is_ascii_digit()
                } else {
                    shape == byte
                }
            });
        if head {
            let mut end = i + SHAPE.len();
            if bytes.get(end) == Some(&b'.') {
                end += 1;
                while bytes.get(end).is_some_and(u8::is_ascii_digit) {
                    end += 1;
                }
            }
            if bytes.get(end) == Some(&b'Z') {
                out.push_str("TIME");
                i = end + 1;
                continue;
            }
            // A fraction of nine digits, the nanoseconds of a card, or an offset.
            let nanos = end == i + SHAPE.len() + 10;
            let offset = text[end..].starts_with("+00:00");
            if nanos || offset {
                if offset {
                    end += "+00:00".len();
                }
                out.push_str("TIME");
                i = end;
                continue;
            }
        }
        let c = text[i..].chars().next().unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// Tell whether a text starts with the time of a purge, such as `2026-12-09 14:01:32`.
/// # Arguments
/// * `text` - The text.
/// # Returns
/// Whether its first 19 bytes have the shape of such a time.
fn starts_with_purge_time(text: &str) -> bool {
    // The shape of the time; `9` stands for a digit.
    const SHAPE: &[u8] = b"9999-99-99 99:99:99";
    text.len() >= SHAPE.len()
        && SHAPE.iter().zip(text.as_bytes()).all(|(shape, byte)| {
            if *shape == b'9' {
                byte.is_ascii_digit()
            } else {
                shape == byte
            }
        })
}

/// Replace the time of a purge with `TIME`, after `purged on ` and after the hash that
/// starts a line of `gos v purge list`.
/// # Arguments
/// * `line` - One line.
/// # Returns
/// The line with that time masked.
fn mask_purge_time(line: &str) -> String {
    if let Some((head, rest)) = line.split_once("purged on ")
        && starts_with_purge_time(rest)
    {
        return format!("{head}purged on TIME{}", &rest[19..]);
    }
    if let Some((hash, rest)) = line.split_once(' ')
        && matches!(hash.len(), 40 | 64)
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
        && starts_with_purge_time(rest)
    {
        return format!("{hash} TIME{}", &rest[19..]);
    }
    line.to_owned()
}

/// Mask the values of one line that are not names: a password, a version, the byte
/// counts of a push and of a backup, and the time of the copy that a restore keeps.
/// # Arguments
/// * `line` - One line, after its last carriage return.
/// # Returns
/// The line with those values masked.
fn mask_line(line: &str) -> String {
    let mut line = match line.split_once("password is \"") {
        Some((head, rest)) => {
            let tail = rest.split_once('"').map_or("", |(_, tail)| tail);
            format!("{head}password is PASSWORD{tail}")
        }
        None => line.to_owned(),
    };
    if let Some((head, rest)) = line.split_once("gossil ") {
        // The version ends at the first other character, or at the end of the line.
        let end = rest
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(rest.len());
        if rest.starts_with(|c: char| c.is_ascii_digit()) && rest[..end].contains('.') {
            line = format!("{head}gossil VERSION{}", &rest[end..]);
        }
    }
    if line.starts_with("Backed up repository ")
        && let Some((head, tail)) = line.rsplit_once(" (")
        && let Some((count, rest)) = tail.split_once(' ')
        && count.bytes().all(|b| b.is_ascii_digit())
    {
        line = format!("{head} (N {rest}");
    }
    if let Some((head, rest)) = line.split_once(".before-restore-") {
        let stamp = rest.get(..16).unwrap_or("");
        let shape = stamp.bytes().enumerate().all(|(i, b)| match i {
            8 => b == b'T',
            15 => b == b'Z',
            _ => b.is_ascii_digit(),
        });
        if stamp.len() == 16 && shape {
            line = format!("{head}.before-restore-TIME{}", &rest[16..]);
        }
    }
    line = mask_purge_time(&line);
    if line.contains("wire bytes sent: ") {
        line = line
            .split(' ')
            .map(|word| {
                if !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit()) {
                    "N"
                } else {
                    word
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
    }
    line
}

impl Masker {
    /// Mask one output.
    /// # Arguments
    /// * `text` - The output.
    /// # Returns
    /// The output with each hash and ID named, and the other changing values masked.
    pub fn mask(&mut self, text: &str) -> String {
        let lines: Vec<String> = text
            .split('\n')
            .map(|line| {
                let shown = line.rsplit('\r').find(|part| !part.is_empty());
                let shown = shown.unwrap_or("");
                mask_line(shown.trim_end())
            })
            .collect();
        let text = mask_times(&lines.join("\n"));
        let mut out = String::new();
        let mut run = String::new();
        for c in text.chars().chain(std::iter::once('\0')) {
            if c.is_ascii_digit() || ('a'..='f').contains(&c) {
                run.push(c);
                continue;
            }
            if run.len() >= 10 {
                let name = self.hash_name(&run);
                out.push_str(&format!("H{name}:{}", run.len()));
            } else {
                out.push_str(&run);
            }
            run.clear();
            if c != '\0' {
                out.push(c);
            }
        }
        self.mask_ids(&out)
    }

    /// Give a hash its name, a new one on its first use.
    /// # Arguments
    /// * `hash` - The run of 10 or more hexadecimal digits.
    /// # Returns
    /// The number of its name.
    fn hash_name(&mut self, hash: &str) -> usize {
        let next = self.hashes.len() + 1;
        let name = *self.hashes.entry(hash[..10].to_owned()).or_insert(next);
        self.hash_values
            .entry(name)
            .or_insert_with(|| hash.to_owned());
        name
    }

    /// Name each Gest ID of a text, which is a word of exactly 8 or 32 letters from `k` to `z`.
    /// # Arguments
    /// * `text` - The text, with its hashes already named.
    /// # Returns
    /// The text with each ID replaced by `G` and its number.
    fn mask_ids(&mut self, text: &str) -> String {
        let mut out = String::new();
        for (word, is_word) in words(text) {
            if is_word && is_id(word) {
                let next = self.ids.len() + 1;
                let name = *self.ids.entry(word[..8].to_owned()).or_insert(next);
                self.id_values
                    .entry(name)
                    .or_insert_with(|| word.to_owned());
                out.push_str(&format!("G{name}:{}", word.len()));
            } else {
                out.push_str(word);
            }
        }
        out
    }

    /// Replace each ID and hash of a command of the guide with the value of the same name
    /// in the run.
    /// # Arguments
    /// * `command` - The command as the guide shows it.
    /// * `run` - The masker of the outputs of the run.
    /// # Returns
    /// The command to run.
    /// # Panics
    /// Panics when the command names an ID or a hash that no earlier output of the guide
    /// showed, or that no earlier output of the run showed.
    pub fn translate(&self, command: &str, run: &Masker) -> String {
        let mut out = String::new();
        for (word, is_word) in words(command) {
            let hash = word.len() >= 10 && word.bytes().all(|b| b.is_ascii_hexdigit());
            let found = if is_word && is_id(word) {
                let name = self.ids.get(&word[..8]);
                let name = name.unwrap_or_else(|| panic!("{word} is in no earlier output"));
                Some(&run.id_values[name])
            } else if is_word && hash && word.bytes().all(|b| !b.is_ascii_uppercase()) {
                let name = self.hashes.get(&word[..10]);
                let name = name.unwrap_or_else(|| panic!("{word} is in no earlier output"));
                Some(&run.hash_values[name])
            } else {
                None
            };
            match found {
                Some(value) => out.push_str(&value[..word.len().min(value.len())]),
                None => out.push_str(word),
            }
        }
        out
    }
}

/// Tell whether a word is a Gest ID.
/// # Arguments
/// * `word` - A word of ASCII letters and digits.
/// # Returns
/// Whether it has exactly 8 or 32 letters, each from `k` to `z`.
fn is_id(word: &str) -> bool {
    (word.len() == 8 || word.len() == 32) && word.bytes().all(id_letter)
}

/// Split a text into words of ASCII letters and digits, and the text between them.
/// # Arguments
/// * `text` - The text.
/// # Returns
/// Each part in order, with `true` for a word.
fn words(text: &str) -> Vec<(&str, bool)> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut in_word = false;
    for (i, c) in text.char_indices() {
        let word = c.is_ascii_alphanumeric();
        if word != in_word && i > start {
            parts.push((&text[start..i], in_word));
            start = i;
        }
        in_word = word;
    }
    if start < text.len() {
        parts.push((&text[start..], in_word));
    }
    parts
}

/// Give the folder that `cd DIR` moves to.
/// # Arguments
/// * `cwd` - The folder of the commands before it.
/// * `home` - The fixture home, which stands for `~`.
/// * `dir` - The folder that the command names.
/// # Returns
/// `dir` below `home` when it starts with `~/`, `dir` itself when it is absolute, and
/// otherwise `dir` below `cwd`.
pub fn next_folder(cwd: &Path, home: &Path, dir: &str) -> PathBuf {
    match dir.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => cwd.join(dir),
    }
}

/// Run each command of a guide, and compare its output and its status.
/// # Arguments
/// * `steps` - The commands.
/// * `home` - The fixture home, which stands for `~`.
/// * `path` - The folders of the executables under test, first on `PATH`.
/// # Panics
/// Panics when a command gives another status or another output than the guide shows.
pub fn run(steps: &[Step], home: &Path, path: &[&Path]) {
    let mut cwd = home.to_path_buf();
    let (mut expected, mut actual) = (Masker::default(), Masker::default());
    let mut search: Vec<String> = path.iter().map(|dir| dir.display().to_string()).collect();
    search.extend(["/usr/bin".to_owned(), "/bin".to_owned()]);
    let search = search.join(":");
    for step in steps {
        if let Some(dir) = step.command.strip_prefix("cd ") {
            cwd = next_folder(&cwd, home, dir);
            assert!(step.output.is_empty(), "{}", step.command);
            continue;
        }
        let line = expected.translate(&step.command, &actual);
        let mut command = std::process::Command::new("sh");
        command.env_clear();
        command
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home)
            .env("XDG_DATA_HOME", home)
            .env("FOSSIL_HOME", home)
            .env("USER", "me")
            .env("LOGNAME", "me")
            .env("PATH", &search)
            .env("LANG", "C")
            .current_dir(&cwd)
            .arg("-c")
            .arg(&line);
        // A run with coverage writes the profile of each executable where `LLVM_PROFILE_FILE` says.
        if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
            command.env("LLVM_PROFILE_FILE", profile);
        }
        // A command writes its scratch files where the test does, and not in `/tmp`.
        if let Some(scratch) = std::env::var_os("TMPDIR") {
            command.env("TMPDIR", scratch);
        }
        let output = command.output().unwrap();
        let mut text = String::from_utf8(output.stdout).unwrap();
        text.push_str(&String::from_utf8(output.stderr).unwrap());
        let text = text.replace(home.to_str().unwrap(), "~");
        assert_eq!(
            output.status.code(),
            Some(step.status),
            "{}\n{text}",
            step.command
        );
        assert_eq!(
            actual.mask(&text),
            expected.mask(&step.output),
            "{}",
            step.command
        );
    }
}
