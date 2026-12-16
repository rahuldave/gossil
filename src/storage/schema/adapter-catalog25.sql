-- Catalog 17: catalog 16 with catalog 17 in the check of the marker of g_storage, and no
-- other change. Gossil 0.68.0 writes private ticket changes of the path patterns of a
-- compartment, which 0.67.0 does not read: it would claim a path by the old patterns and
-- could add it as code. So each refuses the SQLite file of the other by its marker.
-- Catalog 16: catalog 15 with catalog 16 in the check of the marker of g_storage, and the
-- column compartment of g_vfile and g_undo_vfile in the checkout tables. Gossil 0.64.0 records
-- the working files of a native compartment on its private branch gossil-compartment/ID, and
-- g_checkout_compartment holds the check-in of each compartment that a working copy shows.
-- Gossil 0.63.0 would read such a working file as a working file of the code, so each refuses
-- the SQLite file of the other by its marker.
-- Catalog 15: catalog 14 with catalog 15 in the check of the marker of g_storage, and no
-- other change. Gossil 0.63.0 takes the agentic paths from the compartments, and 0.62.0
-- took them from the config row gossil-agentic-glob, so each refuses the SQLite file of
-- the other by its marker.
-- Catalog 25: catalog 24 with g_code_card, the derived table of the code card of each check-in C of
-- a native compartment (CBR-02 of the compartment branches amendment), and its index, which finds
-- the newest C that names a code check-in. The full proof replays the table from the cards.
-- Catalog 14: catalog 13 with the Gest field gossil_paths of a source-registry entry, the
-- ordered path patterns of a native compartment (point t of the compartment addressing
-- amendment), as a column of ticket and ticketchng.
-- Catalog 13: catalog 12 with a check on g_purged, which gos v purge writes: each
-- purged hash is the full lowercase SHA1 or SHA3-256 name of an artifact, and its key
-- is the hash and the path, so one hash can name several paths.
-- Catalog 12 is catalog 11 without the receipts of publication. It drops g_public_receipt and
-- adds g_private_ledger, the RID of each private artifact that Gossil wrote. The proof
-- refuses a ledger row whose artifact is no longer in Fossil's table private, which a
-- stock fossil publish or a stock check-in of the bytes of a private file leaves. It also
-- adds g_control_card, the tag-check table, a cache of the T cards of each control
-- artifact.
-- Catalog 11 is catalog 10 with one head for each working copy. It drops the scope of each
-- path (g_path_scope, g_checkin_scope, g_pending_path), the selectors (g_selector*), the
-- second head of g_checkout and of g_journal, and the undo head of g_checkout_compartment,
-- and names the one head of a working copy `head`. New repositories start at catalog 17,
-- and no migration reaches it. Catalog 10 added the tables of the compartment addressing
-- amendment: the change records, the compartments, the source registry locations, the
-- current change of each location, the compartments of each working copy, the purged
-- artifacts and the Gest field gossil_declaration. Catalog 9 added g_receive, the receive
-- records that Gossil wrote, and g_admitted, the mark of what the repository admitted.
-- Catalog 8 added the generations of closed checkouts in g_storage, so that several
-- checkouts can share the repository. Existing native artifacts and entity/file wire
-- versions are unchanged.
PRAGMA foreign_keys=ON;
CREATE TABLE g_storage(
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 repository_id TEXT NOT NULL UNIQUE,
 storage_version INTEGER NOT NULL CHECK(storage_version=25),
 projection_version TEXT NOT NULL CHECK(projection_version='gest-ticket-v1'),
 policy_complete INTEGER NOT NULL CHECK(policy_complete IN(0,1)),
 checkout_count INTEGER NOT NULL CHECK(typeof(checkout_count)='integer' AND checkout_count>=0),
 closed_generation INTEGER NOT NULL CHECK(typeof(closed_generation)='integer' AND closed_generation>=0)
);
CREATE TABLE g_local_owner(
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 owner_id TEXT NOT NULL UNIQUE CHECK(length(owner_id)>0)
);
CREATE TABLE g_checkout(
 checkout_id TEXT PRIMARY KEY NOT NULL,
 root TEXT NOT NULL UNIQUE,
 head TEXT NOT NULL,
 generation INTEGER NOT NULL CHECK(generation>=0),
 pending_version INTEGER NOT NULL CHECK(pending_version>=0),
 availability TEXT NOT NULL CHECK(availability IN('ready','recovering','blocked'))
) WITHOUT ROWID;
-- The private ledger: the RID of each private artifact that Gossil wrote, in the
-- transaction that wrote it. Gossil deletes the row in the transaction that makes the
-- artifact public. A row whose artifact is not in the table private is private work that
-- stock Fossil made public.
CREATE TABLE g_private_ledger(
 rid INTEGER PRIMARY KEY CHECK(rid>0)
);
-- The tag-check table: the parse of each control artifact, keyed by its RID and its hash.
-- The rule of the public artifacts reads a row in place of a parse when the hash matches
-- the blob of the RID. Each write stores the row of each control artifact that has none,
-- and verify requires each row to equal a full parse.
CREATE TABLE g_control_card(
 rid INTEGER PRIMARY KEY CHECK(rid>0),
 uuid TEXT NOT NULL CHECK(typeof(uuid)='text'),
 cards BLOB NOT NULL CHECK(typeof(cards)='blob')
);
-- The code card of each check-in C of a native compartment: its RID, the registry ID of its
-- compartment, the kind of its card, `code` for `T +gossil-code * HASH` and `git` for
-- `T +gossil-git * OID`, and the hash or the Git commit that the card names. Each write of a C
-- writes its row, and the full proof replays the table from the cards. Local derived.
CREATE TABLE g_code_card(
 rid INTEGER PRIMARY KEY CHECK(typeof(rid)='integer' AND rid>0),
 compartment_id TEXT NOT NULL CHECK(typeof(compartment_id)='text' AND length(compartment_id)=32 AND compartment_id NOT GLOB '*[^k-z]*'),
 kind TEXT NOT NULL CHECK(kind IN('code','git')),
 code TEXT NOT NULL CHECK(typeof(code)='text' AND length(code) IN(40,64) AND code NOT GLOB '*[^0-9a-f]*')
);
CREATE INDEX g_code_card_code ON g_code_card(compartment_id,kind,code,rid);
-- Each receive record that Gossil wrote, with the time of its rcvfrom row. Stock Fossil
-- writes each receive record under a new rcvid, so no row of stock Fossil stands in for
-- one.
CREATE TABLE g_receive(
 rcvid INTEGER PRIMARY KEY CHECK(rcvid>0),
 mtime REAL NOT NULL
);
-- The mark of what the repository admitted: the largest RID and receive ID at the
-- last write. A blob or a receive record of stock Fossil above it is new, and the next
-- write runs the full proof before it moves the mark.
CREATE TABLE g_admitted(
 id INTEGER PRIMARY KEY CHECK(id=1),
 rid INTEGER NOT NULL CHECK(rid>0),
 rcvid INTEGER NOT NULL CHECK(rcvid>0)
);
CREATE TABLE g_journal(
 checkout_id TEXT PRIMARY KEY NOT NULL REFERENCES g_checkout(checkout_id),
 operation_id TEXT NOT NULL UNIQUE,
 expected_generation INTEGER NOT NULL,
 expected_pending_version INTEGER NOT NULL CHECK(expected_pending_version>=0),
 resulting_pending_version INTEGER NOT NULL CHECK(resulting_pending_version=max(expected_pending_version+1,expected_generation+3)),
 resulting_generation INTEGER NOT NULL CHECK(resulting_generation=expected_generation+1),
 old_head TEXT NOT NULL,
 new_head TEXT NOT NULL,
 state TEXT NOT NULL CHECK(state IN('pending','blocked'))
) WITHOUT ROWID;
CREATE TABLE g_journal_file(
 checkout_id TEXT NOT NULL REFERENCES g_journal(checkout_id),
 path TEXT NOT NULL,
 before_hash TEXT, after_hash TEXT,
 before_mode INTEGER, after_mode INTEGER,
 phase TEXT NOT NULL CHECK(phase IN('pending','written','blocked')),
 before_kind TEXT NOT NULL CHECK(before_kind IN('absent','regular','symlink','directory')),
 after_kind TEXT NOT NULL CHECK(after_kind IN('absent','regular','symlink','directory')),
 CHECK((before_kind='regular' AND before_hash IS NOT NULL AND before_mode IS NOT NULL AND before_mode IN(0,1)) OR
       (before_kind='symlink' AND before_hash IS NOT NULL AND before_mode IS NOT NULL AND before_mode=2) OR
       (before_kind IN('absent','directory') AND before_hash IS NULL AND before_mode IS NULL)),
 CHECK((after_kind='regular' AND after_hash IS NOT NULL AND after_mode IS NOT NULL AND after_mode IN(0,1)) OR
       (after_kind='symlink' AND after_hash IS NOT NULL AND after_mode IS NOT NULL AND after_mode=2) OR
       (after_kind IN('absent','directory') AND after_hash IS NULL AND after_mode IS NULL)),
 PRIMARY KEY(checkout_id,path)
) WITHOUT ROWID;
CREATE TABLE g_local_command(
 command_id TEXT PRIMARY KEY NOT NULL,
 owner_id TEXT NOT NULL REFERENCES g_local_owner(owner_id),
 project_id TEXT,
 stack_sequence INTEGER NOT NULL CHECK(stack_sequence>=0),
 recipe_version INTEGER NOT NULL,
 recipe BLOB NOT NULL,
 undone INTEGER NOT NULL CHECK(undone IN(0,1)),
 command_kind TEXT NOT NULL CHECK(command_kind IN('gest_entity','checkout_file')),
 checkout_id TEXT REFERENCES g_checkout(checkout_id),
 CHECK((command_kind='gest_entity' AND project_id IS NOT NULL
         AND checkout_id IS NULL AND recipe_version IN(1,3)) OR
       (command_kind='checkout_file' AND project_id IS NULL
         AND checkout_id IS NOT NULL AND recipe_version IN(2,3))),
 UNIQUE(owner_id,project_id,stack_sequence)
) WITHOUT ROWID;
CREATE INDEX g_command_pending
 ON g_local_command(owner_id,project_id,undone,stack_sequence DESC)
 WHERE command_kind='gest_entity';
