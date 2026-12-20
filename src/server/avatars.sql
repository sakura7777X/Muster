CREATE TABLE avatars (
    member TEXT PRIMARY KEY REFERENCES members(name),
    revision TEXT NOT NULL UNIQUE,
    image BLOB NOT NULL CHECK (length(image) BETWEEN 1 AND 131072)
) STRICT;
PRAGMA user_version=6;
