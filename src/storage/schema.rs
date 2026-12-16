//! Install six accepted DDL inputs for catalog1 or empty catalog 25 inside the borrowed writer.
//!
//! ## Recommendations
//! Install only as part of complete repository initialization; validate before admission.
use super::{StorageError, WriteTransaction, content::Budget, metered_query::SqlWork};

/// The exact schema inputs of catalog1.
///
/// At installation, catalog 25 substitutes its adapter and the checkout tables of
/// catalog 16.
const DDL: [&str; 6] = [
    include_str!("schema/native-repository.sql"),
    include_str!("schema/adapter-v4.sql"),
    include_str!("schema/checkout.sql"),
    include_str!("schema/local-bindings-v3.sql"),
    include_str!("schema/typed-projections.sql"),
    include_str!("schema/discussion-projections-v3.sql"),
];

#[cfg(test)]
pub(super) mod catalog_injection {
    use std::cell::RefCell;
    thread_local! {
        pub(in crate::storage) static ROWS: RefCell<Option<Vec<Vec<libsql::Value>>>> = const { RefCell::new(None) };
    }
    pub(in crate::storage) struct Reset;
    impl Reset {
        pub(in crate::storage) fn consumed(&self) {
            ROWS.with(|slot| assert!(slot.borrow().is_none()));
        }
    }
    impl Drop for Reset {
        fn drop(&mut self) {
            ROWS.with(|slot| *slot.borrow_mut() = None);
        }
    }
}

/// Encode owned catalog fields, including native nullable SQL definitions.
/// # Arguments
/// * `value` - Owned typed catalog field to encode.
/// * `bytes` - Input bytes for this operation.
/// # Returns
/// Success after encoding the typed catalog field.
/// # Errors
/// Rejects unsupported native catalog value types.
fn encode_catalog_value(value: libsql::Value, bytes: &mut Vec<u8>) -> Result<(), StorageError> {
    match value {
        libsql::Value::Text(value) => {
            bytes.extend_from_slice(&(value.len() as u64).to_be_bytes());
            bytes.extend_from_slice(value.as_bytes());
        }
        libsql::Value::Null => bytes.extend_from_slice(&u64::MAX.to_be_bytes()),
        _ => return Err(StorageError::state("corrupt schema catalog value")),
    }
    Ok(())
}

/// The catalog that this build creates and that new routes admit (CAT-04).
///
/// Older routes still admit catalog 1. A metered route admits only this catalog.
pub(super) const NEWEST_CATALOG: i64 = 25;

/// The registered raw schema fingerprint of catalog 25 (CAT-04), which CAT-T02 compares.
///
/// It covers every row of [`CATALOG_ROWS`] of a fresh repository. No fingerprint of
/// catalog 4, 5 or 6 is registered, because the marker check refuses those repositories.
const CATALOG25_FINGERPRINT: &str =
    "6aa00b31b90bc50a749497e048e6b8d7a3ce2383d9aeb9a8329e399e251f9fa7";

/// The registered fingerprint of catalog 25 with the lock against stock Fossil, which
/// [`FOSSIL_LOCK`] adds to the rows of [`CATALOG25_FINGERPRINT`].
const CATALOG25_LOCKED_FINGERPRINT: &str =
    "8ad94cc610b4b528f51278564c9710940812628d893bed820f3501817c3c77b9";

/// The names that catalog 25 adds to catalog 24: the table of the code card of each check-in
/// C and its index.
const CATALOG25_NAMES: [&str; 2] = ["g_code_card", "g_code_card_code"];

/// Each command refuses these fingerprints of catalog 24, of Gossil 0.81.0, as an older
/// catalog, with exit 78.
///
/// They are the fingerprints without and with the lock against stock Fossil. Catalog 24
/// has the tables, columns and indexes of catalog 23, and the check of its marker names
/// catalog 24. Catalog 25 adds the code card of each check-in C and one compartment branch
/// for each code branch. Gossil 0.81 would read the notes of a code commit by the date and
/// the receipt, and take the tip of a branch that no longer exists. So a later build refuses
/// a catalog 24 SQLite file, and 0.81 refuses a catalog 25 SQLite file by its marker.
const CATALOG24_FINGERPRINTS: [&str; 2] = [
    "59b9ff9d81064cc09cccc84b333d3c59e48bd14d390038f0cc6567d51eb17a3e",
    "76aa549dee056ce1c9fb2681a130f7031f969d42661671a4b5b71f736bbebed9",
];

