CREATE TABLE IF NOT EXISTS translation_events (
    id uuid PRIMARY KEY,
    platform text NOT NULL,
    source_type text NOT NULL,
    channel_id text NOT NULL,
    message_id text,
    user_id text,
    display_name text,
    input_text text NOT NULL,
    output_text text,
    lang_a text NOT NULL,
    lang_b text NOT NULL,
    source_lang text,
    target_lang text,
    home_lang text,
    model_used text,
    fallback_chain jsonb NOT NULL DEFAULT '[]'::jsonb,
    validation_status text NOT NULL,
    validation_error text,
    latency_ms integer,
    created_at timestamptz NOT NULL DEFAULT now(),
    CHECK (platform IN ('discord', 'telegram', 'api')),
    CHECK (source_type IN ('text', 'voice', 'live_voice')),
    CHECK (validation_status IN ('accepted', 'rejected', 'failed')),
    CHECK (lang_a IN ('es', 'ru', 'ja', 'en', 'ky', 'pt', 'fr', 'de', 'zh', 'ko')),
    CHECK (lang_b IN ('es', 'ru', 'ja', 'en', 'ky', 'pt', 'fr', 'de', 'zh', 'ko')),
    CHECK (source_lang IS NULL OR source_lang IN ('es', 'ru', 'ja', 'en', 'ky', 'pt', 'fr', 'de', 'zh', 'ko')),
    CHECK (target_lang IS NULL OR target_lang IN ('es', 'ru', 'ja', 'en', 'ky', 'pt', 'fr', 'de', 'zh', 'ko')),
    CHECK (home_lang IS NULL OR home_lang IN ('es', 'ru', 'ja', 'en', 'ky', 'pt', 'fr', 'de', 'zh', 'ko')),
    CHECK (latency_ms IS NULL OR latency_ms >= 0)
);

CREATE INDEX IF NOT EXISTS translation_events_channel_created_idx
    ON translation_events (channel_id, created_at DESC);

CREATE INDEX IF NOT EXISTS translation_events_user_created_idx
    ON translation_events (user_id, created_at DESC)
    WHERE user_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS translation_events_status_created_idx
    ON translation_events (validation_status, created_at DESC);

COMMENT ON TABLE translation_events IS
'Durable audit trail for accepted, rejected, and failed translation attempts.';

COMMENT ON COLUMN translation_events.fallback_chain IS
'Ordered JSON array of model attempts and validation/API outcomes.';
