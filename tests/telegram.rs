use legba::core::telegram::{
    InboundTelegramContent, TelegramSendMessageRequest, TelegramUpdate, extract_inbound_message,
    format_compact_translation, verify_webhook_secret,
};

#[test]
fn telegram_text_update_extracts_group_message() {
    let update: TelegramUpdate = serde_json::from_value(serde_json::json!({
        "update_id": 1000,
        "message": {
            "message_id": 77,
            "from": {
                "id": 10,
                "is_bot": false,
                "first_name": "Sol Demo",
                "username": "demo_player"
            },
            "chat": {
                "id": -1000000000001i64,
                "type": "supergroup",
                "title": "Demo Group"
            },
            "date": 1760000000,
            "text": "¿jugamos mañana?"
        }
    }))
    .expect("fixture must deserialize");

    let inbound = extract_inbound_message(&update, None).expect("text message should be extracted");

    assert_eq!(inbound.chat_id, -1000000000001);
    assert_eq!(inbound.message_id, 77);
    assert_eq!(inbound.message_date, Some(1760000000));
    assert_eq!(inbound.user_id, 10);
    assert_eq!(inbound.display_name, "demo_player");
    assert_eq!(
        inbound.content,
        InboundTelegramContent::Text("¿jugamos mañana?".to_owned())
    );
}

#[test]
fn telegram_extract_ignores_bot_authored_messages() {
    let update: TelegramUpdate = serde_json::from_value(serde_json::json!({
        "update_id": 1001,
        "message": {
            "message_id": 78,
            "from": { "id": 11, "is_bot": true, "first_name": "TranslatorBot" },
            "chat": { "id": -1000000000001i64, "type": "supergroup" },
            "date": 1760000001,
            "text": "loop"
        }
    }))
    .expect("fixture must deserialize");

    assert!(extract_inbound_message(&update, None).is_none());
}

#[test]
fn telegram_extract_detects_mention_and_strips_it() {
    let update: TelegramUpdate = serde_json::from_value(serde_json::json!({
        "update_id": 1002,
        "message": {
            "message_id": 79,
            "from": {
                "id": 10,
                "is_bot": false,
                "first_name": "Sol Demo",
                "username": "demo_player"
            },
            "chat": { "id": -1000000000001i64, "type": "supergroup" },
            "date": 1760000002,
            "text": "@TranslatorBot que hora es en Tokio?"
        }
    }))
    .expect("fixture must deserialize");

    let inbound = extract_inbound_message(&update, Some("TranslatorBot"))
        .expect("mention message should be extracted");

    assert_eq!(
        inbound.content,
        InboundTelegramContent::Mention("que hora es en Tokio?".to_owned())
    );
}

#[test]
fn telegram_extract_is_case_insensitive_for_mentions() {
    let update: TelegramUpdate = serde_json::from_value(serde_json::json!({
        "update_id": 1003,
        "message": {
            "message_id": 80,
            "from": { "id": 10, "is_bot": false, "first_name": "Sol Demo" },
            "chat": { "id": -1000000000001i64, "type": "supergroup" },
            "date": 1760000003,
            "text": "@translatorbot hola"
        }
    }))
    .expect("fixture must deserialize");

    let inbound = extract_inbound_message(&update, Some("TranslatorBot"))
        .expect("mention message should be extracted");

    assert_eq!(
        inbound.content,
        InboundTelegramContent::Mention("hola".to_owned())
    );
}

#[test]
fn telegram_extract_treats_plain_text_as_translation_when_bot_username_known() {
    let update: TelegramUpdate = serde_json::from_value(serde_json::json!({
        "update_id": 1004,
        "message": {
            "message_id": 81,
            "from": { "id": 10, "is_bot": false, "first_name": "Sol Demo" },
            "chat": { "id": -1000000000001i64, "type": "supergroup" },
            "date": 1760000004,
            "text": "hola sin mencion"
        }
    }))
    .expect("fixture must deserialize");

    let inbound = extract_inbound_message(&update, Some("TranslatorBot"))
        .expect("text message should be extracted");

    assert_eq!(
        inbound.content,
        InboundTelegramContent::Text("hola sin mencion".to_owned())
    );
}

#[test]
fn compact_translation_format_uses_target_language_flag_only() {
    assert_eq!(
        format_compact_translation("ru", "сыграем завтра?"),
        "🇷🇺 сыграем завтра?"
    );
    assert_eq!(
        format_compact_translation("es", "sí, después del juego"),
        "🇪🇸 sí, después del juego"
    );
}

#[test]
fn webhook_secret_requires_exact_match() {
    assert!(verify_webhook_secret(Some("s3cret"), "s3cret").is_ok());
    assert!(verify_webhook_secret(Some("wrong"), "s3cret").is_err());
    assert!(verify_webhook_secret(None, "s3cret").is_err());
}

#[test]
fn setup_is_scoped_to_this_bot_and_verifiable_humans() {
    let extract = |text: &str, anonymous: bool| {
        let update = serde_json::from_value(serde_json::json!({
            "update_id": 1, "message": {
                "message_id": 77, "chat":{"id":-42,"type":"supergroup"},
                "from":{"id":7,"is_bot":false,"first_name":"Demo"},
                "sender_chat": if anonymous {Some(serde_json::json!({"id":-42,"type":"supergroup"}))} else {None},
                "text":text
            }
        })).unwrap();
        extract_inbound_message(&update, Some("QuipBot")).map(|m| m.content)
    };
    assert_eq!(
        extract("/start@quipbot a-B_3", false),
        Some(InboundTelegramContent::Setup {
            code: Some("a-B_3".into())
        })
    );
    assert_eq!(
        extract("/setup", false),
        Some(InboundTelegramContent::Setup { code: None })
    );
    for text in [
        "/start@otherBot abc",
        "/start a b",
        "/help",
        "/start https://invalid",
    ] {
        assert_eq!(extract(text, false), None);
    }
    assert_eq!(extract("/start", true), None);
}

