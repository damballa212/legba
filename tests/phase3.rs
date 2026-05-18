use discord_ai_admin::core::{
    discord::{Channel, ChannelType, GuildStructure},
    plans::{
        ActionKind, Plan, PlanStatus, PlannedAction, dry_run_plan, dry_run_plan_with_structure,
        validate_plan,
    },
};
use uuid::Uuid;

// ─── Helpers ────────────────────────────────────────────────────────────────

fn make_plan(actions: Vec<ActionKind>) -> Plan {
    let planned: Vec<PlannedAction> = actions.into_iter().map(PlannedAction::new).collect();
    Plan::new("guild123", Some("test plan".to_owned())).with_actions(planned)
}

// ─── validate_plan ───────────────────────────────────────────────────────────

#[test]
fn validate_plan_fails_on_empty_actions() {
    let plan = Plan::new("guild123", None);
    let result = validate_plan(&plan);
    assert!(!result.valid);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(result.errors[0].field, "actions");
}

#[test]
fn validate_plan_passes_minimal_create_category() {
    let plan = make_plan(vec![ActionKind::CreateCategory {
        name: "INFORMACIÓN".to_owned(),
        position: None,
    }]);
    let result = validate_plan(&plan);
    assert!(result.valid, "errors: {:?}", result.errors);
    assert!(result.errors.is_empty());
}

#[test]
fn validate_plan_rejects_blank_category_name() {
    let plan = make_plan(vec![ActionKind::CreateCategory {
        name: "   ".to_owned(),
        position: None,
    }]);
    let result = validate_plan(&plan);
    assert!(!result.valid);
    assert!(result.errors.iter().any(|e| e.field == "name"));
}

#[test]
fn validate_plan_rejects_name_over_100_chars() {
    let long_name = "a".repeat(101);
    let plan = make_plan(vec![ActionKind::CreateCategory {
        name: long_name,
        position: None,
    }]);
    let result = validate_plan(&plan);
    assert!(!result.valid);
    assert!(result.errors.iter().any(|e| e.field == "name"));
}

#[test]
fn validate_plan_rejects_rename_with_same_names() {
    let plan = make_plan(vec![ActionKind::RenameChannel {
        channel_id: "ch1".to_owned(),
        old_name: "general".to_owned(),
        new_name: "general".to_owned(),
    }]);
    let result = validate_plan(&plan);
    assert!(!result.valid);
    assert!(result.errors.iter().any(|e| e.field == "new_name"));
}

#[test]
fn validate_plan_rejects_move_to_same_category() {
    let plan = make_plan(vec![ActionKind::MoveChannel {
        channel_id: "ch1".to_owned(),
        channel_name: "general".to_owned(),
        old_category_id: Some("cat1".to_owned()),
        new_category_id: "cat1".to_owned(),
        new_category_name: "General".to_owned(),
    }]);
    let result = validate_plan(&plan);
    assert!(!result.valid);
    assert!(result.errors.iter().any(|e| e.field == "new_category_id"));
}

#[test]
fn validate_plan_rejects_blank_topic() {
    let plan = make_plan(vec![ActionKind::UpdateTopic {
        channel_id: "ch1".to_owned(),
        old_topic: None,
        new_topic: "   ".to_owned(),
    }]);
    let result = validate_plan(&plan);
    assert!(!result.valid);
    assert!(result.errors.iter().any(|e| e.field == "new_topic"));
}

#[test]
fn validate_plan_rejects_topic_over_1024_chars() {
    let plan = make_plan(vec![ActionKind::UpdateTopic {
        channel_id: "ch1".to_owned(),
        old_topic: None,
        new_topic: "x".repeat(1025),
    }]);
    let result = validate_plan(&plan);
    assert!(!result.valid);
    assert!(result.errors.iter().any(|e| e.field == "new_topic"));
}

