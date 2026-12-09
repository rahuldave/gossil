INSERT INTO "blob"(rowid,"rid","rcvid","size","uuid","content") VALUES(16,16,11,147,'3fdd92b059786a657c363571f03fa59d9685b9883fce674420622404cd2297b3',x'00000093789c0dc33b0ec2300c00d0bda7c805826c2771e2ce1ca12c6c4eec0889cf50e8c0ede149ef1c0888235204d900d72c2bca094a59b610dfdf67fcecc7eb1e7aaf3a4b6a531c86ab669883a10acd9e9a9a3ad52aedbff72cc06554c4644896b465425e2e61d7dbf158ae4186a35773e6568aa18283d91c9992fb6496e507352b27b4');
INSERT INTO "event"(rowid,"type","mtime","objid","tagid","uid","bgcolor","euser","user","ecomment","comment","brief","omtime") VALUES(16,'g',2461383.575914989,16,NULL,NULL,NULL,NULL,'rahul',NULL,'Edit [bb7af538f9e0ceaa|bb7af538f9]: Cancel tag "trunk".',NULL,NULL);
INSERT INTO "rcvfrom"(rowid,"rcvid","uid","mtime","nonce","ipaddr") VALUES(11,11,1,2461383.5759149883,NULL,NULL);
DELETE FROM "tagxref" WHERE rowid IS 18 AND "tagid" IS 12 AND "tagtype" IS 2 AND "srcid" IS 0 AND "origid" IS 1 AND "value" IS NULL AND "mtime" IS 2461375.875 AND "rid" IS 15;
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(19,12,0,16,15,NULL,2461383.5759149883,15);
INSERT INTO "unclustered"(rowid,"rid") VALUES(16,16);
