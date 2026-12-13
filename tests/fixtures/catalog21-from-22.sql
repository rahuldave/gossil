-- Turn the schema of a new catalog 22 repository into the schema of catalog 21, of
-- Gossil 0.77.0, so that a test can check that every command refuses it. Catalog 22 only
-- names catalog 22 in the check of the marker of g_storage. The marker of g_storage stays
-- 22, so that the fingerprint alone names the catalog. The test of the fixture checks that
-- the result has the registered fingerprints of catalog 21.
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=22','storage_version=21') WHERE name='g_storage';
PRAGMA writable_schema=OFF;
