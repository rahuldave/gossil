//! Authenticate the exact catalog7 scope and private-recording family.
//!
//! ## Recommendations
//! Keep catalog1 on its original validator. Charge shared work before retaining
//! catalog7 authority, then admit only the complete recorded-history projection.
use super::recorded_history::{RecordedHistory, bounded_rows, parse_recording_budgeted};
use super::update::{columns, ensure, text_value};
use super::{AdmissionLimits, ParseWork, Principal, StorageError, Value, validate_empty_root};
use crate::storage::{WriteTransaction, content::Budget};
use std::{os::unix::fs::MetadataExt, path::Path};

/// Describe fixed SQL queries that retain raw text bytes and native numeric values.
struct SnapshotTable {
    /// The table that the bounds read, which the test of the counts names.
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "only the test of the column counts reads the name"
        )
    )]
    table: &'static str,
    /// Number of physical columns, before type/value expansion.
    columns: usize,
    /// Scalar count and total retained byte lengths, evaluated before ownership.
    bounds: &'static str,
}
/// All nonempty authority surfaces in this exact initialized/recorded family.
/// Blob envelopes are authenticated by content reads, not copied into this proof;
/// their native type and byte length remain part of the sealed metadata.
const AUTHORITY_TABLES: &[SnapshotTable] = &[
    SnapshotTable {
        table: "sqlite_schema",
        columns: 5,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"type\" AS BLOB)),0)+coalesce(length(CAST(\"name\" AS BLOB)),0)+coalesce(length(CAST(\"tbl_name\" AS BLOB)),0)+coalesce(length(CAST(\"rootpage\" AS BLOB)),0)+coalesce(length(CAST(\"sql\" AS BLOB)),0)),0) FROM \"sqlite_schema\"",
    },
    SnapshotTable {
        table: "g_storage",
        columns: 7,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"singleton\" AS BLOB)),0)+coalesce(length(CAST(\"repository_id\" AS BLOB)),0)+coalesce(length(CAST(\"storage_version\" AS BLOB)),0)+coalesce(length(CAST(\"projection_version\" AS BLOB)),0)+coalesce(length(CAST(\"policy_complete\" AS BLOB)),0)+coalesce(length(CAST(\"checkout_count\" AS BLOB)),0)+coalesce(length(CAST(\"closed_generation\" AS BLOB)),0)),0) FROM \"g_storage\"",
    },
    SnapshotTable {
        table: "g_local_owner",
        columns: 2,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"singleton\" AS BLOB)),0)+coalesce(length(CAST(\"owner_id\" AS BLOB)),0)),0) FROM \"g_local_owner\"",
    },
    SnapshotTable {
        table: "g_public_receipt",
        columns: 3,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"native_hash\" AS BLOB)),0)+coalesce(length(CAST(\"validation_class\" AS BLOB)),0)+coalesce(length(CAST(\"supporting_root\" AS BLOB)),0)),0) FROM \"g_public_receipt\"",
    },
    SnapshotTable {
        table: "g_checkout",
        columns: 6,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"checkout_id\" AS BLOB)),0)+coalesce(length(CAST(\"root\" AS BLOB)),0)+coalesce(length(CAST(\"head\" AS BLOB)),0)+coalesce(length(CAST(\"generation\" AS BLOB)),0)+coalesce(length(CAST(\"pending_version\" AS BLOB)),0)+coalesce(length(CAST(\"availability\" AS BLOB)),0)),0) FROM \"g_checkout\"",
    },
    SnapshotTable {
        table: "g_checkout_owner",
        columns: 4,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"checkout_id\" AS BLOB)),0)+coalesce(length(CAST(\"owner_id\" AS BLOB)),0)+coalesce(length(CAST(\"root_device\" AS BLOB)),0)+coalesce(length(CAST(\"root_inode\" AS BLOB)),0)),0) FROM \"g_checkout_owner\"",
    },
    SnapshotTable {
        table: "g_vvar",
        columns: 3,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"checkout_id\" AS BLOB)),0)+coalesce(length(CAST(\"name\" AS BLOB)),0)+coalesce(length(CAST(\"value\" AS BLOB)),0)),0) FROM \"g_vvar\"",
    },
    SnapshotTable {
        table: "g_vfile",
        columns: 15,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"checkout_id\" AS BLOB)),0)+coalesce(length(CAST(\"id\" AS BLOB)),0)+coalesce(length(CAST(\"vid\" AS BLOB)),0)+coalesce(length(CAST(\"chnged\" AS BLOB)),0)+coalesce(length(CAST(\"deleted\" AS BLOB)),0)+coalesce(length(CAST(\"isexe\" AS BLOB)),0)+coalesce(length(CAST(\"islink\" AS BLOB)),0)+coalesce(length(CAST(\"rid\" AS BLOB)),0)+coalesce(length(CAST(\"mrid\" AS BLOB)),0)+coalesce(length(CAST(\"mtime\" AS BLOB)),0)+coalesce(length(CAST(\"pathname\" AS BLOB)),0)+coalesce(length(CAST(\"origname\" AS BLOB)),0)+coalesce(length(CAST(\"mhash\" AS BLOB)),0)+coalesce(length(CAST(\"inode\" AS BLOB)),0)+coalesce(length(CAST(\"ctime\" AS BLOB)),0)),0) FROM \"g_vfile\"",
    },
    SnapshotTable {
        table: "blob",
        columns: 5,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"rid\" AS BLOB)),0)+coalesce(length(CAST(\"rcvid\" AS BLOB)),0)+coalesce(length(CAST(\"size\" AS BLOB)),0)+coalesce(length(CAST(\"uuid\" AS BLOB)),0)+coalesce(length(CAST(length(\"content\") AS BLOB)),0)),0) FROM \"blob\"",
    },
    SnapshotTable {
        table: "event",
        columns: 12,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"type\" AS BLOB)),0)+coalesce(length(CAST(\"mtime\" AS BLOB)),0)+coalesce(length(CAST(\"objid\" AS BLOB)),0)+coalesce(length(CAST(\"tagid\" AS BLOB)),0)+coalesce(length(CAST(\"uid\" AS BLOB)),0)+coalesce(length(CAST(\"bgcolor\" AS BLOB)),0)+coalesce(length(CAST(\"euser\" AS BLOB)),0)+coalesce(length(CAST(\"user\" AS BLOB)),0)+coalesce(length(CAST(\"ecomment\" AS BLOB)),0)+coalesce(length(CAST(\"comment\" AS BLOB)),0)+coalesce(length(CAST(\"brief\" AS BLOB)),0)+coalesce(length(CAST(\"omtime\" AS BLOB)),0)),0) FROM \"event\"",
    },
    SnapshotTable {
        table: "tag",
        columns: 2,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"tagid\" AS BLOB)),0)+coalesce(length(CAST(\"tagname\" AS BLOB)),0)),0) FROM \"tag\"",
    },
    SnapshotTable {
        table: "tagxref",
        columns: 7,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"tagid\" AS BLOB)),0)+coalesce(length(CAST(\"tagtype\" AS BLOB)),0)+coalesce(length(CAST(\"srcid\" AS BLOB)),0)+coalesce(length(CAST(\"origid\" AS BLOB)),0)+coalesce(length(CAST(\"value\" AS BLOB)),0)+coalesce(length(CAST(\"mtime\" AS BLOB)),0)+coalesce(length(CAST(\"rid\" AS BLOB)),0)),0) FROM \"tagxref\"",
    },
    SnapshotTable {
        table: "leaf",
        columns: 1,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"rid\" AS BLOB)),0)),0) FROM \"leaf\"",
    },
    SnapshotTable {
        table: "rcvfrom",
        columns: 5,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"rcvid\" AS BLOB)),0)+coalesce(length(CAST(\"uid\" AS BLOB)),0)+coalesce(length(CAST(\"mtime\" AS BLOB)),0)+coalesce(length(CAST(\"nonce\" AS BLOB)),0)+coalesce(length(CAST(\"ipaddr\" AS BLOB)),0)),0) FROM \"rcvfrom\"",
    },
    SnapshotTable {
        table: "private",
        columns: 1,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"rid\" AS BLOB)),0)),0) FROM \"private\"",
    },
    SnapshotTable {
        table: "unclustered",
        columns: 1,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"rid\" AS BLOB)),0)),0) FROM \"unclustered\"",
    },
    SnapshotTable {
        table: "unsent",
        columns: 1,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"rid\" AS BLOB)),0)),0) FROM \"unsent\"",
    },
    SnapshotTable {
        table: "plink",
        columns: 5,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"pid\" AS BLOB)),0)+coalesce(length(CAST(\"cid\" AS BLOB)),0)+coalesce(length(CAST(\"isprim\" AS BLOB)),0)+coalesce(length(CAST(\"mtime\" AS BLOB)),0)+coalesce(length(CAST(\"baseid\" AS BLOB)),0)),0) FROM \"plink\"",
    },
    SnapshotTable {
        table: "mlink",
        columns: 8,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"mid\" AS BLOB)),0)+coalesce(length(CAST(\"fid\" AS BLOB)),0)+coalesce(length(CAST(\"pmid\" AS BLOB)),0)+coalesce(length(CAST(\"pid\" AS BLOB)),0)+coalesce(length(CAST(\"fnid\" AS BLOB)),0)+coalesce(length(CAST(\"pfnid\" AS BLOB)),0)+coalesce(length(CAST(\"mperm\" AS BLOB)),0)+coalesce(length(CAST(\"isaux\" AS BLOB)),0)),0) FROM \"mlink\"",
    },
    SnapshotTable {
        table: "filename",
        columns: 2,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"fnid\" AS BLOB)),0)+coalesce(length(CAST(\"name\" AS BLOB)),0)),0) FROM \"filename\"",
    },
    SnapshotTable {
        table: "config",
        columns: 3,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"name\" AS BLOB)),0)+coalesce(length(CAST(\"value\" AS BLOB)),0)+coalesce(length(CAST(\"mtime\" AS BLOB)),0)),0) FROM \"config\"",
    },
    SnapshotTable {
        table: "user",
        columns: 11,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"uid\" AS BLOB)),0)+coalesce(length(CAST(\"login\" AS BLOB)),0)+coalesce(length(CAST(\"pw\" AS BLOB)),0)+coalesce(length(CAST(\"cap\" AS BLOB)),0)+coalesce(length(CAST(\"cookie\" AS BLOB)),0)+coalesce(length(CAST(\"ipaddr\" AS BLOB)),0)+coalesce(length(CAST(\"cexpire\" AS BLOB)),0)+coalesce(length(CAST(\"info\" AS BLOB)),0)+coalesce(length(CAST(\"mtime\" AS BLOB)),0)+coalesce(length(CAST(\"photo\" AS BLOB)),0)+coalesce(length(CAST(\"jx\" AS BLOB)),0)),0) FROM \"user\"",
    },
    SnapshotTable {
        table: "ticket",
        columns: 46,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"tkt_id\" AS BLOB)),0)+coalesce(length(CAST(\"tkt_uuid\" AS BLOB)),0)+coalesce(length(CAST(\"tkt_mtime\" AS BLOB)),0)+coalesce(length(CAST(\"tkt_ctime\" AS BLOB)),0)+coalesce(length(CAST(\"type\" AS BLOB)),0)+coalesce(length(CAST(\"status\" AS BLOB)),0)+coalesce(length(CAST(\"subsystem\" AS BLOB)),0)+coalesce(length(CAST(\"priority\" AS BLOB)),0)+coalesce(length(CAST(\"severity\" AS BLOB)),0)+coalesce(length(CAST(\"foundin\" AS BLOB)),0)+coalesce(length(CAST(\"private_contact\" AS BLOB)),0)+coalesce(length(CAST(\"resolution\" AS BLOB)),0)+coalesce(length(CAST(\"title\" AS BLOB)),0)+coalesce(length(CAST(\"comment\" AS BLOB)),0)+coalesce(length(CAST(\"archived_at\" AS BLOB)),0)+coalesce(length(CAST(\"assigned_to\" AS BLOB)),0)+coalesce(length(CAST(\"author_id\" AS BLOB)),0)+coalesce(length(CAST(\"author_type\" AS BLOB)),0)+coalesce(length(CAST(\"body\" AS BLOB)),0)+coalesce(length(CAST(\"completed_at\" AS BLOB)),0)+coalesce(length(CAST(\"created_at\" AS BLOB)),0)+coalesce(length(CAST(\"description\" AS BLOB)),0)+coalesce(length(CAST(\"email\" AS BLOB)),0)+coalesce(length(CAST(\"entity_id\" AS BLOB)),0)+coalesce(length(CAST(\"entity_type\" AS BLOB)),0)+coalesce(length(CAST(\"gest_id\" AS BLOB)),0)+coalesce(length(CAST(\"gossil_deleted\" AS BLOB)),0)+coalesce(length(CAST(\"gossil_key\" AS BLOB)),0)+coalesce(length(CAST(\"gossil_kind\" AS BLOB)),0)+coalesce(length(CAST(\"gossil_schema\" AS BLOB)),0)+coalesce(length(CAST(\"iteration_id\" AS BLOB)),0)+coalesce(length(CAST(\"label\" AS BLOB)),0)+coalesce(length(CAST(\"metadata\" AS BLOB)),0)+coalesce(length(CAST(\"name\" AS BLOB)),0)+coalesce(length(CAST(\"phase\" AS BLOB)),0)+coalesce(length(CAST(\"project_id\" AS BLOB)),0)+coalesce(length(CAST(\"rel_type\" AS BLOB)),0)+coalesce(length(CAST(\"resolved_at\" AS BLOB)),0)+coalesce(length(CAST(\"source_id\" AS BLOB)),0)+coalesce(length(CAST(\"source_type\" AS BLOB)),0)+coalesce(length(CAST(\"tag_id\" AS BLOB)),0)+coalesce(length(CAST(\"target_id\" AS BLOB)),0)+coalesce(length(CAST(\"target_type\" AS BLOB)),0)+coalesce(length(CAST(\"task_id\" AS BLOB)),0)+coalesce(length(CAST(\"updated_at\" AS BLOB)),0)+coalesce(length(CAST(\"gossil_declaration\" AS BLOB)),0)),0) FROM \"ticket\"",
    },
    SnapshotTable {
        table: "ticketchng",
        columns: 43,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"tkt_id\" AS BLOB)),0)+coalesce(length(CAST(\"tkt_rid\" AS BLOB)),0)+coalesce(length(CAST(\"tkt_mtime\" AS BLOB)),0)+coalesce(length(CAST(\"tkt_user\" AS BLOB)),0)+coalesce(length(CAST(\"login\" AS BLOB)),0)+coalesce(length(CAST(\"username\" AS BLOB)),0)+coalesce(length(CAST(\"mimetype\" AS BLOB)),0)+coalesce(length(CAST(\"icomment\" AS BLOB)),0)+coalesce(length(CAST(\"archived_at\" AS BLOB)),0)+coalesce(length(CAST(\"assigned_to\" AS BLOB)),0)+coalesce(length(CAST(\"author_id\" AS BLOB)),0)+coalesce(length(CAST(\"author_type\" AS BLOB)),0)+coalesce(length(CAST(\"body\" AS BLOB)),0)+coalesce(length(CAST(\"completed_at\" AS BLOB)),0)+coalesce(length(CAST(\"created_at\" AS BLOB)),0)+coalesce(length(CAST(\"description\" AS BLOB)),0)+coalesce(length(CAST(\"email\" AS BLOB)),0)+coalesce(length(CAST(\"entity_id\" AS BLOB)),0)+coalesce(length(CAST(\"entity_type\" AS BLOB)),0)+coalesce(length(CAST(\"gest_id\" AS BLOB)),0)+coalesce(length(CAST(\"gossil_deleted\" AS BLOB)),0)+coalesce(length(CAST(\"gossil_key\" AS BLOB)),0)+coalesce(length(CAST(\"gossil_kind\" AS BLOB)),0)+coalesce(length(CAST(\"gossil_schema\" AS BLOB)),0)+coalesce(length(CAST(\"iteration_id\" AS BLOB)),0)+coalesce(length(CAST(\"label\" AS BLOB)),0)+coalesce(length(CAST(\"metadata\" AS BLOB)),0)+coalesce(length(CAST(\"name\" AS BLOB)),0)+coalesce(length(CAST(\"phase\" AS BLOB)),0)+coalesce(length(CAST(\"priority\" AS BLOB)),0)+coalesce(length(CAST(\"project_id\" AS BLOB)),0)+coalesce(length(CAST(\"rel_type\" AS BLOB)),0)+coalesce(length(CAST(\"resolved_at\" AS BLOB)),0)+coalesce(length(CAST(\"source_id\" AS BLOB)),0)+coalesce(length(CAST(\"source_type\" AS BLOB)),0)+coalesce(length(CAST(\"status\" AS BLOB)),0)+coalesce(length(CAST(\"tag_id\" AS BLOB)),0)+coalesce(length(CAST(\"target_id\" AS BLOB)),0)+coalesce(length(CAST(\"target_type\" AS BLOB)),0)+coalesce(length(CAST(\"task_id\" AS BLOB)),0)+coalesce(length(CAST(\"title\" AS BLOB)),0)+coalesce(length(CAST(\"updated_at\" AS BLOB)),0)+coalesce(length(CAST(\"gossil_declaration\" AS BLOB)),0)),0) FROM \"ticketchng\"",
    },
    SnapshotTable {
        table: "g_gest_projects",
        columns: 5,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"scope_key\" AS BLOB)),0)+coalesce(length(CAST(\"id\" AS BLOB)),0)+coalesce(length(CAST(\"created_at\" AS BLOB)),0)+coalesce(length(CAST(\"updated_at\" AS BLOB)),0)+coalesce(length(CAST(\"archived_at\" AS BLOB)),0)),0) FROM \"g_gest_projects\"",
    },
    SnapshotTable {
        table: "g_gest_tasks",
        columns: 12,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"scope_key\" AS BLOB)),0)+coalesce(length(CAST(\"id\" AS BLOB)),0)+coalesce(length(CAST(\"project_id\" AS BLOB)),0)+coalesce(length(CAST(\"title\" AS BLOB)),0)+coalesce(length(CAST(\"priority\" AS BLOB)),0)+coalesce(length(CAST(\"status\" AS BLOB)),0)+coalesce(length(CAST(\"description\" AS BLOB)),0)+coalesce(length(CAST(\"assigned_to\" AS BLOB)),0)+coalesce(length(CAST(\"metadata\" AS BLOB)),0)+coalesce(length(CAST(\"resolved_at\" AS BLOB)),0)+coalesce(length(CAST(\"created_at\" AS BLOB)),0)+coalesce(length(CAST(\"updated_at\" AS BLOB)),0)),0) FROM \"g_gest_tasks\"",
    },
    SnapshotTable {
        table: "g_project_binding",
        columns: 3,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"checkout_id\" AS BLOB)),0)+coalesce(length(CAST(\"project_id\" AS BLOB)),0)+coalesce(length(CAST(\"root\" AS BLOB)),0)),0) FROM \"g_project_binding\"",
    },
    SnapshotTable {
        table: "g_checkout_project",
        columns: 2,
        bounds: "SELECT count(*),coalesce(sum(coalesce(length(CAST(\"checkout_id\" AS BLOB)),0)+coalesce(length(CAST(\"project_id\" AS BLOB)),0)),0) FROM \"g_checkout_project\"",
    },
];

