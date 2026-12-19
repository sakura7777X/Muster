CREATE TABLE members (
    name TEXT PRIMARY KEY, uid TEXT UNIQUE NOT NULL,
    owner INTEGER NOT NULL DEFAULT 0, enabled INTEGER NOT NULL DEFAULT 1
) STRICT;
CREATE UNIQUE INDEX one_owner ON members(owner) WHERE owner=1;
CREATE TABLE devices (
    id INTEGER PRIMARY KEY, member TEXT NOT NULL REFERENCES members(name),
    label TEXT NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('cli','web')),
    credential TEXT NOT NULL UNIQUE, passkey TEXT, version TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 1, seen INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;
CREATE TABLE invitations (
    hash TEXT PRIMARY KEY, member TEXT NOT NULL REFERENCES members(name), expires INTEGER NOT NULL
) STRICT;
CREATE TABLE sessions (
    hash TEXT PRIMARY KEY, device INTEGER NOT NULL REFERENCES devices,
    expires INTEGER NOT NULL, seen INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;
CREATE TABLE spaces (
    id INTEGER PRIMARY KEY, kind TEXT NOT NULL CHECK(kind IN ('personal','public','dm','project')),
    title TEXT NOT NULL, creator TEXT REFERENCES members(name)
) STRICT;
CREATE UNIQUE INDEX project_title ON spaces(title) WHERE kind='project';
INSERT INTO spaces(kind,title) VALUES('public','公共空间');
CREATE TABLE participants (
    space INTEGER NOT NULL REFERENCES spaces, member TEXT NOT NULL REFERENCES members(name),
    last_read INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(space,member)
) STRICT;
CREATE TABLE messages (
    id INTEGER PRIMARY KEY, space INTEGER NOT NULL REFERENCES spaces,
    sender TEXT NOT NULL REFERENCES members(name), device INTEGER NOT NULL REFERENCES devices,
    body TEXT NOT NULL, created INTEGER NOT NULL DEFAULT (unixepoch()),
    reply INTEGER REFERENCES messages, assignee TEXT REFERENCES members(name),
    status TEXT CHECK(status IN ('open','claimed','done','returned','cancelled')),
    version INTEGER NOT NULL DEFAULT 1, claimant INTEGER REFERENCES devices,
    claimed_at INTEGER, progress INTEGER, review INTEGER NOT NULL DEFAULT 0,
    outcome INTEGER REFERENCES messages
) STRICT;
CREATE INDEX timeline ON messages(space,id);
CREATE INDEX replies ON messages(reply,id);
CREATE INDEX work ON messages(assignee,status);
CREATE TABLE files (
    message INTEGER PRIMARY KEY REFERENCES messages, object TEXT UNIQUE NOT NULL,
    name TEXT NOT NULL, size INTEGER NOT NULL, sha256 TEXT NOT NULL,
    removed INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE requests (
    member TEXT NOT NULL REFERENCES members(name), key TEXT NOT NULL, fingerprint TEXT NOT NULL,
    response TEXT NOT NULL, PRIMARY KEY(member,key)
) STRICT;
CREATE TABLE audit (
    id INTEGER PRIMARY KEY, at INTEGER NOT NULL DEFAULT (unixepoch()),
    actor TEXT NOT NULL, action TEXT NOT NULL, target TEXT NOT NULL
) STRICT;
CREATE TABLE metadata (key TEXT PRIMARY KEY, value INTEGER NOT NULL) STRICT;
PRAGMA user_version=1;