CREATE TABLE g_inverse_chain(
 command_id TEXT PRIMARY KEY NOT NULL REFERENCES g_local_command(command_id),
 provenance BLOB NOT NULL
) WITHOUT ROWID;
-- Retained incomplete/raw admission is distinct from completed public authority.
CREATE TABLE g_admission(
 native_hash TEXT PRIMARY KEY NOT NULL,
 state TEXT NOT NULL CHECK(state IN('shared_pending','legacy_shared_incomplete','owner_unclassified')),
 reason TEXT NOT NULL
) WITHOUT ROWID;
-- Local audit bookkeeping of entity commands; local durable, never rebuilt.
CREATE TABLE transactions(
 id TEXT PRIMARY KEY NOT NULL,
 project_id TEXT NOT NULL,
 author_id TEXT,
 command TEXT NOT NULL,
 undone_at TEXT,
 created_at TEXT NOT NULL
);
CREATE INDEX idx_transactions_project_id ON transactions(project_id);
CREATE TABLE transaction_events(
 id TEXT PRIMARY KEY NOT NULL,
 transaction_id TEXT NOT NULL REFERENCES transactions(id),
 before_data TEXT,
 event_type TEXT NOT NULL,
 row_id TEXT NOT NULL,
 table_name TEXT NOT NULL,
 semantic_type TEXT,
 old_value TEXT,
 new_value TEXT,
 created_at TEXT NOT NULL
);
CREATE INDEX idx_transaction_events_transaction_id ON transaction_events(transaction_id);
CREATE TABLE g_command_audit(
 command_id TEXT PRIMARY KEY NOT NULL REFERENCES g_local_command(command_id),
 transaction_id TEXT NOT NULL UNIQUE REFERENCES transactions(id),
 owner_id TEXT NOT NULL REFERENCES g_local_owner(owner_id)
);
-- The local path map of the source registry (SRC-09) and the current change of each
-- location (COMP-07, SRC-11). Local durable.
CREATE TABLE g_source_location(
 owner_id TEXT NOT NULL REFERENCES g_local_owner(owner_id),
 location_id TEXT NOT NULL,
 registry_id TEXT NOT NULL,
 root_path_hex TEXT NOT NULL,
 common_dir_hex TEXT NOT NULL,
 device TEXT NOT NULL,
 inode TEXT NOT NULL,
 PRIMARY KEY(owner_id,location_id),
 UNIQUE(owner_id,root_path_hex)
) WITHOUT ROWID;
CREATE TABLE g_current_change(
 owner_id TEXT NOT NULL REFERENCES g_local_owner(owner_id),
 location_id TEXT NOT NULL,
 change_key TEXT NOT NULL,
 change_ticket TEXT NOT NULL,
 PRIMARY KEY(owner_id,location_id)
) WITHOUT ROWID;
-- The check-in of each native compartment that each checkout shows, in head. Catalog 16
-- writes no line_id and no agentic compartment: line_id stays NULL and agentic 0 (point w of
-- the compartment addressing amendment). Local durable.
CREATE TABLE g_checkout_compartment(
 checkout_id TEXT NOT NULL REFERENCES g_checkout(checkout_id),
 compartment_id TEXT NOT NULL,
 line_id TEXT CHECK(line_id IS NULL OR (length(line_id)=32 AND line_id NOT GLOB '*[^k-z]*')),
 head TEXT,
 agentic INTEGER NOT NULL DEFAULT 0 CHECK(agentic IN(0,1)),
 PRIMARY KEY(checkout_id,compartment_id)
) WITHOUT ROWID;
CREATE UNIQUE INDEX g_checkout_agentic ON g_checkout_compartment(checkout_id) WHERE agentic=1;
-- Each artifact that gos v purge removed, with each path that held it and the time.
-- One purge of several paths that share bytes writes one row for each path. Local durable.
CREATE TABLE g_purged(
 artifact_hash TEXT NOT NULL CHECK(typeof(artifact_hash)='text' AND length(CAST(artifact_hash AS BLOB)) IN (40,64) AND length(artifact_hash)=length(CAST(artifact_hash AS BLOB)) AND artifact_hash NOT GLOB '*[^0-9a-f]*'),
 path TEXT NOT NULL,
 purged_at TEXT NOT NULL,
 PRIMARY KEY(artifact_hash,path)
) WITHOUT ROWID;
-- Derived tables below are wholly replaceable in a rebuild transaction.
CREATE TABLE g_contributor(
 scope_key TEXT NOT NULL, ticket_k TEXT NOT NULL, native_hash TEXT NOT NULL,
 comparison_sha3 TEXT NOT NULL CHECK(length(comparison_sha3)=64),
 d_seconds INTEGER, d_nanos INTEGER CHECK(d_nanos BETWEEN 0 AND 999999999),
 status TEXT NOT NULL CHECK(status IN('valid','invalid','unsupported','unresolved')),
 PRIMARY KEY(scope_key,ticket_k,native_hash)
) WITHOUT ROWID;
CREATE INDEX g_contributor_order ON g_contributor(scope_key,ticket_k,d_seconds,d_nanos,comparison_sha3);
CREATE TABLE g_identity(
 scope_key TEXT NOT NULL, ticket_k TEXT NOT NULL,
 kind TEXT NOT NULL, identity_key TEXT NOT NULL,
 status TEXT NOT NULL CHECK(status IN('valid','invalid','unsupported','unresolved','conflict')),
 PRIMARY KEY(scope_key,ticket_k)
) WITHOUT ROWID;
-- No UNIQUE on identity_key: contradictory raw contributors must remain diagnosable.
CREATE INDEX g_identity_lookup ON g_identity(scope_key,kind,identity_key);
CREATE TABLE g_dependency(
 scope_key TEXT NOT NULL, source_hash TEXT NOT NULL,
 role TEXT NOT NULL, target_hash TEXT NOT NULL,
 required INTEGER NOT NULL CHECK(required IN(0,1)),
 PRIMARY KEY(scope_key,source_hash,role,target_hash)
) WITHOUT ROWID;
CREATE INDEX g_dependency_reverse ON g_dependency(scope_key,target_hash,source_hash);
CREATE TABLE g_diagnostic(
 scope_key TEXT NOT NULL, ticket_k TEXT NOT NULL, native_hash TEXT NOT NULL,
 field TEXT NOT NULL, code TEXT NOT NULL, detail TEXT NOT NULL,
 PRIMARY KEY(scope_key,ticket_k,native_hash,field,code)
) WITHOUT ROWID;

