-- Turn the schema of a catalog 16 repository, which catalog16-from-17.sql gives, into the schema of catalog 15, of
-- Gossil 0.63.0, so that a test can check that every command refuses it. Catalog 16
-- adds the column compartment to g_vfile and g_undo_vfile, and names catalog 16 in the
-- check of the marker of g_storage. A new repository has no row in either table. The
-- marker of g_storage stays 19, so that the fingerprint alone names the catalog. The
-- test of the fixture checks that the result has the registered fingerprints of catalog 15.
PRAGMA writable_schema=ON;
UPDATE sqlite_schema SET sql=replace(sql,'storage_version=16','storage_version=15') WHERE name='g_storage';
UPDATE sqlite_schema SET sql=replace(sql,' compartment TEXT CHECK(compartment IS NULL OR (typeof(compartment)=''text'' AND length(compartment)=32 AND compartment NOT GLOB ''*[^k-z]*'')),','') WHERE name='g_vfile';
UPDATE sqlite_schema SET sql=replace(sql,', compartment TEXT','') WHERE name='g_undo_vfile';
PRAGMA writable_schema=OFF;
