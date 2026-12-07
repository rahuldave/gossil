INSERT INTO "blob"(rowid,"rid","rcvid","size","uuid","content") VALUES(15,15,10,158,'d4f1fbb55c528070120e52271daa809c790d7be7c1e01eab068f8a251b3c9f27',x'0000009e789c0dcc310ec2300c00c03dafc88e02b61bc76d679e5016b6d849a05211a80504bf877bc01d3d01a580144026e431d288bc4fdde026bfdbbeb770b96fdbbc84c73abff3b31e3e5eab5ac2dc178a9c9388500236d50e6aca16e3006042d26b69990621b08c9c4b8f91cd621177f26bbebe1677f6159b59522dd09898fe5157548a35a915b9a9fb01699f2c3d');
INSERT INTO "event"(rowid,"type","mtime","objid","tagid","uid","bgcolor","euser","user","ecomment","comment","brief","omtime") VALUES(15,'g',2461382.154347674,15,NULL,NULL,NULL,NULL,'rahul',NULL,'Edit [bebc61a8d245a677|bebc61a8d2]: Add tag "gossil-private/x".',NULL,NULL);
INSERT INTO "rcvfrom"(rowid,"rcvid","uid","mtime","nonce","ipaddr") VALUES(10,10,1,2461382.1543476735,NULL,NULL);
INSERT INTO "tag"(rowid,"tagid","tagname") VALUES(20,20,'sym-gossil-private/x');
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(21,20,1,15,10,NULL,2461382.1543476735,10);
INSERT INTO "unclustered"(rowid,"rid") VALUES(15,15);
