INSERT INTO "blob"(rowid,"rid","rcvid","size","uuid","content") VALUES(17,17,11,142,'bda0a3dccf6050a8116b1ef56122b6f08319a6b5a1deae95004c29ddb693f36a',x'0000008e789c15c23d1202210c06d09e53d03beb7cc90642ac3dc2dad801099536fedcdff1cdbb6606d78d78031d840bfecf00d2914ff3f17d7fe29565420a7a5de2d50c3b957d1516e636cb5831b47989586ce17d7a95a5cc423a1070ada074cbcf48f74c6ed27a58b54a6398a3179da6b19acf50ede907fa85252d');
INSERT INTO "event"(rowid,"type","mtime","objid","tagid","uid","bgcolor","euser","user","ecomment","comment","brief","omtime") VALUES(17,'g',2461375.916666667,17,NULL,NULL,NULL,NULL,'me',NULL,'Edit [4c0450a6f4d69903|4c0450a6f4]: Add "cluster".',NULL,NULL);
DELETE FROM "private" WHERE rowid IS 12 AND "rid" IS 12;
INSERT INTO "rcvfrom"(rowid,"rcvid","uid","mtime","nonce","ipaddr") VALUES(11,11,1,2461384.8378389585,NULL,NULL);
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(18,7,1,17,12,NULL,2461375.9166666665,12);
INSERT INTO "unclustered"(rowid,"rid") VALUES(12,12);
INSERT INTO "unclustered"(rowid,"rid") VALUES(17,17);
INSERT INTO "unsent"(rowid,"rid") VALUES(12,12);
