-- Add user_id column and migrate PK from username to user_id
ALTER TABLE translation_speakers ADD COLUMN IF NOT EXISTS user_id TEXT;

-- Backfill: copy username into user_id for existing rows (will be overwritten with real IDs)
UPDATE translation_speakers SET user_id = username WHERE user_id IS NULL;

-- Drop old PK and create new one on (channel_id, user_id)
ALTER TABLE translation_speakers DROP CONSTRAINT IF EXISTS translation_speakers_pkey;
ALTER TABLE translation_speakers ALTER COLUMN user_id SET NOT NULL;
ALTER TABLE translation_speakers ADD PRIMARY KEY (channel_id, user_id);

-- Keep username as display_name (nullable, informational)
ALTER TABLE translation_speakers RENAME COLUMN username TO display_name;
