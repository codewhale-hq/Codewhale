CREATE TABLE IF NOT EXISTS exact_daily (
  day TEXT NOT NULL, metric TEXT NOT NULL,
  k1 TEXT NOT NULL, k2 TEXT NOT NULL, k3 TEXT NOT NULL, k4 TEXT NOT NULL,
  value INTEGER NOT NULL,
  PRIMARY KEY (day, metric, k1, k2, k3, k4)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS exact_daily_metric_day ON exact_daily (metric, day);
