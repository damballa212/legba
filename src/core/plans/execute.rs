use serde::{Deserialize, Serialize};
use tracing::{debug, error, info, instrument, warn};
use uuid::Uuid;

use crate::core::{
    discord::{ChannelType, DiscordClient, Role, actions::PlanChannel},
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
    RestoreChannelPermissions {
        overwrite_type: u8,
        allow: u64,
        deny: u64,
    },
    /// Remove an overwrite that did not exist before the action.
    DeleteChannelPermissions,
}

impl RollbackAction {
    pub(super) fn matches_action(&self, planned: &PlannedAction) -> bool {
        use ActionKind::*;
        use RollbackType::*;

        if self.action_id != planned.id {
            return false;
        }
        let id = &self.resource_id;
        match (&planned.action, &self.rollback_type) {
            (
                CreateCategory { .. } | CreateTextChannel { .. } | CreateVoiceChannel { .. },
                DeleteChannel,
            )
            | (CreateRole { .. }, DeleteRole) => check_id(id).is_ok(),
            (RenameChannel { channel_id, .. }, RestoreName { .. })
            | (UpdateTopic { channel_id, .. }, RestoreTopic { .. }) => id == channel_id,
            (
                MoveChannel {
                    channel_id,
                    old_category_id,
                    ..
                },
                RestoreCategory {
                    original_category_id,
                },
            ) => id == channel_id && original_category_id == old_category_id,
            (
                ModifyRolePermissions {
                    role_id,
                    old_permissions,
                    ..
                },
                RestorePermissions {
                    original_permissions,
                },
            ) => id == role_id && original_permissions == old_permissions,
            (
                SetChannelPermissions {
                    channel_id,
                    overwrite_id,
                    ..
                },
                DeleteChannelPermissions,
            ) => id == &format!("{channel_id}/{overwrite_id}"),
            _ => false,
        }
    }
}

