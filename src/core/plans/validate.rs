use crate::core::plans::models::{ActionKind, Plan, ValidationError, ValidationResult};

/// Validate a plan before dry-run or execution.
pub fn validate_plan(plan: &Plan) -> ValidationResult {
    let mut errors: Vec<ValidationError> = Vec::new();

    if plan.actions.is_empty() {
        errors.push(ValidationError {
            action_id: None,
            field: "actions".to_owned(),
            message: "Plan must contain at least one action".to_owned(),
        });
        return ValidationResult::with_errors(errors);
    }

    validate_id(&plan.guild_id, "guild_id", None, &mut errors);
    let mut ids = std::collections::HashSet::new();
    for planned in &plan.actions {
        let action_id = Some(planned.id);
        if planned.id.is_nil() || !ids.insert(planned.id) {
            errors.push(ValidationError {
                action_id,
                field: "id".into(),
                message: "Action IDs must be nonzero and unique".into(),
            });
        }
        match &planned.action {
            ActionKind::CreateCategory {
                position: Some(position),
                ..
            }
            | ActionKind::CreateTextChannel {
                position: Some(position),
                ..
            }
            | ActionKind::CreateVoiceChannel {
                position: Some(position),
                ..
            } if *position < 0 => {
                errors.push(ValidationError {
                    action_id,
                    field: "position".into(),
                    message: "Position cannot be negative".into(),
                });
            }
            _ => {}
        }
        match &planned.action {
            ActionKind::CreateCategory { name, .. } => {
                validate_name(name, "name", action_id, &mut errors);
            }

            ActionKind::CreateTextChannel {
                name,
                category_id,
                topic,
                ..
            } => {
                if let Some(topic) = topic {
                    validate_topic(topic, "topic", action_id, &mut errors);
                }
                validate_name(name, "name", action_id, &mut errors);
                validate_id(category_id, "category_id", action_id, &mut errors);
            }

            ActionKind::CreateVoiceChannel {
                name, category_id, ..
            } => {
                validate_name(name, "name", action_id, &mut errors);
                validate_id(category_id, "category_id", action_id, &mut errors);
            }

            ActionKind::RenameChannel {
                channel_id,
                old_name,
                new_name,
            } => {
                validate_id(channel_id, "channel_id", action_id, &mut errors);
                validate_name(old_name, "old_name", action_id, &mut errors);
                validate_name(new_name, "new_name", action_id, &mut errors);
                if old_name.trim() == new_name.trim() {
                    errors.push(ValidationError {
                        action_id,
                        field: "new_name".to_owned(),
                        message: "new_name must differ from old_name".to_owned(),
                    });
                }
            }

            ActionKind::MoveChannel {
                channel_id,
                new_category_id,
                old_category_id,
                channel_name,
                new_category_name,
            } => {
                validate_name(channel_name, "channel_name", action_id, &mut errors);
                validate_name(
                    new_category_name,
                    "new_category_name",
                    action_id,
                    &mut errors,
                );
                if let Some(old) = old_category_id {
                    validate_id(old, "old_category_id", action_id, &mut errors);
                }
                if channel_id == new_category_id || old_category_id.as_ref() == Some(channel_id) {
                    errors.push(ValidationError {
                        action_id,
                        field: "channel_id".into(),
                        message: "A channel cannot be its own parent".into(),
                    });
                }
                validate_id(channel_id, "channel_id", action_id, &mut errors);
                validate_id(new_category_id, "new_category_id", action_id, &mut errors);
                if old_category_id.as_deref() == Some(new_category_id.as_str()) {
                    errors.push(ValidationError {
                        action_id,
                        field: "new_category_id".to_owned(),
                        message: "new_category_id must differ from old_category_id".to_owned(),
                    });
                }
            }

            ActionKind::CreateRole { name, color, .. } => {
                if *color > 0xff_ffff {
                    errors.push(ValidationError {
                        action_id,
                        field: "color".into(),
                        message: "Color must be a 24-bit RGB value".into(),
                    });
                }
                validate_name(name, "name", action_id, &mut errors);
            }

            ActionKind::UpdateTopic {
                channel_id,
                new_topic,
                old_topic,
            } => {
                validate_id(channel_id, "channel_id", action_id, &mut errors);
                validate_topic(new_topic, "new_topic", action_id, &mut errors);
                if old_topic.as_ref() == Some(new_topic) {
                    errors.push(ValidationError {
                        action_id,
                        field: "new_topic".into(),
                        message: "The topic must change".into(),
                    });
                }
            }

            ActionKind::ModifyRolePermissions {
                role_id,
                role_name,
                old_permissions,
                new_permissions,
            } => {
                validate_id(role_id, "role_id", action_id, &mut errors);
                validate_name(role_name, "role_name", action_id, &mut errors);
                if old_permissions == new_permissions {
                    errors.push(ValidationError {
                        action_id,
                        field: "new_permissions".to_owned(),
                        message: "new_permissions must differ from old_permissions".to_owned(),
                    });
                }
            }

            ActionKind::SetChannelPermissions {
                channel_id,
                overwrite_id,
                overwrite_type,
                channel_name,
                overwrite_name,
                allow,
                deny,
            } => {
                validate_name(channel_name, "channel_name", action_id, &mut errors);
                validate_name(overwrite_name, "overwrite_name", action_id, &mut errors);
                if allow & deny != 0 {
                    errors.push(ValidationError {
                        action_id,
                        field: "deny".into(),
                        message: "A permission cannot be both allowed and denied".into(),
                    });
                }
                validate_id(channel_id, "channel_id", action_id, &mut errors);
                validate_id(overwrite_id, "overwrite_id", action_id, &mut errors);
                if *overwrite_type > 1 {
                    errors.push(ValidationError {
                        action_id,
                        field: "overwrite_type".to_owned(),
                        message: "overwrite_type must be 0 (role) or 1 (member)".to_owned(),
                    });
                }
            }
        }
    }

    ValidationResult::with_errors(errors)
}

