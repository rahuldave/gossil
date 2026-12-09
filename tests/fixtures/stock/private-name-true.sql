INSERT INTO "blob"(rowid,"rid","rcvid","size","uuid","content") VALUES(14,14,10,148,'222cd521ef6095170b1e9882f26968306341ae30b29c00d44601770032002b5f',x'00000094789c05c1310ec2300c00c03dafc88c54643b8e1d77e6096561736b570c20a1560cfc9ebb5b2520999026b00570669b11aea058967a397fefe9fc1ce951c5b9c98ea184ea1a48897d4027150001f7e02ed659d8b075b28c806c2623fb605b5b947b3dfcf97d9547dd32363547b2a6697b0c1dbe8231acd286ec51febd80261e');
INSERT INTO "event"(rowid,"type","mtime","objid","tagid","uid","bgcolor","euser","user","ecomment","comment","brief","omtime") VALUES(14,'g',2461383.575811007,14,NULL,NULL,NULL,NULL,'rahul',NULL,'Edit [6a436f1d7217a7d1|6a436f1d72]: Add propagating tag "spread".',NULL,NULL);
INSERT INTO "rcvfrom"(rowid,"rcvid","uid","mtime","nonce","ipaddr") VALUES(10,10,1,2461383.575812257,NULL,'127.0.0.1');
INSERT INTO "tag"(rowid,"tagid","tagname") VALUES(19,19,'sym-spread');
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(17,19,2,14,4,NULL,2461383.575811007,4);
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(18,19,2,0,4,NULL,2461383.575811007,6);
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(19,19,2,0,4,NULL,2461383.575811007,9);
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(20,19,2,0,4,NULL,2461383.575811007,8);
INSERT INTO "unclustered"(rowid,"rid") VALUES(14,14);
