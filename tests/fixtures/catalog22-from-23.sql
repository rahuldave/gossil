-- Turn the schema of a new catalog 23 repository into the schema of catalog 22, of
-- Gossil 0.78.0 and 0.78.1, so that a test can check that every command refuses it.
-- Catalog 23 adds two indexes on g_change_point and names catalog 23 in the check of the
-- marker of g_storage. The marker of g_storage stays 23, so that the fingerprint alone
-- names the catalog. The test of the fixture checks that the result has the registered
-- fingerprints of catalog 22.
DROP INDEX g_change_point_relation;
DROP INDEX g_change_point_change;
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=23','storage_version=22') WHERE name='g_storage';
PRAGMA writable_schema=OFF;