#[test]
fn validate_plan_passes_full_valid_plan() {
    let plan = make_plan(vec![
        ActionKind::CreateCategory {
            name: "SOPORTE".to_owned(),
            position: Some(1),
        },
        ActionKind::CreateTextChannel {
            name: "chat-general".to_owned(),
            category_id: "cat123".to_owned(),
            topic: Some("Canal principal".to_owned()),
            position: Some(0),
        },
        ActionKind::CreateVoiceChannel {
            name: "voz-general".to_owned(),
            category_id: "cat123".to_owned(),
            position: None,
        },
        ActionKind::RenameChannel {
            channel_id: "ch1".to_owned(),
            old_name: "old-name".to_owned(),
            new_name: "new-name".to_owned(),
        },
        ActionKind::MoveChannel {
            channel_id: "ch2".to_owned(),
            channel_name: "general".to_owned(),
            old_category_id: Some("cat_a".to_owned()),
            new_category_id: "cat_b".to_owned(),
            new_category_name: "Archive".to_owned(),
        },
        ActionKind::CreateRole {
            name: "Moderador".to_owned(),
            permissions: 0,
            color: 0x00_FF_00,
            hoist: true,
            mentionable: false,
        },
        ActionKind::UpdateTopic {
            channel_id: "ch3".to_owned(),
            old_topic: Some("viejo".to_owned()),
            new_topic: "nuevo tema".to_owned(),
        },
    ]);
    let result = validate_plan(&plan);
    assert!(result.valid, "unexpected errors: {:?}", result.errors);
}

// ─── dry_run_plan ────────────────────────────────────────────────────────────

#[test]
fn dry_run_returns_one_action_per_planned_action() {
    let plan = make_plan(vec![
        ActionKind::CreateCategory {
            name: "STAFF".to_owned(),
            position: None,
        },
        ActionKind::CreateTextChannel {
            name: "staff-chat".to_owned(),
            category_id: "cat1".to_owned(),
            topic: None,
            position: None,
        },
    ]);
    let result = dry_run_plan(&plan);
    assert_eq!(result.actions.len(), 2);
    assert_eq!(result.summary.total_actions, 2);
}

#[test]
fn dry_run_flags_sensitive_role() {
    let plan = make_plan(vec![ActionKind::CreateRole {
        name: "SuperAdmin".to_owned(),
        permissions: 8, // ADMINISTRATOR bit
        color: 0,
        hoist: false,
        mentionable: false,
    }]);
    let result = dry_run_plan(&plan);
    assert_eq!(result.summary.sensitive_actions, 1);
    assert!(result.has_sensitive_actions);
    assert!(result.actions[0].is_sensitive);
    assert!(result.actions[0].note.contains('⚠'));
}

#[test]
fn dry_run_non_sensitive_role_has_zero_sensitive_count() {
    let plan = make_plan(vec![ActionKind::CreateRole {
        name: "Miembro".to_owned(),
        permissions: 0,
        color: 0,
        hoist: false,
        mentionable: true,
    }]);
    let result = dry_run_plan(&plan);
    assert_eq!(result.summary.sensitive_actions, 0);
    assert!(!result.has_sensitive_actions);
    assert!(!result.actions[0].is_sensitive);
}

#[test]
fn dry_run_rename_note_contains_old_and_new_name() {
    let plan = make_plan(vec![ActionKind::RenameChannel {
        channel_id: "ch1".to_owned(),
        old_name: "antigua".to_owned(),
        new_name: "nueva".to_owned(),
    }]);
    let result = dry_run_plan(&plan);
    let note = &result.actions[0].note;
    assert!(note.contains("antigua"), "note: {note}");
    assert!(note.contains("nueva"), "note: {note}");
}

