-- Per-channel Discord translation config, replacing RedBot's Config JSON store.
CREATE TABLE IF NOT EXISTS discord_channel_config (
    channel_id          TEXT        PRIMARY KEY,
    guild_id            TEXT        NOT NULL,
    translation_enabled BOOLEAN     NOT NULL DEFAULT false,
    lang_a              TEXT        NOT NULL DEFAULT 'es',
    lang_b              TEXT        NOT NULL DEFAULT 'ja',
    extra_langs         TEXT[]      NOT NULL DEFAULT '{}',
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT discord_channel_config_lang_a_check
        CHECK (lang_a IN ('es', 'ru', 'ja', 'en', 'ky', 'pt', 'fr', 'de', 'zh', 'ko')),
    CONSTRAINT discord_channel_config_lang_b_check
        CHECK (lang_b IN ('es', 'ru', 'ja', 'en', 'ky', 'pt', 'fr', 'de', 'zh', 'ko'))
);

CREATE INDEX IF NOT EXISTS idx_discord_channel_config_guild
    ON discord_channel_config (guild_id);

COMMENT ON TABLE discord_channel_config IS
'Per-Discord-channel translation settings, set via the !aiadmin traduccion command. Replaces RedBot Config JSON.';
