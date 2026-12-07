-- Linear per project (read only): Linear accounts (their keys are in the credential store) and each project's link.
CREATE TABLE IF NOT EXISTS linear_accounts (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  email TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS project_linear (
  project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
  account_id TEXT NOT NULL REFERENCES linear_accounts(id) ON DELETE CASCADE,
  team_id TEXT NOT NULL,
  team_key TEXT NOT NULL,
  team_name TEXT NOT NULL,
  project_ids TEXT NOT NULL,
  label_ids TEXT NOT NULL
);
