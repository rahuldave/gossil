//! Check the catalog line through fresh processes.
//!
//! The tests check the creation at catalog 25, its fingerprint, the refusal of older
//! catalogs and of unknown markers, and the native `ticket-table` setting.
//!
//! ## Recommendations
//! Make every admitted fixture through the product. A refusal fixture may write an
//! older marker with plain SQL, because it checks a refusal and not an admission (CAT-11).
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The registered raw schema fingerprint of catalog 25, as `src/storage/schema.rs` holds it.
const CATALOG25_FINGERPRINT: &str =
    "6aa00b31b90bc50a749497e048e6b8d7a3ce2383d9aeb9a8329e399e251f9fa7";

/// The fingerprint of catalog 25 with the lock against stock Fossil, as
/// `src/storage/schema.rs` holds it.
const CATALOG25_LOCKED_FINGERPRINT: &str =
    "8ad94cc610b4b528f51278564c9710940812628d893bed820f3501817c3c77b9";

/// The fingerprint of catalog 24, of Gossil 0.81.0, which every command now refuses.
const CATALOG24_FINGERPRINT: &str =
    "59b9ff9d81064cc09cccc84b333d3c59e48bd14d390038f0cc6567d51eb17a3e";

/// The fingerprint of catalog 24 with the lock against stock Fossil.
const CATALOG24_LOCKED_FINGERPRINT: &str =
    "76aa549dee056ce1c9fb2681a130f7031f969d42661671a4b5b71f736bbebed9";

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 24.
/// It drops the table of the code cards and its index, names catalog 24 in the check of the
/// marker, and keeps the marker.
const CATALOG24_FROM_25: &str = include_str!("fixtures/catalog24-from-25.sql");

/// SQL that writes the marker of catalog 24, as a repository of 0.81 holds it.
const CATALOG24_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=24";

/// The markers that `supported_catalog_from_rows` of Gossil 0.81.0 admits: catalog 1 and
/// catalog 24. It refuses each other marker.
const MARKERS_OF_0_81: [i64; 2] = [1, 24];

/// The fingerprint of catalog 23, of Gossil 0.79.0 and 0.80.0, which every command now
/// refuses.
const CATALOG23_FINGERPRINT: &str =
    "c4d2ae139ef46abb9598e3ef3eb5d9b085cf3904d4598069e8f29e6f4e53e25a";

/// The fingerprint of catalog 23 with the lock against stock Fossil.
const CATALOG23_LOCKED_FINGERPRINT: &str =
    "efd4c33a55167afc3df6d4fe2d91a1aa598e5fcc0fc9ed794b4020b8326a7918";

/// SQL that turns the schema of a catalog 24 repository into the schema of catalog 23.
/// It names catalog 23 in the check of the marker, and keeps the marker. Apply it after
/// [`CATALOG24_FROM_25`], as [`catalog23`] does.
const CATALOG23_FROM_24: &str = include_str!("fixtures/catalog23-from-24.sql");

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 23.
/// # Returns
/// [`CATALOG24_FROM_25`] and then [`CATALOG23_FROM_24`].
fn catalog23() -> String {
    format!("{CATALOG24_FROM_25}\n{CATALOG23_FROM_24}")
}

/// SQL that writes the marker of catalog 23, as a repository of 0.80 holds it.
const CATALOG23_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=23";

/// The markers that `supported_catalog_from_rows` of Gossil 0.80.0 admits: catalog 1 and
/// catalog 23. It refuses each other marker.
const MARKERS_OF_0_80: [i64; 2] = [1, 23];

/// The fingerprint of catalog 22, of Gossil 0.78.0 and 0.78.1, which every command now
/// refuses.
const CATALOG22_FINGERPRINT: &str =
    "29422cda73c56824a4f3d6a993317ca332f3cd25f42fe1eb5bb55677cf71937f";

/// The fingerprint of catalog 22 with the lock against stock Fossil.
const CATALOG22_LOCKED_FINGERPRINT: &str =
    "6e76fc28c73f3da75a1f3441a198314b79378aff4dae7f9686e5dbc3f5616930";

/// SQL that turns the schema of a catalog 23 repository into the schema of catalog 22.
/// It drops the two indexes of catalog 23, names catalog 22 in the check of the marker, and
/// keeps the marker. Apply it after [`catalog23`], as [`catalog22`] does.
const CATALOG22_FROM_23: &str = include_str!("fixtures/catalog22-from-23.sql");

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 22.
/// # Returns
/// [`catalog23`] and then [`CATALOG22_FROM_23`].
fn catalog22() -> String {
    format!("{}\n{CATALOG22_FROM_23}", catalog23())
}

/// SQL that writes the marker of catalog 22, as a repository of 0.78 holds it.
const CATALOG22_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=22";

/// The markers that `supported_catalog_from_rows` of Gossil 0.78.1 admits: catalog 1 and
/// catalog 22. It refuses each other marker.
const MARKERS_OF_0_78: [i64; 2] = [1, 22];

/// The fingerprint of catalog 21, of Gossil 0.77.0, which every command now refuses.
const CATALOG21_FINGERPRINT: &str =
    "29e2a56c0d678d59f9b3ced68dddf93023b388d2bb782dd181e1a88f19552e63";

/// The fingerprint of catalog 21 with the lock against stock Fossil.
const CATALOG21_LOCKED_FINGERPRINT: &str =
    "fa7f4e0b6a0e53cf7e8495374085a8f103cda26344e3b5dea0f0e794e582f030";

/// SQL that turns the schema of a catalog 22 repository into the schema of catalog 21.
/// It names catalog 21 in the check of the marker, and keeps the marker. Apply it after
/// [`catalog22`], as [`catalog21`] does.
const CATALOG21_FROM_22: &str = include_str!("fixtures/catalog21-from-22.sql");

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 21.
/// # Returns
/// [`catalog22`] and then [`CATALOG21_FROM_22`].
fn catalog21() -> String {
    format!("{}\n{CATALOG21_FROM_22}", catalog22())
}

/// SQL that writes the marker of catalog 21, as a repository of 0.77 holds it.
const CATALOG21_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=21";

/// The markers that `supported_catalog_from_rows` of Gossil 0.77.0 admits: catalog 1 and
/// catalog 21. It refuses each other marker.
const MARKERS_OF_0_77: [i64; 2] = [1, 21];

/// The fingerprint of catalog 20, of Gossil 0.76.0, which every command now refuses.
const CATALOG20_FINGERPRINT: &str =
    "fa548a7e661545cad2c1f14de8ba5aeebd340becb58d6e8279113a684ecd0f3e";

/// The fingerprint of catalog 20 with the lock against stock Fossil.
const CATALOG20_LOCKED_FINGERPRINT: &str =
    "4e84938b7a196e4c597eb3ccd1b07c4edcd7b766e656ccb9f0baa0fe5aa18169";

/// SQL that turns the schema of a catalog 21 repository into the schema of catalog 20.
/// It drops the index of catalog 21, names catalog 20 in the check of the marker, and
/// keeps the marker. Apply it after [`catalog21`], as [`catalog20`] does.
const CATALOG20_FROM_21: &str = include_str!("fixtures/catalog20-from-21.sql");

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 20.
/// # Returns
/// [`catalog21`] and then [`CATALOG20_FROM_21`].
fn catalog20() -> String {
    format!("{}\n{CATALOG20_FROM_21}", catalog21())
}

/// SQL that writes the marker of catalog 20, as a repository of 0.76 holds it.
const CATALOG20_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=20";

/// The markers that `supported_catalog_from_rows` of Gossil 0.76.0 admits: catalog 1 and
/// catalog 20. It refuses each other marker.
const MARKERS_OF_0_76: [i64; 2] = [1, 20];

/// The fingerprint of catalog 19, of Gossil 0.73.0 to 0.75.0, which every command now
/// refuses.
const CATALOG19_FINGERPRINT: &str =
    "060992a36f4790576fba8f05a777558f2305da49b698e2ecdd0e88f442c5ffa0";

/// The fingerprint of catalog 19 with the lock against stock Fossil.
const CATALOG19_LOCKED_FINGERPRINT: &str =
    "1afbee4f6a0b6583546ab351c6c64538c9553c6e28cbd3c30891fcfc87c5cc48";

/// SQL that turns the schema of a catalog 20 repository into the schema of catalog 19.
/// It names catalog 19 in the check of the marker, and keeps the marker. Apply it after
/// [`catalog20`], as [`catalog19`] does.
const CATALOG19_FROM_20: &str = include_str!("fixtures/catalog19-from-20.sql");

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 19.
/// # Returns
/// [`catalog20`] and then [`CATALOG19_FROM_20`].
fn catalog19() -> String {
    format!("{}\n{CATALOG19_FROM_20}", catalog20())
}

/// SQL that writes the marker of catalog 19, as a repository of 0.75 holds it.
const CATALOG19_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=19";

/// The markers that `supported_catalog_from_rows` of Gossil 0.73.0 to 0.75.0 admits:
/// catalog 1 and catalog 19. It refuses each other marker.
const MARKERS_OF_0_75: [i64; 2] = [1, 19];

/// The fingerprint of catalog 18, of Gossil 0.72.0 and 0.72.1, which every command now
/// refuses.
const CATALOG18_FINGERPRINT: &str =
    "4325a92716d00f945d5fe0fdea001a0de6bd2056be77e7823b0a21b6082a928a";

/// The fingerprint of catalog 18 with the lock against stock Fossil.
const CATALOG18_LOCKED_FINGERPRINT: &str =
    "15606e2d8fd858e8d1ff49e4b19da3d4998eb489edb20e67b7d145e64ccbb36e";

/// SQL that turns the schema of a catalog 19 repository into the schema of catalog 18.
/// It names catalog 18 in the check of the marker, and keeps the marker. Apply it after
/// [`catalog19`], as [`catalog18`] does.
const CATALOG18_FROM_19: &str = include_str!("fixtures/catalog18-from-19.sql");

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 18.
/// # Returns
/// [`catalog19`] and then [`CATALOG18_FROM_19`].
fn catalog18() -> String {
    format!("{}\n{CATALOG18_FROM_19}", catalog19())
}

/// SQL that writes the marker of catalog 18, as a repository of 0.72 holds it.
const CATALOG18_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=18";

/// The markers that `supported_catalog_from_rows` of Gossil 0.72.0 and 0.72.1 admits:
/// catalog 1 and catalog 18. It refuses each other marker.
const MARKERS_OF_0_72: [i64; 2] = [1, 18];

/// The fingerprint of catalog 17, of Gossil 0.68.0 to 0.71.0, which every command now
/// refuses.
const CATALOG17_FINGERPRINT: &str =
    "eb7e7b796f4593dc8c04e98c93fd515105f833db1c98453193b5f5a9d4b715fa";

/// The fingerprint of catalog 17 with the lock against stock Fossil.
const CATALOG17_LOCKED_FINGERPRINT: &str =
    "c1a565f8012601df92fd0d617c8deb4211372abae93e3a0d72b1ea09d1e4bb64";

/// SQL that turns the schema of a catalog 18 repository into the schema of catalog 17.
/// It names catalog 17 in the check of the marker, and keeps the marker. Apply it after
/// [`catalog18`], as [`catalog17`] does.
const CATALOG17_FROM_18: &str = include_str!("fixtures/catalog17-from-18.sql");

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 17.
/// # Returns
/// [`catalog18`] and then [`CATALOG17_FROM_18`].
fn catalog17() -> String {
    format!("{}\n{CATALOG17_FROM_18}", catalog18())
}

/// SQL that writes the marker of catalog 17, as a repository of 0.71.0 holds it.
const CATALOG17_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=17";

