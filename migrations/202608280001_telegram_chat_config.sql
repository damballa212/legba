-- Per-Telegram-chat language pair, replacing the module-level `es`/`ru` constants.
-- Chats without a row fall back to es/ru in code, preserving the original
-- private group's behavior without requiring a backfill.
CREATE TABLE IF NOT EXISTS telegram_chat_config (
    chat_id     BIGINT      PRIMARY KEY,
    lang_a      TEXT        NOT NULL DEFAULT 'es',
    lang_b      TEXT        NOT NULL DEFAULT 'ru',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT telegram_chat_config_lang_a_check
        CHECK (lang_a IN ('es', 'ru', 'ja', 'en', 'ky', 'pt', 'fr', 'de', 'zh', 'ko')),
    CONSTRAINT telegram_chat_config_lang_b_check
        CHECK (lang_b IN ('es', 'ru', 'ja', 'en', 'ky', 'pt', 'fr', 'de', 'zh', 'ko'))
);

COMMENT ON TABLE telegram_chat_config IS
'Per-Telegram-chat translation language pair, set via !aiadmin traduccion activar. Chats without a row default to es/ru (original private group behavior).';