/// The indexes in [`AUTHORITY_TABLES`] of the schema, `g_storage`, `g_local_owner` and
/// `config`, which each check of the principal charges.
const PRINCIPAL_TABLES: [usize; 4] = [0, 1, 2, 20];

/// Find a row, in a table that a checkout owns, whose checkout ID is not the text ID
/// of a registration. Its cost grows with the rows of the checkouts, which each command
/// already reads, and not with the history.
const ORPHAN_ROWS: &str = "SELECT EXISTS(SELECT 1 FROM g_vvar x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_vfile x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_vmerge x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_stash x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_stashfile x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_file_undo x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_undo_vfile x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_undo_vmerge x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_undo_stash x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_undo_stashfile x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_mergestat x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_journal_file x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_journal x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_checkout_project x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_project_binding x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text')) OR EXISTS(SELECT 1 FROM g_checkout_owner x WHERE NOT EXISTS(SELECT 1 FROM g_checkout c WHERE c.checkout_id=x.checkout_id AND typeof(x.checkout_id)='text'))";

/// The query that checks that `g_admitted` holds its one row, and that the row names no
/// RID and no receive ID above the largest of the file.
const MARK: &str = "SELECT count(*)=1 AND max(id)=1,coalesce(max(rid)<=(SELECT max(rid) FROM blob) AND max(rcvid)<=(SELECT max(rcvid) FROM rcvfrom),0) FROM g_admitted";

/// The refusal of a missing or malformed mark, which no command of Gossil or of stock
/// Fossil writes.
const MARK_EDITED: &str = "the admitted mark in g_admitted differs from the file, which only an edit of the file by hand does; restore a backup with gos v backup --repository REPO --restore BACKUP";

/// The refusal of a mark past the end of the file. The file lost its newest artifact or
/// receive record, as `fossil test-content-erase` of the newest artifact does.
const MARK_PAST: &str = "the admitted mark in g_admitted differs from the file: it names an artifact or a receive record past the end of the file, so the file lost its newest rows. A stock command that removes artifacts, such as fossil test-content-erase, does this, and so does an edit of the file by hand. Restore a backup that gos v verify accepts with gos v backup --repository REPO --restore BACKUP, then make again each gos change that you made after that backup";

/// The query that tells whether stock Fossil added anything above the mark, either a
/// blob under a receive record that Gossil did not write or such a receive record.
pub(super) const ARRIVED: &str = "SELECT EXISTS(SELECT 1 FROM blob b WHERE b.rid>(SELECT rid FROM g_admitted) AND NOT EXISTS(SELECT 1 FROM g_receive g WHERE g.rcvid=b.rcvid)) OR EXISTS(SELECT 1 FROM rcvfrom r WHERE r.rcvid>(SELECT rcvid FROM g_admitted) AND NOT EXISTS(SELECT 1 FROM g_receive g WHERE g.rcvid=r.rcvid))";