/// Each command refuses these fingerprints of catalog 23, of Gossil 0.79.0 and 0.80.0, as
/// an older catalog, with exit 78.
///
/// They are the fingerprints without and with the lock against stock Fossil. Catalog 23
/// has the tables, columns and indexes of catalog 24, and the check of its marker names
/// catalog 23. `gos v source publish` makes the registry entry of a Git repository public.
/// Gossil 0.80 refuses such a SQLite file as a public attachment on a private task, and
/// tells the user to restore a backup, which would lose the work since then. So a later
/// build refuses a catalog 23 SQLite file, and 0.80 refuses a catalog 24 SQLite file by its
/// marker.
const CATALOG23_FINGERPRINTS: [&str; 2] = [
    "c4d2ae139ef46abb9598e3ef3eb5d9b085cf3904d4598069e8f29e6f4e53e25a",
    "efd4c33a55167afc3df6d4fe2d91a1aa598e5fcc0fc9ed794b4020b8326a7918",
];

/// The two indexes that catalog 23 adds to the names of catalogs 21 and 22, on the relation
/// and on the change of a point. Catalog 24 keeps them.
const CATALOG23_NAMES: [&str; 2] = ["g_change_point_relation", "g_change_point_change"];

/// Each command refuses these fingerprints of catalog 22, of Gossil 0.78.0 and 0.78.1, as
/// an older catalog, with exit 78.
///
/// They are the fingerprints without and with the lock against stock Fossil. Catalog 22
/// has the tables and columns of catalog 23, without the indexes [`CATALOG23_NAMES`], and
/// the check of its marker names catalog 22. `gos v commit --change` writes a version of
/// the native history, and Gossil 0.78 reads each version as a Git commit. So its `change
/// show` would print such a version as a Git commit, and its `show --at git:PREFIX` would
/// find it. A later build therefore refuses a catalog 22 SQLite file, and 0.78 refuses a
/// catalog 23 SQLite file by its marker.
const CATALOG22_FINGERPRINTS: [&str; 2] = [
    "29422cda73c56824a4f3d6a993317ca332f3cd25f42fe1eb5bb55677cf71937f",
    "6e76fc28c73f3da75a1f3441a198314b79378aff4dae7f9686e5dbc3f5616930",
];

/// Each command refuses these fingerprints of catalog 21, of Gossil 0.77.0, as an older
/// catalog, with exit 78.
///
/// They are the fingerprints without and with the lock against stock Fossil. Catalog 21
/// has the tables, columns and indexes of catalog 22, and the check of its marker names
/// catalog 21. Gossil 0.77 does not read the restore guard, the config row
/// `gossil-restore-guard`, so after a restore that went back to an older list of path
/// patterns it would record a working file that was private in a public check-in. So a
/// later build refuses a catalog 21 SQLite file, and 0.77 refuses a catalog 22 SQLite file
/// by its marker.
const CATALOG21_FINGERPRINTS: [&str; 2] = [
    "29e2a56c0d678d59f9b3ced68dddf93023b388d2bb782dd181e1a88f19552e63",
    "fa7f4e0b6a0e53cf7e8495374085a8f103cda26344e3b5dea0f0e794e582f030",
];

/// The index that catalog 21 adds to the names of catalogs 12 to 20, on the change of a
/// done mark. Catalogs 22 and 23 keep it.
const CATALOG21_NAME: &str = "g_change_done_change";

/// Each command refuses these fingerprints of catalog 20, of Gossil 0.76.0, as an older
/// catalog, with exit 78.
///
/// They are the fingerprints without and with the lock against stock Fossil. Catalog 20
/// has the tables and columns of catalog 21, without the index [`CATALOG21_NAME`], and the
/// check of its marker names catalog 20. Gossil 0.76 holds the table of a supersession
/// required-empty, and its proof refuses a point written by hand. Because its reads check
/// neither a supersession nor a point written by hand, its `change show` and `show --at`
/// would show a withdrawn point as live, and its `point:PREFIX` would read it. So a later build refuses a catalog 20 SQLite file, and
/// 0.76 refuses a catalog 21 SQLite file by its marker.
const CATALOG20_FINGERPRINTS: [&str; 2] = [
    "fa548a7e661545cad2c1f14de8ba5aeebd340becb58d6e8279113a684ecd0f3e",
    "4e84938b7a196e4c597eb3ccd1b07c4edcd7b766e656ccb9f0baa0fe5aa18169",
];

