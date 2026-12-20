ALTER TABLE devices ADD COLUMN city TEXT NOT NULL DEFAULT '';
-- Acknowledged blocks beyond the first gap in a resumable upload.
CREATE TABLE drive_parts (
    upload TEXT NOT NULL REFERENCES drive_uploads(id) ON DELETE CASCADE,
    start INTEGER NOT NULL,
    PRIMARY KEY(upload, start)
) STRICT;
PRAGMA user_version=5;