fn validate_name(
    value: &str,
    field: &str,
    action_id: Option<uuid::Uuid>,
    errors: &mut Vec<ValidationError>,
) {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        errors.push(ValidationError {
            action_id,
            field: field.to_owned(),
            message: format!("{field} must not be blank"),
        });
    } else if value.chars().count() > 100 {
        errors.push(ValidationError {
            action_id,
            field: field.to_owned(),
            message: format!("{field} exceeds Discord's 100-character channel/role name limit"),
        });
    }
}

fn validate_id(
    value: &str,
    field: &str,
    action_id: Option<uuid::Uuid>,
    errors: &mut Vec<ValidationError>,
) {
    if value.is_empty()
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || value.to_ascii_lowercase().starts_with("placeholder")
        || value.eq_ignore_ascii_case("id")
        || value.eq_ignore_ascii_case("null")
        || (value.bytes().all(|b| b.is_ascii_digit())
            && (value.starts_with('0') || value.parse::<u64>().is_err()))
    {
        errors.push(ValidationError {
            action_id,
            field: field.to_owned(),
            message: format!("{field} must identify an existing resource"),
        });
    }
}

fn validate_topic(
    value: &str,
    field: &str,
    action_id: Option<uuid::Uuid>,
    errors: &mut Vec<ValidationError>,
) {
    if value.trim().is_empty() || value.chars().count() > 1024 {
        errors.push(ValidationError {
            action_id,
            field: field.into(),
            message: format!("{field} must contain 1 to 1024 characters and cannot be blank"),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::plans::PlannedAction;

    #[test]
    fn rejects_conflicting_permissions_and_duplicate_ids() {
        let action = PlannedAction::new(ActionKind::SetChannelPermissions {
            channel_id: "2".into(),
            channel_name: "chat".into(),
            overwrite_id: "3".into(),
            overwrite_name: "staff".into(),
            overwrite_type: 0,
            allow: 8,
            deny: 12,
        });
        let plan = Plan::new("1", None).with_actions(vec![action.clone(), action]);
        let result = validate_plan(&plan);
        for field in ["deny", "id"] {
            assert!(result.errors.iter().any(|error| error.field == field));
        }
    }

    #[test]
    fn rejects_unresolved_references_and_invalid_channel_settings() {
        let action = PlannedAction::new(ActionKind::CreateTextChannel {
            name: "chat".into(),
            category_id: "PLACEHOLDER_CATEGORY_ID".into(),
            topic: Some("x".repeat(1025)),
            position: Some(-1),
        });
        let plan = Plan::new("1", None).with_actions(vec![action]);
        let result = validate_plan(&plan);
        for field in ["category_id", "topic", "position"] {
            assert!(result.errors.iter().any(|error| error.field == field));
        }
    }
}
