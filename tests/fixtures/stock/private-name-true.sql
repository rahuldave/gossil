INSERT INTO "blob"(rowid,"rid","rcvid","size","uuid","content") VALUES(17,17,11,148,'dc1154b9b35af2102043929ea31e17445c2d70db3884abd39fa59dd760b552a0',x'00000094789c05c13b0ec2300c00d0bda7c88c54e44fec38cc1ca12c6c0e76c400126ac5c0ed79ef5a084857a4156103bb805e48cec2bc6ce574fcdeebf1d9d3a3a857d689d1089bb7404a1403a1a6000aee5145bb54ad1d59a867042477b514ab7d702cb7b2fbf3fb5aee25b331aa4fe6d11c67aa5987780c1e5673365bfebc5d2648');
INSERT INTO "event"(rowid,"type","mtime","objid","tagid","uid","bgcolor","euser","user","ecomment","comment","brief","omtime") VALUES(17,'g',2461384.837795521,17,NULL,NULL,NULL,NULL,'rahul',NULL,'Edit [6a436f1d7217a7d1|6a436f1d72]: Add propagating tag "spread".',NULL,NULL);
INSERT INTO "rcvfrom"(rowid,"rcvid","uid","mtime","nonce","ipaddr") VALUES(11,11,1,2461384.837796435,NULL,'127.0.0.1');
INSERT INTO "tag"(rowid,"tagid","tagname") VALUES(20,20,'sym-spread');
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(18,20,2,17,4,NULL,2461384.8377955207,4);
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(19,20,2,0,4,NULL,2461384.8377955207,6);
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(20,20,2,0,4,NULL,2461384.8377955207,9);
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(21,20,2,0,4,NULL,2461384.8377955207,8);
INSERT INTO "unclustered"(rowid,"rid") VALUES(17,17);