/// The markers that `supported_catalog_from_rows` of Gossil 0.68.0 to 0.71.0 admits:
/// catalog 1 and catalog 17. It refuses each other marker.
const MARKERS_OF_0_71: [i64; 2] = [1, 17];

/// The fingerprint of catalog 16, of Gossil 0.64.0 to 0.67.0, which every command now
/// refuses.
const CATALOG16_FINGERPRINT: &str =
    "c635131639a63cf40678667acce174cb162e7a793ec2ef1376f99e2c8db29d2e";

/// The fingerprint of catalog 16 with the lock against stock Fossil.
const CATALOG16_LOCKED_FINGERPRINT: &str =
    "64fcba8919521a07469dc6b324a3668cb17055e2ac33a99dfb070b11ebf62627";

/// SQL that turns the schema of a catalog 17 repository into the schema of catalog 16.
/// It names catalog 16 in the check of the marker, and keeps the marker. Apply it after
/// [`catalog17`], as [`catalog16`] does.
const CATALOG16_FROM_17: &str = include_str!("fixtures/catalog16-from-17.sql");

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 16.
/// # Returns
/// [`catalog17`] and then [`CATALOG16_FROM_17`].
fn catalog16() -> String {
    format!("{}\n{CATALOG16_FROM_17}", catalog17())
}

/// SQL that writes the marker of catalog 16, as a repository of 0.67.0 holds it.
const CATALOG16_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=16";

/// The markers that `supported_catalog_from_rows` of Gossil 0.64.0 to 0.67.0 admits:
/// catalog 1 and catalog 16. It refuses each other marker.
const MARKERS_OF_0_67: [i64; 2] = [1, 16];

/// The fingerprint of catalog 15, of Gossil 0.63.0, which every command now refuses.
const CATALOG15_FINGERPRINT: &str =
    "ab2b9c08ba9d758df94248eb445ade686f0bbdb1abcea570e2560bf9aed80c72";

/// The fingerprint of catalog 15 with the lock against stock Fossil.
const CATALOG15_LOCKED_FINGERPRINT: &str =
    "7d64c880b0fd0fa16b79850a55b3c117669fcac5e160f9128c61c46d8537c383";

/// SQL that turns the schema of a catalog 16 repository into the schema of catalog 15.
/// It drops the column `compartment` of `g_vfile` and `g_undo_vfile`, names catalog 15 in
/// the check of the marker, and keeps the marker. Apply it after [`catalog16`], as
/// [`catalog15`] does.
const CATALOG15_FROM_16: &str = include_str!("fixtures/catalog15-from-16.sql");

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 15.
/// # Returns
/// [`catalog16`] and then [`CATALOG15_FROM_16`].
fn catalog15() -> String {
    format!("{}\n{CATALOG15_FROM_16}", catalog16())
}

/// SQL that writes the marker of catalog 15, as a repository of 0.63.0 holds it.
const CATALOG15_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=15";

/// The markers that `supported_catalog_from_rows` of Gossil 0.63.0 admits: catalog 1 and
/// catalog 15. It refuses each other marker.
const MARKERS_OF_0_63: [i64; 2] = [1, 15];

/// The fingerprint of catalog 14, of Gossil 0.62.0, which every command now refuses.
const CATALOG14_FINGERPRINT: &str =
    "3e017df1498d610f4fa1ff6ba0104f82efcf519a79abc33fbc7cb2eee314069b";

/// The fingerprint of catalog 14 with the lock against stock Fossil.
const CATALOG14_LOCKED_FINGERPRINT: &str =
    "a3a03a941fea01a2f5dfefa2fd6e2bb6cd4039545be9f68e4665ff01cb102957";

/// SQL that turns the schema of a catalog 15 repository into the schema of catalog 14.
/// It names catalog 14 in the check of the marker, and keeps the marker. Apply it after
/// [`catalog15`], as [`catalog14`] does.
const CATALOG14_FROM_15: &str = include_str!("fixtures/catalog14-from-15.sql");

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 14.
/// # Returns
/// [`catalog15`] and then [`CATALOG14_FROM_15`].
fn catalog14() -> String {
    format!("{}\n{CATALOG14_FROM_15}", catalog15())
}

/// SQL that writes the marker of catalog 14, as a repository of 0.62.0 holds it.
const CATALOG14_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=14";

/// The markers that `supported_catalog_from_rows` of Gossil 0.62.0 admits: catalog 1 and
/// catalog 14. It refuses each other marker.
const MARKERS_OF_0_62: [i64; 2] = [1, 14];

/// The fingerprint of catalog 13, of Gossil 0.59.0 to 0.61.1, which every command now
/// refuses.
const CATALOG13_FINGERPRINT: &str =
    "f3209910419a51333767f8f22d4e1c426a14dd72925ff873c038143cb449b056";

/// The fingerprint of catalog 13 with the lock against stock Fossil.
const CATALOG13_LOCKED_FINGERPRINT: &str =
    "9f3fe98bf2d134a5a04766478124c3c84418f3bf0d2c855cbd6c7a7a92934c31";

/// SQL that turns the schema of a catalog 14 repository into the schema of catalog 13.
/// It drops the column `gossil_paths` of `ticket` and `ticketchng`, and keeps the marker.
/// Apply it after [`catalog14`], as [`catalog13`] does.
const CATALOG13_FROM_14: &str = include_str!("fixtures/catalog13-from-14.sql");

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 13.
/// # Returns
/// [`catalog14`] and then [`CATALOG13_FROM_14`].
fn catalog13() -> String {
    format!("{}\n{CATALOG13_FROM_14}", catalog14())
}

/// SQL that writes the marker of catalog 13, as a repository of 0.61.1 holds it.
const CATALOG13_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=13";

/// The fingerprint of catalog 12, of Gossil 0.58.0, which every command now refuses.
const CATALOG12_FINGERPRINT: &str =
    "9542413bb97613ccfc3e5397adceb18d146844dfa6da0860faceaff3f966a307";

/// The fingerprint of catalog 12 with the lock against stock Fossil.
const CATALOG12_LOCKED_FINGERPRINT: &str =
    "cd86384034aa09a0455b9f1e2bd2140582c75359472efb3a31185de134393981";

/// SQL that turns the schema of a catalog 13 repository into the schema of catalog 12.
/// It drops the check of the hash of `g_purged` and its key of the hash and the path, and
/// keeps the marker. Apply it after [`catalog13`], as [`catalog12`] does.
const CATALOG12_FROM_13: &str = include_str!("fixtures/catalog12-from-13.sql");

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 12.
/// # Returns
/// [`catalog13`] and then [`CATALOG12_FROM_13`].
fn catalog12() -> String {
    format!("{}\n{CATALOG12_FROM_13}", catalog13())
}

/// SQL that writes the marker of catalog 12, as a repository of 0.58.0 holds it.
const CATALOG12_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=12";

/// The fingerprint of catalog 11, of Gossil 0.57.0, which every command now refuses.
const CATALOG11_FINGERPRINT: &str =
    "710eeb74e944c875f56ddb9ee610ad07bf4bb09a07b9fb4af5e16b996bfc85a7";

/// The fingerprint of catalog 11 with the lock against stock Fossil.
const CATALOG11_LOCKED_FINGERPRINT: &str =
    "5d128c096951d85ce4cd12bde41317a2e34c8b7258871c6bffae970f6f648af6";

/// SQL that turns the schema of a catalog 12 repository into the schema of catalog 11.
/// It holds the catalog 11 DDL of the receipts of publication, drops the private ledger
/// and keeps the marker. Apply it after [`CATALOG12_FROM_13`], as [`catalog11`] does.
const CATALOG11_FROM_12: &str = include_str!("fixtures/catalog11-from-12.sql");

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 11.
/// # Returns
/// [`catalog12`] and then [`CATALOG11_FROM_12`].
fn catalog11() -> String {
    format!("{}\n{CATALOG11_FROM_12}", catalog12())
}

/// SQL that writes the marker of catalog 11, as a repository of 0.57.0 holds it.
const CATALOG11_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=11";

/// A row that a catalog 11 repository of 0.57.0 holds: the receipt of the shared root.
const CATALOG11_RECEIPT_ROW: &str = "INSERT INTO g_public_receipt SELECT uuid,'local-explicit-publication',uuid FROM blob WHERE rid=1";

/// The fingerprint of catalog 10, of Gossil 0.56.0 to 0.56.3, which every command now
/// refuses.
const CATALOG10_FINGERPRINT: &str =
    "4ec63cd5576a9ef3c446146206ddeb2d756178916da7429e605d1a891a167e8f";

/// The fingerprint of catalog 10 with the lock against stock Fossil.
const CATALOG10_LOCKED_FINGERPRINT: &str =
    "6c37888fd046f2c6f4c8e65dd2ae8c497fa54f174759dedcdb3688876e465dd9";

/// SQL that turns the schema of a catalog 11 repository into the schema of catalog 10.
/// It holds the catalog 10 DDL of the tables that catalog 11 drops, and keeps the marker.
/// Apply it after [`catalog11`], as [`catalog10`] does.
const CATALOG10_FROM_11: &str = include_str!("fixtures/catalog10-from-11.sql");

/// SQL that writes the marker of catalog 10, as a repository of 0.56.x holds it.
const CATALOG10_MARKER: &str =
    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=10";

/// Rows that a catalog 10 repository of 0.56.x could hold: a scope of a path of the
/// working copy `work`, and a scope of a path of a check-in.
const CATALOG10_SCOPE_ROWS: &str = "INSERT INTO g_path_scope VALUES('work','file','private',NULL); INSERT INTO g_checkin_scope VALUES((SELECT uuid FROM blob WHERE rid=1),'file','private')";

/// The registered fingerprint of catalog 9, of Gossil 0.46.0 to 0.55.0, which every
/// command now refuses.
const CATALOG9_FINGERPRINT: &str =
    "ada10c478bfcd17c53d8cb4c53bf33c65b6221cbec4ebd3575fa6b04a4345a88";

/// SQL that turns the schema of a catalog 10 repository back into the schema of catalog 9.
/// It drops the objects of the compartment addressing amendment, the column
/// `compartment` of `g_path_scope` and the Gest column `gossil_declaration`. Apply it
/// after [`catalog10`], as [`catalog9`] does.
const CATALOG9_FROM_10: &str = "PRAGMA writable_schema=ON; DELETE FROM sqlite_schema WHERE name IN('g_source_location','g_current_change','g_checkout_compartment','g_checkout_agentic','g_purged','g_compartment','g_change','g_change_record','g_change_record_change','g_change_supersedes','g_change_supersedes_reverse','g_change_edge','g_change_resolution','g_change_lineage','g_change_issue','g_change_issue_issue','g_change_commit','g_change_commit_record','g_change_point','g_change_point_member','g_change_done','g_change_landing') OR name GLOB 'sqlite_autoindex_g_source_location_*' OR name GLOB 'sqlite_autoindex_g_purged_*'; UPDATE sqlite_schema SET sql=replace(sql,', \"gossil_declaration\" TEXT','') WHERE name IN('ticket','ticketchng'); UPDATE sqlite_schema SET sql=replace(sql,' -- The compartment of the path: NULL for main, else the ID of an added native compartment.'||char(10)||' compartment TEXT CHECK(compartment IS NULL OR (length(compartment)=32 AND compartment NOT GLOB ''*[^k-z]*'')),'||char(10),'') WHERE name='g_path_scope'; UPDATE sqlite_schema SET sql=replace(sql,'storage_version=10','storage_version=9') WHERE name='g_storage'";

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 10.
/// # Returns
/// [`catalog11`] and then [`CATALOG10_FROM_11`].
fn catalog10() -> String {
    format!("{}; {CATALOG10_FROM_11}", catalog11())
}

