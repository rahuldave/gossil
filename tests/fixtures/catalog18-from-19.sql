-- Turn the schema of a catalog 19 repository, which catalog19-from-20.sql gives, into the schema of catalog 18, of
-- Gossil 0.72.0 and 0.72.1, so that a test can check that every command refuses it.
-- Catalog 19 changes only the check of the marker of g_storage, which names catalog 19.
-- The marker of g_storage stays 20, so that the fingerprint alone names the catalog. The
-- test of the fixture checks that the result has the registered fingerprints of catalog 18.
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=19','storage_version=18') WHERE name='g_storage';
PRAGMA writable_schema=OFF;
