//! Both executables recognise every command of the `issue` group under both group
//! names. Each command that this build does not run, every one but those of [`RUNS`],
//! refuses with status 69 and changes no file (CLI-01, CLI-05).
//! `tests/issue_init_cli.rs` tests `init`, `tests/issue_task_cli.rs` tests
//! `task create`, and `tests/issue_read_cli.rs` tests `task list` and `task show`.
use std::path::Path;
use std::process::{Command, Output};

/// Both product executables, which share one entry.
fn binaries() -> [&'static str; 2] {
    [env!("CARGO_BIN_EXE_gossil"), env!("CARGO_BIN_EXE_gos")]
}

/// Every command path that runs a handler, as the command table of the CLI page of
/// the specification lists it under `issue`/`i`.
const RUNNABLE: [&str; 84] = [
    "artifact archive",
    "artifact create",
    "artifact delete",
    "artifact list",
    "artifact meta",
    "artifact meta get",
    "artifact meta set",
    "artifact meta unset",
    "artifact note add",
    "artifact note delete",
    "artifact note list",
    "artifact note show",
    "artifact note update",
    "artifact show",
    "artifact tag",
    "artifact untag",
    "artifact update",
    "config get",
    "config set",
    "config show",
    "generate completions",
    "generate man-pages",
    "init",
    "iteration add",
    "iteration advance",
    "iteration cancel",
    "iteration complete",
    "iteration create",
    "iteration delete",
    "iteration graph",
    "iteration link",
    "iteration list",
    "iteration meta",
    "iteration meta get",
    "iteration meta set",
    "iteration meta unset",
    "iteration next",
    "iteration remove",
    "iteration reopen",
    "iteration show",
    "iteration status",
    "iteration tag",
    "iteration unlink",
    "iteration untag",
    "iteration update",
    "migrate",
    "project",
    "project archive",
    "project attach",
    "project delete",
    "project detach",
    "project list",
    "project unarchive",
    "purge",
    "search",
    "self-update",
    "tag",
    "tag add",
    "tag list",
    "tag remove",
    "task block",
    "task cancel",
    "task claim",
    "task complete",
    "task create",
    "task delete",
    "task link",
    "task list",
    "task meta",
    "task meta get",
    "task meta set",
    "task meta unset",
    "task note add",
    "task note delete",
    "task note list",
    "task note show",
    "task note update",
    "task show",
    "task tag",
    "task untag",
    "task unlink",
    "task update",
    "undo",
    "version",
];

/// The command paths that this build runs.
const RUNS: [&str; 4] = ["init", "task create", "task list", "task show"];

/// Every command path of the specification that only selects a subcommand.
const CONTAINERS: [&str; 7] = [
    "artifact",
    "artifact note",
    "config",
    "generate",
    "iteration",
    "task",
    "task note",
];

/// Each alias of the pinned Gest source, written as a path, with its canonical path.
const ALIASES: [(&str, &str); 28] = [
    ("a list", "artifact list"),
    ("artifact new", "artifact create"),
    ("artifact rm", "artifact delete"),
    ("artifact ls", "artifact list"),
    ("artifact view", "artifact show"),
    ("artifact edit", "artifact update"),
    ("artifact meta delete", "artifact meta unset"),
    ("i list", "iteration list"),
    ("iteration new", "iteration create"),
    ("iteration ls", "iteration list"),
    ("iteration rm", "iteration remove"),
    ("iteration view", "iteration show"),
    ("iteration edit", "iteration update"),
    ("iteration meta delete", "iteration meta unset"),
    ("p", "project"),
    ("project rm", "project delete"),
    ("project ls", "project list"),
    ("grep", "search"),
    ("t list", "task list"),
    ("task new", "task create"),
    ("task rm", "task delete"),
    ("task ls", "task list"),
    ("task view", "task show"),
    ("task edit", "task update"),
    ("task meta delete", "task meta unset"),
    ("u", "undo"),
    ("t meta delete", "task meta unset"),
    ("a ls", "artifact list"),
];

