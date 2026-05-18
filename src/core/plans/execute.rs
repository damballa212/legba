use serde::{Deserialize, Serialize};
use tracing::{debug, error, info, instrument, warn};
use uuid::Uuid;

use crate::core::{
    discord::DiscordClient,
    errors::{AppError, AppResult},
    plans::{ActionKind, Plan, PlanStatus, PlannedAction},
};

/// Result of executing a single action
#[derive(Debug, Clone)]
pub struct ActionResult {
    pub action_id: Uuid,
    pub success: bool,
    pub resource_id: Option<String>,
    pub error_message: Option<String>,
}

/// Result of executing a complete plan
#[derive(Debug, Clone)]
pub struct ExecutionResult {
    pub plan_id: Uuid,
    pub guild_id: String,
    pub success: bool,
    pub actions_executed: usize,
    pub actions_failed: usize,
    pub action_results: Vec<ActionResult>,
    pub rollback_data: Option<RollbackData>,
}

#[derive(Debug, Clone)]
pub struct RollbackActionResult {
    pub action_id: Uuid,
    pub resource_id: String,
    pub success: bool,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RollbackExecutionResult {
    pub plan_id: Uuid,
    pub success: bool,
    pub actions_rolled_back: usize,
    pub actions_failed: usize,
    pub action_results: Vec<RollbackActionResult>,
}

/// Data needed to rollback a plan
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RollbackData {
    pub plan_id: Uuid,
    pub actions: Vec<RollbackAction>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RollbackAction {
    pub action_id: Uuid,
    pub resource_id: String,
    pub rollback_type: RollbackType,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RollbackType {
    /// Delete a created resource
    DeleteChannel,
    DeleteRole,
    /// Restore original name
    RestoreName {
        original_name: String,
    },
    /// Restore original category
    RestoreCategory {
        original_category_id: Option<String>,
    },
    /// Restore original topic
    RestoreTopic {
        original_topic: Option<String>,
    },
    /// Restore original role permissions
    RestorePermissions {
        original_permissions: u64,
    },
    /// Delete a channel permission overwrite (rollback of SetChannelPermissions)
    DeleteChannelPermissions,
}

/// Execute a confirmed plan
#[instrument(skip(discord), name = "plans.execute")]
pub async fn execute_plan(plan: &Plan, discord: &DiscordClient) -> AppResult<ExecutionResult> {
    info!(
        plan_id = %plan.id,
        guild_id = %plan.guild_id,
        actions = plan.actions.len(),
        "executing plan"
    );

    // Verify plan is confirmed
    if plan.status != PlanStatus::Confirmed {
        return Err(AppError::PlanNotConfirmed(plan.id));
    }

    let mut action_results = Vec::new();
    let mut rollback_actions = Vec::new();
    let mut actions_executed = 0;
    let mut actions_failed = 0;

    for planned_action in &plan.actions {
        debug!(
            action_id = %planned_action.id,
            action = ?planned_action.action,
            "executing action"
        );

        match execute_action(&plan.guild_id, planned_action, discord).await {
            Ok(result) => {
                actions_executed += 1;

                // Store rollback data if resource was created
                if let Some(resource_id) = &result.resource_id
                    && let Some(rollback) = create_rollback_action(planned_action, resource_id)
                {
                    rollback_actions.push(rollback);
                }

                action_results.push(result);
            }
            Err(e) => {
                actions_failed += 1;
                error!(
                    action_id = %planned_action.id,
                    error = %e,
                    "action failed"
                );

                action_results.push(ActionResult {
                    action_id: planned_action.id,
                    success: false,
                    resource_id: None,
                    error_message: Some(e.to_string()),
                });

                // Stop execution on first failure
                warn!("stopping plan execution due to failure");
                break;
            }
        }
    }

    let success = actions_failed == 0;
    let rollback_data = if !rollback_actions.is_empty() {
        Some(RollbackData {
            plan_id: plan.id,
            actions: rollback_actions,
        })
    } else {
        None
    };

    info!(
        plan_id = %plan.id,
        success,
        actions_executed,
        actions_failed,
        "plan execution completed"
    );

    Ok(ExecutionResult {
        plan_id: plan.id,
        guild_id: plan.guild_id.clone(),
        success,
        actions_executed,
        actions_failed,
        action_results,
        rollback_data,
    })
}

/// Execute a single action
async fn execute_action(
    guild_id: &str,
    planned_action: &PlannedAction,
    discord: &DiscordClient,
) -> AppResult<ActionResult> {
    let resource_id = match &planned_action.action {
        ActionKind::CreateCategory { name, position } => {
            let id = discord.create_category(guild_id, name, *position).await?;
            Some(id)
        }
        ActionKind::CreateTextChannel {
            name,
            category_id,
            topic,
            position,
        } => {
            let id = discord
                .create_text_channel(guild_id, name, category_id, topic.as_deref(), *position)
                .await?;
            Some(id)
        }
        ActionKind::CreateVoiceChannel {
            name,
            category_id,
            position,
        } => {
            let id = discord
                .create_voice_channel(guild_id, name, category_id, *position)
                .await?;
            Some(id)
        }
        ActionKind::RenameChannel {
            channel_id,
            new_name,
            ..
        } => {
            discord.rename_channel(channel_id, new_name).await?;
            Some(channel_id.clone())
        }
        ActionKind::MoveChannel {
            channel_id,
            new_category_id,
            ..
        } => {
            discord.move_channel(channel_id, new_category_id).await?;
            Some(channel_id.clone())
        }
        ActionKind::CreateRole {
            name,
            permissions,
            color,
            hoist,
            mentionable,
        } => {
            let id = discord
                .create_role(guild_id, name, *permissions, *color, *hoist, *mentionable)
                .await?;
            Some(id)
        }
        ActionKind::UpdateTopic {
            channel_id,
            new_topic,
            ..
        } => {
            discord.update_topic(channel_id, new_topic).await?;
            Some(channel_id.clone())
        }
        ActionKind::ModifyRolePermissions {
            role_id,
            new_permissions,
            ..
        } => {
            discord
                .modify_role_permissions(guild_id, role_id, *new_permissions)
                .await?;
            Some(role_id.clone())
        }
        ActionKind::SetChannelPermissions {
            channel_id,
            overwrite_id,
            overwrite_type,
            allow,
            deny,
            ..
        } => {
            discord
                .set_channel_permissions(channel_id, overwrite_id, *overwrite_type, *allow, *deny)
                .await?;
            // resource_id encodes "channel_id/overwrite_id" for rollback
            Some(format!("{channel_id}/{overwrite_id}"))
        }
    };

    Ok(ActionResult {
        action_id: planned_action.id,
        success: true,
        resource_id,
        error_message: None,
    })
}

/// Create rollback action for a planned action
fn create_rollback_action(
    planned_action: &PlannedAction,
    resource_id: &str,
) -> Option<RollbackAction> {
    let rollback_type = match &planned_action.action {
        ActionKind::CreateCategory { .. } => RollbackType::DeleteChannel,
        ActionKind::CreateTextChannel { .. } => RollbackType::DeleteChannel,
        ActionKind::CreateVoiceChannel { .. } => RollbackType::DeleteChannel,
        ActionKind::CreateRole { .. } => RollbackType::DeleteRole,
        ActionKind::RenameChannel { old_name, .. } => RollbackType::RestoreName {
            original_name: old_name.clone(),
        },
        ActionKind::MoveChannel {
            old_category_id, ..
        } => RollbackType::RestoreCategory {
            original_category_id: old_category_id.clone(),
        },
        ActionKind::UpdateTopic { old_topic, .. } => RollbackType::RestoreTopic {
            original_topic: old_topic.clone(),
        },
        ActionKind::ModifyRolePermissions {
            old_permissions, ..
        } => RollbackType::RestorePermissions {
            original_permissions: *old_permissions,
        },
        ActionKind::SetChannelPermissions { .. } => RollbackType::DeleteChannelPermissions,
    };

    Some(RollbackAction {
        action_id: planned_action.id,
        resource_id: resource_id.to_owned(),
        rollback_type,
    })
}

/// Rollback a plan execution
#[instrument(skip(discord), name = "plans.rollback")]
pub async fn rollback_plan(
    guild_id: &str,
    rollback_data: &RollbackData,
    discord: &DiscordClient,
) -> AppResult<RollbackExecutionResult> {
    info!(
        plan_id = %rollback_data.plan_id,
        actions = rollback_data.actions.len(),
        "rolling back plan"
    );

    let mut action_results = Vec::new();
    let mut actions_rolled_back = 0;
    let mut actions_failed = 0;

    // Execute rollback actions in reverse order
    for rollback_action in rollback_data.actions.iter().rev() {
        debug!(
            action_id = %rollback_action.action_id,
            resource_id = %rollback_action.resource_id,
            rollback_type = ?rollback_action.rollback_type,
            "executing rollback action"
        );

        let result = match &rollback_action.rollback_type {
            RollbackType::DeleteChannel => {
                discord.delete_channel(&rollback_action.resource_id).await
            }
            RollbackType::DeleteRole => {
                discord
                    .delete_role(guild_id, &rollback_action.resource_id)
                    .await
            }
            RollbackType::RestoreName { original_name } => {
                discord
                    .rename_channel(&rollback_action.resource_id, original_name)
                    .await
            }
            RollbackType::RestoreCategory {
                original_category_id,
            } => {
                if let Some(category_id) = original_category_id {
                    discord
                        .move_channel(&rollback_action.resource_id, category_id)
                        .await
                } else {
                    Err(AppError::Validation(
                        "cannot rollback channel move without original category id".to_owned(),
                    ))
                }
            }
            RollbackType::RestoreTopic { original_topic } => {
                let topic = original_topic.as_deref().unwrap_or("");
                discord
                    .update_topic(&rollback_action.resource_id, topic)
                    .await
            }
            RollbackType::RestorePermissions {
                original_permissions,
            } => {
                discord
                    .modify_role_permissions(
                        guild_id,
                        &rollback_action.resource_id,
                        *original_permissions,
                    )
                    .await
            }
            RollbackType::DeleteChannelPermissions => {
                // resource_id is "channel_id/overwrite_id"
                let parts: Vec<&str> = rollback_action.resource_id.splitn(2, '/').collect();
                if parts.len() == 2 {
                    discord.delete_channel_permissions(parts[0], parts[1]).await
                } else {
                    Err(AppError::Validation(
                        "invalid resource_id for DeleteChannelPermissions rollback".to_owned(),
                    ))
                }
            }
        };

        match result {
            Ok(()) => {
                actions_rolled_back += 1;
                action_results.push(RollbackActionResult {
                    action_id: rollback_action.action_id,
                    resource_id: rollback_action.resource_id.clone(),
                    success: true,
                    error_message: None,
                });
            }
            Err(e) => {
                actions_failed += 1;
                let error_message = e.to_string();
                warn!(
                    resource_id = %rollback_action.resource_id,
                    error = %error_message,
                    "rollback action failed"
                );
                action_results.push(RollbackActionResult {
                    action_id: rollback_action.action_id,
                    resource_id: rollback_action.resource_id.clone(),
                    success: false,
                    error_message: Some(error_message),
                });
            }
        }
    }

    let success = actions_failed == 0;

    if success {
        info!(plan_id = %rollback_data.plan_id, "rollback completed");
    } else {
        warn!(
            plan_id = %rollback_data.plan_id,
            actions_rolled_back,
            actions_failed,
            "rollback completed with failures"
        );
    }

    Ok(RollbackExecutionResult {
        plan_id: rollback_data.plan_id,
        success,
        actions_rolled_back,
        actions_failed,
        action_results,
    })
}
