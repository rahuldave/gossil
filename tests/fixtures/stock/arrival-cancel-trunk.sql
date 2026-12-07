INSERT INTO "blob"(rowid,"rid","rcvid","size","uuid","content") VALUES(18,18,11,147,'160a5d2a70ded53d2c6ac1a5c1e3a00dc88d1edacd892890988e7cbe6b2af0af',x'00000093789c0dcd3b12c3200c00d19e53700132422004ae7304a749270998cce453d87191dbc7c5b66faf1e014b881880d7484bc605e8526271ab0ffbef1dbedbf1797a559649a9ce36c08648866905b8e1d454a5cb40e656cf54738342c631a61eb127a9194fede637791c2f77f722a446c3b4b77343626c9cad0ee0813929bb3f387527a0');
INSERT INTO "event"(rowid,"type","mtime","objid","tagid","uid","bgcolor","euser","user","ecomment","comment","brief","omtime") VALUES(18,'g',2461382.154231667,18,NULL,NULL,NULL,NULL,'rahul',NULL,'Edit [bb7af538f9e0ceaa|bb7af538f9]: Cancel tag "trunk".',NULL,NULL);
INSERT INTO "rcvfrom"(rowid,"rcvid","uid","mtime","nonce","ipaddr") VALUES(11,11,1,2461382.1542316666,NULL,NULL);
DELETE FROM "tagxref" WHERE rowid IS 22 AND "tagid" IS 12 AND "tagtype" IS 2 AND "srcid" IS 0 AND "origid" IS 1 AND "value" IS NULL AND "mtime" IS 2461375.875 AND "rid" IS 16;
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(26,12,0,18,16,NULL,2461382.1542316666,16);
INSERT INTO "unclustered"(rowid,"rid") VALUES(18,18);
