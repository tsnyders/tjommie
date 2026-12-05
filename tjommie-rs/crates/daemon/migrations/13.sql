CREATE TABLE IF NOT EXISTS cowork_settings (project_id TEXT PRIMARY KEY REFERENCES projects(id), data TEXT NOT NULL CHECK(json_valid(data)));
CREATE TABLE IF NOT EXISTS cowork_friends (project_id TEXT NOT NULL REFERENCES projects(id), friend_id TEXT NOT NULL, name TEXT NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('pending','friend','ignored')), PRIMARY KEY(project_id, friend_id));
