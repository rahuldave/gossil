DELETE FROM "private" WHERE rowid IS 7 AND "rid" IS 7;
DELETE FROM "private" WHERE rowid IS 8 AND "rid" IS 8;
INSERT INTO "unclustered"(rowid,"rid") VALUES(7,7);
INSERT INTO "unclustered"(rowid,"rid") VALUES(8,8);
