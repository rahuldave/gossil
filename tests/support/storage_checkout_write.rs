//! Check the writers on a real directory, without a repository.
use super::*;
use std::os::unix::fs::PermissionsExt;

/// Open a pass with no guard over a fresh directory.
/// # Arguments
/// * `path` - The directory.
/// # Returns
/// The held root.
fn root(path: &std::path::Path) -> super::super::OpenedRoot {
    let canonical = path.canonicalize().unwrap();
    let metadata = std::fs::metadata(&canonical).unwrap();
    use std::os::unix::fs::MetadataExt;
    super::super::OpenedRoot::open(&canonical, metadata.dev(), metadata.ino()).unwrap()
}

/// The bits follow Fossil's file_setexe in each case.
#[test]
fn executable_bits_follow_fossil() {
    assert_eq!(set_executable(0o644, true), 0o755);
    assert_eq!(set_executable(0o600, true), 0o700);
    assert_eq!(set_executable(0o640, true), 0o750);
    assert_eq!(set_executable(0o744, true), 0o744);
    assert_eq!(set_executable(0o755, false), 0o644);
    assert_eq!(set_executable(0o654, false), 0o654);
    assert_eq!(set_executable(0o644, false), 0o644);
}

/// A new file lands through its temporary file, a replace keeps the permission
/// bits, and a name that appeared is never replaced.
#[test]
fn install_creates_replaces_and_refuses_an_entry_that_appeared() {
    let temp = tempfile::tempdir().unwrap();
    let held = root(temp.path());
    let pass = Pass::begin(&held, &[]).unwrap();
    let parent = pass.parent_for_write("a/b/new.txt", true).unwrap().unwrap();
    let name = CString::new(".gossil-tmp-x").unwrap();
    let Installed::Done(seen) = pass
        .install(&parent, "a/b/new.txt", &name, b"one", true, None)
        .unwrap()
    else {
        panic!("conflict")
    };
    let path = temp.path().join("a/b/new.txt");
    assert_eq!(std::fs::read(&path).unwrap(), b"one");
    assert_eq!(seen.executable(), 1);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    let OnDisk::Leaf { seen, .. } = pass.locate("a/b/new.txt").unwrap() else {
        panic!("absent")
    };
    let Installed::Done(_) = pass
        .install(&parent, "a/b/new.txt", &name, b"two", false, Some(&seen))
        .unwrap()
    else {
        panic!("conflict")
    };
    assert_eq!(std::fs::read(&path).unwrap(), b"two");
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
    // A replace refuses a file whose facts changed, and a new file refuses a name
    // that exists. Neither leaves its temporary file.
    let Installed::Conflict(_) = pass
        .install(&parent, "a/b/new.txt", &name, b"three", false, Some(&seen))
        .unwrap()
    else {
        panic!("replaced a changed file")
    };
    let Installed::Conflict(_) = pass
        .install(&parent, "a/b/new.txt", &name, b"three", false, None)
        .unwrap()
    else {
        panic!("replaced an existing file")
    };
    assert_eq!(std::fs::read(&path).unwrap(), b"two");
    assert!(!temp.path().join("a/b/.gossil-tmp-x").exists());
}

/// A file in place of a directory blocks the path, and a symlink is never
/// followed.
#[test]
fn locate_and_parents_follow_no_symlink() {
    let temp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("file"), b"x").unwrap();
    std::os::unix::fs::symlink(outside.path(), temp.path().join("link")).unwrap();
    let held = root(temp.path());
    let pass = Pass::begin(&held, &[]).unwrap();
    assert!(matches!(
        pass.locate("file/x").unwrap(),
        OnDisk::Blocked {
            kind: LeafKind::File,
            ..
        }
    ));
    assert!(matches!(
        pass.locate("link/x").unwrap(),
        OnDisk::Blocked {
            kind: LeafKind::Symlink,
            ..
        }
    ));
    assert!(matches!(
        pass.locate("link").unwrap(),
        OnDisk::Leaf {
            kind: LeafKind::Symlink,
            ..
        }
    ));
    assert!(matches!(pass.locate("none/x").unwrap(), OnDisk::Absent));
    assert_eq!(
        pass.parent_for_write("link/x", true)
            .unwrap()
            .err()
            .unwrap(),
        "link"
    );
    assert_eq!(
        pass.parent_for_write("file/x", true)
            .unwrap()
            .err()
            .unwrap(),
        "file"
    );
    assert!(std::fs::read_dir(outside.path()).unwrap().next().is_none());
}

