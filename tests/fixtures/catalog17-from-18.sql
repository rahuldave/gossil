-- Turn the schema of a new catalog 18 repository into the schema of catalog 17, of
-- Gossil 0.68.0 to 0.71.0, so that a test can check that every command refuses it.
-- Catalog 18 changes only the check of the marker of g_storage, which names catalog 18.
-- The marker of g_storage stays 18, so that the fingerprint alone names the catalog. The
-- test of the fixture checks that the result has the registered fingerprints of catalog 17.
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=18','storage_version=17') WHERE name='g_storage';
PRAGMA writable_schema=OFF;