#[test]
fn dry_run_update_topic_uses_channel_name_and_spanish_copy() {
    let plan = make_plan(vec![ActionKind::UpdateTopic {
        channel_id: "1505340602810765419".to_owned(),
        old_topic: None,
        new_topic: "Reglas oficiales que todos los miembros deben seguir.".to_owned(),
    }]);
    let structure = GuildStructure {
        guild_id: "guild123".to_owned(),
        guild_name: "Damballa".to_owned(),
        owner_id: "owner".to_owned(),
        bot_id: "bot".to_owned(),
        roles: vec![],
        categories: vec![],
        channels: vec![Channel {
            id: "1505340602810765419".to_owned(),
            name: "reglas".to_owned(),
            channel_type: ChannelType::GuildText,
            position: 0,
            parent_id: None,
            topic: None,
            permission_overwrites: vec![],
        }],
    };

    let result = dry_run_plan_with_structure(&plan, &structure);
    let note = &result.actions[0].note;

    assert!(note.contains("#reglas"), "note: {note}");
    assert!(!note.contains("1505340602810765419"), "note: {note}");
    assert!(!note.contains("Would"), "note: {note}");
    assert!(!note.contains("Reversible"), "note: {note}");
}

#[test]
fn dry_run_refreshes_stale_stored_notes() {
    let mut plan = make_plan(vec![ActionKind::UpdateTopic {
        channel_id: "1505340602810765419".to_owned(),
        old_topic: None,
        new_topic: "Reglas oficiales que todos los miembros deben seguir.".to_owned(),
    }]);
    plan.actions[0].dry_run_note =
        Some("Would update topic of channel 1505340602810765419 from (none).".to_owned());
    let structure = GuildStructure {
        guild_id: "guild123".to_owned(),
        guild_name: "Damballa".to_owned(),
        owner_id: "owner".to_owned(),
        bot_id: "bot".to_owned(),
        roles: vec![],
        categories: vec![],
        channels: vec![Channel {
            id: "1505340602810765419".to_owned(),
            name: "reglas".to_owned(),
            channel_type: ChannelType::GuildText,
            position: 0,
            parent_id: None,
            topic: None,
            permission_overwrites: vec![],
        }],
    };

    let result = dry_run_plan_with_structure(&plan, &structure);
    let note = &result.actions[0].note;

    assert!(note.contains("#reglas"), "note: {note}");
    assert!(!note.contains("Would"), "note: {note}");
    assert!(!note.contains("1505340602810765419"), "note: {note}");
}

#[test]
fn dry_run_action_ids_match_planned_action_ids() {
    let plan = make_plan(vec![
        ActionKind::CreateCategory {
            name: "CAT".to_owned(),
            position: None,
        },
        ActionKind::CreateRole {
            name: "Rol".to_owned(),
            permissions: 0,
            color: 0,
            hoist: false,
            mentionable: false,
        },
    ]);
    let planned_ids: Vec<Uuid> = plan.actions.iter().map(|a| a.id).collect();
    let result = dry_run_plan(&plan);
    let dry_run_ids: Vec<Uuid> = result.actions.iter().map(|a| a.id).collect();
    assert_eq!(planned_ids, dry_run_ids);
}

// ─── Plan model ──────────────────────────────────────────────────────────────

#[test]
fn new_plan_starts_as_draft() {
    let plan = Plan::new("guild1", None);
    assert_eq!(plan.status, PlanStatus::Draft);
    assert!(plan.actions.is_empty());
}

#[test]
fn plan_is_non_empty_only_with_actions() {
    let empty = Plan::new("g", None);
    assert!(!empty.is_non_empty());

    let with_action = make_plan(vec![ActionKind::CreateCategory {
        name: "X".to_owned(),
        position: None,
    }]);
    assert!(with_action.is_non_empty());
}

#[test]
fn plan_detects_sensitive_actions() {
    let plan = make_plan(vec![ActionKind::CreateRole {
        name: "Mod".to_owned(),
        permissions: 16, // MANAGE_CHANNELS
        color: 0,
        hoist: false,
        mentionable: false,
    }]);
    assert!(plan.has_sensitive_actions());

    let safe = make_plan(vec![ActionKind::CreateCategory {
        name: "INFO".to_owned(),
        position: None,
    }]);
    assert!(!safe.has_sensitive_actions());
}
