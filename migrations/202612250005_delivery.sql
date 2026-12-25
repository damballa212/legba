-- channel_id includes the platform and conversation scope.
CREATE TABLE message_delivery (
    channel_id TEXT NOT NULL CHECK (octet_length(channel_id) BETWEEN 1 AND 256),
    message_id TEXT NOT NULL CHECK (octet_length(message_id) BETWEEN 1 AND 128),
    claim_id UUID NOT NULL UNIQUE,
    status TEXT NOT NULL CHECK (status IN ('processing', 'uncertain', 'delivered')),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (channel_id, message_id)
);

CREATE INDEX message_delivery_expiry ON message_delivery (updated_at);
