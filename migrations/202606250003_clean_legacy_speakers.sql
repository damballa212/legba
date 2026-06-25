-- Remove legacy speaker rows where user_id = display_name (not a real user ID).
-- Only delete if a real user-id row already exists for the same channel + display_name + lang.
DELETE FROM translation_speakers AS legacy
WHERE legacy.user_id = legacy.display_name
  AND EXISTS (
    SELECT 1 FROM translation_speakers AS real
    WHERE real.channel_id = legacy.channel_id
      AND real.display_name = legacy.display_name
      AND real.lang = legacy.lang
      AND real.user_id <> real.display_name
  );
