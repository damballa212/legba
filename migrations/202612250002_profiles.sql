CREATE TABLE translation_profiles (
    conversation_id TEXT PRIMARY KEY CHECK (conversation_id <> ''),
    tone TEXT NOT NULL DEFAULT 'neutral'
        CHECK (tone IN ('neutral', 'legacy', 'venezuelan', 'kansai', 'russian')),
    glossary JSONB NOT NULL DEFAULT '[]'::jsonb
        CHECK (jsonb_typeof(glossary) = 'array' AND jsonb_array_length(glossary) <= 10)
);

-- Mirror conversation::discord (Rust string lengths count UTF-8 bytes)
-- and telegram_context_id. Only settings present at migration time opt in.
INSERT INTO translation_profiles (conversation_id, tone)
SELECT 'discord:' || octet_length(guild_id) || ':' || guild_id || ':' || channel_id, 'legacy'
FROM discord_channel_config
UNION ALL
SELECT 'telegram:' || chat_id, 'legacy'
FROM telegram_chat_config;