/// SQL that turns the schema of a new catalog 25 repository into the schema of catalog 9.
/// # Returns
/// [`catalog10`] and then [`CATALOG9_FROM_10`].
fn catalog9() -> String {
    format!("{}; {CATALOG9_FROM_10}", catalog10())
}

/// Keep command invocations independent of inherited Gest selection and preferences.
/// # Arguments
/// * `binary` - Product executable to invoke.
/// * `home` - Isolated fixture home and platform configuration directory.
/// # Returns
/// A command with inherited Gest environment values removed and fixture paths set.
fn command(binary: &str, home: &Path) -> Command {
    let mut value = Command::new(binary);
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(|key| key.starts_with("GEST_")) {
            value.env_remove(key);
        }
    }
    value
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_DATA_HOME", home);
    value
}

/// Run one product command and require success.
/// # Arguments
/// * `command` - The prepared command.
/// # Returns
/// The captured output.
/// # Panics
/// Panics when the process fails to start or exits nonzero.
fn succeed(mut command: Command) -> Output {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// Run a query on a fixture connection and keep every value.
/// # Arguments
/// * `path` - Existing fixture database.
/// * `sql` - Fixture query.
/// # Returns
/// The rows, each as owned values.
/// # Panics
/// Panics on fixture SQL failure.
fn rows(path: &Path, sql: &str) -> Vec<Vec<libsql::Value>> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(path).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection.query(sql, ()).await.unwrap();
            let mut values = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                values.push(
                    (0..row.column_count())
                        .map(|index| row.get_value(index).unwrap())
                        .collect(),
                );
            }
            values
        })
}

/// Run fixture SQL that writes, outside every product admission path.
/// # Arguments
/// * `path` - Existing fixture database.
/// * `sql` - One or more fixture statements.
/// # Panics
/// Panics on fixture SQL failure.
fn write(path: &Path, sql: &str) {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(path).build().await.unwrap();
            database
                .connect()
                .unwrap()
                .execute_batch(sql)
                .await
                .unwrap();
        });
}

/// Compute the raw schema fingerprint the way the catalog check does.
///
/// Each value of `type,name,tbl_name,sql` gets an eight-byte big-endian length and
/// its bytes, and a null gets the length `u64::MAX`.
/// # Arguments
/// * `path` - Existing repository.
/// # Returns
/// The lowercase SHA3-256 of the encoding.
/// # Panics
/// Panics on fixture SQL failure or a value that is neither text nor null.
fn fingerprint(path: &Path) -> String {
    let mut bytes = Vec::new();
    for row in rows(
        path,
        "SELECT type,name,tbl_name,sql FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name",
    ) {
        for value in row {
            match value {
                libsql::Value::Text(text) => {
                    bytes.extend_from_slice(&(text.len() as u64).to_be_bytes());
                    bytes.extend_from_slice(text.as_bytes());
                }
                libsql::Value::Null => bytes.extend_from_slice(&u64::MAX.to_be_bytes()),
                other => panic!("schema value {other:?}"),
            }
        }
    }
    gossil::content_hash::hex(&gossil::content_hash::sha3(&bytes, 256).unwrap())
}

/// Create a repository with `gos v init` or `gos v new` in a fresh home.
/// # Arguments
/// * `binary` - Product executable.
/// * `verb` - `init` or `new`.
/// # Returns
/// The temporary home, which owns the files, and the repository path.
fn create(binary: &str, verb: &str) -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    succeed({
        let mut init = command(binary, temp.path());
        init.args(["v", verb]).arg(&repo);
        init
    });
    (temp, repo)
}

#[test]
/// `gos v lock` gives the registered fingerprint of a locked catalog 25, and `gos v unlock`
/// gives back the fingerprint of a new repository.
fn lock_and_unlock_give_the_two_registered_fingerprints() {
    let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
    let set = |verb: &str| {
        succeed({
            let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
            value.args(["v", verb, "--repository"]).arg(&repo);
            value
        });
    };
    set("lock");
    assert_eq!(fingerprint(&repo), CATALOG25_LOCKED_FINGERPRINT);
    set("unlock");
    assert_eq!(fingerprint(&repo), CATALOG25_FINGERPRINT);
}

/// Run one fixture statement and keep its error.
/// # Arguments
/// * `path` - Existing fixture database.
/// * `sql` - One fixture statement.
/// # Returns
/// The error text, or `None` when the statement ran.
fn try_write(path: &Path, sql: &str) -> Option<String> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(path).build().await.unwrap();
            database
                .connect()
                .unwrap()
                .execute(sql, ())
                .await
                .err()
                .map(|error| error.to_string())
        })
}

