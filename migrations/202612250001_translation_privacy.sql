-- Keep legacy rows intact while allowing metadata-only writes.
ALTER TABLE translation_events ALTER COLUMN input_text DROP NOT NULL;
ALTER TABLE translation_speakers ALTER COLUMN display_name DROP NOT NULL;

CREATE INDEX translation_history_created_idx ON translation_history (created_at);
CREATE INDEX translation_speakers_seen_idx ON translation_speakers (seen_at);
CREATE INDEX translation_events_created_idx ON translation_events (created_at);