/// Removal checks the facts, a directory goes only when empty, and a leftover
/// temporary file goes only when it is a prefix of the content.
#[test]
fn removal_and_leftovers_need_the_checked_state() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("d")).unwrap();
    std::fs::write(temp.path().join("d/f"), b"keep").unwrap();
    std::fs::write(temp.path().join("d/.t"), b"con").unwrap();
    let held = root(temp.path());
    let pass = Pass::begin(&held, &[]).unwrap();
    let parent = pass.parent_for_write("d/f", false).unwrap().unwrap();
    let OnDisk::Leaf { seen, .. } = pass.locate("d/f").unwrap() else {
        panic!("absent")
    };
    assert!(!pass.remove_directory("d").unwrap());
    let temp_name = CString::new(".t").unwrap();
    assert!(!pass.clear_temp(&parent, &temp_name, b"other").unwrap());
    assert!(pass.clear_temp(&parent, &temp_name, b"content").unwrap());
    std::fs::write(temp.path().join("d/f"), b"edit").unwrap();
    let mut changed = seen.clone();
    changed.0.inode ^= 1;
    assert!(
        pass.remove_leaf(&parent, "d/f", &changed)
            .unwrap()
            .is_some()
    );
    let OnDisk::Leaf { seen, .. } = pass.locate("d/f").unwrap() else {
        panic!("absent")
    };
    assert!(pass.remove_leaf(&parent, "d/f", &seen).unwrap().is_none());
    assert!(pass.remove_directory("d").unwrap());
    assert!(!temp.path().join("d").exists());
}

/// Each kind has a noun, and a FIFO is a special file, as a leaf and in a path.
#[test]
fn kinds_have_nouns_and_a_fifo_is_special() {
    let nouns: Vec<&str> = [
        LeafKind::File,
        LeafKind::Directory,
        LeafKind::Symlink,
        LeafKind::Other,
    ]
    .into_iter()
    .map(LeafKind::noun)
    .collect();
    assert_eq!(
        nouns,
        ["a file", "a directory", "a symlink", "a special file"]
    );
    let temp = tempfile::tempdir().unwrap();
    let fifo = CString::new(temp.path().join("p").into_os_string().into_encoded_bytes()).unwrap();
    // SAFETY: the name is a live NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let held = root(temp.path());
    let pass = Pass::begin(&held, &[]).unwrap();
    assert!(matches!(
        pass.locate("p").unwrap(),
        OnDisk::Leaf {
            kind: LeafKind::Other,
            ..
        }
    ));
    assert!(matches!(
        pass.locate("p/x").unwrap(),
        OnDisk::Blocked {
            kind: LeafKind::Other,
            ..
        }
    ));
}

/// The helpers turn results of system calls into values and errors that name the path.
#[test]
fn failed_calls_name_their_path() {
    let denied = || std::io::Error::from_raw_os_error(libc::EACCES);
    assert_eq!(present(Ok(7), "x").unwrap(), Some(7));
    assert_eq!(
        present::<()>(Err(std::io::Error::from_raw_os_error(libc::ENOENT)), "x").unwrap(),
        None
    );
    let error = present::<()>(Err(denied()), "a/b").unwrap_err();
    assert!(error.operation.contains("\"a/b\""), "{}", error.operation);
    assert!(failed("c")(denied()).operation.contains("\"c\""));
    assert_eq!(check(3).unwrap(), 3);
    assert!(check(-1).is_err());
}

/// Where the rename that refuses a name that exists is missing, a hard link and an
/// unlink do the same.
#[test]
fn the_link_fallback_refuses_a_name_that_exists() {
    let temp = tempfile::tempdir().unwrap();
    let held = root(temp.path());
    let pass = Pass::begin(&held, &[]).unwrap();
    let parent = pass.parent_for_write("f", false).unwrap().unwrap();
    let name = CString::new(".gossil-tmp-y").unwrap();
    NO_NATIVE_RENAME.with(|flag| flag.set(true));
    let first = pass.install(&parent, "f", &name, b"one", false, None);
    let second = pass.install(&parent, "f", &name, b"two", false, None);
    NO_NATIVE_RENAME.with(|flag| flag.set(false));
    assert!(matches!(first.unwrap(), Installed::Done(_)));
    assert!(matches!(second.unwrap(), Installed::Conflict(_)));
    assert_eq!(std::fs::read(temp.path().join("f")).unwrap(), b"one");
    assert!(!temp.path().join(".gossil-tmp-y").exists());
}

/// Set the mode of a path, and give it back to the cleanup at the end of a test.
struct Mode(std::path::PathBuf);

impl Mode {
    /// Set the mode.
    fn set(path: std::path::PathBuf, mode: u32) -> Self {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        Self(path)
    }
}