/// Each command refuses these fingerprints of catalog 19, of Gossil 0.73.0 to 0.75.0, as
/// an older catalog, with exit 78.
///
/// They are the fingerprints without and with the lock against stock Fossil. Catalog 19
/// has the tables and columns of catalog 20, but the check of its marker names catalog
/// 19. Gossil 0.75 holds the table of a done mark required-empty, refuses an `implements`
/// link, and its full proof refuses the ticket change of a description. So it would
/// refuse a SQLite file with a done mark only with the message of a table that must stay
/// empty, and its `change show` would print no description and no done mark. So a later
/// build refuses a catalog 19 SQLite file, and 0.75 refuses a catalog 20 SQLite file by
/// its marker.
const CATALOG19_FINGERPRINTS: [&str; 2] = [
    "060992a36f4790576fba8f05a777558f2305da49b698e2ecdd0e88f442c5ffa0",
    "1afbee4f6a0b6583546ab351c6c64538c9553c6e28cbd3c30891fcfc87c5cc48",
];

/// Each command refuses these fingerprints of catalog 18, of Gossil 0.72.0 and 0.72.1, as
/// an older catalog, with exit 78.
///
/// They are the fingerprints without and with the lock against stock Fossil. Catalog 18
/// has the tables and columns of catalog 20, but the check of its marker names catalog
/// 18. Gossil 0.72 holds the tables of a version and a point required-empty, so each of
/// its writes and its `verify` refuse a SQLite file with a bound Git commit. But its
/// `change show` reads no point, and prints `points: none yet` for a change that has some.
/// So a later build refuses a catalog 18 SQLite file, and 0.72 refuses a catalog 19
/// SQLite file by its marker.
const CATALOG18_FINGERPRINTS: [&str; 2] = [
    "4325a92716d00f945d5fe0fdea001a0de6bd2056be77e7823b0a21b6082a928a",
    "15606e2d8fd858e8d1ff49e4b19da3d4998eb489edb20e67b7d145e64ccbb36e",
];

/// Each command refuses these fingerprints of catalog 17, of Gossil 0.68.0 to 0.71.0, as
/// an older catalog, with exit 78.
///
/// They are the fingerprints without and with the lock against stock Fossil. Catalog 17
/// has the tables and columns of catalog 20, but the check of its marker names catalog
/// 17. Gossil 0.71.0 holds the tables of a change required-empty. But its `open`, `close`
/// and `user default` write a SQLite file that holds a change, and its `close` leaves the
/// current change of the working copy that it closes. So a later build refuses a catalog
/// 17 SQLite file, and 0.71.0 refuses a catalog 18 SQLite file by its marker.
const CATALOG17_FINGERPRINTS: [&str; 2] = [
    "eb7e7b796f4593dc8c04e98c93fd515105f833db1c98453193b5f5a9d4b715fa",
    "c1a565f8012601df92fd0d617c8deb4211372abae93e3a0d72b1ea09d1e4bb64",
];

/// Each command refuses these fingerprints of catalog 16, of Gossil 0.64.0 to 0.67.0, as
/// an older catalog, with exit 78.
///
/// They are the fingerprints without and with the lock against stock Fossil. Catalog 16
/// has the tables and columns of catalog 20, but the check of its marker names catalog
/// 16. Gossil 0.67.0 does not read a private ticket change of the path patterns of a
/// compartment, so it would claim a path by the old patterns and could add it as code. So
/// a later build refuses a catalog 16 SQLite file, and 0.67.0 refuses a catalog 17 SQLite
/// file by its marker.
const CATALOG16_FINGERPRINTS: [&str; 2] = [
    "c635131639a63cf40678667acce174cb162e7a793ec2ef1376f99e2c8db29d2e",
    "64fcba8919521a07469dc6b324a3668cb17055e2ac33a99dfb070b11ebf62627",
];

/// Each command refuses these fingerprints of catalog 15, of Gossil 0.63.0, as an older
/// catalog, with exit 78.
///
/// They are the fingerprints without and with the lock against stock Fossil. Catalog 15
/// has the tables of catalog 16, but its `g_vfile` and `g_undo_vfile` have no column
/// `compartment`, and the check of its marker names catalog 15. Gossil 0.63.0 would read
/// a working file of a compartment as a working file of the code, so a later build refuses
/// its SQLite file, and 0.63.0 refuses the SQLite file of a later catalog by its marker.
const CATALOG15_FINGERPRINTS: [&str; 2] = [
    "ab2b9c08ba9d758df94248eb445ade686f0bbdb1abcea570e2560bf9aed80c72",
    "7d64c880b0fd0fa16b79850a55b3c117669fcac5e160f9128c61c46d8537c383",
];

