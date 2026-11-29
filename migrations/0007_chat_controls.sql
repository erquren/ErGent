ALTER TABLE chats ADD COLUMN model TEXT;
ALTER TABLE chats ADD COLUMN permission_mode TEXT NOT NULL DEFAULT 'default';
ALTER TABLE chats ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chats ADD COLUMN active_turn TEXT;
ALTER TABLE chats ADD COLUMN create_fingerprint TEXT;
ALTER TABLE chat_events ADD COLUMN files TEXT NOT NULL DEFAULT '[]';
CREATE TABLE chat_files (
    id TEXT PRIMARY KEY,
    chat_id TEXT NOT NULL REFERENCES chats(id),
    name TEXT NOT NULL,
    bytes BLOB NOT NULL
);
CREATE TABLE chat_questions (
    chat_id TEXT NOT NULL REFERENCES chats(id),
    request_id TEXT NOT NULL,
    questions TEXT NOT NULL,
    response TEXT NOT NULL DEFAULT '',
    sent INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(chat_id,request_id)
);
CREATE TABLE chat_steers (
    chat_id TEXT NOT NULL REFERENCES chats(id),
    request_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    request_hash TEXT NOT NULL,
    text TEXT NOT NULL,
    images TEXT NOT NULL,
    files TEXT NOT NULL,
    PRIMARY KEY(chat_id,request_id)
);