impl Drop for Mode {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

/// A directory that the user cannot read or search gives an error, never an entry in
/// the way or an absent path, and nothing is changed.
#[test]
fn a_directory_without_permission_is_an_error() {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    for name in ["locked", "hidden/s", "fixed/s"] {
        std::fs::create_dir_all(dir.join(name)).unwrap();
    }
    std::fs::write(dir.join("hidden/f"), b"h").unwrap();
    std::fs::write(dir.join("fixed/f"), b"f").unwrap();
    std::fs::write(dir.join("fixed/.t"), b"pre").unwrap();
    let held = root(dir);
    let pass = Pass::begin(&held, &[]).unwrap();
    let fixed = pass.parent_for_write("fixed/f", false).unwrap().unwrap();
    let OnDisk::Leaf { seen, .. } = pass.locate("fixed/f").unwrap() else {
        panic!("absent")
    };
    let hidden = pass.parent_for_write("hidden/f", false).unwrap().unwrap();
    let _locked = Mode::set(dir.join("locked"), 0o000);
    let _hidden = Mode::set(dir.join("hidden"), 0o600);
    let _fixed = Mode::set(dir.join("fixed"), 0o500);
    // No search permission: the lookups fail.
    assert!(pass.locate("locked/f").is_err());
    assert!(pass.parent_for_write("locked/f", false).is_err());
    assert!(pass.locate("hidden/f").is_err());
    assert!(pass.leaf(&hidden, "hidden/f").is_err());
    assert!(pass.remove_directory("hidden/s").is_err());
    let temp_name = CString::new(".t").unwrap();
    assert!(pass.clear_temp(&hidden, &temp_name, b"prefix").is_err());
    // No write permission: the changes fail.
    assert!(pass.parent_for_write("fixed/new/x", true).is_err());
    assert!(pass.remove_leaf(&fixed, "fixed/f", &seen).is_err());
    assert!(pass.remove_directory("fixed/s").is_err());
    assert!(pass.clear_temp(&fixed, &temp_name, b"prefix").is_err());
    let name = CString::new(".gossil-tmp-z").unwrap();
    assert!(
        pass.install(&fixed, "fixed/g", &name, b"g", false, None)
            .is_err()
    );
    drop((_locked, _hidden, _fixed));
    assert_eq!(std::fs::read(dir.join("fixed/f")).unwrap(), b"f");
    assert_eq!(std::fs::read(dir.join("fixed/.t")).unwrap(), b"pre");
    assert!(dir.join("fixed/s").is_dir() && dir.join("hidden/s").is_dir());
    assert!(!dir.join("fixed/new").exists() && !dir.join("fixed/g").exists());
}

/// Removal accepts a path that is already gone, and a mode change refuses a file that
/// changed or went away.
#[test]
fn absent_and_changed_files_are_handled() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("f"), b"one").unwrap();
    let held = root(temp.path());
    let pass = Pass::begin(&held, &[]).unwrap();
    let parent = pass.parent_for_write("f", false).unwrap().unwrap();
    let OnDisk::Leaf { seen, .. } = pass.locate("f").unwrap() else {
        panic!("absent")
    };
    assert!(pass.remove_leaf(&parent, "gone", &seen).unwrap().is_none());
    assert!(pass.remove_directory("gone").unwrap());
    let temp_name = CString::new(".t").unwrap();
    assert!(pass.clear_temp(&parent, &temp_name, b"x").unwrap());
    std::fs::write(temp.path().join("f"), b"longer").unwrap();
    let changed = pass.set_mode(&parent, "f", &seen, true).unwrap();
    assert!(changed.unwrap_err().contains("changed during the command"));
    assert!(pass.set_mode(&parent, "gone", &seen, true).is_err());
    assert_eq!(
        std::fs::metadata(temp.path().join("f"))
            .unwrap()
            .permissions()
            .mode()
            & 0o111,
        0
    );
}

/// Only regular files from the set, and directories above them, count. A symlink,
/// a name that is not UTF-8, a file in place of the directory and too deep a tree
/// do not count.
#[test]
fn holds_only_counts_only_allowed_files() {
    use std::os::unix::ffi::OsStrExt;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    for name in ["d/e", "s", "u"] {
        std::fs::create_dir_all(dir.join(name)).unwrap();
    }
    std::fs::write(dir.join("d/e/f"), b"f").unwrap();
    std::fs::write(dir.join("file"), b"x").unwrap();
    std::os::unix::fs::symlink("elsewhere", dir.join("s/l")).unwrap();
    std::fs::write(
        dir.join("u").join(std::ffi::OsStr::from_bytes(b"\xff")),
        b"x",
    )
    .unwrap();
    let held = root(dir);
    let pass = Pass::begin(&held, &[]).unwrap();
    let allowed: std::collections::BTreeSet<String> =
        ["d/e/f", "s/l", "file/x"].map(String::from).into();
    assert!(pass.holds_only("d", &allowed, 2).unwrap());
    assert!(!pass.holds_only("d", &allowed, 1).unwrap());
    assert!(!pass.holds_only("s", &allowed, 2).unwrap());
    assert!(!pass.holds_only("u", &allowed, 2).unwrap());
    assert!(!pass.holds_only("file", &allowed, 2).unwrap());
}

