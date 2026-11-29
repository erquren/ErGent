CREATE TABLE IF NOT EXISTS chats (
    id TEXT PRIMARY KEY,
    machine_id TEXT NOT NULL REFERENCES machines(id),
    title TEXT NOT NULL,
    cwd TEXT NOT NULL,
    thread_id TEXT,
    status TEXT NOT NULL,
    connection_id TEXT,
    updated_at INTEGER NOT NULL,
    create_key TEXT,
    UNIQUE(machine_id,create_key)
);
CREATE INDEX IF NOT EXISTS chats_device ON chats(machine_id,updated_at);
CREATE TABLE IF NOT EXISTS chat_events (
    id INTEGER PRIMARY KEY,
    chat_id TEXT NOT NULL REFERENCES chats(id),
    kind TEXT NOT NULL,
    text TEXT NOT NULL,
    images TEXT NOT NULL DEFAULT '[]',
    request_id TEXT,
    request_hash TEXT,
    UNIQUE(chat_id,request_id)
);
CREATE INDEX IF NOT EXISTS chat_history ON chat_events(chat_id,id);
CREATE TABLE IF NOT EXISTS chat_images (
    id TEXT PRIMARY KEY,
    chat_id TEXT NOT NULL REFERENCES chats(id),
    mime TEXT NOT NULL,
    bytes BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS chat_approvals (
    chat_id TEXT NOT NULL REFERENCES chats(id),
    request_id TEXT NOT NULL,
    text TEXT NOT NULL,
    sent INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(chat_id,request_id)
);
