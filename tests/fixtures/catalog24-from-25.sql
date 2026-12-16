-- Turn the schema of a new catalog 25 repository into the schema of catalog 24, of
-- Gossil 0.81.0, so that a test can check that every command refuses it. Catalog 25 adds
-- the table g_code_card and its index, and names catalog 25 in the check of the marker of
-- g_storage. The marker of g_storage stays 25, so that the fingerprint alone names the
-- catalog. The test of the fixture checks that the result has the registered fingerprints
-- of catalog 24.
DROP INDEX g_code_card_code;
DROP TABLE g_code_card;
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=25','storage_version=24') WHERE name='g_storage';
PRAGMA writable_schema=OFF;