/// Run one executable in a directory, with that directory as home and configuration.
///
/// # Arguments
/// * `binary` - The executable to run.
/// * `dir` - The working, home and configuration directory.
/// * `args` - The arguments after the executable name.
///
/// # Returns
/// The finished process output.
fn run(binary: &str, dir: &Path, args: &[&str]) -> Output {
    Command::new(binary)
        .args(args)
        .current_dir(dir)
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env_remove("GEST_CONFIG")
        .output()
        .unwrap()
}

/// Run `GROUP PATH ARGS` for one executable and group name.
fn run_path(binary: &str, dir: &Path, group: &str, path: &str, extra: &[&str]) -> Output {
    let mut args = vec![group];
    args.extend(path.split(' '));
    args.extend_from_slice(extra);
    run(binary, dir, &args)
}

/// Each recognised command outside [`RUNS`] exits 69 with one refusal line on
/// stderr, under the four executable and group pairs, with or without arguments, and
/// writes no file.
#[test]
fn every_recognised_command_refuses_with_69() {
    let temp = tempfile::tempdir().unwrap();
    for binary in binaries() {
        for group in ["issue", "i"] {
            for path in RUNNABLE.into_iter().filter(|path| !RUNS.contains(path)) {
                for extra in [&[][..], &["x", "--json", "help"]] {
                    let out = run_path(binary, temp.path(), group, path, extra);
                    assert_eq!(out.status.code(), Some(69), "{group} {path} {extra:?}");
                    assert!(out.stdout.is_empty(), "{group} {path}");
                    assert_eq!(
                        String::from_utf8(out.stderr).unwrap(),
                        format!("gossil: issue {path} is not available in this build\n"),
                        "{group} {path}"
                    );
                }
            }
            for (alias, path) in ALIASES.into_iter().filter(|(_, path)| !RUNS.contains(path)) {
                let out = run_path(binary, temp.path(), group, alias, &[]);
                assert_eq!(out.status.code(), Some(69), "{alias}");
                assert_eq!(
                    String::from_utf8(out.stderr).unwrap(),
                    format!("gossil: issue {path} is not available in this build\n"),
                    "{alias}"
                );
            }
        }
    }
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
}

/// Commands whose real forms would write files write nothing in a directory that
/// already holds a file, and leave its bytes unchanged. `init` and `task create` outside an
/// open checkout refuse with status 78 and write nothing either.
#[test]
fn refused_writers_leave_files_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let kept = temp.path().join("kept.db");
    std::fs::write(&kept, b"unchanged").unwrap();
    for binary in binaries() {
        for args in [
            &["i", "init", "--local"][..],
            &["issue", "task", "create", "Title", "-d", "text"],
        ] {
            let out = run(binary, temp.path(), args);
            assert_eq!(out.status.code(), Some(78), "{args:?}");
        }
        for args in [
            &["i", "config", "set", "-g", "log.level", "debug"][..],
            &["i", "generate", "man-pages", "man"],
            &["i", "undo"],
        ] {
            let out = run(binary, temp.path(), args);
            assert_eq!(out.status.code(), Some(69), "{args:?}");
        }
    }
    let names: Vec<_> = std::fs::read_dir(temp.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["kept.db"]);
    assert_eq!(std::fs::read(kept).unwrap(), b"unchanged");
}

/// A command that only selects a subcommand fails with status 2 without one.
#[test]
fn containers_need_a_command() {
    let temp = tempfile::tempdir().unwrap();
    for binary in binaries() {
        for group in ["issue", "i"] {
            for path in CONTAINERS {
                let out = run_path(binary, temp.path(), group, path, &[]);
                assert_eq!(out.status.code(), Some(2), "{path}");
                assert!(out.stdout.is_empty());
                assert_eq!(
                    String::from_utf8(out.stderr).unwrap(),
                    format!(
                        "gossil: issue {path} needs a command\n\
                         Run \"gossil issue {path} --help\" to list its commands.\n"
                    )
                );
            }
        }
    }
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
}

