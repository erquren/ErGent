ALTER TABLE chats ADD COLUMN provider TEXT NOT NULL DEFAULT 'codex' CHECK(provider IN ('codex','ercode','antigravity','claude'));
