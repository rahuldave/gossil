INSERT INTO "blob"(rowid,"rid","rcvid","size","uuid","content") VALUES(15,15,10,142,'64d8ede9f363c6a1bd1ebc5ea7f22f4db8776efa3205bdf25d236ea5cd74085a',x'0000008e789c15c23d1202210c06d09e53d03bebe40b10b2d61e616dec80249536fedcdff1cdbb6626960dbc110ed085fecf44948e7c5a8feffbe3afacbac3a24eefcaa30e21148854efd22776e65ea4aa184b040517b2be56b8e95e864c5e966ef9e9e99ec526566034770614a534278da92d6c887bfa01e7ed251f');
INSERT INTO "event"(rowid,"type","mtime","objid","tagid","uid","bgcolor","euser","user","ecomment","comment","brief","omtime") VALUES(15,'g',2461375.916666667,15,NULL,NULL,NULL,NULL,'me',NULL,'Edit [8891df4be782a4a6|8891df4be7]: Add "cluster".',NULL,NULL);
DELETE FROM "private" WHERE rowid IS 13 AND "rid" IS 13;
INSERT INTO "rcvfrom"(rowid,"rcvid","uid","mtime","nonce","ipaddr") VALUES(10,10,1,2461382.055911285,NULL,NULL);
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(21,7,1,15,13,NULL,2461375.9166666665,13);
INSERT INTO "unclustered"(rowid,"rid") VALUES(13,13);
INSERT INTO "unclustered"(rowid,"rid") VALUES(15,15);
INSERT INTO "unsent"(rowid,"rid") VALUES(13,13);
