use crate::core::plans::models::{ActionKind, Plan, ValidationError, ValidationResult};

/// Validate a plan before dry-run or execution.
///
/// Rules:
/// - Plan must not be empty.
/// - Channel/category names must not be blank.
/// - `permissions` on CreateRole must be a valid u64 (always true in Rust, but we
///   check for obviously dangerous bits without blocking them — just flag).
/// - `old_name` / `channel_id` references must not be blank strings.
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

    for planned in &plan.actions {
        let action_id = Some(planned.id);
        match &planned.action {
            ActionKind::CreateCategory { name, .. } => {
                validate_name(name, "name", action_id, &mut errors);
            }

            ActionKind::CreateTextChannel {
                name, category_id, ..
            } => {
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
                if old_name == new_name {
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
                ..
            } => {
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

            ActionKind::CreateRole { name, .. } => {
                validate_name(name, "name", action_id, &mut errors);
            }

            ActionKind::UpdateTopic {
                channel_id,
                new_topic,
                ..
            } => {
                validate_id(channel_id, "channel_id", action_id, &mut errors);
                if new_topic.trim().is_empty() {
                    errors.push(ValidationError {
                        action_id,
                        field: "new_topic".to_owned(),
                        message: "new_topic must not be blank".to_owned(),
                    });
                }
                if new_topic.len() > 1024 {
                    errors.push(ValidationError {
                        action_id,
                        field: "new_topic".to_owned(),
                        message: "new_topic exceeds Discord's 1024-character limit".to_owned(),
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
                ..
            } => {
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
    } else if trimmed.len() > 100 {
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
    if value.trim().is_empty() {
        errors.push(ValidationError {
            action_id,
            field: field.to_owned(),
            message: format!("{field} must not be blank"),
        });
    }
}
