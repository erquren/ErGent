ALTER TABLE chats ADD COLUMN reasoning_effort TEXT;
ALTER TABLE chats ADD COLUMN service_tier TEXT CHECK(service_tier IN ('default','fast'));
