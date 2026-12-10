-- Turn the schema of a new catalog 14 repository into the schema of catalog 13, of
-- Gossil 0.59.0 to 0.61.1, so that a test can check that every command refuses it.
-- Catalog 14 adds the Gest column gossil_paths to ticket and ticketchng, and names
-- catalog 14 in the check of the marker. The marker of g_storage stays 14, so that the
-- fingerprint alone names the catalog. The test of the fixture checks that the result
-- has the registered fingerprints of catalog 13.
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=14','storage_version=13') WHERE name='g_storage';
UPDATE sqlite_schema SET sql=replace(sql,', "gossil_paths" TEXT','') WHERE name IN('ticket','ticketchng');
PRAGMA writable_schema=OFF;