/// Each command refuses these fingerprints of catalog 14, of Gossil 0.62.0, as an older
/// catalog, with exit 78.
///
/// They are the fingerprints without and with the lock against stock Fossil. Catalog 14
/// has the tables and columns of catalog 15, but the check of its marker in `g_storage`
/// names catalog 14. Gossil 0.62.0 read the agentic paths from the config row
/// `gossil-agentic-glob`, and not from the compartments, so a later build refuses its
/// SQLite file, and 0.62.0 refuses the SQLite file of a later catalog by its marker.
const CATALOG14_FINGERPRINTS: [&str; 2] = [
    "3e017df1498d610f4fa1ff6ba0104f82efcf519a79abc33fbc7cb2eee314069b",
    "a3a03a941fea01a2f5dfefa2fd6e2bb6cd4039545be9f68e4665ff01cb102957",
];

/// Each command refuses these fingerprints of catalog 13, of Gossil 0.59.0 to 0.61.1, as
/// an older catalog, with exit 78.
///
/// They are the fingerprints without and with the lock against stock Fossil. Catalog 13
/// has the tables of catalog 14, but its tables `ticket` and `ticketchng` have no column
/// `gossil_paths`.
const CATALOG13_FINGERPRINTS: [&str; 2] = [
    "f3209910419a51333767f8f22d4e1c426a14dd72925ff873c038143cb449b056",
    "9f3fe98bf2d134a5a04766478124c3c84418f3bf0d2c855cbd6c7a7a92934c31",
];

/// Each command refuses these fingerprints of catalog 12, of Gossil 0.58.0, as an older
/// catalog, with exit 78.
///
/// They are the fingerprints without and with the lock against stock Fossil. Catalog 12
/// has the tables and columns of catalog 13, but its `g_purged` has no `CHECK` on the
/// hash, and its key is the hash alone.
const CATALOG12_FINGERPRINTS: [&str; 2] = [
    "9542413bb97613ccfc3e5397adceb18d146844dfa6da0860faceaff3f966a307",
    "cd86384034aa09a0455b9f1e2bd2140582c75359472efb3a31185de134393981",
];

/// The fingerprints of catalog 11, of Gossil 0.57.0, without and with the lock against
/// stock Fossil. Each command refuses them as an older catalog, with exit 78.
const CATALOG11_FINGERPRINTS: [&str; 2] = [
    "710eeb74e944c875f56ddb9ee610ad07bf4bb09a07b9fb4af5e16b996bfc85a7",
    "5d128c096951d85ce4cd12bde41317a2e34c8b7258871c6bffae970f6f648af6",
];

/// The fingerprints of catalog 10, of Gossil 0.56.0 to 0.56.3, without and with the lock
/// against stock Fossil. Each command refuses them as an older catalog, with exit 78.
const CATALOG10_FINGERPRINTS: [&str; 2] = [
    "4ec63cd5576a9ef3c446146206ddeb2d756178916da7429e605d1a891a167e8f",
    "6c37888fd046f2c6f4c8e65dd2ae8c497fa54f174759dedcdb3688876e465dd9",
];

/// The fingerprints of catalog 9, of Gossil 0.46.0 to 0.55.0, without and with the lock
/// against stock Fossil. Each command refuses them as an older catalog, with exit 78.
const CATALOG9_FINGERPRINTS: [&str; 2] = [
    "ada10c478bfcd17c53d8cb4c53bf33c65b6221cbec4ebd3575fa6b04a4345a88",
    "bd5411ad34d721f6f1037917ee429e47329ead6f17103fb618d9327a88bb4279",
];

/// The lock against stock Fossil, which `gos v lock` adds.
///
/// Stock Fossil takes a file as a repository only when 7 names of its schema are among
/// `blob`, `delta`, `rcvfrom`, `user`, `config`, `mlink` and `plink`
/// (`db_looks_like_a_repository` of its `db.c`). SQLite keeps the names of triggers
/// apart from the names of tables, so this trigger adds an eighth name, and every stock
/// command that opens the file as a repository refuses it with `not a valid
/// repository`. The trigger changes no table. It runs before a delete from `g_storage`,
/// which is never deleted, and `WHEN 0` keeps it from running. The catalog fingerprint
/// holds its exact text, so a trigger of any other text is refused.
pub(super) const FOSSIL_LOCK: &str = "CREATE TRIGGER \"user\" BEFORE DELETE ON g_storage WHEN 0 BEGIN SELECT 'gos v lock: stock Fossil counts this trigger as its table user and refuses the file; gos v unlock drops it'; END";

/// Drop the lock against stock Fossil, for `gos v unlock`.
pub(super) const FOSSIL_UNLOCK: &str = "DROP TRIGGER \"user\"";

/// Count the triggers named `user`.
///
/// The count is 1 when the file holds the lock, and 0 when not.
pub(super) const FOSSIL_LOCKED: &str =
    "SELECT count(*) FROM sqlite_schema WHERE type='trigger' AND name='user'";

