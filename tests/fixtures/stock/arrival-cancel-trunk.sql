INSERT INTO "blob"(rowid,"rid","rcvid","size","uuid","content") VALUES(19,19,12,147,'441d808a2fd3cf9fa6612ffc440a2f6af778e99fd4ed871f5ed1af8058aff6d4',x'00000093789c0dc3390ec2301000c03eaff0078cf6b0d7bba9794268e8d69790388a400a7e0f23cd39109044a488b081ae202bc34918972dc4f7f7193ffbf1ba875a8bcfcc3a6d401bee0966132846b3b27af741a598fed79a0c24b782c81da9b36b2294e51276bf1d8fe51a1a9a0e81419841544c74e4665d5316acc873f9011538265c');
INSERT INTO "event"(rowid,"type","mtime","objid","tagid","uid","bgcolor","euser","user","ecomment","comment","brief","omtime") VALUES(19,'g',2461384.837854526,19,NULL,NULL,NULL,NULL,'rahul',NULL,'Edit [bb7af538f9e0ceaa|bb7af538f9]: Cancel tag "trunk".',NULL,NULL);
INSERT INTO "rcvfrom"(rowid,"rcvid","uid","mtime","nonce","ipaddr") VALUES(12,12,1,2461384.8378545255,NULL,NULL);
DELETE FROM "tagxref" WHERE rowid IS 19 AND "tagid" IS 12 AND "tagtype" IS 2 AND "srcid" IS 0 AND "origid" IS 1 AND "value" IS NULL AND "mtime" IS 2461375.875 AND "rid" IS 18;
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(20,12,0,19,18,NULL,2461384.8378545255,18);
INSERT INTO "unclustered"(rowid,"rid") VALUES(19,19);
