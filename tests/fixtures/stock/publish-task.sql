DELETE FROM "private" WHERE rowid IS 12 AND "rid" IS 12;
INSERT INTO "unclustered"(rowid,"rid") VALUES(12,12);
INSERT INTO "unsent"(rowid,"rid") VALUES(12,12);
