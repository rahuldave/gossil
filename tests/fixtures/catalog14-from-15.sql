-- Turn the schema of a new catalog 15 repository into the schema of catalog 14, of
-- Gossil 0.62.0, so that a test can check that every command refuses it. Catalog 15
-- names catalog 15 in the check of the marker of g_storage, and changes no table. The
-- marker of g_storage stays 15, so that the fingerprint alone names the catalog. The test
-- of the fixture checks that the result has the registered fingerprints of catalog 14.
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=15','storage_version=14') WHERE name='g_storage';
PRAGMA writable_schema=OFF;
