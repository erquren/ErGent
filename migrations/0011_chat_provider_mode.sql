ALTER TABLE chats ADD COLUMN provider_mode TEXT;
ALTER TABLE chats ADD COLUMN requires_permission_controls INTEGER NOT NULL DEFAULT 0;
