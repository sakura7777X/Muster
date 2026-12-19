CREATE TABLE browser_pins (
    member TEXT PRIMARY KEY REFERENCES members(name),
    salt BLOB NOT NULL, verifier BLOB NOT NULL
) STRICT;
CREATE TABLE browser_keys (
    member TEXT PRIMARY KEY REFERENCES browser_pins(member),
    hash TEXT NOT NULL UNIQUE, expires INTEGER NOT NULL,
    failures INTEGER NOT NULL DEFAULT 0,
    issuer INTEGER REFERENCES devices(id)
) STRICT;
PRAGMA user_version=2;
