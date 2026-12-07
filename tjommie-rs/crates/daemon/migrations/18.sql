-- Many-agents plan, task 3: each agent's thinking level and the Paseo profile it came from.
CREATE TABLE IF NOT EXISTS bot_details (
  bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
  effort TEXT,
  paseo_id TEXT
);
