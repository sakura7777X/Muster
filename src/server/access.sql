-- One approval model for looking at a machine, its shared folder, commands and SSH.
DROP TABLE metric_grants;
CREATE TABLE access_grants(
 id INTEGER PRIMARY KEY, requester TEXT NOT NULL REFERENCES members(name),
 requester_device INTEGER NOT NULL REFERENCES devices, requester_key TEXT NOT NULL,
 device INTEGER NOT NULL REFERENCES devices,
 scope TEXT NOT NULL CHECK(scope IN ('view','files','exec','ssh','full')),
 reason TEXT NOT NULL, seconds INTEGER NOT NULL,
 status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','approved','denied','revoked')),
 created INTEGER NOT NULL DEFAULT(unixepoch()), decided INTEGER,
 -- While pending: when the request lapses. Once approved: when access ends.
 expires INTEGER NOT NULL, signature TEXT
) STRICT;
CREATE INDEX grant_target ON access_grants(device,status);
CREATE INDEX grant_requester ON access_grants(requester,status);
CREATE TABLE remote_sessions(
 id TEXT PRIMARY KEY, requester TEXT NOT NULL REFERENCES members(name),
 requester_device INTEGER NOT NULL REFERENCES devices, device INTEGER NOT NULL REFERENCES devices,
 kind TEXT NOT NULL, basis TEXT NOT NULL, grant_id INTEGER REFERENCES access_grants,
 summary TEXT NOT NULL DEFAULT '', started INTEGER NOT NULL DEFAULT(unixepoch()),
 ended INTEGER, outcome TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE INDEX session_device ON remote_sessions(device,started);
CREATE TABLE ip_bans(
 ip TEXT PRIMARY KEY, reason TEXT NOT NULL, created INTEGER NOT NULL DEFAULT(unixepoch())
) STRICT;
ALTER TABLE devices ADD COLUMN platform TEXT NOT NULL DEFAULT '';
ALTER TABLE devices ADD COLUMN bound_ip TEXT NOT NULL DEFAULT '';
ALTER TABLE devices ADD COLUMN bound_agent TEXT NOT NULL DEFAULT '';
CREATE TABLE releases(
 id INTEGER PRIMARY KEY, platform TEXT NOT NULL, artifact TEXT NOT NULL,
 sequence INTEGER NOT NULL, version TEXT NOT NULL, size INTEGER NOT NULL, sha256 TEXT NOT NULL,
 manifest BLOB NOT NULL, signature BLOB NOT NULL, added INTEGER NOT NULL DEFAULT(unixepoch()),
 UNIQUE(platform,artifact,sequence)
) STRICT;
CREATE TABLE rollouts(
 id INTEGER PRIMARY KEY, sequence INTEGER NOT NULL, role TEXT, device INTEGER REFERENCES devices,
 actor TEXT NOT NULL, at INTEGER NOT NULL DEFAULT(unixepoch())
) STRICT;
PRAGMA user_version=7;
