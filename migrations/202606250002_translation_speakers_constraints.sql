ALTER TABLE translation_speakers
ADD CONSTRAINT translation_speakers_lang_check
CHECK (lang IN ('es', 'ru', 'ja', 'en', 'ky', 'pt', 'fr', 'de', 'zh', 'ko'));

COMMENT ON TABLE translation_speakers IS
'Stable per-channel speaker home language used as disambiguation context, not the language of the latest message.';

COMMENT ON COLUMN translation_speakers.lang IS
'Stable home language for the speaker in this channel.';
