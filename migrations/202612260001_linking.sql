-- Authorization is separate from saved language pairs. Older settings never
-- authorize an external request merely because a bot was added to a group.
CREATE TABLE quip_instance (
    singleton BOOLEAN PRIMARY KEY DEFAULT true CHECK (singleton),
    public_join BOOLEAN NOT NULL DEFAULT false
);
INSERT INTO quip_instance DEFAULT VALUES;

CREATE TABLE quip_invitations (
    digest BYTEA PRIMARY KEY,
    platform TEXT NOT NULL CHECK (platform IN ('telegram','discord')),
    expires_at TIMESTAMPTZ NOT NULL DEFAULT (now() + interval '15 minutes')
);
CREATE INDEX quip_invitation_expiry ON quip_invitations(expires_at);

CREATE TABLE quip_links (
    scope TEXT PRIMARY KEY,
    generation UUID NOT NULL DEFAULT gen_random_uuid(),
    public_join BOOLEAN NOT NULL,
    transcription BOOLEAN NOT NULL DEFAULT false,
    speech BOOLEAN NOT NULL DEFAULT false,
    history BOOLEAN NOT NULL DEFAULT false,
    days INTEGER CHECK (days BETWEEN 1 AND 365),
    voice TEXT CHECK (voice IN ('alloy','nova','onyx')),
    engine TEXT NOT NULL DEFAULT 'auto' CHECK (engine IN ('auto','primary','second','third')),
    linked_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Telegram topics inherit the root chat's shorter retention. Other scopes
-- use their exact keys, including HTTP callers with similar-looking IDs.
CREATE FUNCTION quip_retention_days(conversation TEXT, ceiling INTEGER)
RETURNS INTEGER LANGUAGE sql STABLE AS $$
    SELECT LEAST(ceiling, (SELECT days FROM quip_links
        WHERE scope = CASE WHEN conversation LIKE 'telegram:%'
            THEN split_part(conversation, ':topic:', 1)
            ELSE conversation END))
$$;
