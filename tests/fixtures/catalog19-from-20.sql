-- Turn the schema of a new catalog 20 repository into the schema of catalog 19, of
-- Gossil 0.73.0 to 0.75.0, so that a test can check that every command refuses it.
-- Catalog 20 changes only the check of the marker of g_storage, which names catalog 20.
-- The marker of g_storage stays 20, so that the fingerprint alone names the catalog. The
-- test of the fixture checks that the result has the registered fingerprints of catalog 19.
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=20','storage_version=19') WHERE name='g_storage';
PRAGMA writable_schema=OFF;
