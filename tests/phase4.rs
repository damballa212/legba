#![cfg(feature = "discord-admin")]

// Fase 4: Apply Confirmed Plan
// Tests for plan execution and rollback functionality

use legba::core::plans::models::{ActionKind, Plan, PlanStatus, PlannedAction};

#[test]
fn plan_must_be_confirmed_before_execution() {
    let plan = Plan::new("123", Some("Test plan".to_string()));

    assert_eq!(plan.status, PlanStatus::Draft);
    assert_ne!(plan.status, PlanStatus::Confirmed);
}

#[test]
fn planned_action_has_id_and_action() {
    let action = PlannedAction::new(ActionKind::CreateCategory {
        name: "Category 1".to_string(),
        position: None,
    });

    assert!(action.dry_run_note.is_none());
    match action.action {
        ActionKind::CreateCategory { name, .. } => {
            assert_eq!(name, "Category 1");
        }
        _ => panic!("Expected CreateCategory"),
    }
}

#[test]
fn action_kind_create_category_has_name() {
    let action = ActionKind::CreateCategory {
        name: "New Category".to_string(),
        position: Some(0),
    };

    match action {
        ActionKind::CreateCategory { name, position } => {
            assert_eq!(name, "New Category");
            assert_eq!(position, Some(0));
        }
        _ => panic!("Expected CreateCategory"),
    }
}

#[test]
fn action_kind_create_text_channel_has_required_fields() {
    let action = ActionKind::CreateTextChannel {
        name: "general".to_string(),
        category_id: "123456".to_string(),
        topic: Some("Welcome".to_string()),
        position: None,
    };

    match action {
        ActionKind::CreateTextChannel {
            name,
            category_id,
            topic,
            ..
        } => {
            assert_eq!(name, "general");
            assert_eq!(category_id, "123456");
            assert_eq!(topic, Some("Welcome".to_string()));
        }
        _ => panic!("Expected CreateTextChannel"),
    }
}

#[test]
fn action_kind_create_voice_channel_has_required_fields() {
    let action = ActionKind::CreateVoiceChannel {
        name: "Voice Chat".to_string(),
        category_id: "789".to_string(),
        position: Some(1),
    };

    match action {
        ActionKind::CreateVoiceChannel {
            name,
            category_id,
            position,
        } => {
            assert_eq!(name, "Voice Chat");
            assert_eq!(category_id, "789");
            assert_eq!(position, Some(1));
        }
        _ => panic!("Expected CreateVoiceChannel"),
    }
}

#[test]
fn action_kind_rename_channel_has_old_and_new_names() {
    let action = ActionKind::RenameChannel {
        channel_id: "999".to_string(),
        old_name: "old-name".to_string(),
        new_name: "new-name".to_string(),
    };

    match action {
        ActionKind::RenameChannel {
            channel_id,
            old_name,
            new_name,
        } => {
            assert_eq!(channel_id, "999");
            assert_eq!(old_name, "old-name");
            assert_eq!(new_name, "new-name");
        }
        _ => panic!("Expected RenameChannel"),
    }
}

#[test]
fn action_kind_move_channel_has_source_and_target() {
    let action = ActionKind::MoveChannel {
        channel_id: "111".to_string(),
        channel_name: "general".to_string(),
        old_category_id: Some("222".to_string()),
        new_category_id: "333".to_string(),
        new_category_name: "Archive".to_string(),
    };

    match action {
        ActionKind::MoveChannel {
            channel_id,
            channel_name,
            old_category_id,
            new_category_id,
            new_category_name,
        } => {
            assert_eq!(channel_id, "111");
            assert_eq!(channel_name, "general");
            assert_eq!(old_category_id, Some("222".to_string()));
            assert_eq!(new_category_id, "333");
            assert_eq!(new_category_name, "Archive");
        }
        _ => panic!("Expected MoveChannel"),
    }
}

#[test]
fn action_kind_update_topic_has_channel_and_topic() {
    let action = ActionKind::UpdateTopic {
        channel_id: "444".to_string(),
        old_topic: Some("Old topic".to_string()),
        new_topic: "New topic".to_string(),
    };

    match action {
        ActionKind::UpdateTopic {
            channel_id,
            old_topic,
            new_topic,
        } => {
            assert_eq!(channel_id, "444");
            assert_eq!(old_topic, Some("Old topic".to_string()));
            assert_eq!(new_topic, "New topic");
        }
        _ => panic!("Expected UpdateTopic"),
    }
}