/// Move the mark to the largest RID and receive ID of the file.
const MOVE_MARK: &str =
    "UPDATE g_admitted SET rid=(SELECT max(rid) FROM blob),rcvid=(SELECT max(rcvid) FROM rcvfrom)";

/// Lists the tables of one checkout that update, checkout, revert, undo and redo write.
/// A write to any other table of the file counts as a write that can change the verdict
/// of [`WriteTransaction::refuse_exposed`] and [`WriteTransaction::admit_arrivals`].
///
/// The two steps read these tables only in checks whose verdict a write of these
/// tables cannot change within the transaction. `refuse_exposed` counts the rows of
/// `g_checkout` when it checks the owner, and `checkout_inventory` checks that count
/// in every check, skipped or not. `admit_arrivals` reads them in the full proof,
/// which runs only when `ARRIVED` finds new rows of `blob` or `rcvfrom`, both watched.
/// Add a table here only after the same reasoning holds for it.
pub(super) const UNWATCHED_TABLES: [&str; 7] = [
    "g_checkout",
    "g_file_undo",
    "g_journal",
    "g_journal_file",
    "g_undo_vfile",
    "g_vfile",
    "g_vvar",
];

/// Makes the temporary table that counts the writes to the watched tables on this
/// connection, with the schema version of the file when its triggers were made. A temporary table
/// and its triggers live on the connection only, and the file never holds them.
const WATCH_TABLE: &str =
    "CREATE TEMP TABLE IF NOT EXISTS g_watched_writes(n INTEGER NOT NULL,schema INTEGER NOT NULL)";

/// Reads the count of watched writes, and whether the triggers match the schema of the
/// file.
const WATCH_COUNT: &str =
    "SELECT n,schema=(SELECT schema_version FROM pragma_schema_version) FROM temp.g_watched_writes";

