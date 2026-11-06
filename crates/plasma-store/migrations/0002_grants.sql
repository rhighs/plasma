CREATE TABLE grants (
  scope TEXT NOT NULL,
  tool TEXT NOT NULL,
  pattern TEXT NOT NULL,
  PRIMARY KEY (scope, tool, pattern)
) STRICT, WITHOUT ROWID;