/// Execute a confirmed plan
#[instrument(skip_all, name = "plans.execute")]
pub async fn execute_plan(plan: &Plan, discord: &DiscordClient) -> AppResult<ExecutionResult> {
    info!(actions = plan.actions.len(), "executing plan");

    // Verify plan is confirmed
    if plan.status != PlanStatus::Confirmed || !super::validate_plan(plan).valid {
        return Err(AppError::PlanNotConfirmed(plan.id));
    }

    let mut action_results = Vec::new();
    let mut rollback_actions = Vec::new();
    let mut actions_executed = 0;
    let mut actions_failed = 0;

    for planned_action in &plan.actions {
        debug!("executing action");

        match execute_action(&plan.guild_id, planned_action, discord).await {
            Ok(rollback) => {
                actions_executed += 1;
                action_results.push(ActionResult {
                    action_id: rollback.action_id,
                    success: true,
                    resource_id: Some(rollback.resource_id.clone()),
                    error_message: None,
                });
                rollback_actions.push(rollback);
            }
            Err(_) => {
                actions_failed += 1;
                error!("action failed");

                action_results.push(ActionResult {
                    action_id: planned_action.id,
                    success: false,
                    resource_id: None,
                    error_message: Some("Plan action failed.".to_owned()),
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
        success,
        actions_executed, actions_failed, "plan execution completed"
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

fn invalid_state() -> AppError {
    AppError::Validation("Missing or invalid Discord resource in this guild".into())
}

fn check_id(id: &str) -> AppResult<()> {
    if id.starts_with('0') || !id.bytes().all(|b| b.is_ascii_digit()) || id.parse::<u64>().is_err()
    {
        return Err(invalid_state());
    }
    Ok(())
}

fn channel<'a>(channels: &'a [PlanChannel], id: &str) -> AppResult<&'a PlanChannel> {
    check_id(id)?;
    channels
        .iter()
        .find(|c| c.id == id)
        .ok_or_else(invalid_state)
}

fn category(channels: &[PlanChannel], id: &str) -> AppResult<()> {
    if channel(channels, id)?.kind != ChannelType::GuildCategory {
        return Err(invalid_state());
    }
    Ok(())
}

async fn role(discord: &DiscordClient, guild: &str, id: &str) -> AppResult<Role> {
    check_id(id)?;
    discord
        .get_roles(guild)
        .await?
        .into_iter()
        .find(|r| r.id == id && id != guild && !r.managed)
        .ok_or_else(invalid_state)
}

fn bits(value: &str) -> AppResult<u64> {
    value.parse().map_err(|_| invalid_state())
}

async fn overwrite_state(
    discord: &DiscordClient,
    guild: &str,
    channel_id: &str,
    target: &str,
    kind: Option<u8>,
) -> AppResult<Option<RollbackType>> {
    check_id(target)?;
    let channels = discord.plan_channels(guild).await?;
    let entries = channel(&channels, channel_id)?
        .permission_overwrites
        .as_ref()
        .ok_or_else(invalid_state)?;
    let mut matching = entries.iter().filter(|entry| entry.id == target);
    let previous = matching.next();
    if matching.next().is_some()
        || previous.is_some_and(|entry| kind.is_some_and(|k| k != entry.overwrite_type))
    {
        return Err(invalid_state());
    }
    match kind.or_else(|| previous.map(|entry| entry.overwrite_type)) {
        Some(0) => {
            role(discord, guild, target).await?;
        }
        Some(1) => discord.check_member(guild, target).await?,
        _ => return Err(invalid_state()),
    }
    previous
        .map(|entry| {
            Ok(RollbackType::RestoreChannelPermissions {
                overwrite_type: entry.overwrite_type,
                allow: bits(&entry.allow)?,
                deny: bits(&entry.deny)?,
            })
        })
        .transpose()
}

/// Execute a single action
async fn execute_action(
    guild_id: &str,
    planned_action: &PlannedAction,
    discord: &DiscordClient,
) -> AppResult<RollbackAction> {
    check_id(guild_id)?;
    let (resource_id, rollback_type) = match &planned_action.action {
        ActionKind::CreateCategory { name, position } => {
            let channels = discord.plan_channels(guild_id).await?;
            let id = discord.create_category(guild_id, name, *position).await?;
            check_id(&id)?;
            if channels.iter().any(|item| item.id == id) {
                return Err(invalid_state());
            }
            (id, RollbackType::DeleteChannel)
        }
        ActionKind::CreateTextChannel {
            name,
            category_id,
            topic,
            position,
        } => {
            let channels = discord.plan_channels(guild_id).await?;
            category(&channels, category_id)?;
            let id = discord
                .create_text_channel(guild_id, name, category_id, topic.as_deref(), *position)
                .await?;
            check_id(&id)?;
            if channels.iter().any(|item| item.id == id) {
                return Err(invalid_state());
            }
            (id, RollbackType::DeleteChannel)
        }
        ActionKind::CreateVoiceChannel {
            name,
            category_id,
            position,
        } => {
            let channels = discord.plan_channels(guild_id).await?;
            category(&channels, category_id)?;
            let id = discord
                .create_voice_channel(guild_id, name, category_id, *position)
                .await?;
            check_id(&id)?;
            if channels.iter().any(|item| item.id == id) {
                return Err(invalid_state());
            }
            (id, RollbackType::DeleteChannel)
        }
        ActionKind::RenameChannel {
            channel_id,
            new_name,
            ..
        } => {
            let channels = discord.plan_channels(guild_id).await?;
            let original_name = channel(&channels, channel_id)?.name.clone();
            discord.rename_channel(channel_id, new_name).await?;
            (
                channel_id.clone(),
                RollbackType::RestoreName { original_name },
            )
        }
        ActionKind::MoveChannel {
            channel_id,
            old_category_id,
            new_category_id,
            ..
        } => {
            let channels = discord.plan_channels(guild_id).await?;
            category(&channels, new_category_id)?;
            let original_category_id = channel(&channels, channel_id)?.parent_id.clone();
            if &original_category_id != old_category_id {
                return Err(invalid_state());
            }
            if let Some(id) = &original_category_id {
                category(&channels, id)?;
            }
            discord.move_channel(channel_id, new_category_id).await?;
            (
                channel_id.clone(),
                RollbackType::RestoreCategory {
                    original_category_id,
                },
            )
        }
        ActionKind::CreateRole {
            name,
            permissions,
            color,
            hoist,
            mentionable,
        } => {
            let roles = discord.get_roles(guild_id).await?;
            let id = discord
                .create_role(guild_id, name, *permissions, *color, *hoist, *mentionable)
                .await?;
            check_id(&id)?;
            if roles.iter().any(|item| item.id == id) {
                return Err(invalid_state());
            }
            (id, RollbackType::DeleteRole)
        }
        ActionKind::UpdateTopic {
            channel_id,
            new_topic,
            ..
        } => {
            let channels = discord.plan_channels(guild_id).await?;
            let original_topic = channel(&channels, channel_id)?.topic.clone();
            discord.update_topic(channel_id, new_topic).await?;
            (
                channel_id.clone(),
                RollbackType::RestoreTopic { original_topic },
            )
        }
        ActionKind::ModifyRolePermissions {
            role_id,
            old_permissions,
            new_permissions,
            ..
        } => {
            let original_permissions = bits(&role(discord, guild_id, role_id).await?.permissions)?;
            if original_permissions != *old_permissions || new_permissions & !old_permissions != 0 {
                return Err(invalid_state());
            }
            discord
                .modify_role_permissions(guild_id, role_id, *new_permissions)
                .await?;
            (
                role_id.clone(),
                RollbackType::RestorePermissions {
                    original_permissions,
                },
            )
        }
        ActionKind::SetChannelPermissions {
            channel_id,
            overwrite_id,
            overwrite_type,
            allow,
            deny,
            ..
        } => {
            let undo = overwrite_state(
                discord,
                guild_id,
                channel_id,
                overwrite_id,
                Some(*overwrite_type),
            )
            .await?
            .unwrap_or(RollbackType::DeleteChannelPermissions);
            if *overwrite_type == 0 && undo != RollbackType::DeleteChannelPermissions {
                return Err(invalid_state());
            }
            discord
                .set_channel_permissions(channel_id, overwrite_id, *overwrite_type, *allow, *deny)
                .await?;
            // resource_id encodes "channel_id/overwrite_id" for rollback
            (format!("{channel_id}/{overwrite_id}"), undo)
        }
    };

    Ok(RollbackAction {
        action_id: planned_action.id,
        resource_id,
        rollback_type,
    })
}

async fn rollback_action(
    guild: &str,
    step: &RollbackAction,
    discord: &DiscordClient,
) -> AppResult<()> {
    check_id(guild)?;
    let id = step.resource_id.as_str();
    match &step.rollback_type {
        RollbackType::DeleteRole => {
            role(discord, guild, id).await?;
            discord.delete_role(guild, id).await
        }
        RollbackType::RestorePermissions {
            original_permissions,
        } => {
            role(discord, guild, id).await?;
            discord
                .modify_role_permissions(guild, id, *original_permissions)
                .await
        }
        RollbackType::RestoreChannelPermissions {
            overwrite_type,
            allow,
            deny,
        } => {
            let (channel_id, target) = id.split_once('/').ok_or_else(invalid_state)?;
            overwrite_state(discord, guild, channel_id, target, Some(*overwrite_type)).await?;
            discord
                .set_channel_permissions(channel_id, target, *overwrite_type, *allow, *deny)
                .await
        }
        RollbackType::DeleteChannelPermissions => {
            let (channel_id, target) = id.split_once('/').ok_or_else(invalid_state)?;
            overwrite_state(discord, guild, channel_id, target, None).await?;
            discord.delete_channel_permissions(channel_id, target).await
        }
        RollbackType::DeleteChannel => {
            channel(&discord.plan_channels(guild).await?, id)?;
            discord.delete_channel(id).await
        }
        RollbackType::RestoreName { original_name } => {
            channel(&discord.plan_channels(guild).await?, id)?;
            discord.rename_channel(id, original_name).await
        }
        RollbackType::RestoreCategory {
            original_category_id,
        } => {
            let channels = discord.plan_channels(guild).await?;
            channel(&channels, id)?;
            if let Some(parent) = original_category_id {
                category(&channels, parent)?;
            }
            discord
                .set_parent(id, original_category_id.as_deref())
                .await
        }
        RollbackType::RestoreTopic { original_topic } => {
            channel(&discord.plan_channels(guild).await?, id)?;
            discord.set_topic(id, original_topic.as_deref()).await
        }
    }
}

/// Rollback a plan execution
#[instrument(skip_all, name = "plans.rollback")]
pub async fn rollback_plan(
    guild_id: &str,
    rollback_data: &RollbackData,
    discord: &DiscordClient,
) -> AppResult<RollbackExecutionResult> {
    info!(actions = rollback_data.actions.len(), "rolling back plan");

    if rollback_data.actions.is_empty() {
        return Err(AppError::Validation("Empty rollback history".into()));
    }
    let mut action_results = Vec::new();
    let mut actions_rolled_back = 0;
    let mut actions_failed = 0;

    // Execute rollback actions in reverse order
    for step in rollback_data.actions.iter().rev() {
        debug!("executing rollback action");

        let result = rollback_action(guild_id, step, discord).await;

        match result {
            Ok(()) => {
                actions_rolled_back += 1;
                action_results.push(RollbackActionResult {
                    action_id: step.action_id,
                    resource_id: step.resource_id.clone(),
                    success: true,
                    error_message: None,
                });
            }
            Err(_) => {
                actions_failed += 1;
                warn!("rollback action failed");
                action_results.push(RollbackActionResult {
                    action_id: step.action_id,
                    resource_id: step.resource_id.clone(),
                    success: false,
                    error_message: Some("Rollback action failed.".to_owned()),
                });
            }
        }
    }

    let success = actions_failed == 0;

    if success {
        info!("rollback completed");
    } else {
        warn!(
            actions_rolled_back,
            actions_failed, "rollback completed with failures"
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_json, method, path},
    };

    const CHANNELS: &str = "/guilds/1/channels";
    const ROLES: &str = "/guilds/1/roles";

    fn confirmed(actions: Vec<ActionKind>) -> Plan {
        let mut plan = Plan::new("1", None)
            .with_actions(actions.into_iter().map(PlannedAction::new).collect());
        plan.status = PlanStatus::Confirmed;
        plan
    }

    async fn read(server: &MockServer, url: &str, data: Value, count: u64) {
        Mock::given(method("GET"))
            .and(path(url))
            .respond_with(ResponseTemplate::new(200).set_body_json(data))
            .expect(count)
            .mount(server)
            .await;
    }

    async fn write(server: &MockServer, verb: &str, url: &str, body: Value, status: u16) {
        Mock::given(method(verb))
            .and(path(url))
            .and(body_json(body))
            .respond_with(ResponseTemplate::new(status))
            .expect(1)
            .mount(server)
            .await;
    }

    fn rename() -> ActionKind {
        ActionKind::RenameChannel {
            channel_id: "2".into(),
            old_name: "stale".into(),
            new_name: "after".into(),
        }
    }

    #[tokio::test]
    async fn restores_live_fields_in_reverse_even_after_partial_failure() {
        let server = MockServer::start().await;
        let client = DiscordClient::mock(server.uri());
        let plan = confirmed(vec![
            rename(),
            ActionKind::MoveChannel {
                channel_id: "2".into(),
                channel_name: "after".into(),
                old_category_id: None,
                new_category_id: "3".into(),
                new_category_name: "parent".into(),
            },
            ActionKind::UpdateTopic {
                channel_id: "2".into(),
                old_topic: Some("stale".into()),
                new_topic: "new".into(),
            },
            ActionKind::CreateCategory {
                name: "blocked".into(),
                position: None,
            },
            rename(),
        ]);
        read(
            &server,
            CHANNELS,
            json!([
                {"id":"2","name":"live","type":0,"parent_id":null,"topic":null},
                {"id":"3","name":"parent","type":4}
            ]),
            7,
        )
        .await;
        for (body, status) in [
            (json!({"name":"after"}), 200),
            (json!({"parent_id":"3"}), 200),
            (json!({"topic":"new"}), 200),
            (json!({"topic":null}), 200),
            (json!({"parent_id":null}), 403),
            (json!({"name":"live"}), 200),
        ] {
            write(&server, "PATCH", "/channels/2", body, status).await;
        }
        write(
            &server,
            "POST",
            CHANNELS,
            json!({"name":"blocked","type":4}),
            403,
        )
        .await;
        let result = execute_plan(&plan, &client).await.unwrap();
        assert!(!result.success);
        assert_eq!((result.actions_executed, result.actions_failed), (3, 1));
        let undo = result.rollback_data.unwrap();
        assert_eq!(undo.actions.len(), 3);
        let result = rollback_plan("1", &undo, &client).await.unwrap();
        assert!(!result.success);
        assert_eq!((result.actions_rolled_back, result.actions_failed), (2, 1));
        assert_eq!(result.action_results[1].action_id, plan.actions[1].id);
        assert!(!result.action_results[1].success);
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 14);
        for pair in requests.as_chunks::<2>().0 {
            assert_eq!(pair[0].method.as_str(), "GET");
        }
        assert_eq!(
            requests[9].body_json::<Value>().unwrap(),
            json!({"topic":null})
        );
        assert_eq!(
            requests[13].body_json::<Value>().unwrap(),
            json!({"name":"live"})
        );
    }

    fn overwrite() -> ActionKind {
        ActionKind::SetChannelPermissions {
            channel_id: "2".into(),
            channel_name: "chat".into(),
            overwrite_id: "4".into(),
            overwrite_name: "member".into(),
            overwrite_type: 1,
            allow: 8,
            deny: 1,
        }
    }

    #[tokio::test]
    async fn restores_existing_member_overwrites_and_deletes_only_new_ones() {
        for existed in [true, false] {
            let server = MockServer::start().await;
            let client = DiscordClient::mock(server.uri());
            let endpoint = "/channels/2/permissions/4";
            let old = json!({"id":"4","type":1,"allow":"32","deny":"2"});
            let entries = if existed { json!([old]) } else { json!([]) };
            read(
                &server,
                CHANNELS,
                json!([{"id":"2","name":"chat","type":0,"permission_overwrites":entries}]),
                1,
            )
            .await;
            read(
                &server,
                "/guilds/1/members/4",
                json!({"user":{"id":"4"}}),
                1,
            )
            .await;
            write(
                &server,
                "PUT",
                endpoint,
                json!({"type":1,"allow":"8","deny":"1"}),
                204,
            )
            .await;
            let result = execute_plan(&confirmed(vec![overwrite()]), &client)
                .await
                .unwrap();
            let saved = serde_json::to_vec(&result.rollback_data.unwrap()).unwrap();
            server.verify().await;
            server.reset().await;
            read(
                &server,
                CHANNELS,
                json!([{"id":"2","name":"chat","type":0,"permission_overwrites":[
                    {"id":"4","type":1,"allow":"8","deny":"1"}
                ]}]),
                1,
            )
            .await;
            read(
                &server,
                "/guilds/1/members/4",
                json!({"user":{"id":"4"}}),
                1,
            )
            .await;
            if existed {
                write(
                    &server,
                    "PUT",
                    endpoint,
                    json!({"type":1,"allow":"32","deny":"2"}),
                    204,
                )
                .await;
            } else {
                Mock::given(method("DELETE"))
                    .and(path(endpoint))
                    .respond_with(ResponseTemplate::new(204))
                    .expect(1)
                    .mount(&server)
                    .await;
            }
            let undo = serde_json::from_slice(&saved).unwrap();
            assert!(rollback_plan("1", &undo, &client).await.unwrap().success);
        }
    }

    #[tokio::test]
    async fn incomplete_overwrite_snapshot_blocks_the_write() {
        let server = MockServer::start().await;
        let client = DiscordClient::mock(server.uri());
        read(
            &server,
            CHANNELS,
            json!([{"id":"2","name":"chat","type":0}]),
            1,
        )
        .await;
        let result = execute_plan(&confirmed(vec![overwrite()]), &client)
            .await
            .unwrap();
        assert_eq!(result.actions_failed, 1);
        assert!(result.rollback_data.is_none());
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn rejects_foreign_channels_before_writing_in_either_direction() {
        let server = MockServer::start().await;
        let client = DiscordClient::mock(server.uri());
        read(
            &server,
            CHANNELS,
            json!([{"id":"2","guild_id":"9","name":"foreign","type":0}]),
            2,
        )
        .await;
        let plan = confirmed(vec![rename()]);
        let result = execute_plan(&plan, &client).await.unwrap();
        assert!(!result.success && result.rollback_data.is_none());
        let undo = RollbackData {
            plan_id: plan.id,
            actions: vec![RollbackAction {
                action_id: plan.actions[0].id,
                resource_id: "2".into(),
                rollback_type: RollbackType::DeleteChannel,
            }],
        };
        assert!(!rollback_plan("1", &undo, &client).await.unwrap().success);
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn stale_role_permissions_block_the_write() {
        let server = MockServer::start().await;
        let client = DiscordClient::mock(server.uri());
        let plan = confirmed(vec![ActionKind::ModifyRolePermissions {
            role_id: "5".into(),
            role_name: "staff".into(),
            old_permissions: 20,
            new_permissions: 4,
        }]);
        read(
            &server,
            ROLES,
            json!([{"id":"5","name":"staff","permissions":"28","position":1,
                "color":0,"hoist":false,"managed":false,"mentionable":false}]),
            1,
        )
        .await;
        let result = execute_plan(&plan, &client).await.unwrap();
        assert!(!result.success);
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn restores_live_role_bits_and_removes_created_resources() {
        let server = MockServer::start().await;
        let client = DiscordClient::mock(server.uri());
        let plan = confirmed(vec![
            ActionKind::ModifyRolePermissions {
                role_id: "5".into(),
                role_name: "staff".into(),
                old_permissions: 20,
                new_permissions: 4,
            },
            ActionKind::CreateRole {
                name: "new".into(),
                permissions: 0,
                color: 0,
                hoist: false,
                mentionable: false,
            },
            ActionKind::CreateCategory {
                name: "group".into(),
                position: None,
            },
        ]);
        let mut staff = json!({"id":"5","name":"staff","permissions":"20","position":1,"color":0,"hoist":false,"managed":false,"mentionable":false});
        read(&server, ROLES, json!([staff]), 2).await;
        read(&server, CHANNELS, json!([]), 1).await;
        write(
            &server,
            "PATCH",
            "/guilds/1/roles/5",
            json!({"permissions":"4"}),
            200,
        )
        .await;
        for (url, id) in [(ROLES, "6"), (CHANNELS, "7")] {
            Mock::given(method("POST"))
                .and(path(url))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":id})))
                .expect(1)
                .mount(&server)
                .await;
        }
        let result = execute_plan(&plan, &client).await.unwrap();
        assert!(result.success);
        server.verify().await;
        server.reset().await;
        staff["permissions"] = json!("4");
        let mut created = staff.clone();
        created["id"] = json!("6");
        read(&server, ROLES, json!([staff, created]), 2).await;
        read(
            &server,
            CHANNELS,
            json!([{"id":"7","type":4,"name":"group"}]),
            1,
        )
        .await;
        for url in ["/channels/7", "/guilds/1/roles/6"] {
            Mock::given(method("DELETE"))
                .and(path(url))
                .respond_with(ResponseTemplate::new(204))
                .expect(1)
                .mount(&server)
                .await;
        }
        write(
            &server,
            "PATCH",
            "/guilds/1/roles/5",
            json!({"permissions":"20"}),
            200,
        )
        .await;
        let result = rollback_plan("1", &result.rollback_data.unwrap(), &client)
            .await
            .unwrap();
        assert!(result.success);
        assert_eq!(result.actions_rolled_back, 3);
    }
}