impl WriteTransaction<'_> {
    /// Give the count of writes to the watched tables on this connection, and make the
    /// triggers that count them when the schema of the file changed since they were made.
    ///
    /// Each table of the file other than [`UNWATCHED_TABLES`] gets a temporary trigger
    /// after each insert, update and delete, which adds one to the count. So a write
    /// through any statement adds to the count. A write to a table that a later catalog
    /// adds counts too, because a change of the schema makes the triggers again.
    /// # Returns
    /// The count.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn watched_writes(&mut self) -> Result<i64, StorageError> {
        self.execute(WATCH_TABLE).await?;
        let rows = self.query_bound(WATCH_COUNT, vec![]).await?;
        let mut before = 0;
        if let [row] = rows.as_slice()
            && let [Value::Integer(count), current] = row.as_slice()
        {
            if *current == Value::Integer(1) {
                return Ok(*count);
            }
            before = *count;
        }
        let tables = self
            .query_bound(
                "SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name",
                vec![],
            )
            .await?;
        for row in &tables {
            let [name] = columns(row, "watched table name")?;
            let table = text_value(name, "watched table name")?;
            if UNWATCHED_TABLES.contains(&table.as_str()) {
                continue;
            }
            // A table name of the schema holds no double quote, and the doubling escapes
            // one if it does.
            let quoted = table.replace('"', "\"\"");
            for event in ["INSERT", "UPDATE", "DELETE"] {
                self.execute(&format!(
                    "CREATE TEMP TRIGGER IF NOT EXISTS \"g_watch {quoted} {event}\" AFTER {event} ON main.\"{quoted}\" BEGIN UPDATE g_watched_writes SET n=n+1; END"
                ))
                .await?;
            }
        }
        // A change of the schema is itself a write, so the count moves on and never
        // equals a mark taken before it.
        let count = before.saturating_add(1);
        self.execute("DELETE FROM temp.g_watched_writes").await?;
        self.execute(&format!(
            "INSERT INTO temp.g_watched_writes SELECT {count},schema_version FROM pragma_schema_version"
        ))
        .await?;
        Ok(count)
    }

    /// Charge the complete result before a fixed authority query materializes rows.
    /// # Arguments
    /// * `table` - Private fixed SQL surface whose complete values are retained.
    /// * `budget` - Borrowed operation ledger, including row and cell overhead.
    /// # Returns
    /// Expected row count after bounded accounting.
    /// # Errors
    /// Refuses scalar corruption, arithmetic overflow, allocation-scale work or SQL failure.
    async fn preflight_authority_table(
        &mut self,
        table: &SnapshotTable,
        budget: &mut Budget,
    ) -> Result<usize, StorageError> {
        let rows = self.query_bound(table.bounds, vec![]).await?;
        charge_authority_bounds(&rows, table.columns, budget)
    }

    /// Load OS-opened local identity only after bounding its raw provider bytes.
    /// # Arguments
    /// * `budget` - Original admission work ledger.
    /// # Returns
    /// Sealed identity for subsequent exact catalog/policy authentication.
    /// # Errors
    /// Refuses extra/missing rows, malformed text or exhausted retained work.
    pub(super) async fn read_recording_principal_budgeted(
        &mut self,
        budget: &mut Budget,
    ) -> Result<Principal, StorageError> {
        self.preflight_authority_table(&AUTHORITY_TABLES[1], budget)
            .await?;
        self.preflight_authority_table(&AUTHORITY_TABLES[2], budget)
            .await?;
        let rows=self.query_bound("SELECT CAST(s.repository_id AS BLOB),CAST(o.owner_id AS BLOB),typeof(s.repository_id),typeof(o.owner_id) FROM g_storage s CROSS JOIN g_local_owner o WHERE s.singleton=1 AND o.singleton=1 LIMIT 2",vec![]).await?;
        recording_principal_from_rows(&rows)
    }

    /// Authenticate schema, sealed owner and native markers with precharged ownership.
    ///
    /// Each content read repeats this check. The schema and policy surfaces are charged
    /// once per admission, and later only by their growth, through
    /// [`Budget::charge_reserved`](crate::storage::content::Budget::charge_reserved).
    /// # Arguments
    /// * `principal` - OS-established sealed local identity, never caller-selected authority.
    /// * `budget` - Shared operation work retained by the caller.
    /// # Returns
    /// Success after exact schema/policy/owner/marker authentication.
    /// # Errors
    /// Refuses unbounded catalog or policy material, schema drift and identity changes.
    pub(in crate::storage) async fn validate_recording_principal_budgeted(
        &mut self,
        principal: &Principal,
        budget: &mut Budget,
    ) -> Result<(), StorageError> {
        let result = async {
            // validate_principal owns schema rows and these complete policy tables.
            // Precharge the full surfaces before its existing fixed queries run.
            // A content read repeats this check, so each surface is reserved once per admission.
            for index in PRINCIPAL_TABLES {
                let table = &AUTHORITY_TABLES[index];
                let rows = self.query_bound(table.bounds, vec![]).await?;
                let (_, bytes) = authority_bounds(&rows, table.columns)?;
                budget.charge_reserved(table.bounds, bytes)?;
            }
            if self
                .query_bound(
                    "SELECT singleton FROM g_local_owner ORDER BY singleton LIMIT 2",
                    vec![],
                )
                .await?
                != vec![vec![Value::Integer(1)]]
            {
                return Err(StorageError::state(
                    "unsupported catalog7 owner cardinality",
                ));
            }
            self.validate_principal(principal).await
        }
        .await;
        self.record(result)
    }

    /// Check the identity, the schema and the policy at the start of a command.
    ///
    /// The check observes the provider and the file, and runs
    /// [`Self::validate_recording_principal_budgeted`]. That method checks the catalog
    /// marker, the schema, the policy tables, the owner, the checkout count and the
    /// native markers. It keeps no snapshot between commands, so the next command sees a
    /// change that another process commits.
    /// # Arguments
    /// * `principal` - Sealed owner binding of the opened repository.
    /// * `budget` - Shared caller work ledger.
    /// # Returns
    /// Success when the repository still holds this principal under catalog7.
    /// # Errors
    /// Rejects a changed file or provider, a changed identity, schema or policy,
    /// another catalog and exhausted work.
    pub(super) async fn check_admission_budgeted(
        &mut self,
        principal: &Principal,
        budget: &mut Budget,
    ) -> Result<(), StorageError> {
        let result = async {
            self.observe_recording_provider()?;
            self.validate_recording_principal_budgeted(principal, budget)
                .await?;
            self.require_native_checkout().await
        }
        .await;
        self.record(result)
    }

    /// Observe the retained provider, allowing only the existing private memory fixtures.
    /// # Returns
    /// Success for the original provider namespace and regular-file identity.
    /// # Errors
    /// Preserves cooperative namespace/identity observation failures.
    fn observe_recording_provider(&self) -> Result<(), StorageError> {
        if let Some(identity) = &self.store.identity {
            identity.observe()?;
        }
        Ok(())
    }

    /// Check the facts of the repository whose cost does not grow with its history.
    ///
    /// Every command runs this check after [`Self::check_admission_budgeted`], in its
    /// own transaction. The check reads the one receipt of the shared root and the
    /// row of its blob, the server code, the checkout count and the registration.
    /// With a registration it also reads the head of the checkout, its three native
    /// keys and the receipt that the fingerprint names. Then it checks the project
    /// binding, and the mark of `g_admitted` with
    /// [`WriteTransaction::check_admitted_mark`].
    ///
    /// A read stops there. It reads no
    /// content, parses no artifact and compares no whole table, except when the check
    /// of a registration refuses. Then each command runs
    /// [`WriteTransaction::refuse_exposed`] first, so the message names an artifact
    /// that stock Fossil made public. A write then runs that rule of the public
    /// artifacts, which the full proof runs too, and whose cost grows with the history.
    /// Last, a write runs [`WriteTransaction::admit_arrivals`], which runs the full
    /// proof when stock Fossil added artifacts above the mark.
    /// [`Self::validate_recording_repository_history`] is the full proof.
    /// # Arguments
    /// * `principal` - Sealed owner binding.
    /// * `limits` - Registration text ceilings.
    /// * `budget` - Shared content/retained-work ledger.
    /// # Returns
    /// Success when each of these facts holds.
    /// # Errors
    /// Refuses a missing or changed root receipt, a bad server code, an unsupported
    /// checkout inventory, an invalid registration, checkout keys or fingerprint that
    /// do not match the head, an unsupported project binding, a mark of `g_admitted`
    /// that differs from the file and SQL failures. In a write, or when the check of a
    /// registration refuses, also returns each refusal of
    /// [`WriteTransaction::refuse_exposed`]. In a write, also returns each refusal of
    /// the full proof that [`WriteTransaction::admit_arrivals`] runs.
    pub(in crate::storage) async fn check_recording_state(
        &mut self,
        principal: &Principal,
        limits: AdmissionLimits,
        budget: &mut Budget,
    ) -> Result<(), StorageError> {
        let result = async {
            let root = self.public_root().await?;
            self.require_server_code().await?;
            // The mark comes before the facts of each checkout: when a stock command
            // removed the newest artifact, which is often the head of a checkout, the
            // refusal names that command and its recovery.
            self.check_admitted_mark().await?;
            let count = self.checkout_inventory().await?;
            // Each row of a table that a checkout owns names a registered checkout.
            if self.query_bound(ORPHAN_ROWS, vec![]).await? != vec![vec![Value::Integer(0)]] {
                return Err(StorageError::state(
                    "checkout rows name no registered checkout",
                ));
            }
            if count > 0 {
                let mut parse = ParseWork::new(limits.parser)?;
                self.registration_or_exposed(principal, &root, limits, budget, &mut parse)
                    .await?;
                self.check_checkout_keys(count, limits.parser.input_bytes, budget)
                    .await?;
            }
            self.admit_project_binding(budget).await?;
            // Each write runs the one rule of the public artifacts, as `verify` does, so
            // that no write builds beside an artifact that shows private data. It then
            // admits what stock Fossil added since the last admission.
            //
            // A second check in the same transaction runs the two again only when the
            // transaction wrote a watched table since the first passed. Another
            // connection cannot write while this one holds the write lock, and the two
            // read no table of [`UNWATCHED_TABLES`], so with no such write they would
            // read the same rows and give the same verdict.
            if self.writes() {
                let unchanged = match self.exposure_mark {
                    Some(mark) => self.watched_writes().await? == mark,
                    None => false,
                };
                if !unchanged {
                    let mut parse = ParseWork::new(limits.parser)?;
                    self.refuse_exposed(principal, budget, &mut parse).await?;
                    self.admit_arrivals(principal, limits).await?;
                    // The mark comes after the move of `g_admitted`, a watched table.
                    self.exposure_mark = Some(self.watched_writes().await?);
                }
            }
            Ok(())
        }
        .await;
        self.record(result)
    }

    /// Find the shared root, and check its receipt and its blob row.
    ///
    /// The root is the first artifact, as `fossil init` stores it. It is the one public
    /// check-in with no parent, and its receipt names itself. A shared commit adds a
    /// receipt for each artifact that it makes public, so the receipts are not
    /// counted here. The full proof checks each one. The cost of the check does not
    /// grow with the history.
    /// # Returns
    /// The native hash of the shared root.
    /// # Errors
    /// Refuses a missing or malformed receipt of the root, a root with a parent or a
    /// `private` row, a changed root blob row and SQL failures.
    pub(super) async fn public_root(&mut self) -> Result<String, StorageError> {
        // The root is the first artifact, with no parent and no private row. Its
        // receipts are found by its name, as text or as a blob, through the index, so
        // a receipt of the wrong type is found and refused below.
        let first=self.query_bound("SELECT uuid FROM blob b WHERE b.rid=1 AND NOT EXISTS(SELECT 1 FROM plink p WHERE p.cid=b.rid) AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid)",vec![]).await?;
        let [Some(Value::Text(first))] = [first.first().and_then(|row| row.first())] else {
            return Err(StorageError::state(
                "unsupported required public graph closure",
            ));
        };
        let roots=self.query_bound("SELECT CAST(native_hash AS BLOB),CAST(supporting_root AS BLOB),CAST(validation_class AS BLOB) FROM g_public_receipt WHERE native_hash IN(?1,CAST(?1 AS BLOB)) AND supporting_root IN(?1,CAST(?1 AS BLOB)) ORDER BY validation_class LIMIT 2",vec![Value::Text(first.clone())]).await?;
        // Each column is NOT NULL and cast to a blob, so one row always has three blobs.
        let one = roots
            .first()
            .filter(|_| roots.len() == 1)
            .map(Vec::as_slice);
        let Some([Value::Blob(hash), Value::Blob(root), Value::Blob(class)]) = one else {
            return Err(StorageError::state(
                "unsupported required public graph closure",
            ));
        };
        let root =
            std::str::from_utf8(root).map_err(|e| StorageError::caused("public root UTF-8", e))?;
        if hash.as_slice() != root.as_bytes()
            || class.as_slice() != b"local-explicit-publication"
            || !native_hash(root)
        {
            return Err(StorageError::state(
                "unsupported required public graph closure",
            ));
        }
        let root_type=self.query_bound("SELECT typeof(native_hash),typeof(supporting_root),typeof(validation_class) FROM g_public_receipt WHERE native_hash IN(?1,CAST(?1 AS BLOB)) AND supporting_root IN(?1,CAST(?1 AS BLOB))",vec![Value::Text(root.into())]).await?;
        if root_type != vec![vec![Value::Text("text".into()); 3]] {
            return Err(StorageError::state("corrupt public root binding"));
        }
        let root_row = self
            .query_bound(
                "SELECT rid,rcvid,typeof(uuid),typeof(content) FROM blob WHERE uuid=?1",
                vec![Value::Text(root.into())],
            )
            .await?;
        if root_row
            != vec![vec![
                Value::Integer(1),
                Value::Integer(1),
                Value::Text("text".into()),
                Value::Text("blob".into()),
            ]]
        {
            return Err(StorageError::state(
                "immutable shared root provenance differs",
            ));
        }
        Ok(root.to_owned())
    }

    /// Check that the `server-code` config row holds forty lowercase hex digits.
    /// # Returns
    /// Success for one such text row.
    /// # Errors
    /// Refuses a missing, extra or malformed row and SQL failures.
    async fn require_server_code(&mut self) -> Result<(), StorageError> {
        let server = self
            .query_bound(
                "SELECT CAST(value AS BLOB),typeof(value) FROM config WHERE name='server-code'",
                vec![],
            )
            .await?;
        if !matches!(server.as_slice(),[row] if matches!(row.as_slice(),[Value::Blob(value),Value::Text(kind)] if kind=="text" && value.len()==40 && value.iter().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(b))))
        {
            return Err(StorageError::state("native server identity unavailable"));
        }
        Ok(())
    }

    /// Count the registrations, and check that `g_checkout_owner` and the stored
    /// `checkout_count` give the same count.
    /// # Returns
    /// The count of registrations.
    /// # Errors
    /// Refuses counts that differ, and SQL failures.
    pub(super) async fn checkout_inventory(&mut self) -> Result<usize, StorageError> {
        // The query gives a row only when the three counts agree.
        let counts = self.query_bound("SELECT checkout_count FROM g_storage WHERE singleton=1 AND checkout_count=(SELECT count(*) FROM g_checkout) AND checkout_count=(SELECT count(*) FROM g_checkout_owner)", vec![]).await?;
        counts
            .first()
            .and_then(|row| row.first())
            .and_then(Value::as_integer)
            .and_then(|count| usize::try_from(*count).ok())
            .ok_or(StorageError::state("unsupported native checkout inventory"))
    }

    /// Check the three native keys of each checkout against its head.
    ///
    /// `checkout` must name the RID of the head and `checkout-hash` its hash. The
    /// fingerprint must hold the checksum of the receipt that it names. After a
    /// check-in, that receipt must be the receipt of the head.
    /// # Arguments
    /// * `count` - The number of registered checkouts.
    /// * `width` - The ceiling of one value.
    /// * `budget` - Shared content/retained-work ledger.
    /// # Returns
    /// Success when the keys match the head.
    /// # Errors
    /// Refuses a missing head blob, missing, extra or changed keys, a bad fingerprint
    /// and SQL failures.
    async fn check_checkout_keys(
        &mut self,
        count: usize,
        width: usize,
        budget: &mut Budget,
    ) -> Result<(), StorageError> {
        let checkouts = bounded_rows(self, "SELECT c.checkout_id,c.head,b.rid,b.rcvid FROM g_checkout c JOIN blob b ON b.uuid=c.head ORDER BY c.checkout_id", vec![], count, width, budget).await?;
        // A head with no blob drops its row, so the count finds it.
        let selection = || StorageError::state("recording native checkout selection");
        ensure(
            checkouts.len() == count,
            "recording native checkout selection",
        )?;
        for checkout in &checkouts {
            let text = |at: usize| checkout.get(at).and_then(Value::as_text).ok_or(selection());
            let number = |at: usize| {
                checkout
                    .get(at)
                    .and_then(Value::as_integer)
                    .ok_or(selection())
            };
            let (id, head, rid, receipt) = (text(0)?, text(1)?, number(2)?, number(3)?);
            self.check_one_checkout_keys(id, head, *rid, *receipt, width, budget)
                .await?;
        }
        Ok(())
    }

    /// Check the three native keys, the fingerprint, the journal and the undo state of
    /// one checkout against its head.
    /// # Arguments
    /// * `id` - The checkout.
    /// * `head` - The hash of its version.
    /// * `rid` - The RID of its version.
    /// * `receipt` - The receipt of its version.
    /// * `width` - The ceiling of one value.
    /// * `budget` - Shared content/retained-work ledger.
    /// # Returns
    /// Success when the keys match the head.
    /// # Errors
    /// Refuses missing, extra or changed keys, a bad fingerprint, a journal or undo
    /// state that does not fit, and SQL failures.
    async fn check_one_checkout_keys(
        &mut self,
        id: &str,
        head: &str,
        rid: i64,
        receipt: i64,
        width: usize,
        budget: &mut Budget,
    ) -> Result<(), StorageError> {
        // The racy stamp, the default user and the undo keys may stand beside the
        // three native keys.
        let vars = super::undo::without_undo_keys(super::default_user::without_default_user(
            super::edits::without_racy_stamp(
                bounded_rows(
                    self,
                    "SELECT name,value FROM g_vvar WHERE checkout_id=?1 ORDER BY name",
                    vec![Value::Text(id.to_owned())],
                    9,
                    width,
                    budget,
                )
                .await?,
            )?,
        )?);
        let fingerprint = match vars.get(2).map(Vec::as_slice) {
            Some([Value::Text(name), Value::Text(value)]) if name == "fingerprint" => value.clone(),
            _ => return Err(StorageError::state("recording native checkout keys")),
        };
        let expected = vec![
            vec![Value::Text("checkout".into()), Value::Text(rid.to_string())],
            vec![
                Value::Text("checkout-hash".into()),
                Value::Text(head.to_owned()),
            ],
            vec![
                Value::Text("fingerprint".into()),
                Value::Text(fingerprint.clone()),
            ],
        ];
        if vars != expected {
            return Err(StorageError::state("recording native checkout selection"));
        }
        let witness = self
            .verify_recording_fingerprint(&fingerprint, width, budget)
            .await?;
        // A commit and an update take the newest receipt, as Fossil's db_set_checkout
        // does, so the receipt is never older than that of the version. The root has
        // the first receipt.
        if witness < receipt {
            return Err(StorageError::state("recording current receipt relation"));
        }
        self.check_journal_state(id, width, budget).await?;
        self.check_undo_state(id, width, budget).await
    }

    /// Refuse a write to a checkout whose last update did not finish.
    ///
    /// [`super::LocalOwnerRepository::finish_update`] must finish the journal of that
    /// update first. Each write command of the CLI runs it first.
    /// # Arguments
    /// * `checkout` - The checkout.
    /// # Returns
    /// Success when the checkout is ready.
    /// # Errors
    /// Refuses a recovering or blocked checkout, and SQL failures.
    pub(super) async fn require_ready_checkout(
        &mut self,
        checkout: &str,
    ) -> Result<(), StorageError> {
        let rows = self
            .query_bound(
                "SELECT availability='ready' FROM g_checkout WHERE checkout_id=?1",
                vec![Value::Text(checkout.into())],
            )
            .await?;
        if rows != vec![vec![Value::Integer(1)]] {
            return Err(StorageError::state(
                "an update of this checkout did not finish; run any write command, such as gos v update, to finish it",
            ));
        }
        Ok(())
    }

    /// Check the journal of an unfinished update against the state of the checkout.
    ///
    /// A ready checkout has no journal. A recovering or blocked checkout has one
    /// journal whose state is `pending` or `blocked`. The resulting heads and counters
    /// of that journal are those of the checkout, because the transaction that wrote
    /// the journal also moved the checkout. Each file row belongs to that journal.
    /// # Arguments
    /// * `checkout` - The sole checkout.
    /// * `width` - The ceiling of one value.
    /// * `budget` - The operation ledger.
    /// # Returns
    /// Success when the journal matches the availability of the checkout.
    /// # Errors
    /// Refuses a journal without its availability, an availability without its journal,
    /// a journal of other heads or counters, and SQL failures.
    pub(super) async fn check_journal_state(
        &mut self,
        checkout: &str,
        width: usize,
        budget: &mut Budget,
    ) -> Result<(), StorageError> {
        budget.charge_decoded(width.min(4096).saturating_add(256))?;
        let state = self.query_bound("SELECT c.availability,(SELECT count(*) FROM g_journal j WHERE j.checkout_id=c.checkout_id),(SELECT count(*) FROM g_journal_file f WHERE f.checkout_id=c.checkout_id),(SELECT count(*) FROM g_journal j WHERE j.checkout_id=c.checkout_id AND j.resulting_generation=c.generation AND j.resulting_pending_version=c.pending_version AND j.new_head=c.head AND j.state=CASE c.availability WHEN 'recovering' THEN 'pending' WHEN 'blocked' THEN 'blocked' END),(SELECT count(*) FROM g_journal_file f WHERE NOT EXISTS(SELECT 1 FROM g_journal j WHERE j.checkout_id=f.checkout_id)) FROM g_checkout c WHERE c.checkout_id=?1", vec![Value::Text(checkout.into())]).await?;
        // The checkout ID is a key, so at most one row comes.
        let valid = state.iter().any(|row| match row.as_slice() {
            [
                Value::Text(ready),
                Value::Integer(0),
                Value::Integer(0),
                _,
                Value::Integer(0),
            ] => ready == "ready",
            [
                Value::Text(_),
                Value::Integer(1),
                Value::Integer(_),
                Value::Integer(1),
                Value::Integer(0),
            ] => true,
            _ => false,
        });
        if !valid {
            return Err(StorageError::state(
                "the journal of an unfinished update does not match the checkout",
            ));
        }
        Ok(())
    }

    /// Return supported history only after every complete catalog7 admission guard.
    ///
    /// It starts a new admission on `budget`, so each whole shared surface is charged
    /// again, once. After the checks of the shared root and the registration, it runs
    /// `PRAGMA integrity_check(1)`, because the proof of the history reads rows
    /// through indexes that must match their tables.
    /// # Arguments
    /// * `principal` - Sealed owner binding.
    /// * `limits` - Complete native and registration ceilings.
    /// * `budget` - Shared content/retained-work ledger.
    /// * `parse` - Shared parser ledger for S and every private manifest.
    /// # Returns
    /// Authenticated history for the sole registration, or None only for valid unregistered state.
    /// The compatibility wrapper discards this value without adding charges or queries.
    /// # Errors
    /// Refuses a failed SQLite integrity check with `repository index integrity
    /// failure`. Refuses foreign schema/policy/provider, corrupted S, unsupported tables,
    /// invalid registration or any history/projection/fingerprint mismatch.
    pub(super) async fn validate_recording_repository_history(
        &mut self,
        principal: &Principal,
        limits: AdmissionLimits,
        budget: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<Option<RecordedHistory>, StorageError> {
        // Each full proof charges the schema and policy surfaces again, once.
        budget.begin_admission();
        let result = async {
            self.observe_recording_provider()?;
            self.validate_recording_principal_budgeted(principal,budget).await?;
            self.require_native_checkout().await?;
            if self.query_bound("SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",vec![]).await? != vec![vec![Value::Integer(0)]] {return Err(StorageError::state("repository foreign key integrity failure"));}
            // Bound every potentially populated surface before legacy typed reads
            // or the separately owned exact recorded-history validator.
            for table in AUTHORITY_TABLES { self.preflight_authority_table(table,budget).await?; }
            self.require_recording_empty_tables().await?;
            let root=self.public_root().await?;
            let root=root.as_str();
            let bytes=self.read_recording_content_budget(principal,root,budget).await?;
            let parsed=parse_recording_budgeted(self,&bytes,parse,budget).await?;
            validate_empty_root(&parsed)?;
            let date=parsed.date().ok_or_else(||StorageError::state("shared root date unavailable"))?;
            let julian=date;
            let date=super::native_stored_date(date);
            let user=parsed.user().ok_or_else(||StorageError::state("shared root user unavailable"))?;
            let user=std::str::from_utf8(&user.bytes[..user.c_string_len]).map_err(|e|StorageError::caused("shared root user UTF-8",e))?;
            let event=self.query_bound("SELECT objid,type,mtime,user,comment,omtime,tagid,uid,bgcolor,euser,ecomment,brief FROM event WHERE objid=1",vec![]).await?;
            // Fossil's `time_fudge` may rewrite the `mtime` of the root, and not its `omtime`.
            let mtime=event.first().and_then(|row|row.get(2)).filter(|mtime|super::recorded_history::fudged_date(mtime,julian)).cloned().unwrap_or_else(||date.clone());
            if event!=vec![vec![Value::Integer(1),Value::Text("ci".into()),mtime,Value::Text(user.into()),Value::Text("initial empty check-in".into()),date.clone(),Value::Null,Value::Null,Value::Null,Value::Null,Value::Null,Value::Null]] {return Err(StorageError::state("root event differs from canonical bytes"));}
            let root_tags=self.query_bound("SELECT tagid,tagtype,srcid,origid,value,mtime,rid FROM tagxref WHERE rid=1 AND tagid IN(8,12) ORDER BY tagid",vec![]).await?;
            if root_tags!=vec![vec![Value::Integer(8),Value::Integer(2),Value::Integer(1),Value::Integer(1),Value::Text("trunk".into()),date.clone(),Value::Integer(1)],vec![Value::Integer(12),Value::Integer(2),Value::Integer(1),Value::Integer(1),Value::Null,date.clone(),Value::Integer(1)]] {return Err(StorageError::state("root branch crosslinks differ from canonical bytes"));}
            let receive=self.query_bound("SELECT rcvid,uid,mtime,nonce,ipaddr FROM rcvfrom WHERE rcvid=1",vec![]).await?;
            if receive!=vec![vec![Value::Integer(1),Value::Integer(0),date.clone(),Value::Null,Value::Null]] {return Err(StorageError::state("native root receive facts differ"));}
            let tags=self.query_bound("SELECT tagid,tagname FROM tag WHERE tagid<=12 ORDER BY tagid",vec![]).await?;
            let expected:Vec<Vec<Value>>=["bgcolor","comment","user","date","hidden","private","cluster","branch","closed","parent","note","sym-trunk"].into_iter().enumerate().map(|(i,name)|vec![Value::Integer((i+1) as i64),Value::Text(name.into())]).collect();
            if tags!=expected {return Err(StorageError::state("unsupported native tag definitions"));}
            self.require_server_code().await?;
            // The mark comes before the facts of each checkout: when a stock command
            // removed the newest artifact, which is often the head of a checkout, the
            // refusal names that command and its recovery.
            self.check_admitted_mark().await?;
            let count = self.checkout_inventory().await?;
            let history = if count == 0 {
                // Without a registration, reject private history and scoped or native rows.
                self.require_index_integrity(budget).await?;
                self.validate_empty_catalog7(root,principal,limits,budget,parse).await?;
                None
            } else {
                self.registration_or_exposed(principal,root,limits,budget,parse).await?;
                self.require_index_integrity(budget).await?;
                Some(self.validate_recorded_history(principal,root,limits,budget,parse).await?)
            };
            self.observe_recording_provider()?;
            Ok(history)
        }.await;
        self.record(result)
    }

    /// Check that each index of the repository matches its table, before the proof of
    /// the history.
    ///
    /// The proof of the history reads rows through indexes that the checks before it
    /// do not use, so a stale index could hide a row or show a row that is gone.
    /// SQLite checks every page and index, in bounded memory. It skips the `CHECK`
    /// constraints, which the proof checks with its own messages, as the earlier proof
    /// did. The check comes after the checks of the registration, so their refusals
    /// keep their messages.
    /// # Arguments
    /// * `budget` - The ledger of the operation.
    /// # Returns
    /// Success when SQLite reports no problem.
    /// # Errors
    /// Refuses any problem that `PRAGMA integrity_check` reports, and SQL failures.
    async fn require_index_integrity(&mut self, budget: &mut Budget) -> Result<(), StorageError> {
        self.index_integrity("PRAGMA integrity_check(1)", budget)
            .await
    }

    /// Run one integrity check with the `CHECK` constraints off, and always turn them
    /// on again.
    ///
    /// `PRAGMA ignore_check_constraints` belongs to the connection and outlives the
    /// transaction. A failed check latches the transaction, so the statement that
    /// turns the constraints on again bypasses the latch. Otherwise a writable owner
    /// whose proof failed would keep the constraints off for its later writes.
    /// # Arguments
    /// * `check` - The fixed integrity check, which a test replaces with a failing one.
    /// * `budget` - The ledger of the operation.
    /// # Returns
    /// Success when SQLite reports no problem.
    /// # Errors
    /// Refuses any problem that the check reports, and SQL failures.
    async fn index_integrity(
        &mut self,
        check: &str,
        budget: &mut Budget,
    ) -> Result<(), StorageError> {
        budget.charge_decoded(128)?;
        self.query_bound("PRAGMA ignore_check_constraints=ON", vec![])
            .await?;
        let integrity = self.query_bound(check, vec![]).await;
        let reset = self.control("PRAGMA ignore_check_constraints=OFF").await;
        let reset = self.record(reset);
        let integrity = integrity?;
        reset?;
        if integrity != vec![vec![Value::Text("ok".into())]] {
            return Err(StorageError::state("repository index integrity failure"));
        }
        Ok(())
    }

    /// Check the one row of `g_admitted`, the mark of what the repository admitted.
    ///
    /// The mark never names a row that the file lacks. Its cost does not grow with the
    /// history.
    /// # Returns
    /// Success for one row whose RID and receive ID are at most the largest of the file.
    /// # Errors
    /// Refuses a missing or malformed mark as an edit by hand, and a mark past the end
    /// of the file with [`MARK_PAST`], which names the stock command that removes the
    /// newest artifact. Also refuses SQL failures.
    pub(super) async fn check_admitted_mark(&mut self) -> Result<(), StorageError> {
        let held = self.query_bound(MARK, vec![]).await?;
        match held.as_slice() {
            [row] if row == &[Value::Integer(1), Value::Integer(1)] => Ok(()),
            [row] if row.first() == Some(&Value::Integer(1)) => Err(StorageError::state(MARK_PAST)),
            _ => Err(StorageError::state(MARK_EDITED)),
        }
    }

    /// Admit the artifacts that stock Fossil added since the last admission, then move
    /// the mark of `g_admitted` to the end of the file.
    ///
    /// Stock Fossil writes each artifact under a receive record of its own, which is
    /// not in `g_receive`. A blob above the mark under such a record, or such a record
    /// above the mark, is new. Then the write runs the full proof, the one that
    /// `verify` runs, so a write admits exactly what `verify` admits. With nothing new,
    /// the write compares the mark alone. The mark moves in the transaction of the
    /// write, so a refused write leaves it where it was.
    /// # Arguments
    /// * `principal` - Sealed owner binding.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// Success when nothing is new, or when the full proof admits the file.
    /// # Errors
    /// Gives each refusal of the full proof, and SQL failures.
    pub(super) async fn admit_arrivals(
        &mut self,
        principal: &Principal,
        limits: AdmissionLimits,
    ) -> Result<(), StorageError> {
        if self.query_bound(ARRIVED, vec![]).await? != vec![vec![Value::Integer(0)]] {
            let (content, mut budget, mut parse) = super::verification::proof_ledgers(limits)?;
            self.full_proof(principal, limits, content, &mut budget, &mut parse)
                .await?;
        }
        self.execute_bound(MOVE_MARK, vec![]).await?;
        Ok(())
    }

    /// Check the registration of each checkout, and name a public artifact that shows
    /// private data when the check refuses.
    ///
    /// A stock command can leave a registration that the check refuses, such as one
    /// whose head is no longer a check-in. When a public artifact shows private data,
    /// the refusal of [`WriteTransaction::refuse_exposed`] names the artifact and gives
    /// the recovery, so it comes first.
    /// # Arguments
    /// * `principal` - Sealed owner binding.
    /// * `shared` - The hash of the shared root.
    /// * `limits` - Registration text ceilings.
    /// * `budget` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// Success when each registration holds.
    /// # Errors
    /// Refuses a public artifact that shows private data, then the refusal of the
    /// registration, and SQL failures.
    async fn registration_or_exposed(
        &mut self,
        principal: &Principal,
        shared: &str,
        limits: AdmissionLimits,
        budget: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<(), StorageError> {
        if let Err(error) = self
            .validate_recording_registration(principal, shared, limits)
            .await
        {
            self.refuse_exposed(principal, budget, parse).await?;
            return Err(error);
        }
        Ok(())
    }

    /// Check exact owner/root and scalar boundaries independently of private history.
    ///
    /// The one head of the working copy, in `head`, is the root or a check-in, public or
    /// private. A check-in of stock Fossil has no receipt, and a checkout is at one after
    /// an update to it.
    ///
    /// Before the first check-in, the pending version is 0 exactly when the checkout
    /// tracks nothing. After it, the version is above 0, and a commit that removed the
    /// last tracked file leaves no row.
    /// # Arguments
    /// * `principal` - Sealed owner identity.
    /// * `shared` - Authenticated immutable S native hash.
    /// * `limits` - Caller registration text ceilings.
    /// # Returns
    /// Success for one ready exact-root registration with bounded nonnegative counters.
    /// # Errors
    /// Refuses type/null/length/spelling, foreign owner/head or replaced ancestry.
    async fn validate_recording_registration(
        &mut self,
        principal: &Principal,
        shared: &str,
        limits: AdmissionLimits,
    ) -> Result<(), StorageError> {
        // Admission reads no folder, so it checks the spelling of each root alone: an
        // absolute path with no NUL, no empty, `.` or `..` component and no final `/`.
        // The view of the selected checkout then checks its folder.
        let valid=self.query_bound("SELECT typeof(c.checkout_id)='text' AND length(CAST(c.checkout_id AS BLOB)) BETWEEN 1 AND ?1 AND typeof(c.root)='text' AND length(CAST(c.root AS BLOB)) BETWEEN 1 AND ?2 AND substr(c.root,1,1)='/' AND instr(CAST(c.root AS BLOB),x'00')=0 AND instr(c.root,'//')=0 AND instr(c.root,'/./')=0 AND instr(c.root,'/../')=0 AND c.root NOT GLOB '*/.' AND c.root NOT GLOB '*/..' AND (c.root='/' OR c.root NOT GLOB '*/') AND typeof(c.head)='text' AND (c.head IS ?3 OR (length(CAST(c.head AS BLOB))=64 AND EXISTS(SELECT 1 FROM blob b JOIN event e ON e.objid=b.rid AND e.type='ci' WHERE b.uuid=c.head))) AND typeof(c.generation)='integer' AND c.generation>=0 AND typeof(c.pending_version)='integer' AND c.pending_version>=c.generation AND (c.generation=0 OR c.pending_version>=c.generation+1) AND (c.generation>0 OR (c.pending_version=0)=(NOT EXISTS(SELECT 1 FROM g_vfile v WHERE v.checkout_id=c.checkout_id))) AND typeof(c.availability)='text' AND c.availability IN('ready','recovering','blocked') AND typeof(o.checkout_id)='text' AND o.checkout_id IS c.checkout_id AND typeof(o.owner_id)='text' AND o.owner_id IS ?4 AND typeof(o.root_device)='text' AND length(CAST(o.root_device AS BLOB)) BETWEEN 1 AND 20 AND typeof(o.root_inode)='text' AND length(CAST(o.root_inode AS BLOB)) BETWEEN 1 AND 20 AND instr(CAST(o.root_device AS BLOB),x'00')=0 AND instr(CAST(o.root_inode AS BLOB),x'00')=0 AND o.root_device NOT GLOB '*[^0-9]*' AND o.root_inode NOT GLOB '*[^0-9]*' FROM g_checkout c JOIN g_checkout_owner o ON o.checkout_id=c.checkout_id",vec![Value::Integer(limits.parser.input_bytes.min(1024) as i64),Value::Integer(limits.parser.input_bytes.min(4096) as i64),Value::Text(shared.into()),Value::Text(principal.owner.clone())]).await?;
        if valid.is_empty() || valid.iter().any(|row| row != &vec![Value::Integer(1)]) {
            return Err(StorageError::state("unsupported recording checkout state"));
        }
        let rows=self.query_bound("SELECT CAST(c.checkout_id AS BLOB),CAST(c.root AS BLOB),CAST(o.root_device AS BLOB),CAST(o.root_inode AS BLOB) FROM g_checkout c JOIN g_checkout_owner o ON o.checkout_id=c.checkout_id",vec![]).await?;
        // Both queries join the same rows, so the counts agree.
        ensure(
            rows.len() == valid.len(),
            "checkout owner binding unavailable",
        )?;
        for row in &rows {
            decode_registration_row(row)?;
        }
        Ok(())
    }

    /// Retain every unrelated catalog7 empty-table guard.
    /// # Returns
    /// Success only when no unsupported local/native state is present.
    /// # Errors
    /// Refuses any populated guard surface or SQL error; never repairs it.
    pub(super) async fn require_recording_empty_tables(&mut self) -> Result<(), StorageError> {
        /// Enumerate every unrelated native surface that must remain empty.
        const GUARDS: &[(&str, &str)] = &[
            // `accesslog` and `admin_log` are left out: stock Fossil writes a row of a
            // login or of an admin change there. A row names no artifact, and a sync
            // never sends it.
            // Each attachment must be a private carrier on an artifact entity. The full
            // proof admits each carrier; this check scans the rows, whose count grows with
            // the records.
            (
                "attachment",
                "SELECT EXISTS(SELECT 1 FROM attachment a WHERE NOT (EXISTS(SELECT 1 FROM private p WHERE p.rid=a.attachid) AND EXISTS(SELECT 1 FROM ticket k WHERE k.tkt_uuid=a.target AND k.gossil_kind='artifact')))",
            ),
            ("chat", "SELECT EXISTS(SELECT 1 FROM chat)"),
            ("concealed", "SELECT EXISTS(SELECT 1 FROM concealed)"),
            ("forumpost", "SELECT EXISTS(SELECT 1 FROM forumpost)"),
            ("g_admission", "SELECT EXISTS(SELECT 1 FROM g_admission)"),
            // The tables of catalog 11 that this build does not write yet.
            ("g_change", "SELECT EXISTS(SELECT 1 FROM g_change)"),
            (
                "g_change_commit",
                "SELECT EXISTS(SELECT 1 FROM g_change_commit)",
            ),
            (
                "g_change_done",
                "SELECT EXISTS(SELECT 1 FROM g_change_done)",
            ),
            (
                "g_change_edge",
                "SELECT EXISTS(SELECT 1 FROM g_change_edge)",
            ),
            (
                "g_change_issue",
                "SELECT EXISTS(SELECT 1 FROM g_change_issue)",
            ),
            (
                "g_change_landing",
                "SELECT EXISTS(SELECT 1 FROM g_change_landing)",
            ),
            (
                "g_change_lineage",
                "SELECT EXISTS(SELECT 1 FROM g_change_lineage)",
            ),
            (
                "g_change_point",
                "SELECT EXISTS(SELECT 1 FROM g_change_point)",
            ),
            (
                "g_change_resolution",
                "SELECT EXISTS(SELECT 1 FROM g_change_resolution)",
            ),
            (
                "g_change_supersedes",
                "SELECT EXISTS(SELECT 1 FROM g_change_supersedes)",
            ),
            (
                "g_checkout_compartment",
                "SELECT EXISTS(SELECT 1 FROM g_checkout_compartment)",
            ),
            (
                "g_current_change",
                "SELECT EXISTS(SELECT 1 FROM g_current_change)",
            ),
            ("g_purged", "SELECT EXISTS(SELECT 1 FROM g_purged)"),
            ("g_code_link", "SELECT EXISTS(SELECT 1 FROM g_code_link)"),
            (
                "g_command_audit",
                "SELECT EXISTS(SELECT 1 FROM g_command_audit)",
            ),
            (
                "g_contributor",
                "SELECT EXISTS(SELECT 1 FROM g_contributor)",
            ),
            ("g_delivery", "SELECT EXISTS(SELECT 1 FROM g_delivery)"),
            (
                "g_delivery_lane",
                "SELECT EXISTS(SELECT 1 FROM g_delivery_lane)",
            ),
            ("g_dependency", "SELECT EXISTS(SELECT 1 FROM g_dependency)"),
            ("g_descriptor", "SELECT EXISTS(SELECT 1 FROM g_descriptor)"),
            ("g_diagnostic", "SELECT EXISTS(SELECT 1 FROM g_diagnostic)"),
            (
                "g_discussion_message",
                "SELECT EXISTS(SELECT 1 FROM g_discussion_message)",
            ),
            (
                "g_discussion_target",
                "SELECT EXISTS(SELECT 1 FROM g_discussion_target)",
            ),
            (
                "g_discussion_thread",
                "SELECT EXISTS(SELECT 1 FROM g_discussion_thread)",
            ),
            (
                "g_gest_authors",
                "SELECT EXISTS(SELECT 1 FROM g_gest_authors)",
            ),
            (
                "g_gest_entity_tags",
                "SELECT EXISTS(SELECT 1 FROM g_gest_entity_tags)",
            ),
            (
                "g_gest_iteration_tasks",
                "SELECT EXISTS(SELECT 1 FROM g_gest_iteration_tasks)",
            ),
            (
                "g_gest_iterations",
                "SELECT EXISTS(SELECT 1 FROM g_gest_iterations)",
            ),
            ("g_gest_notes", "SELECT EXISTS(SELECT 1 FROM g_gest_notes)"),
            (
                "g_gest_relationships",
                "SELECT EXISTS(SELECT 1 FROM g_gest_relationships)",
            ),
            ("g_gest_tags", "SELECT EXISTS(SELECT 1 FROM g_gest_tags)"),
            ("g_identity", "SELECT EXISTS(SELECT 1 FROM g_identity)"),
            (
                "g_inverse_chain",
                "SELECT EXISTS(SELECT 1 FROM g_inverse_chain)",
            ),
            (
                "g_local_command",
                "SELECT EXISTS(SELECT 1 FROM g_local_command)",
            ),
            ("g_mergestat", "SELECT EXISTS(SELECT 1 FROM g_mergestat)"),
            (
                "g_message_context",
                "SELECT EXISTS(SELECT 1 FROM g_message_context)",
            ),
            (
                "g_message_context_target",
                "SELECT EXISTS(SELECT 1 FROM g_message_context_target)",
            ),
            (
                "g_project_workspaces",
                "SELECT EXISTS(SELECT 1 FROM g_project_workspaces)",
            ),
            (
                "g_record_diagnostic",
                "SELECT EXISTS(SELECT 1 FROM g_record_diagnostic)",
            ),
            ("g_stash", "SELECT EXISTS(SELECT 1 FROM g_stash)"),
            ("g_stashfile", "SELECT EXISTS(SELECT 1 FROM g_stashfile)"),
            ("g_suggestion", "SELECT EXISTS(SELECT 1 FROM g_suggestion)"),
            (
                "g_suggestion_application",
                "SELECT EXISTS(SELECT 1 FROM g_suggestion_application)",
            ),
            (
                "g_target_entity_member",
                "SELECT EXISTS(SELECT 1 FROM g_target_entity_member)",
            ),
            ("g_undo_stash", "SELECT EXISTS(SELECT 1 FROM g_undo_stash)"),
            (
                "g_undo_stashfile",
                "SELECT EXISTS(SELECT 1 FROM g_undo_stashfile)",
            ),
            (
                "g_undo_vmerge",
                "SELECT EXISTS(SELECT 1 FROM g_undo_vmerge)",
            ),
            ("g_vmerge", "SELECT EXISTS(SELECT 1 FROM g_vmerge)"),
            ("modreq", "SELECT EXISTS(SELECT 1 FROM modreq)"),
            ("orphan", "SELECT EXISTS(SELECT 1 FROM orphan)"),
            ("phantom", "SELECT EXISTS(SELECT 1 FROM phantom)"),
            ("shun", "SELECT EXISTS(SELECT 1 FROM shun)"),
            (
                "transaction_events",
                "SELECT EXISTS(SELECT 1 FROM transaction_events)",
            ),
            ("transactions", "SELECT EXISTS(SELECT 1 FROM transactions)"),
        ];
        for &(table, sql) in GUARDS {
            if self.query_bound(sql, vec![]).await? != vec![vec![Value::Integer(0)]] {
                if table == "attachment" {
                    return Err(super::stock_artifacts::attachment_refusal(self).await?);
                }
                return Err(StorageError::state(format!(
                    "unsupported nonempty table: {table}"
                )));
            }
        }
        // Stock Fossil writes a `backlink` row for each link such as `[1234abcd]` in the
        // comment of a public check-in (srctype 0, the RID of the check-in) or in a wiki
        // page (srctype 2, the ID of its tag `wiki-TITLE`). Gossil writes none. The table
        // is local to the file and a sync never sends it, so the guard only checks that
        // each row names such a source. It scans the rows, which only stock links add.
        if self.query_bound("SELECT EXISTS(SELECT 1 FROM backlink k WHERE NOT ((k.srctype=0 AND EXISTS(SELECT 1 FROM event e WHERE e.objid=k.srcid AND e.type='ci') AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=k.srcid)) OR (k.srctype=2 AND EXISTS(SELECT 1 FROM tag t WHERE t.tagid=k.srcid AND t.tagname GLOB 'wiki-*'))))", vec![]).await? != vec![vec![Value::Integer(0)]] {
            return Err(StorageError::state(
                "unsupported table: backlink holds a row whose source is not a public check-in or a wiki page, which neither Gossil nor stock Fossil writes",
            ));
        }
        Ok(())
    }
}

/// Decode and charge the scalar preflight before retaining authority rows.
/// # Arguments
/// * `rows` - Provider result from the fixed aggregate query.
/// * `columns` - Number of physical columns in the reviewed authority surface.
/// * `budget` - Borrowed operation ledger, never replenished here.
/// # Returns
/// Exact expected row count after charging bytes and row overhead.
/// # Errors
/// Refuses missing, ambiguous or malformed scalars, overflow and exhausted work.
fn charge_authority_bounds(
    rows: &[Vec<Value>],
    columns: usize,
    budget: &mut Budget,
) -> Result<usize, StorageError> {
    let (count, bytes) = authority_bounds(rows, columns)?;
    budget.charge_decoded(bytes)?;
    Ok(count)
}

/// Decode the scalar preflight of one authority surface into its row count and charge.
/// # Arguments
/// * `rows` - Provider result from the fixed aggregate query.
/// * `columns` - Number of physical columns in the reviewed authority surface.
/// # Returns
/// The exact expected row count, and its raw bytes plus row and cell overhead.
/// # Errors
/// Refuses missing, ambiguous or malformed scalars and overflow.
fn authority_bounds(rows: &[Vec<Value>], columns: usize) -> Result<(usize, usize), StorageError> {
    let [row] = rows else {
        return Err(StorageError::state("authority bounds unavailable"));
    };
    let [Value::Integer(count), Value::Integer(bytes)] = row.as_slice() else {
        return Err(StorageError::state("authority bounds invalid"));
    };
    let count =
        usize::try_from(*count).map_err(|e| StorageError::caused("authority count overflow", e))?;
    let bytes = usize::try_from(*bytes)
        .map_err(|e| StorageError::caused("authority byte count overflow", e))?;
    // Two Values per column plus owned row/vector overhead. The fixed charge
    // bounds even inventories containing only NULL or empty values.
    let charge = columns
        .checked_mul(128)
        .and_then(|v| v.checked_add(64))
        .and_then(|v| v.checked_mul(count))
        .and_then(|v| v.checked_add(bytes))
        .ok_or_else(|| StorageError::state("authority allocation accounting overflow"))?;
    Ok((count, charge))
}

/// Decode the precharged raw local identity binding.
/// # Arguments
/// * `rows` - Exact singleton raw identity and storage-class result.
/// # Returns
/// Validated owned repository and owner identity.
/// # Errors
/// Refuses row shape, storage class, UTF-8, NUL and unsupported identity spelling.
fn recording_principal_from_rows(rows: &[Vec<Value>]) -> Result<Principal, StorageError> {
    let [row] = rows else {
        return Err(StorageError::state("local repository binding unavailable"));
    };
    let [
        Value::Blob(repository),
        Value::Blob(owner),
        Value::Text(a),
        Value::Text(b),
    ] = row.as_slice()
    else {
        return Err(StorageError::state("corrupt local repository binding"));
    };
    if a != "text" || b != "text" {
        return Err(StorageError::state("corrupt local repository binding"));
    }
    let repository = std::str::from_utf8(repository)
        .map_err(|e| StorageError::caused("repository identity UTF-8", e))?
        .to_owned();
    let owner = std::str::from_utf8(owner)
        .map_err(|e| StorageError::caused("owner identity UTF-8", e))?
        .to_owned();
    if owner.contains('\0')
        || owner.is_empty()
        || repository.len() != 40
        || !native_hash(&repository)
    {
        return Err(StorageError::state(
            "invalid local repository identity binding",
        ));
    }
    Ok(Principal { repository, owner })
}

/// Decode one precharged registration: its identity, root, device and inode.
///
/// Admission decodes each registration and reads no folder, so a missing or moved
/// folder of one checkout blocks no command of another checkout.
/// [`authenticate_registered_root`] checks the folder of the checkout that a command
/// selects.
/// # Arguments
/// * `row` - Raw identity, path, device and inode after scalar state validation.
/// # Returns
/// The identity, root, device and inode as text.
/// # Errors
/// Refuses malformed rows, text that is not UTF-8 and NUL.
pub(super) fn decode_registration_row(
    row: &[Value],
) -> Result<(String, String, String, String), StorageError> {
    let [
        Value::Blob(id),
        Value::Blob(path),
        Value::Blob(device),
        Value::Blob(inode),
    ] = row
    else {
        return Err(StorageError::state("checkout owner binding invalid"));
    };
    let text = |bytes: &[u8]| {
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|e| StorageError::caused("registration UTF-8", e))
    };
    let id = text(id)?;
    let path = text(path)?;
    let device = text(device)?;
    let inode = text(inode)?;
    if id.contains('\0') || path.contains('\0') {
        return Err(StorageError::state("registration contains NUL"));
    }
    Ok((id, path, device, inode))
}

