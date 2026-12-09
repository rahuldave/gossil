-- Turn the schema of a new catalog 13 repository into the schema of catalog 12, of
-- Gossil 0.58.0, so that a test can check that every command refuses it. Catalog 13
-- adds a check of the hash to g_purged, keys it by the hash and the path, and names
-- catalog 13 in the check of the marker. The marker of g_storage stays 13, so that
-- the fingerprint alone names the catalog. The test of the fixture checks that the
-- result has the registered fingerprints of catalog 12.
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=13','storage_version=12') WHERE name='g_storage';
UPDATE sqlite_schema SET sql=replace(replace(sql,' TEXT NOT NULL CHECK(typeof(artifact_hash)=''text'' AND length(CAST(artifact_hash AS BLOB)) IN (40,64) AND length(artifact_hash)=length(CAST(artifact_hash AS BLOB)) AND artifact_hash NOT GLOB ''*[^0-9a-f]*'')',' TEXT PRIMARY KEY NOT NULL'),',
 PRIMARY KEY(artifact_hash,path)','') WHERE name='g_purged';
PRAGMA writable_schema=OFF;
