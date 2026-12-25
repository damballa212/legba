-- These are opt-ins. Configuring an integration alone never sends questions to search.
CREATE TABLE conversation_assistant (
    channel_id TEXT PRIMARY KEY,
    mentions BOOLEAN NOT NULL DEFAULT false,
    assistant BOOLEAN NOT NULL DEFAULT false,
    search BOOLEAN NOT NULL DEFAULT false
);