/// Check that the folder of a registration still exists, as a canonical directory with
/// the device and inode that the registration holds.
/// # Arguments
/// * `path` - The registered root.
/// * `device` - The registered device.
/// * `inode` - The registered inode.
/// # Returns
/// Success for the same directory.
/// # Errors
/// Refuses a missing root with `checkout root unavailable`, and a moved, replaced or
/// restored one with `registered checkout root identity differs`. Each message names
/// the command that binds the checkout again or removes it.
pub(super) fn authenticate_registered_root(
    path: &str,
    device: &str,
    inode: &str,
) -> Result<(), StorageError> {
    let hint = super::checkout_close::MOVED_HINT;
    let path = Path::new(path);
    let canonical = std::fs::canonicalize(path).map_err(|e| {
        StorageError::caused(
            format!("checkout root {} unavailable; {hint}", path.display()),
            e,
        )
    })?;
    if canonical.as_os_str() != path.as_os_str() {
        return Err(StorageError::state(
            "registered checkout root or authority differs",
        ));
    }
    for ancestor in path.ancestors() {
        let metadata = std::fs::symlink_metadata(ancestor)
            .map_err(|e| StorageError::caused("checkout root component unavailable", e))?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(StorageError::state(
                "registered checkout root or authority differs",
            ));
        }
    }
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|e| StorageError::caused("registered checkout root unavailable", e))?;
    if device != metadata.dev().to_string() || inode != metadata.ino().to_string() {
        return Err(StorageError::state(format!(
            "registered checkout root identity differs at {}; {hint}",
            path.display()
        )));
    }
    Ok(())
}