/// Unknown names exit 2 with a pointer to the help, at the group and below it. The
/// Gest `serve` command and its alias `s` are not issue commands (CLI-02).
#[test]
fn unknown_issue_names_exit_2() {
    let temp = tempfile::tempdir().unwrap();
    let group_help = "Run \"gossil issue --help\" to list the issue commands.\n";
    for binary in binaries() {
        for group in ["issue", "i"] {
            for (path, expected) in [
                (
                    "frob",
                    format!("gossil: unknown issue command \"frob\"\n{group_help}"),
                ),
                (
                    "serve",
                    format!("gossil: unknown issue command \"serve\"\n{group_help}"),
                ),
                (
                    "s",
                    format!("gossil: unknown issue command \"s\"\n{group_help}"),
                ),
                (
                    "--frob",
                    format!("gossil: unknown issue command \"--frob\"\n{group_help}"),
                ),
                (
                    "task frob",
                    "gossil: unknown issue command \"task frob\"\n\
                     Run \"gossil issue task --help\" to list its commands.\n"
                        .into(),
                ),
                (
                    "a note frob",
                    "gossil: unknown issue command \"artifact note frob\"\n\
                     Run \"gossil issue artifact note --help\" to list its commands.\n"
                        .into(),
                ),
            ] {
                let out = run_path(binary, temp.path(), group, path, &[]);
                assert_eq!(out.status.code(), Some(2), "{path}");
                assert!(out.stdout.is_empty());
                assert_eq!(String::from_utf8(out.stderr).unwrap(), expected, "{path}");
            }
        }
    }
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
}

/// The group help and the product help list every command of the specification,
/// for both executables and both group names, and mark each as not available.
#[test]
fn group_and_product_help_list_every_command() {
    let temp = tempfile::tempdir().unwrap();
    for binary in binaries() {
        let mut outputs = Vec::new();
        for group in ["issue", "i"] {
            for args in [
                vec![group],
                vec![group, "--help"],
                vec![group, "-h"],
                vec![group, "help"],
                vec!["help", group],
            ] {
                let out = run(binary, temp.path(), &args);
                assert_eq!(out.status.code(), Some(0), "{args:?}");
                assert!(out.stderr.is_empty());
                outputs.push(String::from_utf8(out.stdout).unwrap());
            }
        }
        assert!(outputs.iter().all(|help| help == &outputs[0]));
        let root = String::from_utf8(run(binary, temp.path(), &["help"]).stdout).unwrap();
        for help in [&outputs[0], &root] {
            assert!(help.contains("not available in this build"));
            for path in RUNNABLE.iter().chain(&CONTAINERS) {
                let last = path.rsplit(' ').next().unwrap();
                assert!(help.contains(&format!(" {last}")), "{path}");
            }
            assert!(!help.contains("serve "), "{help}");
        }
        assert!(outputs[0].starts_with("Usage: gossil issue COMMAND"));
        assert!(root.contains("\n  issue, i "));
    }
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
}

