CREATE TABLE IF NOT EXISTS bot_descriptions (bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE, text TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS project_agent_drafts (id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id), lead_id TEXT NOT NULL,
  name TEXT NOT NULL, role TEXT NOT NULL, provider TEXT NOT NULL, model TEXT NOT NULL, account_id TEXT, description TEXT NOT NULL, instructions TEXT NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('pending','saved','discarded')), told INTEGER NOT NULL DEFAULT 0 CHECK(told IN (0,1)), created_at TEXT NOT NULL);