/// Recognize an exact supported native hash without accepting embedded NUL.
/// # Arguments
/// * `value` - Raw-decoded persisted hash token.
/// # Returns
/// Whether this is lowercase hexadecimal SHA1 or SHA3-256.
fn native_hash(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
/// Check exact admission projection comparisons and retained snapshot bounds.
mod tests {
    use super::*;
    use crate::storage::{Limits, LocalStore};

    /// Give a private metadata boundary one explicit retained-work ceiling.
    fn budget(bytes: u64) -> Budget {
        Budget::new(Limits {
            max_stored_bytes: 4096,
            max_output_bytes: 4096,
            max_total_stored_bytes: 4096,
            max_total_decoded_bytes: bytes,
        })
        .unwrap()
    }

    /// Repeated metadata reads consume the same ledger, including empty-valued row overhead.
    #[tokio::test]
    async fn authority_preflight_consumes_shared_work_before_ownership() {
        let mut store = LocalStore::open_inner(Path::new(":memory:"), false)
            .await
            .unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("CREATE TABLE g_vvar(checkout_id TEXT,name TEXT,value TEXT)")
            .await
            .unwrap();
        tx.execute("INSERT INTO g_vvar VALUES('','','')")
            .await
            .unwrap();
        let table = &AUTHORITY_TABLES[6];
        let charge = 3 * 128 + 64;
        let mut work = budget(charge * 2 - 1);
        assert_eq!(
            tx.preflight_authority_table(table, &mut work)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            tx.preflight_authority_table(table, &mut work)
                .await
                .unwrap_err()
                .operation,
            "total decoded content limit"
        );
        let mut enough = budget(charge * 2);
        assert!(
            tx.preflight_authority_table(table, &mut enough)
                .await
                .is_ok()
        );
        assert!(
            tx.preflight_authority_table(table, &mut enough)
                .await
                .is_ok()
        );
        tx.rollback().await.unwrap();
    }

    /// Each entry of [`AUTHORITY_TABLES`] counts and charges every column of its table in
    /// the newest catalog, so the test fails on a column added without its count. The
    /// indexes of [`PRINCIPAL_TABLES`] name the four tables of the principal.
    #[tokio::test]
    async fn authority_tables_count_every_column_of_the_newest_catalog() {
        let mut store = LocalStore::open_inner(Path::new(":memory:"), false)
            .await
            .unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.install_schema_newest().await.unwrap();
        for table in AUTHORITY_TABLES {
            let columns = tx
                .query(&format!(
                    "SELECT name FROM pragma_table_info('{}') ORDER BY cid",
                    table.table
                ))
                .await
                .unwrap();
            assert_eq!(columns.len(), table.columns, "{}", table.table);
            for column in columns {
                let name = text_value(&column[0], table.table).unwrap();
                assert!(
                    table.bounds.contains(&format!("\"{name}\"")),
                    "{} misses {name}",
                    table.table
                );
            }
            assert!(
                table.bounds.ends_with(&format!("FROM \"{}\"", table.table)),
                "{}",
                table.table
            );
        }
        assert_eq!(
            PRINCIPAL_TABLES.map(|index| AUTHORITY_TABLES[index].table),
            ["sqlite_schema", "g_storage", "g_local_owner", "config"]
        );
        tx.rollback().await.unwrap();
    }
    /// Scalar shape errors and raw binding corruption remain independently fail-closed.
    #[test]
    fn authority_and_principal_decoders_reject_every_malformed_boundary() {
        for rows in [vec![], vec![vec![], vec![]]] {
            assert_eq!(
                charge_authority_bounds(&rows, 2, &mut budget(4096))
                    .unwrap_err()
                    .operation,
                "authority bounds unavailable"
            );
        }
        assert_eq!(
            charge_authority_bounds(
                &[vec![Value::Null, Value::Integer(0)]],
                2,
                &mut budget(4096)
            )
            .unwrap_err()
            .operation,
            "authority bounds invalid"
        );
        for (count, bytes, error) in [
            (-1, 0, "authority count overflow"),
            (0, -1, "authority byte count overflow"),
        ] {
            assert_eq!(
                charge_authority_bounds(
                    &[vec![Value::Integer(count), Value::Integer(bytes)]],
                    2,
                    &mut budget(4096)
                )
                .unwrap_err()
                .operation,
                error
            );
        }
        let valid = vec![
            Value::Blob(b"0123456789abcdef0123456789abcdef01234567".to_vec()),
            Value::Blob(b"owner".to_vec()),
            Value::Text("text".into()),
            Value::Text("text".into()),
        ];
        let principal = recording_principal_from_rows(std::slice::from_ref(&valid)).unwrap();
        assert_eq!(principal.owner, "owner");
        for index in 0..4 {
            let mut row = valid.clone();
            row[index] = Value::Null;
            assert_eq!(
                recording_principal_from_rows(&[row])
                    .err()
                    .unwrap()
                    .operation,
                "corrupt local repository binding"
            );
        }
        for index in [2, 3] {
            let mut row = valid.clone();
            row[index] = Value::Text("blob".into());
            assert_eq!(
                recording_principal_from_rows(&[row])
                    .err()
                    .unwrap()
                    .operation,
                "corrupt local repository binding"
            );
        }
        for (index, bytes) in [
            (0, b"bad".as_slice()),
            (1, b"".as_slice()),
            (1, b"a\0b".as_slice()),
        ] {
            let mut row = valid.clone();
            row[index] = Value::Blob(bytes.to_vec());
            assert_eq!(
                recording_principal_from_rows(&[row])
                    .err()
                    .unwrap()
                    .operation,
                "invalid local repository identity binding"
            );
        }
        for (index, expected) in [
            (0, "repository identity UTF-8"),
            (1, "owner identity UTF-8"),
        ] {
            let mut row = valid.clone();
            row[index] = Value::Blob(vec![0xff]);
            assert_eq!(
                recording_principal_from_rows(&[row])
                    .err()
                    .unwrap()
                    .operation,
                expected
            );
        }
    }

    /// The raw registration decoder validates real filesystem authority after scalar admission.
    #[test]
    fn registration_decoder_refuses_shape_and_non_directory_roots() {
        assert_eq!(
            decode_registration_row(&[Value::Null, Value::Null, Value::Null, Value::Null])
                .unwrap_err()
                .operation,
            "checkout owner binding invalid"
        );
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let metadata = std::fs::symlink_metadata(&root).unwrap();
        let row = |path: &Path, device: u64, inode: u64| {
            vec![
                Value::Blob(b"work".to_vec()),
                Value::Blob(path.as_os_str().as_encoded_bytes().to_vec()),
                Value::Blob(device.to_string().into_bytes()),
                Value::Blob(inode.to_string().into_bytes()),
            ]
        };
        let check = |row: Vec<Value>| {
            let (_, path, device, inode) = decode_registration_row(&row)?;
            authenticate_registered_root(&path, &device, &inode)
        };
        assert!(check(row(&root, metadata.dev(), metadata.ino())).is_ok());
        assert_eq!(
            check(row(&root, metadata.dev(), metadata.ino() + 1))
                .unwrap_err()
                .operation,
            format!(
                "registered checkout root identity differs at {}; {}",
                root.display(),
                super::super::checkout_close::MOVED_HINT
            )
        );
        assert_eq!(
            check(row(&root.join("gone"), metadata.dev(), metadata.ino()))
                .unwrap_err()
                .operation,
            format!(
                "checkout root {} unavailable; {}",
                root.join("gone").display(),
                super::super::checkout_close::MOVED_HINT
            )
        );
        for (column, bytes, expected) in [
            (0, b"a\0b".as_slice(), "registration contains NUL"),
            (1, b"\xff".as_slice(), "registration UTF-8"),
        ] {
            let mut invalid = row(&root, metadata.dev(), metadata.ino());
            invalid[column] = Value::Blob(bytes.to_vec());
            assert_eq!(check(invalid).unwrap_err().operation, expected);
        }
        let file = root.join("regular-file");
        std::fs::write(&file, b"content").unwrap();
        let metadata = std::fs::symlink_metadata(&file).unwrap();
        assert_eq!(
            check(row(&file, metadata.dev(), metadata.ino()))
                .unwrap_err()
                .operation,
            "registered checkout root or authority differs"
        );
    }

    /// A failed integrity check latches the transaction, but still turns the `CHECK`
    /// constraints of the connection on again, so a later write of the owner keeps them.
    #[tokio::test]
    async fn a_failed_integrity_check_turns_the_check_constraints_on_again() {
        let mut store = LocalStore::open_inner(":memory:", false).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("CREATE TABLE t(x INTEGER CHECK(x>0))")
            .await
            .unwrap();
        let error = tx
            .index_integrity("PRAGMA integrity_check(1) junk", &mut budget(4096))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("syntax error"), "{error}");
        assert!(tx.rollback().await.is_err());
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("CREATE TABLE t(x INTEGER CHECK(x>0))")
            .await
            .unwrap();
        assert_eq!(
            tx.query_bound("PRAGMA ignore_check_constraints", vec![])
                .await
                .unwrap(),
            vec![vec![Value::Integer(0)]]
        );
        assert!(tx.execute("INSERT INTO t VALUES(0)").await.is_err());
        tx.rollback().await.unwrap_err();
        let mut tx = store.begin_write().await.unwrap();
        tx.index_integrity("PRAGMA integrity_check(1)", &mut budget(4096))
            .await
            .unwrap();
        assert_eq!(
            tx.query_bound("PRAGMA ignore_check_constraints", vec![])
                .await
                .unwrap(),
            vec![vec![Value::Integer(0)]]
        );
        tx.rollback().await.unwrap();
    }

    /// Private memory fixtures have no disk namespace to authenticate.
    #[tokio::test]
    async fn provider_observation_accepts_only_the_existing_memory_fixture_path() {
        let mut store = LocalStore::open_inner(":memory:", false).await.unwrap();
        let tx = store.begin_write().await.unwrap();
        tx.observe_recording_provider().unwrap();
        tx.rollback().await.unwrap();
    }

    /// The real raw principal reader rejects stored type and grammar corruption without repair.
    #[tokio::test]
    async fn principal_reader_preserves_rejected_raw_owner_rows() {
        let mut store = LocalStore::open_inner(":memory:", false).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("CREATE TABLE g_storage(singleton INTEGER,repository_id TEXT,storage_version INTEGER,projection_version TEXT,policy_complete INTEGER,checkout_count INTEGER)").await.unwrap();
        tx.execute("CREATE TABLE g_local_owner(singleton INTEGER,owner_id TEXT)")
            .await
            .unwrap();
        tx.execute("INSERT INTO g_storage VALUES(1,'0123456789abcdef0123456789abcdef01234567',4,'gest-ticket-v1',1,0)").await.unwrap();
        tx.execute("INSERT INTO g_local_owner VALUES(1,'owner')")
            .await
            .unwrap();
        assert_eq!(
            tx.read_recording_principal_budgeted(&mut budget(4096))
                .await
                .unwrap()
                .owner,
            "owner"
        );
        for (value, expected) in [
            (Value::Null, "corrupt local repository binding"),
            (
                Value::Blob(b"owner".to_vec()),
                "corrupt local repository binding",
            ),
            (
                Value::Text(String::new()),
                "invalid local repository identity binding",
            ),
            (
                Value::Text("a\0b".into()),
                "invalid local repository identity binding",
            ),
        ] {
            tx.execute_bound("UPDATE g_local_owner SET owner_id=?1", vec![value])
                .await
                .unwrap();
            let before = tx
                .query_bound(
                    "SELECT typeof(owner_id),CAST(owner_id AS BLOB) FROM g_local_owner",
                    vec![],
                )
                .await
                .unwrap();
            assert_eq!(
                tx.read_recording_principal_budgeted(&mut budget(4096))
                    .await
                    .err()
                    .unwrap()
                    .operation,
                expected
            );
            assert_eq!(
                tx.query_bound(
                    "SELECT typeof(owner_id),CAST(owner_id AS BLOB) FROM g_local_owner",
                    vec![]
                )
                .await
                .unwrap(),
                before
            );
        }
        tx.rollback().await.unwrap();
    }
}