/// Each command prints the same help through `--help`, `-h`, `help` before it and
/// `help` before the group, with its usage line and the mark of this build.
#[test]
fn every_command_prints_its_help() {
    let temp = tempfile::tempdir().unwrap();
    let gos = env!("CARGO_BIN_EXE_gos");
    for path in RUNNABLE.iter().chain(&CONTAINERS) {
        let words: Vec<&str> = path.split(' ').collect();
        let mut outputs = Vec::new();
        for args in [
            [&["i"][..], &words, &["--help"]].concat(),
            [&["issue"][..], &words, &["-h"]].concat(),
            [&["i", "help"][..], &words].concat(),
            [&["help", "issue"][..], &words].concat(),
        ] {
            let out = run(gos, temp.path(), &args);
            assert_eq!(out.status.code(), Some(0), "{args:?}");
            assert!(out.stderr.is_empty(), "{args:?}");
            outputs.push(String::from_utf8(out.stdout).unwrap());
        }
        assert!(outputs.iter().all(|help| help == &outputs[0]), "{path}");
        assert!(
            outputs[0].starts_with(&format!("Usage: gossil issue {path}")),
            "{path}"
        );
        assert_eq!(
            outputs[0].contains("not available in this build"),
            !RUNS.contains(path),
            "{path}"
        );
    }
    let out = run(gos, temp.path(), &["i", "t", "new", "--help"]);
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "Usage: gossil issue task create [OPTIONS] [TITLE]\n\n\
         Create a new task.\n\
         Names: create, new.\n\n\
         Create a private task in the Gest project of the open checkout that holds the\n\
         current directory, as one private task ticket, in one transaction. Run gos i init\n\
         first. As in Gest, when stdin is not a terminal, stdin is the description if\n\
         -d is absent. With no TITLE, the first \"# \" heading of stdin is the title, and\n\
         all of stdin is the description. This build never opens an editor, so with a\n\
         terminal and no -d the description is empty. The command stores the text as\n\
         written, a [ included. A task over 2,147,418,109 bytes, or with a row over\n\
         999,998,976 bytes, exits with status 64. Tasks of this build have no undo\n\
         history. The cost of task create does not grow with the count of tasks;\n\
         see docs/cli.md.\n\n\
         Options:\n\
         \x20 -d, --description <DESCRIPTION>  The task description (read from stdin if omitted and stdin is not a terminal)\n\
         \x20 -m, --metadata <KEY=VALUE>       Set a metadata key=value pair (repeatable; supports dot-paths and scalar inference)\n\
         \x20     --metadata-json <JSON>       Merge a JSON object into metadata (repeatable; applied after --metadata pairs)\n\
         \x20 -p, --priority <PRIORITY>        The task priority; either 0-4 (lower is higher) or one of critical|high|medium|low|lowest\n\
         \x20 -s, --status <STATUS>            The initial task status\n\
         \x20 -j, --json                       Emit output as JSON\n\
         \x20 -q, --quiet                      Print only the short task ID\n\
         \x20 -r, --raw                        Accepted; the output has no themed styling\n\
         \x20     --no-color                   Accepted; the output has no color\n\
         \x20     --no-pager                   Accepted; the output is not paged\n\
         \x20 -v, --verbose...                 Accepted; it changes no output\n\
         \x20 -h, --help                       Print help\n\n\
         Not available in this build, and refused with status 69:\n\
         \x20     --assign <ASSIGN>, --batch, -i, --iteration <ITERATION>,\n\
         \x20 -l, --link <LINK>, --phase <PHASE>, --tag <TAG>\n"
    );
    let out = run(gos, temp.path(), &["i", "init", "-h"]);
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "Usage: gossil issue init [OPTIONS]\n\n\
         Initialize gest for the current directory.\n\n\
         Create the Gest project of the open checkout that holds the current directory,\n\
         as a private project ticket, and bind the checkout to it in one transaction.\n\
         Run gos v init and gos v open first. When the checkout already has a project,\n\
         init prints that project and changes nothing.\n\n\
         Options:\n\
         \x20 --local           Accepted; the checkout locator already selects the repository\n\
         \x20 --no-color        Accepted; the output has no color\n\
         \x20 --no-pager        Accepted; the output is not paged\n\
         \x20 -v, --verbose...  Accepted; it changes no output\n\
         \x20 -h, --help        Print help\n"
    );
    let group = String::from_utf8(run(gos, temp.path(), &["i", "--help"]).stdout).unwrap();
    assert!(group.contains(
        "This build recognises each Gest command below.\n\
         It runs init, task create, task list, task show; every other command is not available in this build.\n"
    ));
    assert!(group.contains("\nEach other command refuses to run, and exits with status 69.\n"));
    let out = run(gos, temp.path(), &["help", "i", "task", "create", "extra"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        "Usage: gossil issue help COMMAND\n\
         Run \"gossil issue --help\" to list the issue commands.\n"
    );
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
}
