INSERT INTO "blob"(rowid,"rid","rcvid","size","uuid","content") VALUES(14,14,10,142,'8b9ad6b32972162fc5f0410ed529544e77cee3fac9a3bc1ea9c7bd313449bc2d',x'0000008e789c15ca391202310c05d1dca7704e0df5257925e6084342265b560409cbfd19aa3a7b7d8d0c2e1bf106da0917fc3b03087b3ccdc7f7fd59afd884e64cb5b46adca1b5fb22936e484e993196bae49c9a2791aa39176176235e4a496be1708bcf15ee11e4623d8fda351d38cc8eb9d16c066b6a083fdecf24a9');
INSERT INTO "event"(rowid,"type","mtime","objid","tagid","uid","bgcolor","euser","user","ecomment","comment","brief","omtime") VALUES(14,'g',2461375.916666667,14,NULL,NULL,NULL,NULL,'me',NULL,'Edit [831cc47687d290a7|831cc47687]: Add "cluster".',NULL,NULL);
DELETE FROM "private" WHERE rowid IS 12 AND "rid" IS 12;
INSERT INTO "rcvfrom"(rowid,"rcvid","uid","mtime","nonce","ipaddr") VALUES(10,10,1,2461383.5759211574,NULL,NULL);
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(17,7,1,14,12,NULL,2461375.9166666665,12);
INSERT INTO "unclustered"(rowid,"rid") VALUES(12,12);
INSERT INTO "unclustered"(rowid,"rid") VALUES(14,14);
INSERT INTO "unsent"(rowid,"rid") VALUES(12,12);