/// Set a test step that runs once at a named point.
fn once(point: &'static str, step: impl FnOnce() + 'static) {
    let mut step = Some(step);
    HOOK.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(move |at, _| {
            if at == point
                && let Some(step) = step.take()
            {
                step();
            }
            Ok(())
        }))
    });
}

/// Clear the test step.
fn clear() {
    HOOK.with(|slot| *slot.borrow_mut() = None);
}

/// A change during a command, between the check and the write, is a conflict or a
/// refusal, and the change is kept.
#[test]
fn changes_during_the_command_are_kept() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().to_path_buf();
    std::fs::write(dir.join("f"), b"one").unwrap();
    let held = root(&dir);
    let pass = Pass::begin(&held, &[]).unwrap();
    let parent = pass.parent_for_write("f", false).unwrap().unwrap();
    // A file that grows while it is hashed.
    let path = dir.join("f");
    once("hashed", move || std::fs::write(&path, b"grown").unwrap());
    let error = pass.hash_leaf(&parent, "f").unwrap_err();
    clear();
    assert!(error.operation.contains("changed while it was read"));
    // A file in place of a directory that the command just made.
    let path = dir.join("n");
    once("mkdir", move || {
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, b"user").unwrap();
    });
    let made = pass.parent_for_write("n/x", true).unwrap();
    clear();
    assert_eq!(made.err().unwrap(), "n");
    assert_eq!(std::fs::read(dir.join("n")).unwrap(), b"user");
    // A replaced file that goes away before the rename.
    let OnDisk::Leaf { seen, .. } = pass.locate("f").unwrap() else {
        panic!("absent")
    };
    let name = CString::new(".gossil-tmp-w").unwrap();
    let path = dir.join("f");
    once("temp", move || std::fs::remove_file(&path).unwrap());
    let gone = pass.install(&parent, "f", &name, b"new", false, Some(&seen));
    clear();
    let Installed::Conflict(reason) = gone.unwrap() else {
        panic!("wrote a file that went away")
    };
    assert!(reason.contains("went away"), "{reason}");
    assert!(!dir.join("f").exists() && !dir.join(".gossil-tmp-w").exists());
    // A new file that the user replaces just after the rename.
    let path = dir.join("f");
    once("placed", move || {
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"mine").unwrap();
    });
    let replaced = pass.install(&parent, "f", &name, b"new", false, None);
    clear();
    let Installed::Conflict(reason) = replaced.unwrap() else {
        panic!("missed the replaced file")
    };
    assert!(reason.contains("was replaced"), "{reason}");
    assert_eq!(std::fs::read(dir.join("f")).unwrap(), b"mine");
    // A temporary file that goes away before the rename of a new file.
    let path = dir.join(".gossil-tmp-w");
    once("temp", move || std::fs::remove_file(&path).unwrap());
    let lost = pass.install(&parent, "g", &name, b"new", false, None);
    clear();
    assert!(lost.is_err(), "renamed a temporary file that went away");
    assert!(!dir.join("g").exists());
}

/// The `Hashing` and `Prefix` writers hold nothing to flush.
#[test]
fn the_counting_writers_flush_nothing() {
    let mut hash = Hashing(crate::content_hash::Sha3_256::new());
    hash.write_all(b"abc").unwrap();
    hash.flush().unwrap();
    let mut prefix = Prefix {
        content: b"abc",
        offset: 0,
        same: true,
    };
    prefix.write_all(b"ab").unwrap();
    prefix.flush().unwrap();
    assert!(prefix.same && prefix.offset == 2);
    prefix.write_all(b"x").unwrap();
    assert!(!prefix.same);
}

/// A read for a saved row gives the bytes, refuses a file larger than the ceiling
/// without a read, refuses a file that changes during the read and refuses a path
/// that is not a regular file.
#[test]
fn read_leaf_reads_whole_files_or_refuses() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().to_path_buf();
    std::fs::write(dir.join("f"), b"one").unwrap();
    std::fs::create_dir(dir.join("d")).unwrap();
    let held = root(&dir);
    let pass = Pass::begin(&held, &[]).unwrap();
    let parent = pass.parent_for_write("f", false).unwrap().unwrap();
    let (bytes, _) = pass.read_leaf(&parent, "f", 3).unwrap().unwrap();
    assert_eq!(bytes, b"one");
    assert_eq!(pass.read_leaf(&parent, "f", 2).unwrap().unwrap_err(), 3);
    assert!(pass.read_leaf(&parent, "d", 3).is_err());
    let path = dir.join("f");
    once("read", move || std::fs::write(&path, b"grown").unwrap());
    let error = pass.read_leaf(&parent, "f", 8).unwrap_err();
    clear();
    assert!(error.operation.contains("changed while it was read"));
}
