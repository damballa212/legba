-- Translation history: one row per exchange (user message + bot translation)
CREATE TABLE IF NOT EXISTS translation_history (
    id         BIGSERIAL    PRIMARY KEY,
    channel_id TEXT         NOT NULL,
    user_msg   TEXT         NOT NULL,
    bot_msg    TEXT         NOT NULL,
    created_at TIMESTAMPTZ  NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_translation_history_channel
    ON translation_history (channel_id, id);

-- Speaker registry: which language each user has been observed speaking
CREATE TABLE IF NOT EXISTS translation_speakers (
    channel_id TEXT        NOT NULL,
    username   TEXT        NOT NULL,
    lang       TEXT        NOT NULL,
    seen_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (channel_id, username)
);
