//! Behavior tests of the name of the process that holds the write lock.
//!
//! In the tests another process holds the lock, because the kernel does not report
//! to a process a lock that the process holds itself. The tests start `python3`, whose `sqlite3` module takes the write
//! lock of a WAL database with `BEGIN IMMEDIATE`.
use super::*;
use crate::storage::LocalStore;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

/// Start a process that holds the write lock of a database until it is killed.
/// # Arguments
/// * `database` - The database, in WAL mode.
/// # Returns
/// The process, once it holds the lock.
fn hold(database: &Path) -> Child {
    let mut child = Command::new("python3")
        .arg("-c")
        .arg(
            "import sqlite3, sys, time\n\
             c = sqlite3.connect(sys.argv[1], isolation_level=None)\n\
             c.execute('BEGIN IMMEDIATE')\n\
             print('held', flush=True)\n\
             time.sleep(600)\n",
        )
        .arg(database)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line, "held\n");
    child
}

/// Make a database in WAL mode, with the file identity that a repository store keeps.
/// # Arguments
/// * `folder` - The folder of the database.
/// # Returns
/// The store, which keeps the database open, and the path.
async fn database(folder: &Path) -> (LocalStore, PathBuf) {
    let path = folder.join("store.db");
    let mut store = LocalStore::open(&path).await.unwrap();
    let metadata = std::fs::metadata(&path).unwrap();
    store.identity =
        Some(crate::storage::FileIdentity::from_metadata(&path, true, &metadata).unwrap());
    (store, path)
}

/// When no other process holds the lock, no process is named.
#[tokio::test]
async fn no_holder_is_named_when_the_lock_is_free() {
    let temp = tempfile::tempdir().unwrap();
    let (mut store, path) = database(temp.path()).await;
    assert_eq!(describe(&path), None);
    // The lock of this process is not reported to itself.
    let owner = store.begin_write().await.unwrap();
    assert_eq!(describe(&path), None);
    owner.rollback().await.unwrap();
}

/// A live holder is named by its process ID, its command and its start time, and a
/// holder that was killed is not named, because the kernel dropped its lock.
#[tokio::test]
async fn a_live_holder_is_named_and_a_killed_one_is_not() {
    let temp = tempfile::tempdir().unwrap();
    let (_store, path) = database(temp.path()).await;
    let mut child = hold(&path);
    let named = describe(&path).unwrap();
    assert!(
        named.starts_with(&format!("process {} ", child.id())),
        "{named}"
    );
    assert!(named.ends_with(" holds the write lock"), "{named}");
    #[cfg(target_os = "linux")]
    assert!(named.contains("(python3, started 20"), "{named}");
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(describe(&path), None);
}

/// A write that gives up on the lock keeps the engine failure, so a command still
/// tries once more, and adds the name of the holder.
#[tokio::test]
async fn a_refused_write_names_the_holder() {
    let temp = tempfile::tempdir().unwrap();
    let (mut store, path) = database(temp.path()).await;
    let mut child = hold(&path);
    store
        .connection
        .as_ref()
        .unwrap()
        .busy_timeout(std::time::Duration::ZERO)
        .unwrap();
    let Err(error) = store.begin_write().await else {
        panic!("the write began beside a held lock");
    };
    child.kill().unwrap();
    child.wait().unwrap();
    let text = error.to_string();
    assert!(text.contains("database is locked"), "{text}");
    assert!(
        text.contains(&format!("; process {} ", child.id())),
        "{text}"
    );
    assert!(crate::storage::busy(&error));
}

/// Say whether another process can take the write lock of a database at once.
/// # Arguments
/// * `database` - The database, in WAL mode.
/// # Returns
/// True when `BEGIN IMMEDIATE` with no wait succeeds in a new `python3` process.
fn free_for_another(database: &Path) -> bool {
    let output = Command::new("python3")
        .arg("-c")
        .arg(
            "import sqlite3, sys\n\
             c = sqlite3.connect(sys.argv[1], timeout=0, isolation_level=None)\n\
             try:\n    c.execute('BEGIN IMMEDIATE')\n    print('free')\n\
             except sqlite3.OperationalError as e:\n    print(e)\n",
        )
        .arg(database)
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text == "free\n" || text == "database is locked\n", "{text}");
    text == "free\n"
}

/// A call of `describe`, which asks who holds the lock, keeps the locks of this process.
/// The kernel drops each POSIX lock of a process on a file when the process closes any
/// descriptor of that file, so the module never closes the descriptor that it opened.
#[tokio::test]
async fn a_question_keeps_the_locks_of_this_process() {
    let temp = tempfile::tempdir().unwrap();
    let (mut store, path) = database(temp.path()).await;
    assert_eq!(describe(&path), None);
    let owner = store.begin_write().await.unwrap();
    assert_eq!(describe(&path), None);
    assert_eq!(describe(&path), None);
    assert!(!free_for_another(&path));
    owner.rollback().await.unwrap();
    assert!(free_for_another(&path));
}
