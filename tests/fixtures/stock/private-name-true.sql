INSERT INTO "blob"(rowid,"rid","rcvid","size","uuid","content") VALUES(15,15,10,148,'090c64b0aee7d77b2bb432735813efd6072c613c499a23888e05f46ac5315d4a',x'00000094789c0dc9310ec2300c05d03da7c88c5464ffc44edc992394852dc189184042ad18b83dbcf55d2208ba30162a1bcb9a6ccd768659d8e2e9f8be96e3bd8fe6515b4e3ad90bb8b4e28cc15249509448a935cfa22659b37112d870a7914ceb909aad270fd7b8b7c7e7196ed1272aee7d56fc1fcc5629a1abd9187da27bf801be632600');
INSERT INTO "event"(rowid,"type","mtime","objid","tagid","uid","bgcolor","euser","user","ecomment","comment","brief","omtime") VALUES(15,'g',2461382.152653924,15,NULL,NULL,NULL,NULL,'rahul',NULL,'Edit [6a436f1d7217a7d1|6a436f1d72]: Add propagating tag "spread".',NULL,NULL);
INSERT INTO "rcvfrom"(rowid,"rcvid","uid","mtime","nonce","ipaddr") VALUES(10,10,1,2461382.152655278,NULL,'127.0.0.1');
INSERT INTO "tag"(rowid,"tagid","tagname") VALUES(20,20,'sym-spread');
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(21,20,2,15,6,NULL,2461382.1526539237,6);
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(22,20,2,0,6,NULL,2461382.1526539237,10);
INSERT INTO "unclustered"(rowid,"rid") VALUES(15,15);