CREATE UNIQUE INDEX g_command_checkout_sequence
 ON g_local_command(owner_id,checkout_id,stack_sequence)
 WHERE command_kind='checkout_file';

CREATE INDEX g_command_checkout_pending
 ON g_local_command(owner_id,checkout_id,undone,stack_sequence DESC)
 WHERE command_kind='checkout_file';

-- The compartment addressing amendment: derived change and compartment indexes. Each
-- row carries scope_key, and a rebuild derives every row again from the retained
-- tickets, carriers and payloads.
CREATE TABLE g_compartment(
 scope_key TEXT NOT NULL CHECK(scope_key IN('shared','combined')),
 compartment_id TEXT NOT NULL,
 name TEXT NOT NULL,
 role TEXT NOT NULL,
 store TEXT NOT NULL,
 backend TEXT,
 object_format TEXT,
 registry_ticket TEXT,
 declaration_payload TEXT,
 PRIMARY KEY(scope_key,compartment_id)
) WITHOUT ROWID;
CREATE TABLE g_change(
 scope_key TEXT NOT NULL CHECK(scope_key IN('shared','combined')),
 change_key TEXT NOT NULL,
 ticket_uuid TEXT NOT NULL,
 declaration_heads TEXT NOT NULL,
 PRIMARY KEY(scope_key,change_key)
) WITHOUT ROWID;
CREATE TABLE g_change_record(
 scope_key TEXT NOT NULL CHECK(scope_key IN('shared','combined')),
 payload_hash TEXT NOT NULL CHECK(length(payload_hash)=64),
 record_kind TEXT NOT NULL,
 target_k TEXT NOT NULL,
 carrier_hash TEXT NOT NULL CHECK(length(carrier_hash)=64),
 change_key TEXT,
 status TEXT NOT NULL CHECK(status IN('valid','invalid','unsupported','unresolved','conflict')),
 diagnostic TEXT,
 PRIMARY KEY(scope_key,payload_hash,record_kind,target_k,carrier_hash)
) WITHOUT ROWID;
CREATE INDEX g_change_record_change ON g_change_record(scope_key,change_key,record_kind);
CREATE TABLE g_change_supersedes(
 scope_key TEXT NOT NULL CHECK(scope_key IN('shared','combined')),
 successor TEXT NOT NULL,
 predecessor TEXT NOT NULL,
 PRIMARY KEY(scope_key,successor,predecessor)
) WITHOUT ROWID;
CREATE INDEX g_change_supersedes_reverse ON g_change_supersedes(scope_key,predecessor);
CREATE TABLE g_change_edge(
 scope_key TEXT NOT NULL CHECK(scope_key IN('shared','combined')),
 payload_hash TEXT NOT NULL,
 change_key TEXT NOT NULL,
 relation_id TEXT NOT NULL,
 role TEXT NOT NULL,
 target_change TEXT NOT NULL,
 active INTEGER NOT NULL CHECK(active IN(0,1)),
 enabled INTEGER NOT NULL CHECK(enabled IN(0,1)),
 PRIMARY KEY(scope_key,payload_hash)
) WITHOUT ROWID;
CREATE TABLE g_change_resolution(
 scope_key TEXT NOT NULL CHECK(scope_key IN('shared','combined')),
 payload_hash TEXT NOT NULL,
 change_key TEXT NOT NULL,
 declaration_payload TEXT NOT NULL,
 expected TEXT NOT NULL,
 bindings TEXT NOT NULL,
 PRIMARY KEY(scope_key,payload_hash)
) WITHOUT ROWID;
CREATE TABLE g_change_lineage(
 scope_key TEXT NOT NULL CHECK(scope_key IN('shared','combined')),
 payload_hash TEXT NOT NULL,
 side TEXT NOT NULL CHECK(side IN('source','result')),
 version_payload TEXT NOT NULL,
 PRIMARY KEY(scope_key,payload_hash,side,version_payload)
) WITHOUT ROWID;
CREATE TABLE g_change_issue(
 scope_key TEXT NOT NULL CHECK(scope_key IN('shared','combined')),
 payload_hash TEXT NOT NULL,
 change_key TEXT NOT NULL,
 relation_id TEXT NOT NULL,
 role TEXT NOT NULL,
 issue_key TEXT NOT NULL,
 issue_ticket TEXT NOT NULL,
 active INTEGER NOT NULL CHECK(active IN(0,1)),
 PRIMARY KEY(scope_key,payload_hash)
) WITHOUT ROWID;
CREATE INDEX g_change_issue_issue ON g_change_issue(scope_key,issue_key);
CREATE TABLE g_change_commit(
 scope_key TEXT NOT NULL CHECK(scope_key IN('shared','combined')),
 backend TEXT NOT NULL,
 repository_id TEXT NOT NULL,
 algorithm TEXT NOT NULL,
 oid TEXT NOT NULL,
 payload_hash TEXT NOT NULL,
 change_key TEXT NOT NULL,
 PRIMARY KEY(scope_key,backend,repository_id,algorithm,oid,payload_hash)
) WITHOUT ROWID;
CREATE INDEX g_change_commit_record ON g_change_commit(scope_key,payload_hash);
CREATE TABLE g_change_point(
 scope_key TEXT NOT NULL CHECK(scope_key IN('shared','combined')),
 payload_hash TEXT NOT NULL,
 change_key TEXT NOT NULL,
 relation_id TEXT NOT NULL,
 active INTEGER NOT NULL CHECK(active IN(0,1)),
 member_kind TEXT NOT NULL,
 compartment_id TEXT,
 compartment_store TEXT,
 member_ref TEXT NOT NULL,
 PRIMARY KEY(scope_key,payload_hash,member_kind,member_ref)
) WITHOUT ROWID;
CREATE INDEX g_change_point_member ON g_change_point(scope_key,member_kind,member_ref);
-- Catalog 23: find the points of one relation and of one change without a scan of every
-- point.
CREATE INDEX g_change_point_relation ON g_change_point(scope_key,relation_id);
CREATE INDEX g_change_point_change ON g_change_point(scope_key,change_key);
CREATE TABLE g_change_done(
 scope_key TEXT NOT NULL CHECK(scope_key IN('shared','combined')),
 payload_hash TEXT NOT NULL,
 change_key TEXT NOT NULL,
 versions TEXT NOT NULL,
 PRIMARY KEY(scope_key,payload_hash)
) WITHOUT ROWID;
-- Catalog 21: find the done mark of one change without a scan of every mark.
CREATE INDEX g_change_done_change ON g_change_done(scope_key,change_key);
CREATE TABLE g_change_landing(
 scope_key TEXT NOT NULL CHECK(scope_key IN('shared','combined')),
 payload_hash TEXT NOT NULL,
 change_key TEXT NOT NULL,
 destination_ref TEXT NOT NULL,
 destination_oid TEXT NOT NULL,
 method TEXT NOT NULL,
 PRIMARY KEY(scope_key,payload_hash)
) WITHOUT ROWID;
-- The Gest field of a source-registry entry (SRC-04), a creation field of the ticket.
ALTER TABLE ticket ADD COLUMN "gossil_declaration" TEXT;
ALTER TABLE ticketchng ADD COLUMN "gossil_declaration" TEXT;
-- The Gest field of a native compartment (point t): the JSON array of its path patterns.
ALTER TABLE ticket ADD COLUMN "gossil_paths" TEXT;
ALTER TABLE ticketchng ADD COLUMN "gossil_paths" TEXT;