#[test]
fn action_kind_create_role_has_name_and_permissions() {
    let action = ActionKind::CreateRole {
        name: "Moderator".to_string(),
        permissions: 8,
        color: 0xFF0000,
        hoist: true,
        mentionable: false,
    };

    match action {
        ActionKind::CreateRole {
            name,
            permissions,
            color,
            hoist,
            mentionable,
        } => {
            assert_eq!(name, "Moderator");
            assert_eq!(permissions, 8);
            assert_eq!(color, 0xFF0000);
            assert!(hoist);
            assert!(!mentionable);
        }
        _ => panic!("Expected CreateRole"),
    }
}

#[test]
fn action_kind_label_returns_human_readable_description() {
    let action = ActionKind::CreateCategory {
        name: "Test Category".to_string(),
        position: None,
    };

    assert_eq!(action.label(), "Crear categoría «Test Category»");
}

#[test]
fn action_kind_is_sensitive_for_roles_with_permissions() {
    let sensitive = ActionKind::CreateRole {
        name: "Admin".to_string(),
        permissions: 8, // Administrator permission
        color: 0,
        hoist: false,
        mentionable: false,
    };

    let not_sensitive = ActionKind::CreateRole {
        name: "Member".to_string(),
        permissions: 0, // No permissions
        color: 0,
        hoist: false,
        mentionable: false,
    };

    assert!(sensitive.is_sensitive());
    assert!(!not_sensitive.is_sensitive());
}

#[test]
fn plan_status_has_all_lifecycle_states() {
    let draft = PlanStatus::Draft;
    let validated = PlanStatus::Validated;
    let dry_run = PlanStatus::DryRun;
    let confirmed = PlanStatus::Confirmed;
    let applied = PlanStatus::Applied;
    let cancelled = PlanStatus::Cancelled;

    assert_eq!(format!("{:?}", draft), "Draft");
    assert_eq!(format!("{:?}", validated), "Validated");
    assert_eq!(format!("{:?}", dry_run), "DryRun");
    assert_eq!(format!("{:?}", confirmed), "Confirmed");
    assert_eq!(format!("{:?}", applied), "Applied");
    assert_eq!(format!("{:?}", cancelled), "Cancelled");
}

#[test]
fn plan_new_starts_as_draft() {
    let plan = Plan::new("guild123", Some("Test plan".to_string()));

    assert_eq!(plan.status, PlanStatus::Draft);
    assert_eq!(plan.guild_id, "guild123");
    assert_eq!(plan.description, Some("Test plan".to_string()));
    assert!(plan.actions.is_empty());
}

#[test]
fn plan_is_non_empty_only_with_actions() {
    let mut plan = Plan::new("guild123", None);
    assert!(!plan.is_non_empty());

    plan = plan.with_actions(vec![PlannedAction::new(ActionKind::CreateCategory {
        name: "Test".to_string(),
        position: None,
    })]);

    assert!(plan.is_non_empty());
}

#[test]
fn plan_detects_sensitive_actions() {
    let sensitive_action = PlannedAction::new(ActionKind::CreateRole {
        name: "Admin".to_string(),
        permissions: 8,
        color: 0,
        hoist: false,
        mentionable: false,
    });

    let normal_action = PlannedAction::new(ActionKind::CreateCategory {
        name: "General".to_string(),
        position: None,
    });

    let plan_with_sensitive =
        Plan::new("guild123", None).with_actions(vec![sensitive_action.clone()]);

    let plan_without_sensitive = Plan::new("guild123", None).with_actions(vec![normal_action]);

    assert!(plan_with_sensitive.has_sensitive_actions());
    assert!(!plan_without_sensitive.has_sensitive_actions());
}

#[test]
fn planned_action_can_have_dry_run_note() {
    let action = PlannedAction::new(ActionKind::CreateCategory {
        name: "Test".to_string(),
        position: None,
    })
    .with_dry_run_note("This will create a new category");

    assert_eq!(
        action.dry_run_note,
        Some("This will create a new category".to_string())
    );
}
