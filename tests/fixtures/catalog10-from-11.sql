-- Turn the schema of a catalog 11 repository into the schema of catalog 10, of Gossil
-- 0.56.0 to 0.56.3, so that a test can check that every command refuses it. Apply it
-- after catalog11-from-12.sql, which turns a new catalog 12 repository into catalog 11.
-- The tables below are the catalog 10 DDL that catalog 11 drops, kept for that test
-- only. The statements after them write the catalog 10 text of the five tables that
-- catalog 11 changed. The marker of g_storage stays 12, so that the fingerprint alone
-- names the catalog. The test of the fixture checks that the result has the registered
-- fingerprint of catalog 10.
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
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=11','storage_version=10') WHERE name='g_storage';
UPDATE sqlite_schema SET sql=replace(sql,' head TEXT NOT NULL,'||char(10),' shared_head TEXT NOT NULL,'||char(10)||' combined_head TEXT,'||char(10)) WHERE name='g_checkout';
UPDATE sqlite_schema SET sql=replace(sql,' old_head TEXT NOT NULL,'||char(10)||' new_head TEXT NOT NULL,',' old_shared TEXT NOT NULL, old_combined TEXT,'||char(10)||' new_shared TEXT NOT NULL, new_combined TEXT,') WHERE name='g_journal';
UPDATE sqlite_schema SET sql=replace(sql,' head TEXT,'||char(10),' head TEXT,'||char(10)||' undo_head TEXT,'||char(10)) WHERE name='g_checkout_compartment';
UPDATE sqlite_schema SET sql=replace(sql,' inode INT, ctime INT'||char(10),' inode INT, ctime INT, scope TEXT'||char(10)) WHERE name='g_undo_vfile';
PRAGMA writable_schema=OFF;
