-- Existing chats keep translating until an administrator disables translation.
ALTER TABLE telegram_chat_config
    ADD COLUMN translation_enabled BOOLEAN NOT NULL DEFAULT TRUE;
