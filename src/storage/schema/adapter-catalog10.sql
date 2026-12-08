-- Catalog10: catalog 9, with the tables of the compartment addressing amendment: the
-- change records, the compartments, the source registry locations, the current change of
-- each location, the lines of each checkout, the purged artifacts, the compartment of each
-- path and the Gest field gossil_declaration. New repositories start here, and no
-- migration reaches it. Catalog 9 added g_receive, the receive records that Gossil wrote,
-- and g_admitted, the mark of what the repository admitted. Catalog 8 added the
-- generations of closed checkouts in g_storage, so that several checkouts can share the
-- repository. Existing native artifacts and entity/file wire versions are unchanged.
PRAGMA foreign_keys=ON;
CREATE TABLE g_storage(
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 repository_id TEXT NOT NULL UNIQUE,
 storage_version INTEGER NOT NULL CHECK(storage_version=10),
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
 shared_head TEXT NOT NULL,
 combined_head TEXT,
 generation INTEGER NOT NULL CHECK(generation>=0),
 pending_version INTEGER NOT NULL CHECK(pending_version>=0),
 availability TEXT NOT NULL CHECK(availability IN('ready','recovering','blocked'))
) WITHOUT ROWID;
CREATE TABLE g_path_scope(
 checkout_id TEXT NOT NULL REFERENCES g_checkout(checkout_id),
 path TEXT NOT NULL,
 scope TEXT NOT NULL CHECK(scope IN('shared','private')),
 -- The compartment of the path: NULL for main, else the ID of an added native compartment.
 compartment TEXT CHECK(compartment IS NULL OR (length(compartment)=32 AND compartment NOT GLOB '*[^k-z]*')),
 PRIMARY KEY(checkout_id,path)
) WITHOUT ROWID;
-- The scope of a path of a private branch check-in, where it differs from the rule
-- that a path is shared when the base S holds it. Local durable; a rebuild drops it.
CREATE TABLE g_checkin_scope(
 checkin TEXT NOT NULL,
 path TEXT NOT NULL,
 scope TEXT NOT NULL CHECK(scope IN('shared','private')),
 PRIMARY KEY(checkin,path)
) WITHOUT ROWID;
CREATE TABLE g_selector_revision(
 owner_id TEXT NOT NULL REFERENCES g_local_owner(owner_id), kind TEXT NOT NULL,
 ticket_k TEXT NOT NULL CHECK(length(ticket_k)=40 AND ticket_k NOT GLOB '*[^0-9a-f]*'),
 version INTEGER NOT NULL CHECK(version>=0),
 mode TEXT NOT NULL CHECK(mode IN('follow_shared','private_selection')),
 base_version INTEGER,
 CHECK((mode='follow_shared' AND base_version IS NULL) OR
       (mode='private_selection' AND base_version IS NOT NULL AND base_version<=version)),
 PRIMARY KEY(owner_id,kind,ticket_k,version),
 UNIQUE(owner_id,kind,ticket_k,version,mode),
 FOREIGN KEY(owner_id,kind,ticket_k,base_version)
  REFERENCES g_selector_revision(owner_id,kind,ticket_k,version)
) WITHOUT ROWID;
CREATE TABLE g_selector(
 owner_id TEXT NOT NULL, kind TEXT NOT NULL,
 ticket_k TEXT NOT NULL,
 mode TEXT NOT NULL CHECK(mode IN('follow_shared','private_selection')),
 version INTEGER NOT NULL CHECK(version>=0),
 PRIMARY KEY(owner_id,kind,ticket_k),
 FOREIGN KEY(owner_id,kind,ticket_k,version,mode)
  REFERENCES g_selector_revision(owner_id,kind,ticket_k,version,mode)
) WITHOUT ROWID;
CREATE TABLE g_selector_member(
 owner_id TEXT NOT NULL, kind TEXT NOT NULL, ticket_k TEXT NOT NULL,
 version INTEGER NOT NULL,
 native_hash TEXT NOT NULL,
 member_role TEXT NOT NULL CHECK(member_role IN('frozen_shared_base','selected_private')),
 PRIMARY KEY(owner_id,kind,ticket_k,version,native_hash),
 FOREIGN KEY(owner_id,kind,ticket_k,version)
  REFERENCES g_selector_revision(owner_id,kind,ticket_k,version)
) WITHOUT ROWID;
CREATE TABLE g_pending_path(
 checkout_id TEXT NOT NULL REFERENCES g_checkout(checkout_id),
 path TEXT NOT NULL,
 action TEXT NOT NULL CHECK(action IN('upsert','remove')),
 selected_hash TEXT,
 selected_mode INTEGER CHECK(selected_mode IN(0,1,2)),
 selected_scope TEXT NOT NULL CHECK(selected_scope IN('shared','private')),
 old_path TEXT,
 CHECK((action='upsert' AND selected_hash IS NOT NULL AND selected_mode IS NOT NULL) OR
       (action='remove' AND selected_hash IS NULL AND selected_mode IS NULL)),
 PRIMARY KEY(checkout_id,path)
) WITHOUT ROWID;
CREATE TABLE g_public_receipt(
 native_hash TEXT NOT NULL,
 validation_class TEXT NOT NULL CHECK(validation_class IN('local-explicit-publication','independent-public-receipt','legacy-public-import')),
 supporting_root TEXT NOT NULL,
 PRIMARY KEY(native_hash,validation_class,supporting_root)
) WITHOUT ROWID;
-- Each receive record that Gossil wrote, with the time of its rcvfrom row. Stock Fossil
-- writes each receive record under a new rcvid, so no row of stock Fossil stands in for
-- one. A public artifact with no receipt under such a record was content of Gossil
-- that stock Fossil made public.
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
 old_shared TEXT NOT NULL, old_combined TEXT,
 new_shared TEXT NOT NULL, new_combined TEXT,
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
-- The line and head of each native compartment in each checkout, its saved undo head,
-- and the agentic compartment of the checkout (agentic=1 on at most one row). Local durable.
CREATE TABLE g_checkout_compartment(
 checkout_id TEXT NOT NULL REFERENCES g_checkout(checkout_id),
 compartment_id TEXT NOT NULL,
 line_id TEXT CHECK(line_id IS NULL OR (length(line_id)=32 AND line_id NOT GLOB '*[^k-z]*')),
 head TEXT,
 undo_head TEXT,
 agentic INTEGER NOT NULL DEFAULT 0 CHECK(agentic IN(0,1)),
 PRIMARY KEY(checkout_id,compartment_id)
) WITHOUT ROWID;
CREATE UNIQUE INDEX g_checkout_agentic ON g_checkout_compartment(checkout_id) WHERE agentic=1;
-- Each artifact that gos v purge removed, with its path and the time. Local durable.
CREATE TABLE g_purged(
 artifact_hash TEXT PRIMARY KEY NOT NULL,
 path TEXT NOT NULL,
 purged_at TEXT NOT NULL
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
CREATE TABLE g_change_done(
 scope_key TEXT NOT NULL CHECK(scope_key IN('shared','combined')),
 payload_hash TEXT NOT NULL,
 change_key TEXT NOT NULL,
 versions TEXT NOT NULL,
 PRIMARY KEY(scope_key,payload_hash)
) WITHOUT ROWID;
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
