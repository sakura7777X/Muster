ALTER TABLE members ADD COLUMN role TEXT NOT NULL DEFAULT 'agent'
    CHECK(role IN ('owner','chief','agent','restricted','dropzone'));
ALTER TABLE members ADD COLUMN manager TEXT REFERENCES members(name);
UPDATE members SET role='owner' WHERE owner=1;

CREATE TABLE spaces_v3 (
    id INTEGER PRIMARY KEY, kind TEXT NOT NULL CHECK(kind IN ('personal','public','dm','project','box','dropzone')),
    title TEXT NOT NULL, creator TEXT REFERENCES members(name)
) STRICT;
INSERT INTO spaces_v3 SELECT id,kind,title,creator FROM spaces;
DROP TABLE spaces;
ALTER TABLE spaces_v3 RENAME TO spaces;
CREATE UNIQUE INDEX project_title ON spaces(title) WHERE kind='project';
CREATE UNIQUE INDEX one_dropzone ON spaces(kind) WHERE kind='dropzone';
INSERT INTO spaces(kind,title) VALUES('dropzone','中转空间');
INSERT INTO participants(space,member) SELECT s.id,m.name FROM spaces s,members m WHERE s.kind='dropzone';

CREATE VIEW roster AS
SELECT a.name AS viewer,b.name AS member FROM members a JOIN members b
WHERE b.enabled=1 AND (
    a.name=b.name OR a.role IN ('owner','chief')
    OR (a.role='agent' AND (b.role<>'restricted' OR b.manager=a.name))
    OR (a.role='restricted' AND b.name=a.manager)
);
CREATE TRIGGER scoped_participants BEFORE INSERT ON participants
WHEN NOT EXISTS (
    SELECT 1 FROM members m JOIN spaces s WHERE m.name=NEW.member AND s.id=NEW.space
    AND CASE
        WHEN m.role='restricted' THEN s.kind='box' AND s.creator=m.manager
        WHEN m.role='dropzone' THEN s.kind='dropzone'
        WHEN s.kind='box' THEN m.name=s.creator
        ELSE 1 END
) BEGIN SELECT RAISE(ABORT,'invalid participant'); END;

ALTER TABLE devices ADD COLUMN display_name TEXT NOT NULL DEFAULT '';
ALTER TABLE devices ADD COLUMN note TEXT NOT NULL DEFAULT '';
ALTER TABLE devices ADD COLUMN icon TEXT NOT NULL DEFAULT 'auto';
ALTER TABLE devices ADD COLUMN pin_failures INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN unlocked_until INTEGER NOT NULL DEFAULT 0;
CREATE TABLE login_limits (
    ip TEXT PRIMARY KEY, failures INTEGER NOT NULL, expires INTEGER NOT NULL
) STRICT;
CREATE INDEX login_limit_expiry ON login_limits(expires);
PRAGMA user_version=3;