#[test]
/// The check of `g_purged.artifact_hash` of a new catalog 25 repository refuses every
/// value but lowercase hex text of 40 or 64 bytes, a BLOB and a text with a NUL included.
fn purged_hash_check_admits_only_lowercase_hex_text_of_40_or_64_bytes() {
    let (_temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
    let hex40 = "a".repeat(40);
    let refused = [
        format!("'{}'", "A".repeat(40)),
        format!("'{}'", "a".repeat(39)),
        format!("'{}'", "a".repeat(41)),
        format!("'{}'", "a".repeat(63)),
        format!("'g{}'", "a".repeat(39)),
        format!("CAST('{hex40}' AS BLOB)"),
        format!("'{hex40}'||char(0)||'ZZ'"),
    ];
    // Texts of exactly 40 or 64 bytes with a NUL at the start, in the middle and at the
    // end, which `length` and `GLOB` read only up to the NUL.
    let nul_inside = [40, 64].into_iter().flat_map(|bytes: usize| {
        let head = "a".repeat(bytes / 2);
        let tail = "Z".repeat(bytes - bytes / 2 - 1);
        let rest = "a".repeat(bytes - 1);
        [
            format!("char(0)||'{rest}'"),
            format!("'{head}'||char(0)||'{tail}'"),
            format!("'{rest}'||char(0)"),
        ]
    });
    let refused = refused.into_iter().chain(nul_inside);
    for value in refused {
        let error = try_write(
            &repo,
            &format!("INSERT INTO g_purged VALUES({value},'file','2026-12-09')"),
        );
        assert!(
            error
                .as_deref()
                .is_some_and(|error| error.contains("CHECK constraint failed")),
            "{value}: {error:?}"
        );
    }
    for value in [hex40, "0123456789abcdef".repeat(4)] {
        assert_eq!(
            try_write(
                &repo,
                &format!("INSERT INTO g_purged VALUES('{value}','file','2026-12-09')"),
            ),
            None,
            "{value}"
        );
    }
    assert_eq!(
        rows(&repo, "SELECT count(*) FROM g_purged"),
        vec![vec![libsql::Value::Integer(2)]]
    );
}

#[test]
/// The key of `g_purged` of a new catalog 25 repository is the hash and the path, so one
/// hash has a row for each of several paths, and a repeated hash and path is refused.
fn purged_rows_are_keyed_by_the_hash_and_the_path() {
    let (_temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
    let hash = "b".repeat(40);
    for path in ["a", "b"] {
        assert_eq!(
            try_write(
                &repo,
                &format!("INSERT INTO g_purged VALUES('{hash}','{path}','2026-12-09')"),
            ),
            None,
            "{path}"
        );
    }
    let error = try_write(
        &repo,
        &format!("INSERT INTO g_purged VALUES('{hash}','a','2026-12-10')"),
    );
    assert!(
        error
            .as_deref()
            .is_some_and(|error| error.contains("UNIQUE constraint failed")),
        "{error:?}"
    );
    assert_eq!(
        rows(&repo, "SELECT count(*) FROM g_purged"),
        vec![vec![libsql::Value::Integer(2)]]
    );
}

#[test]
/// `gos v lock` and `gos v unlock` refuse an older catalog with exit 78 and the message of
/// CAT-07, and lost Gossil tables with exit 78 and the message of `verify`, and each
/// refusal keeps every byte.
fn lock_and_unlock_refuse_older_catalogs_and_lost_tables_with_exit_78() {
    let lost = "this repository has lost its Gossil tables (was `fossil rebuild` run on it?); restore a backup with gos v backup --repository REPO --restore BACKUP";
    let mut cases: Vec<(String, String)> = (4..=14)
        .map(|catalog| {
            (
                format!(
                    "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version={catalog}"
                ),
                OLDER.replace("CATALOG", &catalog.to_string()),
            )
        })
        .collect();
    cases.push(("LOST".to_owned(), lost.to_owned()));
    for (marker, message) in cases {
        for verb in ["lock", "unlock"] {
            let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
            if verb == "unlock" {
                succeed({
                    let mut lock = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                    lock.args(["v", "lock", "--repository"]).arg(&repo);
                    lock
                });
            }
            let marker = if marker == "LOST" {
                let mut drop = String::from("PRAGMA foreign_keys=OFF;");
                for row in rows(
                    &repo,
                    "SELECT name FROM sqlite_schema WHERE type='table' AND name GLOB 'g_*'",
                ) {
                    let [libsql::Value::Text(name)] = row.as_slice() else {
                        panic!("table name")
                    };
                    drop.push_str(&format!("DROP TABLE {name};"));
                }
                drop
            } else {
                marker.clone()
            };
            write(&repo, &marker);
            let before = bytes(&repo);
            let output = command(env!("CARGO_BIN_EXE_gos"), temp.path())
                .args(["v", verb, "--repository"])
                .arg(&repo)
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(78), "{verb} {marker}: {stderr}");
            let canonical = std::fs::canonicalize(&repo).unwrap();
            // The older-catalog message names the file; the lost-tables one says REPO.
            let expected = message.replace(
                "repository REPO is",
                &format!("repository {} is", canonical.display()),
            );
            assert!(stderr.contains(&expected), "{verb} {marker}: {stderr}");
            assert!(output.stdout.is_empty(), "{verb} {marker}");
            assert_eq!(bytes(&repo), before, "{verb} {marker}");
        }
    }
}

#[test]
/// A repository that holds the SQLite statistics tables, which `ANALYZE`,
/// `PRAGMA optimize` or a stock Fossil command writes, keeps its fingerprint, and
/// `verify`, `status`, `lock` and `unlock` admit it.
fn a_repository_with_sqlite_statistics_is_admitted() {
    let binary = env!("CARGO_BIN_EXE_gos");
    let (temp, root, _second, repo) = registered_with(binary, "SELECT 1");
    for args in [
        &["add", "--path", "file"][..],
        &[
            "commit",
            "--branch",
            "work",
            "--user",
            "CLI Owner",
            "--comment",
            "c",
            "--date-override",
            "2099-01-01T00:00:01",
            "--allow-future",
        ][..],
    ] {
        let output = invoke(binary, temp.path(), &root, &repo, args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    write(&repo, "ANALYZE");
    assert_eq!(
        rows(
            &repo,
            "SELECT count(*) FROM sqlite_schema WHERE name='sqlite_stat1'"
        ),
        vec![vec![libsql::Value::Integer(1)]]
    );
    assert_eq!(fingerprint(&repo), CATALOG25_FINGERPRINT);
    let output = invoke(binary, temp.path(), &root, &repo, &["status"]);
    assert!(
        output.status.success(),
        "status: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    for verb in ["verify", "lock", "verify", "unlock", "verify"] {
        succeed({
            let mut value = command(binary, temp.path());
            value.args(["v", verb, "--repository"]).arg(&repo);
            value
        });
    }
    assert_eq!(fingerprint(&repo), CATALOG25_FINGERPRINT);
}

#[test]
/// CAT-T01 and CAT-T02: every creating command makes catalog 25 with the registered
/// fingerprint, the three empty audit tables, the empty private ledger and the
/// `ticket-table` setting.
fn init_and_new_create_catalog24_with_the_registered_fingerprint() {
    for binary in [env!("CARGO_BIN_EXE_gos"), env!("CARGO_BIN_EXE_gossil")] {
        for verb in ["init", "new"] {
            let (_temp, repo) = create(binary, verb);
            assert_eq!(
                rows(
                    &repo,
                    "SELECT storage_version,checkout_count FROM g_storage"
                ),
                vec![vec![libsql::Value::Integer(25), libsql::Value::Integer(0)]]
            );
            assert_eq!(fingerprint(&repo), CATALOG25_FINGERPRINT);
            for table in [
                "transactions",
                "transaction_events",
                "g_command_audit",
                "g_private_ledger",
            ] {
                assert_eq!(
                    rows(&repo, &format!("SELECT count(*) FROM {table}")),
                    vec![vec![libsql::Value::Integer(0)]],
                    "{table}"
                );
            }
            let storage = rows(
                &repo,
                "SELECT sql FROM sqlite_schema WHERE name='g_storage'",
            );
            assert!(
                storage[0][0]
                    .as_text()
                    .unwrap()
                    .contains("CHECK(storage_version=25)")
            );
            // CMP-T01: a new repository holds the compartment `main` only.
            assert_eq!(
                rows(
                    &repo,
                    "SELECT c.name,c.role,c.store,c.backend,c.compartment_id=s.repository_id FROM g_compartment c, g_storage s"
                ),
                vec![vec![
                    libsql::Value::Text("main".into()),
                    libsql::Value::Text("code".into()),
                    libsql::Value::Text("native".into()),
                    libsql::Value::Text("native".into()),
                    libsql::Value::Integer(1)
                ]]
            );
            let ticket = ticket_table(&repo);
            assert!(ticket.contains("\"gest_id\" TEXT"), "{ticket}");
            assert!(ticket.contains("\"gossil_declaration\" TEXT"), "{ticket}");
            assert!(ticket.contains("\"gossil_paths\" TEXT"), "{ticket}");
        }
    }
}

/// Read the one `ticket-table` setting of a repository.
/// # Arguments
/// * `path` - Existing repository.
/// # Returns
/// The stored ticket schema.
/// # Panics
/// Panics unless exactly one text row exists.
fn ticket_table(path: &Path) -> String {
    let value = rows(path, "SELECT value FROM config WHERE name='ticket-table'");
    let [row] = value.as_slice() else {
        panic!("ticket-table rows {value:?}");
    };
    let [libsql::Value::Text(text)] = row.as_slice() else {
        panic!("ticket-table value {row:?}");
    };
    text.clone()
}

/// Read the column names of one table in order.
/// # Arguments
/// * `path` - Existing repository.
/// * `table` - Table name.
/// # Returns
/// The column names.
fn columns(path: &Path, table: &str) -> Vec<String> {
    rows(
        path,
        &format!("SELECT name FROM pragma_table_info('{table}')"),
    )
    .into_iter()
    .map(|row| row[0].as_text().unwrap().clone())
    .collect()
}

#[test]
/// The `ticket-table` setting recreates the installed ticket tables exactly, as the
/// `ticket_create_table` step of a stock `fossil rebuild` runs it.
fn ticket_table_setting_recreates_the_gest_ticket_columns() {
    let (_temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
    let schema = |path: &Path| {
        rows(
            path,
            "SELECT name,sql FROM sqlite_schema WHERE tbl_name IN('ticket','ticketchng') ORDER BY name",
        )
    };
    let before = schema(&repo);
    assert_eq!(before.len(), 4, "{before:?}");
    let ticket = columns(&repo, "ticket");
    let change = columns(&repo, "ticketchng");
    for column in ["gest_id", "gossil_kind", "title", "status", "priority"] {
        assert!(ticket.contains(&column.to_owned()), "ticket {column}");
        assert!(change.contains(&column.to_owned()), "ticketchng {column}");
    }
    let setting = ticket_table(&repo);
    write(
        &repo,
        &format!("DROP TABLE IF EXISTS ticket; DROP TABLE IF EXISTS ticketchng; {setting}"),
    );
    assert_eq!(schema(&repo), before);
    assert_eq!(columns(&repo, "ticket"), ticket);
    assert_eq!(columns(&repo, "ticketchng"), change);
}

/// Invoke one checkout command with explicit repository and checkout selections.
/// # Arguments
/// * `binary` - Product executable.
/// * `home` - Isolated fixture home.
/// * `root` - Invocation directory.
/// * `repo` - Repository path.
/// * `args` - Verb and its flags.
/// # Returns
/// The captured output.
fn invoke(binary: &str, home: &Path, root: &Path, repo: &Path, args: &[&str]) -> Output {
    command(binary, home)
        .current_dir(root)
        .args(["v", args[0], "--repository"])
        .arg(repo)
        .args(["--checkout", "work"])
        .args(&args[1..])
        .output()
        .unwrap()
}

/// Every command family that opens an existing repository, with its explicit flags.
const FAMILIES: [&[&str]; 8] = [
    &["open"],
    &["info"],
    &["status"],
    &["add", "--path", "file"],
    &[
        "commit",
        "--branch",
        "work",
        "--user",
        "CLI Owner",
        "--comment",
        "c",
        "--date-override",
        "2099-01-01T00:00:01",
        "--allow-future",
    ],
    &["timeline"],
    &["log"],
    &["open", "--root", "ROOT2"],
];

/// Create a repository with one registered checkout, then replace its marker.
/// # Arguments
/// * `binary` - Product executable.
/// * `marker` - SQL that changes `g_storage`, outside every product path.
/// # Returns
/// The home, the registered root, a second unregistered root and the repository.
fn registered_with(binary: &str, marker: &str) -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let (temp, repo) = create(binary, "init");
    let root = temp.path().join("root");
    let second = temp.path().join("second");
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(&second).unwrap();
    succeed({
        let mut open = command(binary, temp.path());
        open.current_dir(&root)
            .args(["v", "open", "--repository"])
            .arg(&repo)
            .args(["--checkout", "work", "--root"])
            .arg(&root);
        open
    });
    std::fs::write(root.join("file"), b"content").unwrap();
    write(&repo, marker);
    (temp, root, second, repo)
}

/// Read the repository and its sidecars, so that a refusal can be shown to keep every byte.
/// # Arguments
/// * `repo` - Repository path.
/// # Returns
/// The bytes of the database and of each sidecar that exists.
fn bytes(repo: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    ["", "-wal", "-shm", "-journal"]
        .iter()
        .map(|suffix| {
            let mut name = repo.as_os_str().to_owned();
            name.push(suffix);
            (suffix.to_string(), std::fs::read(&name).ok())
        })
        .collect()
}

/// Run each command family and require a refusal that keeps every byte.
/// # Arguments
/// * `binary` - Product executable.
/// * `marker` - SQL that changes `g_storage`.
/// * `code` - The exit status that each refusal must have.
/// * `message` - Text that standard error must equal, or contain when `exact` is false.
/// * `exact` - Whether standard error must equal `message` exactly.
fn refuse_every_family(binary: &str, marker: &str, code: i32, message: &str, exact: bool) {
    let (temp, root, second, repo) = registered_with(binary, marker);
    refuse_families(
        binary,
        (temp.path(), &root, &second, &repo),
        code,
        message,
        exact,
    );
}

/// Run each command family on a prepared repository and require a refusal that keeps
/// every byte.
/// # Arguments
/// * `binary` - Product executable.
/// * `paths` - The home, the registered root, a second unregistered root and the
///   repository, as [`registered_with`] gives them.
/// * `code` - The exit status that each refusal must have.
/// * `message` - Text that standard error must equal, or contain when `exact` is false.
/// * `exact` - Whether standard error must equal `message` exactly.
fn refuse_families(
    binary: &str,
    paths: (&Path, &Path, &Path, &Path),
    code: i32,
    message: &str,
    exact: bool,
) {
    let (home, root, second, repo) = paths;
    let canonical = std::fs::canonicalize(repo).unwrap();
    let expected = message.replace(
        "repository REPO is",
        &format!("repository {} is", canonical.to_str().unwrap()),
    );
    let before = bytes(repo);
    let locator = std::fs::read(root.join(".gossil/checkout.json")).unwrap();
    for family in FAMILIES {
        let args: Vec<&str> = family
            .iter()
            .map(|arg| {
                if *arg == "ROOT2" {
                    second.to_str().unwrap()
                } else {
                    arg
                }
            })
            .collect();
        let output = invoke(binary, home, root, repo, &args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(code), "{family:?}: {stderr}");
        if exact {
            assert_eq!(stderr, expected, "{family:?}");
        } else {
            assert!(stderr.contains(&expected), "{family:?}: {stderr}");
        }
        assert!(output.stdout.is_empty(), "{family:?}");
        assert_eq!(bytes(repo), before, "{family:?}");
        assert_eq!(
            std::fs::read(root.join(".gossil/checkout.json")).unwrap(),
            locator
        );
        assert!(!second.join(".gossil").exists(), "{family:?}");
    }
}

/// The three lines of CAT-07, with REPO in place of the repository path.
const OLDER: &str = "gossil: repository REPO is at catalog CATALOG, and this build needs catalog 25.\n\
Gossil has no upgrade path before its first real release.\n\
Create a new repository with gos v init.\n";

#[test]
/// CAT-T03: the markers of catalogs 4 to 14 are refused by every command family before
/// any effect, with exit 78 and the message of CAT-07.
fn older_catalogs_are_refused_with_exit_78_and_every_byte_kept() {
    for catalog in [4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14] {
        refuse_every_family(
            env!("CARGO_BIN_EXE_gos"),
            &format!(
                "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version={catalog}"
            ),
            78,
            &OLDER.replace("CATALOG", &catalog.to_string()),
            true,
        );
    }
    refuse_every_family(
        env!("CARGO_BIN_EXE_gossil"),
        "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=4",
        78,
        &OLDER.replace("CATALOG", "4"),
        true,
    );
}

#[test]
/// The schema of catalog 7, of Gossil 0.43.0 and of 0.42.0 and earlier, whose
/// `g_undo_vfile` has no column `scope`, is refused by every command family before any
/// effect, with exit 78 and the message of CAT-07. Catalog 7 has no column
/// `closed_generation` in `g_storage`, and its `g_journal` lifts the pending version
/// by exactly one.
fn the_catalog_7_of_an_earlier_release_is_refused_with_exit_78() {
    let catalog7 = format!(
        "{}; DELETE FROM sqlite_schema WHERE name IN('g_receive','g_admitted'); UPDATE sqlite_schema SET sql=replace(replace(sql,'storage_version=9','storage_version=7'),','||char(10)||' closed_generation INTEGER NOT NULL CHECK(typeof(closed_generation)=''integer'' AND closed_generation>=0)','') WHERE name='g_storage'; UPDATE sqlite_schema SET sql=replace(sql,'max(expected_pending_version+1,expected_generation+3)','expected_pending_version+1') WHERE name='g_journal'",
        catalog9()
    );
    for marker in [
        catalog7.clone(),
        format!(
            "{catalog7}; UPDATE sqlite_schema SET sql=replace(sql,', scope TEXT','') WHERE name='g_undo_vfile'"
        ),
    ] {
        refuse_every_family(
            env!("CARGO_BIN_EXE_gos"),
            &marker,
            78,
            &OLDER.replace("CATALOG", "7"),
            true,
        );
    }
}

#[test]
/// The schema of catalog 8, of Gossil 0.45.0, which has no table `g_receive`, is
/// refused by every command family before any effect, with exit 78 and the message of
/// CAT-07.
fn the_catalog_8_of_an_earlier_release_is_refused_with_exit_78() {
    refuse_every_family(
        env!("CARGO_BIN_EXE_gos"),
        &format!(
            "{}; DELETE FROM sqlite_schema WHERE name IN('g_receive','g_admitted'); UPDATE sqlite_schema SET sql=replace(sql,'storage_version=9','storage_version=8') WHERE name='g_storage'",
            catalog9()
        ),
        78,
        &OLDER.replace("CATALOG", "8"),
        true,
    );
}

#[test]
/// Check CAT-T03 at catalog 25 with the schema of catalog 9, of Gossil 0.46.0 to 0.55.0.
/// That schema has none of the tables of the compartment addressing amendment. Every
/// command family refuses it before any effect, with exit 78 and the message of CAT-07.
fn the_catalog_9_of_an_earlier_release_is_refused_with_exit_78() {
    refuse_every_family(
        env!("CARGO_BIN_EXE_gos"),
        &catalog9(),
        78,
        &OLDER.replace("CATALOG", "9"),
        true,
    );
}

#[test]
/// The SQL of the catalog 9 refusal gives exactly the registered fingerprint of catalog 9.
fn the_catalog_9_fixture_has_the_fingerprint_of_catalog_9() {
    let (_temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
    write(&repo, &catalog9());
    assert_eq!(fingerprint(&repo), CATALOG9_FINGERPRINT);
}

#[test]
/// The SQL of the catalog 11 refusal gives exactly the registered fingerprints of catalog
/// 11, without and with the lock of `gos v lock`.
fn the_catalog_11_fixture_has_the_fingerprints_of_catalog_11() {
    for (lock, expected) in [
        (false, CATALOG11_FINGERPRINT),
        (true, CATALOG11_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog11());
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 11, which Gossil 0.57.0 wrote, is refused by every command
/// family, reads and writes, before any effect, with exit 78 and the message of CAT-07.
/// It is refused with and without the receipt of its root, with and without the lock of
/// `gos v lock`, and by its schema fingerprint alone when its marker names catalog 25.
fn the_catalog_11_of_0_57_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, rows, marker) in [
        (false, false, true),
        (false, true, true),
        (true, true, true),
        (false, false, false),
        (true, true, false),
    ] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog11());
        if rows {
            write(&repo, CATALOG11_RECEIPT_ROW);
        }
        if marker {
            write(&repo, CATALOG11_MARKER);
        }
        let expected = if lock {
            CATALOG11_LOCKED_FINGERPRINT
        } else {
            CATALOG11_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {rows} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "11"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {rows} {marker}");
        let canonical = std::fs::canonicalize(&repo).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            OLDER.replace("CATALOG", "11").replace(
                "repository REPO is",
                &format!("repository {} is", canonical.display())
            )
        );
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// The SQL of the catalog 16 refusal gives exactly the registered fingerprints of catalog
/// 16, without and with the lock of `gos v lock`.
fn the_catalog_16_fixture_has_the_fingerprints_of_catalog_16() {
    for (lock, expected) in [
        (false, CATALOG16_FINGERPRINT),
        (true, CATALOG16_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog16());
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 16, which Gossil 0.64.0 to 0.67.0 wrote, is refused by every
/// command family, reads and writes, before any effect, with exit 78 and the message of
/// CAT-07. It is refused with and without the lock of `gos v lock`, and by its schema
/// fingerprint alone when its marker names catalog 25.
fn the_catalog_16_of_0_67_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, marker) in [(false, true), (true, true), (false, false), (true, false)] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog16());
        if marker {
            write(&repo, CATALOG16_MARKER);
        }
        let expected = if lock {
            CATALOG16_LOCKED_FINGERPRINT
        } else {
            CATALOG16_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "16"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {marker}");
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// Gossil 0.67.0 refuses a catalog 25 SQLite file, so it never claims a path by a pattern
/// list that a private ticket change replaced, and never adds such a path as code. Its open
/// admits only the markers [`MARKERS_OF_0_67`], and only the fingerprints of catalog 16. A
/// new catalog 25 SQLite file, locked or not, has neither, and the check of its marker
/// refuses a write of marker 16.
fn gossil_0_67_refuses_a_catalog_18_file_by_its_marker_and_fingerprint() {
    for lock in [false, true] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        let markers = rows(&repo, "SELECT storage_version FROM g_storage");
        let [row] = markers.as_slice() else {
            panic!("one marker: {markers:?}")
        };
        let [libsql::Value::Integer(marker)] = row.as_slice() else {
            panic!("an integer marker: {row:?}")
        };
        assert!(!MARKERS_OF_0_67.contains(marker), "lock {lock}: {marker}");
        let found = fingerprint(&repo);
        assert!(
            ![CATALOG16_FINGERPRINT, CATALOG16_LOCKED_FINGERPRINT].contains(&found.as_str()),
            "lock {lock}"
        );
        assert!(
            try_write(&repo, "UPDATE g_storage SET storage_version=16").is_some(),
            "lock {lock}"
        );
    }
}

#[test]
/// The SQL of the catalog 24 refusal gives exactly the registered fingerprints of catalog
/// 24, without and with the lock of `gos v lock`.
fn the_catalog_24_fixture_has_the_fingerprints_of_catalog_24() {
    for (lock, expected) in [
        (false, CATALOG24_FINGERPRINT),
        (true, CATALOG24_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, CATALOG24_FROM_25);
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 24, which Gossil 0.81.0 wrote, is refused by every command
/// family, reads and writes, before any effect, with exit 78 and the message of CAT-07
/// (CBR-T21). It is refused with and without the lock of `gos v lock`, and by its schema
/// fingerprint alone when its marker names catalog 25.
fn the_catalog_24_of_0_81_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, marker) in [(false, true), (true, true), (false, false), (true, false)] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, CATALOG24_FROM_25);
        if marker {
            write(&repo, CATALOG24_MARKER);
        }
        let expected = if lock {
            CATALOG24_LOCKED_FINGERPRINT
        } else {
            CATALOG24_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "24"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {marker}");
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// Gossil 0.81 refuses a catalog 25 SQLite file, so it never reads the notes of a code commit
/// by the date and the receipt, or takes the tip of a compartment branch that has several
/// (CBR-T21). Its open admits only the markers [`MARKERS_OF_0_81`], and only the
/// fingerprints of catalog 24. A new catalog 25 SQLite file, locked or not, has neither, and
/// the check of its marker refuses a write of marker 24.
fn gossil_0_81_refuses_a_catalog_25_file_by_its_marker_and_fingerprint() {
    for lock in [false, true] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        let markers = rows(&repo, "SELECT storage_version FROM g_storage");
        let [row] = markers.as_slice() else {
            panic!("one marker: {markers:?}")
        };
        let [libsql::Value::Integer(marker)] = row.as_slice() else {
            panic!("an integer marker: {row:?}")
        };
        assert!(!MARKERS_OF_0_81.contains(marker), "lock {lock}: {marker}");
        let found = fingerprint(&repo);
        assert!(
            ![CATALOG24_FINGERPRINT, CATALOG24_LOCKED_FINGERPRINT].contains(&found.as_str()),
            "lock {lock}"
        );
        assert!(
            try_write(&repo, "UPDATE g_storage SET storage_version=24").is_some(),
            "lock {lock}"
        );
    }
}

#[test]
/// The SQL of the catalog 23 refusal gives exactly the registered fingerprints of catalog
/// 23, without and with the lock of `gos v lock`.
fn the_catalog_23_fixture_has_the_fingerprints_of_catalog_23() {
    for (lock, expected) in [
        (false, CATALOG23_FINGERPRINT),
        (true, CATALOG23_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog23());
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 23, which Gossil 0.79.0 and 0.80.0 wrote, is refused by every
/// command family, reads and writes, before any effect, with exit 78 and the message of CAT-07.
/// It is refused with and without the lock of `gos v lock`, and by its schema fingerprint
/// alone when its marker names catalog 25.
fn the_catalog_23_of_0_80_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, marker) in [(false, true), (true, true), (false, false), (true, false)] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog23());
        if marker {
            write(&repo, CATALOG23_MARKER);
        }
        let expected = if lock {
            CATALOG23_LOCKED_FINGERPRINT
        } else {
            CATALOG23_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "23"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {marker}");
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// Gossil 0.80 refuses a catalog 25 SQLite file, so it never reads a published registry
/// entry as a public attachment on a private task, whose recovery would restore a backup
/// and lose the work since then. Its open admits only the markers [`MARKERS_OF_0_80`], and
/// only the fingerprints of catalog 23. A new catalog 25 SQLite file, locked or not, has
/// neither, and the check of its marker refuses a write of marker 23.
fn gossil_0_80_refuses_a_catalog_24_file_by_its_marker_and_fingerprint() {
    for lock in [false, true] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        let markers = rows(&repo, "SELECT storage_version FROM g_storage");
        let [row] = markers.as_slice() else {
            panic!("one marker: {markers:?}")
        };
        let [libsql::Value::Integer(marker)] = row.as_slice() else {
            panic!("an integer marker: {row:?}")
        };
        assert!(!MARKERS_OF_0_80.contains(marker), "lock {lock}: {marker}");
        let found = fingerprint(&repo);
        assert!(
            ![CATALOG23_FINGERPRINT, CATALOG23_LOCKED_FINGERPRINT].contains(&found.as_str()),
            "lock {lock}"
        );
        assert!(
            try_write(&repo, "UPDATE g_storage SET storage_version=23").is_some(),
            "lock {lock}"
        );
    }
}

#[test]
/// The SQL of the catalog 22 refusal gives exactly the registered fingerprints of catalog
/// 22, without and with the lock of `gos v lock`.
fn the_catalog_22_fixture_has_the_fingerprints_of_catalog_22() {
    for (lock, expected) in [
        (false, CATALOG22_FINGERPRINT),
        (true, CATALOG22_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog22());
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 22, which Gossil 0.78.0 and 0.78.1 wrote, is refused by every
/// command family, reads and writes, before any effect, with exit 78 and the message of CAT-07.
/// It is refused with and without the lock of `gos v lock`, and by its schema fingerprint
/// alone when its marker names catalog 25.
fn the_catalog_22_of_0_78_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, marker) in [(false, true), (true, true), (false, false), (true, false)] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog22());
        if marker {
            write(&repo, CATALOG22_MARKER);
        }
        let expected = if lock {
            CATALOG22_LOCKED_FINGERPRINT
        } else {
            CATALOG22_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "22"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {marker}");
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// Gossil 0.78 refuses a catalog 25 SQLite file, so its `change show` never prints a
/// version of the native history as a Git commit, and its `show --at git:PREFIX` never
/// finds one. Its open admits only the
/// markers [`MARKERS_OF_0_78`], and only the fingerprints of catalog 22. A new catalog 25
/// SQLite file, locked or not, has neither, and the check of its marker refuses a write
/// of marker 22.
fn gossil_0_78_refuses_a_catalog_23_file_by_its_marker_and_fingerprint() {
    for lock in [false, true] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        let markers = rows(&repo, "SELECT storage_version FROM g_storage");
        let [row] = markers.as_slice() else {
            panic!("one marker: {markers:?}")
        };
        let [libsql::Value::Integer(marker)] = row.as_slice() else {
            panic!("an integer marker: {row:?}")
        };
        assert!(!MARKERS_OF_0_78.contains(marker), "lock {lock}: {marker}");
        let found = fingerprint(&repo);
        assert!(
            ![CATALOG22_FINGERPRINT, CATALOG22_LOCKED_FINGERPRINT].contains(&found.as_str()),
            "lock {lock}"
        );
        assert!(
            try_write(&repo, "UPDATE g_storage SET storage_version=22").is_some(),
            "lock {lock}"
        );
    }
}

#[test]
/// The SQL of the catalog 21 refusal gives exactly the registered fingerprints of catalog
/// 21, without and with the lock of `gos v lock`.
fn the_catalog_21_fixture_has_the_fingerprints_of_catalog_21() {
    for (lock, expected) in [
        (false, CATALOG21_FINGERPRINT),
        (true, CATALOG21_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog21());
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 21, which Gossil 0.77.0 wrote, is refused by every command
/// family, reads and writes, before any effect, with exit 78 and the message of CAT-07.
/// It is refused with and without the lock of `gos v lock`, and by its schema fingerprint
/// alone when its marker names catalog 25.
fn the_catalog_21_of_0_77_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, marker) in [(false, true), (true, true), (false, false), (true, false)] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog21());
        if marker {
            write(&repo, CATALOG21_MARKER);
        }
        let expected = if lock {
            CATALOG21_LOCKED_FINGERPRINT
        } else {
            CATALOG21_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "21"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {marker}");
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// Gossil 0.77 refuses a catalog 25 SQLite file, so it never writes a public check-in while
/// the restore guard stands, a guard that it does not read. Its open admits only the
/// markers [`MARKERS_OF_0_77`], and only the fingerprints of catalog 21. A new catalog 25
/// SQLite file, locked or not, has neither, and the check of its marker refuses a write
/// of marker 21.
fn gossil_0_77_refuses_a_catalog_22_file_by_its_marker_and_fingerprint() {
    for lock in [false, true] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        let markers = rows(&repo, "SELECT storage_version FROM g_storage");
        let [row] = markers.as_slice() else {
            panic!("one marker: {markers:?}")
        };
        let [libsql::Value::Integer(marker)] = row.as_slice() else {
            panic!("an integer marker: {row:?}")
        };
        assert!(!MARKERS_OF_0_77.contains(marker), "lock {lock}: {marker}");
        let found = fingerprint(&repo);
        assert!(
            ![CATALOG21_FINGERPRINT, CATALOG21_LOCKED_FINGERPRINT].contains(&found.as_str()),
            "lock {lock}"
        );
        assert!(
            try_write(&repo, "UPDATE g_storage SET storage_version=21").is_some(),
            "lock {lock}"
        );
    }
}

#[test]
/// The SQL of the catalog 20 refusal gives exactly the registered fingerprints of catalog
/// 20, without and with the lock of `gos v lock`.
fn the_catalog_20_fixture_has_the_fingerprints_of_catalog_20() {
    for (lock, expected) in [
        (false, CATALOG20_FINGERPRINT),
        (true, CATALOG20_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog20());
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 20, which Gossil 0.76.0 wrote, is refused by every command
/// family, reads and writes, before any effect, with exit 78 and the message of CAT-07.
/// It is refused with and without the lock of `gos v lock`, and by its schema fingerprint
/// alone when its marker names catalog 25.
fn the_catalog_20_of_0_76_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, marker) in [(false, true), (true, true), (false, false), (true, false)] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog20());
        if marker {
            write(&repo, CATALOG20_MARKER);
        }
        let expected = if lock {
            CATALOG20_LOCKED_FINGERPRINT
        } else {
            CATALOG20_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "20"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {marker}");
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// Gossil 0.76 refuses a catalog 25 SQLite file, so its `change show` never shows a
/// withdrawn point as live, and its `point:PREFIX` never reads one. Its open admits only
/// the markers [`MARKERS_OF_0_76`], and only the fingerprints of catalog 20. A new catalog
/// 22 SQLite file, locked or not, has neither, and the check of its marker refuses a write
/// of marker 20.
fn gossil_0_76_refuses_a_catalog_21_file_by_its_marker_and_fingerprint() {
    for lock in [false, true] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        let markers = rows(&repo, "SELECT storage_version FROM g_storage");
        let [row] = markers.as_slice() else {
            panic!("one marker: {markers:?}")
        };
        let [libsql::Value::Integer(marker)] = row.as_slice() else {
            panic!("an integer marker: {row:?}")
        };
        assert!(!MARKERS_OF_0_76.contains(marker), "lock {lock}: {marker}");
        let found = fingerprint(&repo);
        assert!(
            ![CATALOG20_FINGERPRINT, CATALOG20_LOCKED_FINGERPRINT].contains(&found.as_str()),
            "lock {lock}"
        );
        assert!(
            try_write(&repo, "UPDATE g_storage SET storage_version=20").is_some(),
            "lock {lock}"
        );
    }
}

#[test]
/// The SQL of the catalog 19 refusal gives exactly the registered fingerprints of catalog
/// 19, without and with the lock of `gos v lock`.
fn the_catalog_19_fixture_has_the_fingerprints_of_catalog_19() {
    for (lock, expected) in [
        (false, CATALOG19_FINGERPRINT),
        (true, CATALOG19_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog19());
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 19, which Gossil 0.73.0 to 0.75.0 wrote, is refused by every
/// command family, reads and writes, before any effect, with exit 78 and the message of
/// CAT-07. It is refused with and without the lock of `gos v lock`, and by its schema
/// fingerprint alone when its marker names catalog 25.
fn the_catalog_19_of_0_75_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, marker) in [(false, true), (true, true), (false, false), (true, false)] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog19());
        if marker {
            write(&repo, CATALOG19_MARKER);
        }
        let expected = if lock {
            CATALOG19_LOCKED_FINGERPRINT
        } else {
            CATALOG19_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "19"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {marker}");
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// Gossil 0.75 refuses a catalog 25 SQLite file, so its `change show` never reads a done
/// change as a change that is not done. Its open admits only the markers
/// [`MARKERS_OF_0_75`], and only the fingerprints of catalog 19. A new catalog 25 SQLite
/// file, locked or not, has neither, and the check of its marker refuses a write of
/// marker 19.
fn gossil_0_75_refuses_a_catalog_20_file_by_its_marker_and_fingerprint() {
    for lock in [false, true] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        let markers = rows(&repo, "SELECT storage_version FROM g_storage");
        let [row] = markers.as_slice() else {
            panic!("one marker: {markers:?}")
        };
        let [libsql::Value::Integer(marker)] = row.as_slice() else {
            panic!("an integer marker: {row:?}")
        };
        assert!(!MARKERS_OF_0_75.contains(marker), "lock {lock}: {marker}");
        let found = fingerprint(&repo);
        assert!(
            ![CATALOG19_FINGERPRINT, CATALOG19_LOCKED_FINGERPRINT].contains(&found.as_str()),
            "lock {lock}"
        );
        assert!(
            try_write(&repo, "UPDATE g_storage SET storage_version=19").is_some(),
            "lock {lock}"
        );
    }
}

#[test]
/// The SQL of the catalog 18 refusal gives exactly the registered fingerprints of catalog
/// 18, without and with the lock of `gos v lock`.
fn the_catalog_18_fixture_has_the_fingerprints_of_catalog_18() {
    for (lock, expected) in [
        (false, CATALOG18_FINGERPRINT),
        (true, CATALOG18_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog18());
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 18, which Gossil 0.72.0 and 0.72.1 wrote, is refused by every
/// command family, reads and writes, before any effect, with exit 78 and the message of
/// CAT-07. It is refused with and without the lock of `gos v lock`, and by its schema
/// fingerprint alone when its marker names catalog 25.
fn the_catalog_18_of_0_72_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, marker) in [(false, true), (true, true), (false, false), (true, false)] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog18());
        if marker {
            write(&repo, CATALOG18_MARKER);
        }
        let expected = if lock {
            CATALOG18_LOCKED_FINGERPRINT
        } else {
            CATALOG18_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "18"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {marker}");
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// Gossil 0.72 refuses a catalog 25 SQLite file, so its `change show` never reads a change
/// with points as a change with none. Its open admits only the markers [`MARKERS_OF_0_72`],
/// and only the fingerprints of catalog 18. A new catalog 25 SQLite file, locked or not,
/// has neither, and the check of its marker refuses a write of marker 18.
fn gossil_0_72_refuses_a_catalog_20_file_by_its_marker_and_fingerprint() {
    for lock in [false, true] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        let markers = rows(&repo, "SELECT storage_version FROM g_storage");
        let [row] = markers.as_slice() else {
            panic!("one marker: {markers:?}")
        };
        let [libsql::Value::Integer(marker)] = row.as_slice() else {
            panic!("an integer marker: {row:?}")
        };
        assert!(!MARKERS_OF_0_72.contains(marker), "lock {lock}: {marker}");
        let found = fingerprint(&repo);
        assert!(
            ![CATALOG18_FINGERPRINT, CATALOG18_LOCKED_FINGERPRINT].contains(&found.as_str()),
            "lock {lock}"
        );
        assert!(
            try_write(&repo, "UPDATE g_storage SET storage_version=18").is_some(),
            "lock {lock}"
        );
    }
}

#[test]
/// The SQL of the catalog 17 refusal gives exactly the registered fingerprints of catalog
/// 17, without and with the lock of `gos v lock`.
fn the_catalog_17_fixture_has_the_fingerprints_of_catalog_17() {
    for (lock, expected) in [
        (false, CATALOG17_FINGERPRINT),
        (true, CATALOG17_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog17());
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 17, which Gossil 0.68.0 to 0.71.0 wrote, is refused by every
/// command family, reads and writes, before any effect, with exit 78 and the message of
/// CAT-07. It is refused with and without the lock of `gos v lock`, and by its schema
/// fingerprint alone when its marker names catalog 25.
fn the_catalog_17_of_0_71_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, marker) in [(false, true), (true, true), (false, false), (true, false)] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog17());
        if marker {
            write(&repo, CATALOG17_MARKER);
        }
        let expected = if lock {
            CATALOG17_LOCKED_FINGERPRINT
        } else {
            CATALOG17_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "17"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {marker}");
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// Gossil 0.71.0 refuses a catalog 25 SQLite file, so it never opens, closes or writes a
/// SQLite file that holds a change. Its open admits only the markers [`MARKERS_OF_0_71`],
/// and only the fingerprints of catalog 17. A new catalog 25 SQLite file, locked or not,
/// has neither, and the check of its marker refuses a write of marker 17.
fn gossil_0_71_refuses_a_catalog_18_file_by_its_marker_and_fingerprint() {
    for lock in [false, true] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        let markers = rows(&repo, "SELECT storage_version FROM g_storage");
        let [row] = markers.as_slice() else {
            panic!("one marker: {markers:?}")
        };
        let [libsql::Value::Integer(marker)] = row.as_slice() else {
            panic!("an integer marker: {row:?}")
        };
        assert!(!MARKERS_OF_0_71.contains(marker), "lock {lock}: {marker}");
        let found = fingerprint(&repo);
        assert!(
            ![CATALOG17_FINGERPRINT, CATALOG17_LOCKED_FINGERPRINT].contains(&found.as_str()),
            "lock {lock}"
        );
        assert!(
            try_write(&repo, "UPDATE g_storage SET storage_version=17").is_some(),
            "lock {lock}"
        );
    }
}

#[test]
/// The SQL of the catalog 15 refusal gives exactly the registered fingerprints of catalog
/// 14, without and with the lock of `gos v lock`.
fn the_catalog_15_fixture_has_the_fingerprints_of_catalog_15() {
    for (lock, expected) in [
        (false, CATALOG15_FINGERPRINT),
        (true, CATALOG15_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog15());
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 15, which Gossil 0.63.0 wrote, is refused by every command
/// family, reads and writes, before any effect, with exit 78 and the message of CAT-07.
/// It is refused with and without the lock of `gos v lock`, and by its schema
/// fingerprint alone when its marker names catalog 25.
fn the_catalog_15_of_0_63_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, marker) in [(false, true), (true, true), (false, false), (true, false)] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog15());
        if marker {
            write(&repo, CATALOG15_MARKER);
        }
        let expected = if lock {
            CATALOG15_LOCKED_FINGERPRINT
        } else {
            CATALOG15_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "15"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {marker}");
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// Gossil 0.63.0 refuses a catalog 25 SQLite file, so it never reads a working file of a
/// compartment as a working file of the code and records it on a code branch. Its open
/// admits only the markers [`MARKERS_OF_0_63`], and only the fingerprints of catalog 15.
/// A new catalog 25 SQLite file, locked or not, has neither, and the check of its marker
/// refuses a write of marker 15.
fn gossil_0_63_refuses_a_catalog_17_file_by_its_marker_and_fingerprint() {
    for lock in [false, true] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        let markers = rows(&repo, "SELECT storage_version FROM g_storage");
        let [row] = markers.as_slice() else {
            panic!("one marker: {markers:?}")
        };
        let [libsql::Value::Integer(marker)] = row.as_slice() else {
            panic!("an integer marker: {row:?}")
        };
        assert!(!MARKERS_OF_0_63.contains(marker), "lock {lock}: {marker}");
        let found = fingerprint(&repo);
        assert!(
            ![CATALOG15_FINGERPRINT, CATALOG15_LOCKED_FINGERPRINT].contains(&found.as_str()),
            "lock {lock}"
        );
        assert!(
            try_write(&repo, "UPDATE g_storage SET storage_version=15").is_some(),
            "lock {lock}"
        );
    }
}

#[test]
/// The SQL of the catalog 14 refusal gives exactly the registered fingerprints of catalog
/// 14, without and with the lock of `gos v lock`.
fn the_catalog_14_fixture_has_the_fingerprints_of_catalog_14() {
    for (lock, expected) in [
        (false, CATALOG14_FINGERPRINT),
        (true, CATALOG14_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog14());
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 14, which Gossil 0.62.0 wrote, is refused by every command
/// family, reads and writes, before any effect, with exit 78 and the message of CAT-07.
/// It is refused with and without the lock of `gos v lock`, and by its schema
/// fingerprint alone when its marker names catalog 25.
fn the_catalog_14_of_0_62_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, marker) in [(false, true), (true, true), (false, false), (true, false)] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog14());
        if marker {
            write(&repo, CATALOG14_MARKER);
        }
        let expected = if lock {
            CATALOG14_LOCKED_FINGERPRINT
        } else {
            CATALOG14_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "14"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {marker}");
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// Gossil 0.62.0 refuses a catalog 25 SQLite file, so it never takes the agentic paths
/// from its config row `gossil-agentic-glob` and records a path that a compartment
/// claims. Its open admits only the markers [`MARKERS_OF_0_62`], and only the
/// fingerprints of catalog 14. A new catalog 25 SQLite file, locked or not, has neither,
/// and the check of its marker refuses a write of marker 14.
fn gossil_0_62_refuses_a_catalog_17_file_by_its_marker_and_fingerprint() {
    for lock in [false, true] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        let markers = rows(&repo, "SELECT storage_version FROM g_storage");
        let [row] = markers.as_slice() else {
            panic!("one marker: {markers:?}")
        };
        let [libsql::Value::Integer(marker)] = row.as_slice() else {
            panic!("an integer marker: {row:?}")
        };
        assert!(!MARKERS_OF_0_62.contains(marker), "lock {lock}: {marker}");
        let found = fingerprint(&repo);
        assert!(
            ![CATALOG14_FINGERPRINT, CATALOG14_LOCKED_FINGERPRINT].contains(&found.as_str()),
            "lock {lock}"
        );
        assert!(
            try_write(&repo, "UPDATE g_storage SET storage_version=14").is_some(),
            "lock {lock}"
        );
    }
}

#[test]
/// The SQL of the catalog 13 refusal gives exactly the registered fingerprints of catalog
/// 13, without and with the lock of `gos v lock`.
fn the_catalog_13_fixture_has_the_fingerprints_of_catalog_13() {
    for (lock, expected) in [
        (false, CATALOG13_FINGERPRINT),
        (true, CATALOG13_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog13());
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 13, which Gossil 0.59.0 to 0.61.1 wrote, is refused by every
/// command family, reads and writes, before any effect, with exit 78 and the message of
/// CAT-07. It is refused with and without the lock of `gos v lock`, and by its schema
/// fingerprint alone when its marker names catalog 25.
fn the_catalog_13_of_0_61_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, marker) in [(false, true), (true, true), (false, false), (true, false)] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog13());
        if marker {
            write(&repo, CATALOG13_MARKER);
        }
        let expected = if lock {
            CATALOG13_LOCKED_FINGERPRINT
        } else {
            CATALOG13_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "13"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {marker}");
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// The SQL of the catalog 12 refusal gives exactly the registered fingerprints of catalog
/// 12, without and with the lock of `gos v lock`.
fn the_catalog_12_fixture_has_the_fingerprints_of_catalog_12() {
    for (lock, expected) in [
        (false, CATALOG12_FINGERPRINT),
        (true, CATALOG12_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog12());
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 12, which Gossil 0.58.0 wrote, is refused by every command
/// family, reads and writes, before any effect, with exit 78 and the message of CAT-07.
/// It is refused with and without the lock of `gos v lock`, and by its schema
/// fingerprint alone when its marker names catalog 25.
fn the_catalog_12_of_0_58_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, marker) in [(false, true), (true, true), (false, false), (true, false)] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog12());
        if marker {
            write(&repo, CATALOG12_MARKER);
        }
        let expected = if lock {
            CATALOG12_LOCKED_FINGERPRINT
        } else {
            CATALOG12_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "12"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {marker}");
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// The SQL of the catalog 10 refusal gives exactly the registered fingerprints of catalog
/// 10, without and with the lock of `gos v lock`.
fn the_catalog_10_fixture_has_the_fingerprints_of_catalog_10() {
    for (lock, expected) in [
        (false, CATALOG10_FINGERPRINT),
        (true, CATALOG10_LOCKED_FINGERPRINT),
    ] {
        let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
        if lock {
            succeed({
                let mut value = command(env!("CARGO_BIN_EXE_gos"), temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog10());
        assert_eq!(fingerprint(&repo), expected, "lock {lock}");
    }
}

#[test]
/// A repository of catalog 10, which Gossil 0.56.0 to 0.56.3 wrote, is refused by every
/// command family, reads and writes, before any effect, with exit 78 and the message of
/// CAT-07. It is refused with and without rows of the scope of a path, with and without
/// the lock of `gos v lock`, and by its schema fingerprint alone when its marker names
/// catalog 16.
fn the_catalog_10_of_0_56_is_refused_with_exit_78() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (lock, rows, marker) in [
        (false, false, true),
        (false, true, true),
        (true, true, true),
        (false, false, false),
        (true, true, false),
    ] {
        let (temp, root, second, repo) = registered_with(binary, "SELECT 1");
        if lock {
            succeed({
                let mut value = command(binary, temp.path());
                value.args(["v", "lock", "--repository"]).arg(&repo);
                value
            });
        }
        write(&repo, &catalog10());
        if rows {
            write(&repo, CATALOG10_SCOPE_ROWS);
        }
        if marker {
            write(&repo, CATALOG10_MARKER);
        }
        let expected = if lock {
            CATALOG10_LOCKED_FINGERPRINT
        } else {
            CATALOG10_FINGERPRINT
        };
        assert_eq!(fingerprint(&repo), expected, "{lock} {rows} {marker}");
        refuse_families(
            binary,
            (temp.path(), &root, &second, &repo),
            78,
            &OLDER.replace("CATALOG", "10"),
            true,
        );
        // `verify` takes the repository alone, and refuses it in the same words.
        let before = bytes(&repo);
        let output = command(binary, temp.path())
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(78), "{lock} {rows} {marker}");
        let canonical = std::fs::canonicalize(&repo).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            OLDER.replace("CATALOG", "10").replace(
                "repository REPO is",
                &format!("repository {} is", canonical.display())
            )
        );
        assert_eq!(bytes(&repo), before);
    }
}

#[test]
/// CAT-T04: an unknown marker, a higher marker and no marker are refused without
/// the older-catalog exit status, and every byte stays unchanged.
fn unknown_higher_and_absent_markers_are_refused_with_every_byte_kept() {
    for marker in [
        "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=3",
        "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=26",
        "PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=x'36'",
        "DELETE FROM g_storage",
    ] {
        refuse_every_family(
            env!("CARGO_BIN_EXE_gos"),
            marker,
            1,
            "unsupported storage version",
            false,
        );
    }
}

/// Run `verify` and `open` on a file that is not at the newest catalog and not in WAL mode, and
/// require that each keeps every byte of it.
///
/// Open switches a file to WAL, which writes bytes 18 and 19 of its header, so the
/// catalog check must refuse the file before that.
/// # Arguments
/// * `home` - The fixture home.
/// * `repo` - The file, in rollback-journal mode.
/// * `codes` - The exit statuses of `verify` and `open`.
/// * `message` - The standard error of `verify` and `open`, with REPO for the path.
/// # Panics
/// Panics when the file starts in WAL mode, or a command changes a byte or exits
/// with another status.
fn foreign_file_keeps_every_byte(home: &Path, repo: &Path, codes: [i32; 2], message: &str) {
    let repo = &std::fs::canonicalize(repo).unwrap();
    let before = bytes(repo);
    assert_eq!(before[0].1.as_ref().unwrap()[18..20], [1, 1], "not WAL");
    let root = home.join("foreign-root");
    std::fs::create_dir_all(&root).unwrap();
    // Only the CAT-07 message names the path; the restore advice keeps its words.
    let expected = message.replace(
        "repository REPO is",
        &format!(
            "repository {} is",
            std::fs::canonicalize(repo).unwrap().to_str().unwrap()
        ),
    );
    let run = |args: &[&std::ffi::OsStr]| {
        command(env!("CARGO_BIN_EXE_gos"), home)
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap()
    };
    let repo_arg = repo.as_os_str();
    for (code, args) in codes.into_iter().zip([
        vec![
            "v".as_ref(),
            "verify".as_ref(),
            "--repository".as_ref(),
            repo_arg,
        ],
        vec![
            "v".as_ref(),
            "open".as_ref(),
            "--repository".as_ref(),
            repo_arg,
            "--checkout".as_ref(),
            "work".as_ref(),
            "--root".as_ref(),
            root.as_os_str(),
        ],
    ]) {
        let output = run(&args);
        assert_eq!(output.status.code(), Some(code), "{args:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            expected,
            "{args:?}"
        );
        assert_eq!(bytes(repo), before, "{args:?}");
    }
    assert!(!root.join(".gossil").exists());
}

/// The refusal of a repository that has lost its Gossil tables, as `gos` prints it.
const LOST: &str = "this repository has lost its Gossil tables (was `fossil rebuild` run on it?); restore a backup with gos v backup --repository REPO --restore BACKUP\n";

#[test]
/// A plain SQLite file, a file with the Fossil `blob` table and no Gossil tables, and
/// a catalog 4 repository in rollback-journal mode each keep every byte through
/// `verify` and `open`. The catalog 4 repository has a registered checkout and a Gest
/// project, so `status` and `i task list` in that checkout open it, refuse it with
/// status 78 and keep every byte too.
fn files_that_are_not_at_catalog_6_keep_every_byte() {
    let temp = tempfile::tempdir().unwrap();
    let plain = temp.path().join("plain.db");
    write(&plain, "CREATE TABLE t(x)");
    foreign_file_keeps_every_byte(
        temp.path(),
        &plain,
        [74, 1],
        "SQLite failure: `no such table: g_storage`\n",
    );
    let fossil = temp.path().join("fossil-like.fossil");
    write(&fossil, "CREATE TABLE blob(rid INTEGER PRIMARY KEY)");
    foreign_file_keeps_every_byte(temp.path(), &fossil, [78, 78], LOST);
    let (temp, root, _, repo) = registered_with(env!("CARGO_BIN_EXE_gos"), "SELECT 1");
    succeed({
        let mut init = command(env!("CARGO_BIN_EXE_gos"), temp.path());
        init.current_dir(&root).args(["i", "init"]);
        init
    });
    write(
        &repo,
        "PRAGMA journal_mode=DELETE; PRAGMA ignore_check_constraints=ON; UPDATE g_storage SET storage_version=4",
    );
    let older = OLDER.replace("CATALOG", "4");
    foreign_file_keeps_every_byte(temp.path(), &repo, [78, 78], &older);
    let repo = std::fs::canonicalize(&repo).unwrap();
    let before = bytes(&repo);
    let expected = older.replace(
        "repository REPO is",
        &format!("repository {} is", repo.to_str().unwrap()),
    );
    for args in [&["v", "status", "--repository"][..], &["i", "task", "list"]] {
        let mut run = command(env!("CARGO_BIN_EXE_gos"), temp.path());
        run.current_dir(&root).args(args);
        if args[0] == "v" {
            run.arg(&repo).args(["--checkout", "work"]);
        }
        let output = run.output().unwrap();
        assert_eq!(output.status.code(), Some(78), "{args:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            expected,
            "{args:?}"
        );
        assert_eq!(bytes(&repo), before, "{args:?}");
    }
}

/// Run the pinned Fossil reference through jlog and return its standard output.
/// # Arguments
/// * `fossil` - The explicit reference executable.
/// * `args` - Fossil arguments.
/// # Returns
/// Standard output.
/// # Panics
/// Panics when the reference fails.
fn fossil_run(fossil: &std::ffi::OsStr, args: &[&std::ffi::OsStr]) -> Vec<u8> {
    let output = Command::new("jlog")
        .arg("run")
        .arg(fossil)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[test]
#[ignore = "requires explicit pinned native Fossil; run just catalog-interop"]
/// A new repository passes stock `fossil test-integrity`, and stock `fossil rebuild`
/// of a copy keeps the Gest ticket columns because of the `ticket-table` setting.
fn stock_fossil_checks_a_new_catalog7_repository() {
    use std::ffi::OsStr;
    let fossil =
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable");
    let (temp, repo) = create(env!("CARGO_BIN_EXE_gos"), "init");
    let integrity = String::from_utf8(fossil_run(
        &fossil,
        &[
            OsStr::new("test-integrity"),
            OsStr::new("-R"),
            repo.as_os_str(),
        ],
    ))
    .unwrap();
    assert!(integrity.contains("0 errors"), "{integrity}");
    let copy = temp.path().join("copy");
    std::fs::copy(&repo, &copy).unwrap();
    let ticket = columns(&copy, "ticket");
    let change = columns(&copy, "ticketchng");
    fossil_run(&fossil, &[OsStr::new("rebuild"), copy.as_os_str()]);
    assert_eq!(columns(&copy, "ticket"), ticket);
    assert_eq!(columns(&copy, "ticketchng"), change);
    assert!(ticket.contains(&"gest_id".to_owned()));
    // A stock Fossil repository keeps every byte through the commands of Gossil.
    let stock = temp.path().join("stock.fossil");
    fossil_run(&fossil, &[OsStr::new("new"), stock.as_os_str()]);
    foreign_file_keeps_every_byte(temp.path(), &stock, [78, 78], LOST);
}

/// Each entry names an audit table and gives the SQL that inserts one row in it, with the parent rows that its foreign keys need.
const AUDIT_ROWS: [(&str, &str); 3] = [
    (
        "transactions",
        "INSERT INTO transactions VALUES('t','p',NULL,'task create',NULL,'2026-11-24T00:00:00Z')",
    ),
    (
        "transaction_events",
        "INSERT INTO transactions VALUES('t','p',NULL,'task create',NULL,'2026-11-24T00:00:00Z');\
         INSERT INTO transaction_events VALUES('e','t',NULL,'insert','r','g_gest_tasks',NULL,NULL,NULL,'2026-11-24T00:00:00Z')",
    ),
    (
        "g_command_audit",
        "INSERT INTO transactions VALUES('t','p',NULL,'task create',NULL,'2026-11-24T00:00:00Z');\
         INSERT INTO g_local_command VALUES('c',(SELECT owner_id FROM g_local_owner),'p',0,1,x'00',0,'gest_entity',NULL);\
         INSERT INTO g_command_audit VALUES('c','t',(SELECT owner_id FROM g_local_owner))",
    ),
];

/// Run `gos v verify` on a repository and require its refusal without effect.
/// # Arguments
/// * `binary` - Product executable.
/// * `home` - The fixture home.
/// * `repo` - The repository file.
/// * `message` - The diagnostic that stderr must hold.
fn verify_refuses(binary: &str, home: &Path, repo: &Path, message: &str) {
    let before = bytes(repo);
    let output = command(binary, home)
        .args(["v", "verify", "--repository"])
        .arg(repo)
        .output()
        .unwrap();
    // CLI-05 gives 74 for a proof that fails.
    assert_eq!(output.status.code(), Some(74), "{message}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(message),
        "{message}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(bytes(repo), before, "{message}");
}

#[test]
/// `gos v verify` refuses a row in any audit table, with and without a registered
/// checkout. The refusal leaves every byte of the repository unchanged. Open and
/// `status` read no audit table, so they admit the repository.
fn audit_table_rows_are_refused_with_and_without_a_registration() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for (table, sql) in AUDIT_ROWS {
        let message = format!("unsupported nonempty table: {table}");
        let (temp, repo) = create(binary, "init");
        write(&repo, sql);
        verify_refuses(binary, temp.path(), &repo, &message);
        let (temp, root, _second, repo) = registered_with(binary, sql);
        verify_refuses(binary, temp.path(), &repo, &message);
        let output = invoke(binary, temp.path(), &root, &repo, &["status"]);
        assert_eq!(output.status.code(), Some(0), "{table}");
    }
}

/// The tables of catalog 25 that this build does not write yet. `gos v purge` writes
/// `g_purged`, whose rules `a_purge_record_without_its_shun_row_is_refused` checks.
const UNWRITTEN_TABLES: [&str; 12] = [
    "g_change",
    "g_change_commit",
    "g_change_done",
    "g_change_edge",
    "g_change_issue",
    "g_change_landing",
    "g_change_lineage",
    "g_change_point",
    "g_change_resolution",
    "g_change_supersedes",
    "g_checkout_compartment",
    "g_current_change",
];

/// Put one row into `table`, with the real owner and checkout in their columns, so that only
/// the rule that keeps the table empty can refuse it.
/// # Arguments
/// * `repo` - Repository path.
/// * `table` - A table of [`UNWRITTEN_TABLES`].
/// # Panics
/// Panics when the row is not written.
fn insert_unwritten_row(repo: &Path, table: &str) {
    let values = rows(
        repo,
        &format!("SELECT name FROM pragma_table_info('{table}') ORDER BY cid"),
    )
    .iter()
    .map(|row| match &row[0] {
        libsql::Value::Text(name) if name == "owner_id" => "(SELECT owner_id FROM g_local_owner)",
        libsql::Value::Text(name) if name == "checkout_id" => {
            "(SELECT checkout_id FROM g_checkout)"
        }
        _ => "1",
    })
    .collect::<Vec<_>>()
    .join(",");
    write(
        repo,
        &format!(
            "PRAGMA foreign_keys=OFF; PRAGMA ignore_check_constraints=ON; \
             INSERT INTO {table} VALUES({values})"
        ),
    );
    assert_eq!(
        rows(repo, &format!("SELECT count(*) FROM {table}"))[0][0],
        libsql::Value::Integer(1),
        "{table}"
    );
}

#[test]
/// `gos v verify` and a write refuse a row in each table of catalog 25 that this build
/// does not write yet, and each refusal keeps every byte.
fn rows_of_unwritten_catalog17_tables_are_refused() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for table in UNWRITTEN_TABLES {
        let (temp, root, _second, repo) = registered_with(binary, "");
        insert_unwritten_row(&repo, table);
        let message = format!("unsupported nonempty table: {table}");
        verify_refuses(binary, temp.path(), &repo, &message);
        let before = bytes(&repo);
        let output = invoke(
            binary,
            temp.path(),
            &root,
            &repo,
            &["add", "--path", "file"],
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{table}: {stderr}");
        assert!(stderr.contains(&message), "{table}: {stderr}");
        assert_eq!(bytes(&repo), before, "{table}");
    }
}

#[test]
/// On a repository with no checkout, `gos v verify` refuses a row in each table of catalog
/// 12 that this build does not write yet, and keeps every byte. A row of
/// `g_checkout_compartment` needs a checkout in its `NOT NULL` column `checkout_id`, so with
/// no checkout the test cannot write that row and leaves the table out.
fn rows_of_unwritten_catalog17_tables_are_refused_with_no_checkout() {
    let binary = env!("CARGO_BIN_EXE_gos");
    for table in UNWRITTEN_TABLES {
        if table == "g_checkout_compartment" {
            continue;
        }
        let (temp, repo) = create(binary, "init");
        insert_unwritten_row(&repo, table);
        verify_refuses(
            binary,
            temp.path(),
            &repo,
            &format!("unsupported nonempty table: {table}"),
        );
    }
}

#[test]
/// A row of `g_purged` that `gos v purge` did not write, with no row of `shun` beside it,
/// is refused by `gos v verify` and by a write, with and without a checkout, and each
/// refusal keeps every byte.
fn a_purge_record_without_its_shun_row_is_refused() {
    let binary = env!("CARGO_BIN_EXE_gos");
    let hash = "a".repeat(64);
    let row = format!("INSERT INTO g_purged VALUES('{hash}','p','2026-12-09 00:00:00')");
    let message = format!("the purged artifact {hash} has no row in shun");
    let (temp, root, _second, repo) = registered_with(binary, &row);
    verify_refuses(binary, temp.path(), &repo, &message);
    let before = bytes(&repo);
    let output = invoke(
        binary,
        temp.path(),
        &root,
        &repo,
        &["add", "--path", "file"],
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains(&message), "{stderr}");
    assert_eq!(bytes(&repo), before);
    let (temp, repo) = create(binary, "init");
    write(&repo, &row);
    verify_refuses(binary, temp.path(), &repo, &message);
}

#[test]
/// A login through a stock server writes a row of `accesslog`, and an admin change a row
/// of `admin_log`. Neither row names an artifact, so `verify`, a commit and `gos i task
/// create` all accept the repository.
fn login_and_admin_log_rows_are_accepted() {
    let binary = env!("CARGO_BIN_EXE_gos");
    let (temp, root, _second, repo) = registered_with(
        binary,
        "INSERT INTO accesslog VALUES('bob','127.0.0.1',0,julianday('now'));\
         INSERT INTO admin_log(time,page,who,what) VALUES(1765184400,'setup_ulist','bob','Changed user')",
    );
    succeed({
        let mut verify = command(binary, temp.path());
        verify.args(["v", "verify", "--repository"]).arg(&repo);
        verify
    });
    for args in [
        &["add", "--path", "file"][..],
        &[
            "commit",
            "--branch",
            "work",
            "--user",
            "me",
            "--comment",
            "after a login",
        ],
    ] {
        let output = invoke(binary, temp.path(), &root, &repo, args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    for args in [
        &["i", "init"][..],
        &["i", "task", "create", "After a login", "--description", "d"],
    ] {
        succeed({
            let mut task = command(binary, temp.path());
            task.current_dir(&root).args(args);
            task
        });
    }
    assert_eq!(
        rows(&repo, "SELECT count(*) FROM accesslog")[0][0],
        libsql::Value::Integer(1)
    );
}
