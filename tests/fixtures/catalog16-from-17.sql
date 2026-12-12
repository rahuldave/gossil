-- Turn the schema of a catalog 17 repository, which catalog17-from-18.sql gives, into the schema of catalog 16, of
-- Gossil 0.64.0 to 0.67.0, so that a test can check that every command refuses it.
-- Catalog 17 changes only the check of the marker of g_storage, which names catalog 17.
-- The marker of g_storage stays 18, so that the fingerprint alone names the catalog. The
-- test of the fixture checks that the result has the registered fingerprints of catalog 16.
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=17','storage_version=16') WHERE name='g_storage';
PRAGMA writable_schema=OFF;
