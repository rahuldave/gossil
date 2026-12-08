INSERT INTO "blob"(rowid,"rid","rcvid","size","uuid","content") VALUES(15,15,10,149,'1915eb5dc1b1a776b84b66aeafe8498e86b624ef51793797bf60c1587e1a8884',x'00000095789c15c93d0ec2300c06d03da7c805823e3bb113337384b2b0a5750a4820a1f223717bc45bdf2132581371024f68fb8c3db00310a6989edf7b7a6cd7cfab9fa3f6927525af4cb557271e240dc2550145ef5e444d8a16a32c6cc31d239bb621add89c3d1ce3d62fef5b38c5858b1930b02ed68a53b326409f97f93f64e107e4ee25e9');
INSERT INTO "event"(rowid,"type","mtime","objid","tagid","uid","bgcolor","euser","user","ecomment","comment","brief","omtime") VALUES(15,'g',2461376.854166667,15,NULL,NULL,NULL,NULL,'rahul',NULL,'Edit [6a436f1d7217a7d1|6a436f1d72]: Cancel tag "privtag".',NULL,NULL);
INSERT INTO "rcvfrom"(rowid,"rcvid","uid","mtime","nonce","ipaddr") VALUES(10,10,1,2461382.882463588,NULL,NULL);
DELETE FROM "tagxref" WHERE rowid IS 17 AND "tagid" IS 16 AND "tagtype" IS 1 AND "srcid" IS 11 AND "origid" IS 6 AND "value" IS NULL AND "mtime" IS 2461375.878472222 AND "rid" IS 6;
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(21,16,0,15,6,NULL,2461376.8541666665,6);
INSERT INTO "unclustered"(rowid,"rid") VALUES(15,15);
