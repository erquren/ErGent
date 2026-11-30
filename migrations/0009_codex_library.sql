ALTER TABLE chats ADD COLUMN native_checkpoint TEXT;
CREATE INDEX chats_native_thread ON chats(machine_id, thread_id) WHERE thread_id IS NOT NULL AND thread_id != '';
CREATE TABLE codex_local_turns (
    chat_id TEXT NOT NULL REFERENCES chats(id),
    turn_id TEXT NOT NULL,
    PRIMARY KEY(chat_id, turn_id)
);
