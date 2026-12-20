CREATE TABLE drive_nodes(
 id INTEGER PRIMARY KEY AUTOINCREMENT, space INTEGER NOT NULL REFERENCES spaces,
 path TEXT NOT NULL, uploader TEXT NOT NULL REFERENCES members(name),
 object TEXT UNIQUE, size INTEGER NOT NULL DEFAULT 0, sha TEXT NOT NULL DEFAULT '',
 trashed INTEGER, hidden INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL DEFAULT(unixepoch())
) STRICT;
CREATE UNIQUE INDEX drive_live ON drive_nodes(space,path) WHERE trashed IS NULL;
CREATE INDEX drive_trash ON drive_nodes(trashed);
-- A virtual chat folder points at the original bytes; message attachments retain
-- their original removal/recovery rules and are never collected by drive GC.
INSERT OR IGNORE INTO drive_nodes(space,path,uploader)
 SELECT m.space,'.chat-uploads',m.sender FROM messages m JOIN files f ON f.message=m.id;
INSERT INTO drive_nodes(space,path,uploader,hidden)
 SELECT m.space,'.chat-uploads/'||m.id,m.sender,f.removed FROM messages m JOIN files f ON f.message=m.id;
INSERT INTO drive_nodes(space,path,uploader,object,size,sha,hidden)
 SELECT m.space,'.chat-uploads/'||m.id||'/'||f.name,m.sender,f.object,f.size,f.sha256,f.removed
 FROM messages m JOIN files f ON f.message=m.id;
CREATE TRIGGER drive_chat_file AFTER INSERT ON files BEGIN
 INSERT OR IGNORE INTO drive_nodes(space,path,uploader)
  SELECT space,'.chat-uploads',sender FROM messages WHERE id=NEW.message;
 INSERT INTO drive_nodes(space,path,uploader,hidden)
  SELECT space,'.chat-uploads/'||id,sender,NEW.removed FROM messages WHERE id=NEW.message;
 INSERT INTO drive_nodes(space,path,uploader,object,size,sha,hidden)
  SELECT space,'.chat-uploads/'||id||'/'||NEW.name,sender,NEW.object,NEW.size,NEW.sha256,NEW.removed FROM messages WHERE id=NEW.message;
END;
CREATE TRIGGER drive_chat_visibility AFTER UPDATE OF removed ON files BEGIN
 UPDATE drive_nodes SET hidden=NEW.removed WHERE object=NEW.object OR
  (space=(SELECT space FROM messages WHERE id=NEW.message) AND path='.chat-uploads/'||NEW.message);
END;
CREATE TABLE drive_uploads(
 id TEXT PRIMARY KEY, space INTEGER NOT NULL REFERENCES spaces, path TEXT NOT NULL,
 uploader TEXT NOT NULL REFERENCES members(name), size INTEGER NOT NULL, sha TEXT NOT NULL,
 received INTEGER NOT NULL DEFAULT 0, expires INTEGER NOT NULL, UNIQUE(space,path)
) STRICT;
CREATE TABLE drive_garbage(object TEXT PRIMARY KEY) STRICT;
CREATE VIEW disk_usage AS SELECT
 (SELECT coalesce(sum(size),0) FROM drive_nodes) AS used,
 (SELECT coalesce(sum(size),0) FROM drive_uploads) AS reserved,
 (SELECT coalesce(sum(size-received),0) FROM drive_uploads) AS remaining;
CREATE TABLE metric_grants(
 id INTEGER PRIMARY KEY, requester TEXT NOT NULL REFERENCES members(name),
 device INTEGER NOT NULL REFERENCES devices, reason TEXT NOT NULL,
 status TEXT NOT NULL DEFAULT 'pending', expires INTEGER NOT NULL
) STRICT;
PRAGMA user_version=4;
