CREATE TABLE IF NOT EXISTS project_extra_repositories (project_id TEXT NOT NULL REFERENCES projects(id), repository_id TEXT NOT NULL REFERENCES project_repositories(id),
  position INTEGER NOT NULL, base_ref TEXT NOT NULL, target_ref TEXT NOT NULL, checks TEXT NOT NULL CHECK(json_valid(checks)), PRIMARY KEY(project_id, repository_id));
CREATE TABLE IF NOT EXISTS project_accounts (project_id TEXT NOT NULL REFERENCES projects(id), account_id TEXT NOT NULL, position INTEGER NOT NULL, PRIMARY KEY(project_id, account_id));
CREATE TABLE IF NOT EXISTS project_flags (project_id TEXT PRIMARY KEY REFERENCES projects(id), lead_required INTEGER NOT NULL DEFAULT 0 CHECK(lead_required IN (0,1)),
  lead_may_create INTEGER NOT NULL DEFAULT 0 CHECK(lead_may_create IN (0,1)));
CREATE TABLE IF NOT EXISTS task_repositories (task_id TEXT PRIMARY KEY REFERENCES project_tasks(id), repository_id TEXT NOT NULL REFERENCES project_repositories(id));