#[test]
fn callback_uses_clicker_and_message_context() {
    let mut update: TelegramUpdate = serde_json::from_value(serde_json::json!({
        "update_id":2,
        "callback_query":{
            "id":"button", "data":"q:home",
            "from":{"id":9,"is_bot":false,"first_name":"Clicker"},
            "message":{"message_id":23,"is_topic_message":true,"message_thread_id":44,
                "from":{"id":7,"is_bot":true,"first_name":"Quip"},
                "reply_markup":{"inline_keyboard":[[{"text":"Quip","callback_data":"q:home"}]]},
                "chat":{"id":-42,"type":"supergroup"}}
        }
    }))
    .unwrap();
    let inbound = extract_inbound_message(&update, None).unwrap();
    assert_eq!(inbound.user_id, 9);
    assert_eq!(inbound.context_id(), "telegram:-42:topic:44");
    assert_eq!(
        inbound.content,
        InboundTelegramContent::Callback {
            id: "button".into(),
            action: "q:home".into()
        }
    );
    update.callback_query.as_mut().unwrap().data = Some("q:forged:remove".into());
    assert!(extract_inbound_message(&update, None).is_none());
    update.callback_query.as_mut().unwrap().data = Some("q:home".into());
    let chat = &mut update
        .callback_query
        .as_mut()
        .unwrap()
        .message
        .as_mut()
        .unwrap()
        .chat;
    chat.chat_type = "private".into();
    chat.id = 7;
    assert!(extract_inbound_message(&update, None).is_none());
}

#[test]
fn send_message_payload_replies_silently_to_original_message() {
    let payload =
        TelegramSendMessageRequest::translation_reply(-1000000000001, 77, "🇷🇺 сыграем завтра?");
    let value = serde_json::to_value(payload).expect("payload serializes");

    assert_eq!(value["chat_id"], -1000000000001i64);
    assert!(value.get("message_thread_id").is_none());
    assert_eq!(value["text"], "🇷🇺 сыграем завтра?");
    assert_eq!(value["disable_notification"], true);
    assert_eq!(value["reply_parameters"]["message_id"], 77);
}

#[test]
fn same_message_id_in_different_chats_keeps_context_and_replies_separate() {
    use legba::core::telegram::telegram_context_id;

    assert_ne!(telegram_context_id(-42), telegram_context_id(42));
    for chat_id in [-42, 42] {
        let payload = TelegramSendMessageRequest::translation_reply(chat_id, 77, "hola");
        assert_eq!(payload.chat_id, chat_id);
        assert_eq!(payload.reply_parameters.message_id, 77);
    }
}

#[test]
fn telegram_skips_lookalikes_for_assistant_triggers() {
    for text in [
        "hello@QuipBot.com",
        "https://example.org/@QuipBot",
        "@QuipBot_extra hi",
        "@QuipBot.example",
        "someone@QuipBot",
    ] {
        let update: TelegramUpdate=serde_json::from_value(serde_json::json!({
            "update_id":1, "message":{"message_id":2, "from":{"id":7,"is_bot":false,"first_name":"Demo"},
            "chat":{"id":-42,"type":"group"}, "text":text}
        })).unwrap();
        assert_eq!(
            extract_inbound_message(&update, Some("QuipBot"))
                .unwrap()
                .content,
            InboundTelegramContent::Text(text.into())
        );
    }
}

#[test]
fn only_explicit_topics_scope_voice_captions() {
    let mut message = serde_json::json!({
        "message_id": 77, "message_thread_id": 9,
        "from": {"id": 7, "is_bot": false, "first_name": "Demo"},
        "chat": {"id": -42, "type": "supergroup"},
        "voice": {"file_id": "note"},
        "caption": "!quip help @QuipBot"
    });
    let extract = |message: &serde_json::Value| {
        let update = serde_json::from_value(serde_json::json!({
            "update_id": 1, "message": message
        }))
        .unwrap();
        extract_inbound_message(&update, Some("QuipBot"))
    };
    assert_eq!(extract(&message).unwrap().message_thread_id, None);
    message["is_topic_message"] = false.into();
    assert_eq!(extract(&message).unwrap().context_id(), "telegram:-42");
    message["is_topic_message"] = true.into();
    let topic = extract(&message).unwrap();
    assert_eq!(topic.message_thread_id, Some(9));
    assert_eq!(
        topic.content,
        InboundTelegramContent::Voice {
            file_id: "note".into(),
            mime_type: None,
            caption: Some("!quip help @QuipBot".into()),
        }
    );
    message["message_thread_id"] = 10.into();
    assert_ne!(topic.context_id(), extract(&message).unwrap().context_id());
    message["caption"] = "  /start private-code".into();
    assert!(extract(&message).is_none());
    message["caption"] = "caption".into();
    message["message_thread_id"] = serde_json::Value::Null;
    assert!(extract(&message).is_none());
}