/// The fingerprint of catalog 8, of Gossil 0.45.0, before `g_receive`. Each
/// command refuses it as an older catalog, with exit 78.
const CATALOG8_FINGERPRINT: &str =
    "46ce701fcaf2b5dde6365ba8451f8a438d4afc70a5b51a46df2a7ae059f35a5e";

/// The fingerprints of catalog 7, of Gossil 0.43.0 and of 0.42.0 and earlier. Each
/// command refuses them as an older catalog, with exit 78.
const CATALOG7_FINGERPRINTS: [&str; 2] = [
    "c07543b520ad96a180cc350df7381017a5accb9db2ae025b3c3ae1d611bcc889",
    "857de5f1d64408aef9d3e3e8ae9cb00ec8f0aff289a0fd821fe63690643a5d66",
];

/// The table of catalog 11 that catalog 12 drops, which held the receipts of publication.
/// The proof checks each public check-in by the rules of Fossil, whoever wrote it.
const CATALOG11_ONLY_NAME: &str = "g_public_receipt";

/// The tables that catalog 12 adds to catalog 11, the private ledger and the tag-check
/// table.
const CATALOG12_NAMES: [&str; 2] = ["g_private_ledger", "g_control_card"];

/// The tables of catalog 10 that catalog 11 drops, which held the scope of each path and
/// the selectors. A working copy has one head, so no command writes them.
const CATALOG10_ONLY_NAMES: [&str; 6] = [
    "g_checkin_scope",
    "g_path_scope",
    "g_pending_path",
    "g_selector",
    "g_selector_member",
    "g_selector_revision",
];

/// The names that catalog 10 adds to catalog 9, which are the tables and indexes of the
/// compartment addressing amendment.
const CATALOG10_NAMES: [&str; 22] = [
    "g_source_location",
    "g_current_change",
    "g_checkout_compartment",
    "g_checkout_agentic",
    "g_purged",
    "g_compartment",
    "g_change",
    "g_change_record",
    "g_change_record_change",
    "g_change_supersedes",
    "g_change_supersedes_reverse",
    "g_change_edge",
    "g_change_resolution",
    "g_change_lineage",
    "g_change_issue",
    "g_change_issue_issue",
    "g_change_commit",
    "g_change_commit_record",
    "g_change_point",
    "g_change_point_member",
    "g_change_done",
    "g_change_landing",
];

/// Every schema object outside SQLite's own, with its stored definition, in a fixed order.
///
/// SQLite's own objects are its tables `sqlite_sequence` and `sqlite_stat1` to
/// `sqlite_stat4`, and the indexes of `UNIQUE` and `PRIMARY KEY` constraints. Such an index
/// has no SQL, and its name starts with `sqlite_autoindex_`. Every other row counts,
/// including an object whose name starts with `sqlite_`, which a person can add only by an
/// edit of the schema by hand. The query also counts a name such as `sqliteXuser`, which
/// `LIKE 'sqlite_%'` would leave out.
const CATALOG_ROWS: &str = "SELECT type,name,tbl_name,sql FROM sqlite_schema WHERE NOT ((type='table' AND name IN('sqlite_sequence','sqlite_stat1','sqlite_stat2','sqlite_stat3','sqlite_stat4')) OR (type='index' AND sql IS NULL AND substr(name,1,17)='sqlite_autoindex_')) ORDER BY type,name";

/// At most two storage markers, so that a duplicate marker is visible.
const MARKER_ROWS: &str = "SELECT storage_version FROM g_storage LIMIT 2";

/// Count the bytes that [`catalog_version`] encodes for `rows`, before it encodes them.
///
/// # Arguments
/// * `rows` - Materialized schema rows of [`CATALOG_ROWS`].
///
/// # Returns
/// Eight length bytes for each value, plus the bytes of each text value.
///
/// # Errors
/// Rejects arithmetic overflow.
fn encoded_catalog_len(rows: &[Vec<libsql::Value>]) -> Result<usize, StorageError> {
    rows.iter()
        .flatten()
        .try_fold(0usize, |total, value| {
            let text = match value {
                libsql::Value::Text(text) => text.len(),
                _ => 0,
            };
            total.checked_add(8)?.checked_add(text)
        })
        .ok_or_else(|| StorageError::state("catalog encoding size overflow"))
}

