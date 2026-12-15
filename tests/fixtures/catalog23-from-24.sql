-- Turn the schema of a new catalog 24 repository into the schema of catalog 23, of
-- Gossil 0.79.0 and 0.80.0, so that a test can check that every command refuses it.
-- Catalog 24 only names catalog 24 in the check of the marker of g_storage. The marker of
-- g_storage stays 24, so that the fingerprint alone names the catalog. The test of the
-- fixture checks that the result has the registered fingerprints of catalog 23.
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=24','storage_version=23') WHERE name='g_storage';
PRAGMA writable_schema=OFF;
