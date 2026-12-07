INSERT INTO "blob"(rowid,"rid","rcvid","size","uuid","content") VALUES(15,15,10,148,'b3452b9d8d8c79a7f0e2cfed69852bbf3a52effa2ce02f582003f8d54773308d',x'00000094789c05c13b0ec2300c00d03da7c88e8afc499cba3347280b9b9db830802a1518b83def5d3201c98434415bb12e0516aa679e35adf9f4febda663df3f76cf55cadc311a51e300e3c2b514b52d36a9114c507bb0a22941474455c38161d44184487abae6c31edf67bae5e1de645031679f7978872acab8b16b03204f7ffc7526b4');
INSERT INTO "event"(rowid,"type","mtime","objid","tagid","uid","bgcolor","euser","user","ecomment","comment","brief","omtime") VALUES(15,'g',2461382.153071633,15,NULL,NULL,NULL,NULL,'rahul',NULL,'Edit [5648c1e72273e0a3|5648c1e722]: Add tag "rootag".',NULL,NULL);
INSERT INTO "rcvfrom"(rowid,"rcvid","uid","mtime","nonce","ipaddr") VALUES(10,10,1,2461382.153071632,NULL,NULL);
INSERT INTO "tag"(rowid,"tagid","tagname") VALUES(20,20,'sym-rootag');
INSERT INTO "tagxref"(rowid,"tagid","tagtype","srcid","origid","value","mtime","rid") VALUES(21,20,1,15,1,NULL,2461382.153071632,1);
INSERT INTO "unclustered"(rowid,"rid") VALUES(15,15);