/// Map the schema rows of a repository to the catalog that they define.
///
/// # Arguments
/// * `rows` - Materialized schema rows of [`CATALOG_ROWS`].
///
/// # Returns
/// The catalog version whose registered fingerprint the rows match.
///
/// # Errors
/// Rejects an unregistered object, a missing required object, a value of the wrong
/// type and a fingerprint that no supported catalog has.
fn catalog_version(rows: Vec<Vec<libsql::Value>>) -> Result<i64, StorageError> {
    use std::collections::BTreeSet;
    let required: BTreeSet<&str> = include_str!("schema/required-names.txt").lines().collect();
    let required12: BTreeSet<&str> = include_str!("schema/required-names-catalog12.txt")
        .lines()
        .collect();
    // Catalogs 21 and 22 have each name of catalog 12 and one index.
    let mut catalog21 = required12.clone();
    catalog21.insert(CATALOG21_NAME);
    // Catalogs 23 and 24 have each name of catalog 21 and two indexes.
    let mut catalog23 = catalog21.clone();
    catalog23.extend(CATALOG23_NAMES);
    // Catalog 25 has each name of catalog 24, the table of the code cards and its index.
    let mut catalog25 = catalog23.clone();
    catalog25.extend(CATALOG25_NAMES);
    // Catalogs 12 to 20 have the same names, which the fingerprint tells apart.
    // Catalog 11 has each name of catalog 12 except the private ledger and the tag-check
    // table, and it also has the table of the receipts of publication. The set below
    // holds these names, so that the fingerprints of catalog 11 name it.
    let mut catalog11 = required12.clone();
    for name in CATALOG12_NAMES {
        catalog11.remove(name);
    }
    catalog11.insert(CATALOG11_ONLY_NAME);
    // Catalog 10 has each name of catalog 11 and the tables of the scope of each path and
    // of the selectors.
    let mut catalog10 = catalog11.clone();
    catalog10.extend(CATALOG10_ONLY_NAMES);
    // Catalog 9 has each name of catalog 10 but the names of the compartment addressing
    // amendment.
    let mut catalog9 = catalog10.clone();
    for name in CATALOG10_NAMES {
        catalog9.remove(name);
    }
    // Catalogs 7 and 8 have each name of catalog 9 but `g_receive` and `g_admitted`.
    let mut older = catalog9.clone();
    older.remove("g_receive");
    older.remove("g_admitted");
    let mut seen = BTreeSet::new();
    let mut bytes = Vec::new();
    for row in rows {
        let Some(libsql::Value::Text(name)) = row.get(1) else {
            return Err(StorageError::state("corrupt schema object name"));
        };
        if !required.contains(name.as_str())
            && !catalog10.contains(name.as_str())
            && !CATALOG12_NAMES.contains(&name.as_str())
            && name != CATALOG21_NAME
            && !CATALOG23_NAMES.contains(&name.as_str())
            && !CATALOG25_NAMES.contains(&name.as_str())
        {
            let trigger = row.first() == Some(&libsql::Value::Text("trigger".into()));
            let optional = ["fx_", "ticket", "fts", "subscriber", "alert"]
                .iter()
                .any(|prefix| name.starts_with(prefix));
            let reason = if trigger {
                "unregistered persistent trigger"
            } else if optional {
                "unsupported optional native schema family"
            } else {
                "unregistered persistent schema object"
            };
            return Err(StorageError::state(format!("{reason}: {name}")));
        }
        seen.insert(name.clone());
        for value in row {
            encode_catalog_value(value, &mut bytes)?;
        }
    }
    let seen: BTreeSet<&str> = seen.iter().map(String::as_str).collect();
    if seen != required
        && seen != catalog25
        && seen != catalog23
        && seen != catalog21
        && seen != required12
        && seen != catalog11
        && seen != catalog10
        && seen != catalog9
        && seen != older
    {
        return Err(StorageError::state(
            "missing required repository catalog object",
        ));
    }
    let digest = crate::content_hash::sha3(&bytes, 256)
        .ok_or_else(|| StorageError::state("catalog fingerprint unavailable"))?;
    match crate::content_hash::hex(&digest).as_str() {
        "35862e3d85100f9415d63bbb04e6a8e9540e2a53595de25bc44a7ddf478c3e1e" => Ok(1),
        CATALOG25_FINGERPRINT | CATALOG25_LOCKED_FINGERPRINT => Ok(NEWEST_CATALOG),
        hash if CATALOG24_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(24)),
        hash if CATALOG23_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(23)),
        hash if CATALOG22_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(22)),
        hash if CATALOG21_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(21)),
        hash if CATALOG20_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(20)),
        hash if CATALOG19_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(19)),
        hash if CATALOG18_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(18)),
        hash if CATALOG17_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(17)),
        hash if CATALOG16_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(16)),
        hash if CATALOG15_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(15)),
        hash if CATALOG14_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(14)),
        hash if CATALOG13_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(13)),
        hash if CATALOG12_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(12)),
        hash if CATALOG11_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(11)),
        hash if CATALOG10_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(10)),
        hash if CATALOG9_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(9)),
        CATALOG8_FINGERPRINT => Err(StorageError::older_catalog(8)),
        hash if CATALOG7_FINGERPRINTS.contains(&hash) => Err(StorageError::older_catalog(7)),
        hash => Err(StorageError::state(format!(
            "unsupported repository catalog: {hash}"
        ))),
    }
}

