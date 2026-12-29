CREATE TABLE IF NOT EXISTS annotations (
  day TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('release', 'incident', 'note')),
  label TEXT NOT NULL,
  PRIMARY KEY (day, kind, label)
) WITHOUT ROWID;
