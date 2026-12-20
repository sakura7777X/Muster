-- Sessions opened from the server itself have no member or computer behind them, so the
-- log can no longer require one. Every existing row is kept.
CREATE TABLE remote_sessions_new(
 id TEXT PRIMARY KEY, requester TEXT NOT NULL, requester_device INTEGER NOT NULL,
 device INTEGER NOT NULL REFERENCES devices,
 kind TEXT NOT NULL, basis TEXT NOT NULL, grant_id INTEGER REFERENCES access_grants,
 summary TEXT NOT NULL DEFAULT '', started INTEGER NOT NULL DEFAULT(unixepoch()),
 ended INTEGER, outcome TEXT NOT NULL DEFAULT ''
) STRICT;
INSERT INTO remote_sessions_new SELECT * FROM remote_sessions;
DROP TABLE remote_sessions;
ALTER TABLE remote_sessions_new RENAME TO remote_sessions;
CREATE INDEX session_device ON remote_sessions(device,started);
-- Where a computer connects from, and the approximate place that address resolves to.
ALTER TABLE devices ADD COLUMN ip TEXT NOT NULL DEFAULT '';
ALTER TABLE devices ADD COLUMN place TEXT NOT NULL DEFAULT '';
PRAGMA user_version=9;