/// Require any stored marker to name the catalog that the schema defines.
///
/// During construction, a bare schema has no marker yet.
///
/// # Arguments
/// * `markers` - Materialized rows of [`MARKER_ROWS`].
/// * `version` - Catalog version that the schema rows define.
///
/// # Returns
/// Unit when no marker exists or the one marker equals `version`.
///
/// # Errors
/// Rejects a different, duplicate or mistyped marker.
fn check_marker(markers: &[Vec<libsql::Value>], version: i64) -> Result<(), StorageError> {
    if !markers.is_empty() && markers != [vec![libsql::Value::Integer(version)]] {
        return Err(StorageError::state(
            "storage marker differs from exact repository catalog",
        ));
    }
    Ok(())
}

impl WriteTransaction<'_> {
    /// Compare every catalog object and stored definition against the accepted full schema.
    /// # Returns
    /// Success when the stored schema exactly matches the required catalog.
    /// # Errors
    /// Rejects missing or changed required objects, unsupported schemas, unexpected triggers and SQL errors.
    pub(super) async fn validate_catalog(&mut self) -> Result<(), StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = async {
            let rows = self.query_bound(CATALOG_ROWS, vec![]).await?;
            #[cfg(test)]
            let rows = catalog_injection::ROWS
                .with(|slot| slot.borrow_mut().take())
                .unwrap_or(rows);
            let version = catalog_version(rows)?;
            let markers = self.query_bound(MARKER_ROWS, vec![]).await?;
            check_marker(&markers, version)
        }
        .await;
        self.record(result)
    }

    /// Admit only the newest catalog, and charge every result to the operation's allowances.
    ///
    /// The checks are those of [`Self::validate_catalog`]. This route also refuses an
    /// older catalog that the schema defines exactly.
    ///
    /// # Arguments
    /// * `sql` - The operation's remaining SQL rows and payload bytes.
    /// * `content` - The operation's decoded content budget, which also pays for the
    ///   fingerprint encoding.
    ///
    /// # Returns
    /// Unit when the schema is exactly the newest catalog and any marker agrees.
    ///
    /// # Errors
    /// Returns an earlier latched failure, and latches every schema refusal, an older
    /// catalog, exhausted SQL or content work and engine failures.
    pub(super) async fn validate_catalog_with_sql(
        &mut self,
        sql: &mut SqlWork,
        content: &mut Budget,
    ) -> Result<(), StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = async {
            let rows = self
                .query_bound_work(CATALOG_ROWS, vec![], 4, sql, content)
                .await?;
            content.charge_decoded(encoded_catalog_len(&rows)?)?;
            let version = catalog_version(rows)?;
            if version != NEWEST_CATALOG {
                return Err(StorageError::state(format!(
                    "repository catalog {version} is not the newest catalog {NEWEST_CATALOG}"
                )));
            }
            let markers = self
                .query_bound_work(MARKER_ROWS, vec![], 1, sql, content)
                .await?;
            check_marker(&markers, version)
        }
        .await;
        self.record(result)
    }
    /// Install the complete catalog1 schema for bound repository creation.
    /// # Returns
    /// Success after installing all required schema objects.
    /// # Errors
    /// Returns SQL errors while installing the required schema.
    pub(super) async fn install_schema(&mut self) -> Result<(), StorageError> {
        self.install_schema_catalog(false).await
    }
    /// Install the exact catalog 25 adapter and the checkout tables of catalog 16 with the
    /// four unchanged base DDL inputs.
    /// # Returns
    /// Success after all schema inputs execute inside the owned writer.
    /// # Errors
    /// Returns the first latched failure or SQL installation error.
    pub(super) async fn install_schema_newest(&mut self) -> Result<(), StorageError> {
        self.install_schema_catalog(true).await
    }
    /// Select the constructor's exact schema without migrating an existing file.
    /// # Arguments
    /// * `newest` - Select the adapter and checkout tables of the newest catalog.
    /// # Returns
    /// Success after complete installation.
    /// # Errors
    /// Preserves the first SQL or transaction failure.
    async fn install_schema_catalog(&mut self, newest: bool) -> Result<(), StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = async {
            for (index, sql) in DDL.into_iter().enumerate() {
                let sql = match (newest, index) {
                    (true, 1) => include_str!("schema/adapter-catalog25.sql"),
                    (true, 2) => include_str!("schema/checkout-catalog16.sql"),
                    _ => sql,
                };
                self.connection().execute_batch(sql).await?;
            }
            Ok(())
        }
        .await;
        self.record(result)
    }
}

