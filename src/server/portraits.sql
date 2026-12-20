-- A picture for one computer, set by the workspace owner. Members keep `avatars`.
CREATE TABLE device_avatars (
    device INTEGER PRIMARY KEY REFERENCES devices,
    revision TEXT NOT NULL UNIQUE,
    image BLOB NOT NULL CHECK (length(image) BETWEEN 1 AND 131072)
) STRICT;
PRAGMA user_version=8;
