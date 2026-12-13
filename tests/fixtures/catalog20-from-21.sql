-- Turn the schema of a new catalog 21 repository into the schema of catalog 20, of
-- Gossil 0.76.0, so that a test can check that every command refuses it. Catalog 21 adds
-- the index g_change_done_change and names catalog 21 in the check of the marker of
-- g_storage. The marker of g_storage stays 21, so that the fingerprint alone names the
-- catalog. The test of the fixture checks that the result has the registered fingerprints
-- of catalog 20.
DROP INDEX g_change_done_change;
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=21','storage_version=20') WHERE name='g_storage';
PRAGMA writable_schema=OFF;