#[cfg(test)]
mod tests {
    use crate::storage::LocalStore;
    use libsql::Value;

    #[tokio::test(flavor = "current_thread")]
    async fn owned_catalog_fields_decode_native_null_and_reject_typed_corruption_atomically() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("catalog-result-rollback");
        let mut store = LocalStore::open(&path).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("CREATE TABLE audit(value)").await.unwrap();
        tx.commit().await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        let rows = tx.query("SELECT NULL, 'native', 42").await.unwrap();
        let mut encoded = Vec::new();
        super::encode_catalog_value(rows[0][0].clone(), &mut encoded).unwrap();
        super::encode_catalog_value(rows[0][1].clone(), &mut encoded).unwrap();
        assert_eq!(
            encoded,
            [
                u64::MAX.to_be_bytes().as_slice(),
                6u64.to_be_bytes().as_slice(),
                b"native"
            ]
            .concat()
        );
        tx.execute("INSERT INTO audit VALUES(1)").await.unwrap();
        let reset = super::catalog_injection::Reset;
        super::catalog_injection::ROWS.with(|slot| {
            *slot.borrow_mut() = Some(vec![vec![
                Value::Text("table".into()),
                Value::Text("g_storage".into()),
                Value::Text("g_storage".into()),
                rows[0][2].clone(),
            ]])
        });
        let failure = tx.validate_catalog().await.unwrap_err();
        reset.consumed();
        assert_eq!(failure.operation, "corrupt schema catalog value");
        assert_eq!(tx.commit().await.unwrap_err().operation, failure.operation);
        drop(store);
        let mut store = LocalStore::open(&path).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        assert_eq!(
            tx.query("SELECT count(*) FROM audit").await.unwrap(),
            vec![vec![Value::Integer(0)]]
        );
        tx.rollback().await.unwrap();
    }
    /// The full DDL, including the checkout trigger, installs and rolls back atomically.
    #[tokio::test]
    async fn full_schema_install_is_owned_and_atomic() {
        let mut store = LocalStore::open_inner(":memory:", false).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.install_schema().await.unwrap();
        let catalog = tx
            .query("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name")
            .await
            .unwrap();
        assert!(catalog.len() > 70);
        assert!(catalog.contains(&vec![Value::Text("g_storage".into())]));
        assert!(catalog.contains(&vec![Value::Text("g_vmerge".into())]));
        tx.rollback().await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        assert_eq!(
            tx.query("SELECT count(*) FROM sqlite_schema")
                .await
                .unwrap(),
            vec![vec![Value::Integer(0)]]
        );
        tx.install_schema().await.unwrap();
        tx.validate_catalog().await.unwrap();
        tx.commit().await.unwrap();
    }

    /// The encoded length counts eight bytes for every value and the bytes of text only.
    #[test]
    fn encoded_catalog_length_counts_text_bytes_and_eight_bytes_per_value() {
        let rows = vec![vec![
            Value::Text("table".into()),
            Value::Null,
            Value::Integer(7),
        ]];
        assert_eq!(super::encoded_catalog_len(&rows).unwrap(), 3 * 8 + 5);
    }

    /// A schema row whose name is not text is corrupt, before any fingerprint.
    #[test]
    fn a_schema_row_without_a_text_name_is_corrupt() {
        for name in [Value::Null, Value::Integer(1)] {
            let rows = vec![vec![Value::Text("table".into()), name]];
            assert_eq!(
                super::catalog_version(rows).unwrap_err().operation,
                "corrupt schema object name"
            );
        }
    }

    /// No marker or the one equal marker passes, and every other marker set is refused.
    #[test]
    fn the_storage_marker_must_be_absent_or_equal_the_catalog() {
        super::check_marker(&[], 4).unwrap();
        super::check_marker(&[vec![Value::Integer(4)]], 4).unwrap();
        for markers in [
            vec![vec![Value::Integer(1)]],
            vec![vec![Value::Text("4".into())]],
            vec![vec![Value::Integer(4)], vec![Value::Integer(4)]],
        ] {
            assert_eq!(
                super::check_marker(&markers, 4).unwrap_err().operation,
                "storage marker differs from exact repository catalog"
            );
        }
    }
}
