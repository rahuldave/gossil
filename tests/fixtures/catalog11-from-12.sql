-- Turn the schema of a new catalog 12 repository into the schema of catalog 11, of
-- Gossil 0.57.0, so that a test can check that every command refuses it. The table
-- below is the catalog 11 DDL of the receipts of publication, which catalog 12 drops,
-- kept for that test only. Catalog 12 adds the private ledger and the tag-check table,
-- which this SQL drops.
-- The marker of g_storage stays 12, so that the fingerprint alone names the catalog.
-- The test of the fixture checks that the result has the registered fingerprint of
-- catalog 11.
DROP TABLE g_private_ledger;
DROP TABLE g_control_card;
CREATE TABLE g_public_receipt(
 native_hash TEXT NOT NULL,
 validation_class TEXT NOT NULL CHECK(validation_class IN('local-explicit-publication','independent-public-receipt','legacy-public-import')),
 supporting_root TEXT NOT NULL,
 PRIMARY KEY(native_hash,validation_class,supporting_root)
) WITHOUT ROWID;
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=12','storage_version=11') WHERE name='g_storage';
PRAGMA writable_schema=OFF;
