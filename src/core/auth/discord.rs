//! Live Discord checks for the optional HTTP administration routes.
use axum::{
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderValue},
    middleware::Next,
    response::Response,
};
use serde::{Deserialize, de::DeserializeOwned};

use crate::{
    app::AppState,
    core::{
        discord::{ChannelType, DiscordClient, Guild, PermissionOverwrite, Role},
        errors::{AppError, AppResult},
        plans::{ActionKind, Plan},
        transport,
    },
    interfaces::http::AppErrorResponse,
};

const ACCESS_TOKEN: &str = "x-discord-access-token";
const ADMINISTRATOR: u64 = 1 << 3;
const MANAGE_CHANNELS: u64 = 1 << 4;
const VIEW_CHANNEL: u64 = 1 << 10;
const MANAGE_ROLES: u64 = 1 << 28;

#[derive(Deserialize)]
pub(crate) struct GuildPath {
    guild_id: String,
}

#[derive(Deserialize)]
struct User {
    id: String,
    #[serde(default)]
    bot: bool,
    #[serde(default)]
    system: bool,
}

#[derive(Deserialize)]
struct Member {
    user: User,
    roles: Vec<String>,
    #[serde(default)]
    pending: bool,
}

#[derive(Deserialize)]
struct Channel {
    id: String,
    guild_id: String,
    #[serde(rename = "type")]
    kind: ChannelType,
    parent_id: Option<String>,
    permission_overwrites: Vec<PermissionOverwrite>,
}

fn denied() -> AppError {
    AppError::Unauthorized("Discord authorization failed".into())
}

fn require(condition: bool) -> AppResult<()> {
    condition.then_some(()).ok_or_else(denied)
}

fn snowflake(id: &str) -> AppResult<()> {
    require(
        !id.starts_with('0') && id.bytes().all(|b| b.is_ascii_digit()) && id.parse::<u64>().is_ok(),
    )
}

fn take_access_token(headers: &mut HeaderMap) -> AppResult<HeaderValue> {
    require(headers.get_all(ACCESS_TOKEN).iter().count() == 1)?;
    let mut value = headers.remove(ACCESS_TOKEN).ok_or_else(denied)?;
    value.set_sensitive(true);
    require(
        !value.is_empty()
            && value
                .as_bytes()
                .iter()
                .all(|b| b.is_ascii_graphic() && *b != b','),
    )?;
    Ok(value)
}

async fn fetch<T: DeserializeOwned>(request: reqwest::RequestBuilder) -> AppResult<T> {
    let response = request.send().await.map_err(|_| denied())?;
    require(response.status().is_success())?;
    response.json().await.map_err(|_| denied())
}

fn owner(guild: &Guild, user: &User, member: &Member) -> AppResult<()> {
    require(
        !user.bot
            && !user.system
            && user.id == guild.owner_id
            && member.user.id == user.id
            && !member.pending
            && !member.user.bot
            && !member.user.system,
    )
}

#[derive(Clone)]
pub struct VerifiedOwner(pub String);

pub(crate) async fn require_owner(
    State(state): State<AppState>,
    Path(path): Path<GuildPath>,
    mut request: Request,
    next: Next,
) -> Result<Response, AppErrorResponse> {
    let token = take_access_token(request.headers_mut())?;
    let token = token.to_str().map_err(|_| denied())?;
    for secret in [
        &state.config.api_admin_token,
        &state.config.discord_bot_token,
    ]
    .into_iter()
    .flatten()
    {
        require(!super::constant_time_eq(token, secret.expose_secret()))?;
    }
    let discord = state.discord_client()?;
    snowflake(&path.guild_id)?;
    let base = discord.base_url();
    let user: User = fetch(
        transport::client()
            .get(format!("{base}/users/@me"))
            .bearer_auth(token),
    )
    .await?;
    snowflake(&user.id)?;
    require(!user.bot && !user.system)?;
    let guild = load_guild(discord, &path.guild_id).await?;
    require(user.id == guild.owner_id)?;
    let member = load_member(discord, &guild.id, &user.id).await?;
    owner(&guild, &user, &member)?;
    load_bot(discord, &guild).await?;
    request.extensions_mut().insert(VerifiedOwner(user.id));
    Ok(next.run(request).await)
}

async fn load_guild(discord: &DiscordClient, id: &str) -> AppResult<Guild> {
    snowflake(id)?;

    let base = discord.base_url();
    let guild: Guild = fetch(discord.http().get(format!("{base}/guilds/{id}"))).await?;
    require(guild.id == id)?;
    Ok(guild)
}

async fn load_member(discord: &DiscordClient, guild: &str, user: &str) -> AppResult<Member> {
    let base = discord.base_url();
    snowflake(user)?;
    fetch(
        discord
            .http()
            .get(format!("{base}/guilds/{guild}/members/{user}")),
    )
    .await
}

async fn load_bot(discord: &DiscordClient, guild: &Guild) -> AppResult<Member> {
    let base = discord.base_url();
    let bot: User = fetch(discord.http().get(format!("{base}/users/@me"))).await?;
    require(bot.bot)?;
    let member = load_member(discord, &guild.id, &bot.id).await?;
    require(member.user.id == bot.id && member.user.bot && !member.pending)?;
    Ok(member)
}

pub async fn authorize_plan(discord: &DiscordClient, plan: &Plan) -> AppResult<()> {
    let guild = load_guild(discord, &plan.guild_id).await?;
    let bot = load_bot(discord, &guild).await?;
    let base = discord.base_url();
    let channels: Vec<Channel> = fetch(
        discord
            .http()
            .get(format!("{base}/guilds/{}/channels", guild.id)),
    )
    .await?;
    check_plan(plan, &guild, &bot, &channels)
}

fn bits(value: &str) -> AppResult<u64> {
    value.parse().map_err(|_| denied())
}

fn role<'a>(guild: &'a Guild, id: &str) -> AppResult<&'a Role> {
    snowflake(id)?;
    guild.roles.iter().find(|r| r.id == id).ok_or_else(denied)
}

fn check_plan(plan: &Plan, guild: &Guild, bot: &Member, channels: &[Channel]) -> AppResult<()> {
    require(plan.guild_id == guild.id && bot.user.bot && !bot.pending && !plan.actions.is_empty())?;
    let undo = plan.status == crate::core::plans::PlanStatus::Applied;
    let mut permissions = bits(&role(guild, &guild.id)?.permissions)?;
    let mut highest = 0;
    for id in &bot.roles {
        let r = role(guild, id)?;
        permissions |= bits(&r.permissions)?;
        highest = highest.max(r.position);
    }
    let admin = permissions & ADMINISTRATOR != 0;
    let has = |mask: u64| admin || permissions & mask == mask;
    let editable = |id: &str| {
        let r = role(guild, id)?;
        require(
            id != guild.id && !r.managed && r.position < highest && !bot.roles.contains(&r.id),
        )?;
        bits(&r.permissions)
    };
    let channel = |id: &str, required: u64| {
        snowflake(id)?;
        let c = channels
            .iter()
            .find(|c| c.id == id && c.guild_id == guild.id)
            .ok_or_else(denied)?;
        let required = required | VIEW_CHANNEL;
        require(has(required) && !matches!(c.kind, ChannelType::Unknown(_)))?;
        // Do not rely on channel grants to override a denial.
        if !admin {
            for overwrite in &c.permission_overwrites {
                let applies = match overwrite.overwrite_type {
                    0 => overwrite.id == guild.id || bot.roles.contains(&overwrite.id),
                    1 => overwrite.id == bot.user.id,
                    _ => return Err(denied()),
                };
                if applies {
                    require(bits(&overwrite.deny)? & required == 0)?;
                }
            }
        }
        Ok(c)
    };
    let category =
        |id: &str| require(channel(id, MANAGE_CHANNELS)?.kind == ChannelType::GuildCategory);
    let mut changed_roles = std::collections::HashSet::new();
    let mut changed_overwrites = std::collections::HashSet::new();
    for step in &plan.actions {
        match &step.action {
            ActionKind::CreateCategory { .. } => require(has(MANAGE_CHANNELS | VIEW_CHANNEL))?,
            ActionKind::CreateTextChannel { category_id, .. }
            | ActionKind::CreateVoiceChannel { category_id, .. } => category(category_id)?,
            ActionKind::RenameChannel { channel_id, .. } => {
                channel(channel_id, MANAGE_CHANNELS)?;
            }
            ActionKind::UpdateTopic { channel_id, .. } => {
                require(matches!(
                    channel(channel_id, MANAGE_CHANNELS)?.kind,
                    ChannelType::GuildText | ChannelType::GuildAnnouncement
                ))?;
            }
            ActionKind::MoveChannel {
                channel_id,
                old_category_id,
                new_category_id,
                ..
            } => {
                let c = channel(channel_id, MANAGE_CHANNELS)?;
                let expected = if undo {
                    Some(new_category_id.as_str())
                } else {
                    old_category_id.as_deref()
                };
                require(
                    c.kind != ChannelType::GuildCategory && c.parent_id.as_deref() == expected,
                )?;
                if let Some(old) = old_category_id {
                    category(old)?;
                }
                category(new_category_id)?;
            }
            ActionKind::CreateRole { permissions, .. } => {
                require(has(MANAGE_ROLES) && *permissions == 0)?
            }
            ActionKind::ModifyRolePermissions {
                role_id,
                old_permissions,
                new_permissions,
                ..
            } => {
                require(changed_roles.insert(role_id))?;
                let current = editable(role_id)?;
                require(
                    has(MANAGE_ROLES)
                        && current
                            == if undo {
                                *new_permissions
                            } else {
                                *old_permissions
                            }
                        && new_permissions & !old_permissions == 0
                        && has(*old_permissions),
                )?;
            }
            ActionKind::SetChannelPermissions {
                channel_id,
                overwrite_id,
                overwrite_type,
                allow,
                deny,
                ..
            } => {
                let c = channel(channel_id, MANAGE_ROLES | MANAGE_CHANNELS)?;
                require(*overwrite_type == 0 && *allow == 0 && *deny != 0 && has(*deny))?;
                editable(overwrite_id)?;
                require(changed_overwrites.insert((channel_id, overwrite_id)))?;
                let existing = c
                    .permission_overwrites
                    .iter()
                    .find(|o| o.id == *overwrite_id);
                if undo {
                    let rule = existing.ok_or_else(denied)?;
                    require(
                        rule.overwrite_type == 0
                            && bits(&rule.allow)? == *allow
                            && bits(&rule.deny)? == *deny,
                    )?;
                } else {
                    require(existing.is_none())?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::plans::PlannedAction;

    fn user(id: &str, bot: bool) -> User {
        User {
            id: id.into(),
            bot,
            system: false,
        }
    }

    fn fixture() -> (Guild, Member, Channel) {
        let make_role = |id: &str, position: i32, permissions: u64| Role {
            id: id.into(),
            name: id.into(),
            position,
            permissions: permissions.to_string(),
            managed: false,
            color: 0,
            hoist: false,
            mentionable: false,
        };
        let guild = Guild {
            id: "1".into(),
            owner_id: "2".into(),
            name: "Test".into(),
            channels: vec![],
            roles: vec![
                make_role("1", 0, VIEW_CHANNEL),
                make_role("3", 2, MANAGE_ROLES | MANAGE_CHANNELS),
                make_role("4", 1, VIEW_CHANNEL),
            ],
        };
        let bot = Member {
            user: user("5", true),
            roles: vec!["3".into()],
            pending: false,
        };
        let channel = Channel {
            id: "6".into(),
            guild_id: "1".into(),
            kind: ChannelType::GuildText,
            parent_id: None,
            permission_overwrites: vec![],
        };
        (guild, bot, channel)
    }

    fn plan(action: ActionKind) -> Plan {
        Plan::new("1", None).with_actions(vec![PlannedAction::new(action)])
    }

    #[test]
    fn access_header_is_required_unique_sensitive_and_removed() {
        let mut headers = HeaderMap::new();
        assert!(take_access_token(&mut headers).is_err());
        headers.insert(ACCESS_TOKEN, HeaderValue::from_static(" "));
        assert!(take_access_token(&mut headers).is_err());
        headers.insert(ACCESS_TOKEN, HeaderValue::from_static("sample"));
        assert!(take_access_token(&mut headers).unwrap().is_sensitive());
        assert!(!headers.contains_key(ACCESS_TOKEN));
        for _ in 0..2 {
            headers.append(ACCESS_TOKEN, HeaderValue::from_static("sample"));
        }
        assert!(take_access_token(&mut headers).is_err());
        for id in ["", "0", "01", "../2", "1?x", "+1"] {
            assert!(snowflake(id).is_err());
        }
    }

    #[test]
    fn owner_must_match_human_member() {
        let (guild, mut member, _) = fixture();
        let human = user("2", false);
        assert!(owner(&guild, &human, &member).is_err());
        member.user = user("2", false);
        assert!(owner(&guild, &human, &member).is_ok());
        assert!(owner(&guild, &user("2", true), &member).is_err());
        member.user = user("7", false);
        assert!(owner(&guild, &user("7", false), &member).is_err());
    }

    #[test]
    fn role_changes_require_live_permissions_and_strict_hierarchy() {
        let (mut guild, mut bot, _) = fixture();
        let change = |new_permissions| {
            plan(ActionKind::ModifyRolePermissions {
                role_id: "4".into(),
                role_name: "Test".into(),
                old_permissions: VIEW_CHANNEL,
                new_permissions,
            })
        };
        assert!(check_plan(&change(0), &guild, &bot, &[]).is_ok());
        assert!(check_plan(&change(ADMINISTRATOR), &guild, &bot, &[]).is_err());
        guild.roles[2].managed = true;
        assert!(check_plan(&change(0), &guild, &bot, &[]).is_err());
        guild.roles[2].managed = false;
        guild.roles[2].position = 2;
        assert!(check_plan(&change(0), &guild, &bot, &[]).is_err());
        guild.roles[2].position = 1;
        guild.roles[1].permissions = MANAGE_CHANNELS.to_string();
        assert!(check_plan(&change(0), &guild, &bot, &[]).is_err());
        bot.roles = vec!["9".into()];
        assert!(check_plan(&change(0), &guild, &bot, &[]).is_err());
    }

    #[test]
    fn channel_checks_reject_foreign_resources_and_bot_denials() {
        let (guild, bot, mut channel) = fixture();
        let rename = plan(ActionKind::RenameChannel {
            channel_id: "6".into(),
            old_name: "old".into(),
            new_name: "new".into(),
        });
        let allowed =
            |c: &Channel| check_plan(&rename, &guild, &bot, std::slice::from_ref(c)).is_ok();
        assert!(allowed(&channel));
        channel.guild_id = "8".into();
        assert!(!allowed(&channel));
        channel.guild_id = "1".into();
        channel.permission_overwrites.push(PermissionOverwrite {
            id: "5".into(),
            overwrite_type: 1,
            allow: "0".into(),
            deny: MANAGE_CHANNELS.to_string(),
        });
        assert!(!allowed(&channel));
    }

    #[test]
    fn overwrites_cannot_grant_or_replace_permissions() {
        let (guild, bot, mut channel) = fixture();
        let overwrite = |allow, overwrite_type| {
            plan(ActionKind::SetChannelPermissions {
                channel_id: "6".into(),
                channel_name: "Test".into(),
                overwrite_id: "4".into(),
                overwrite_name: "Test".into(),
                overwrite_type,
                allow,
                deny: VIEW_CHANNEL,
            })
        };
        let allowed =
            |p: Plan, c: &Channel| check_plan(&p, &guild, &bot, std::slice::from_ref(c)).is_ok();
        assert!(allowed(overwrite(0, 0), &channel));
        assert!(!allowed(overwrite(MANAGE_ROLES, 0), &channel));
        assert!(!allowed(overwrite(0, 1), &channel));
        channel.permission_overwrites.push(PermissionOverwrite {
            id: "4".into(),
            overwrite_type: 0,
            allow: "0".into(),
            deny: VIEW_CHANNEL.to_string(),
        });
        assert!(!allowed(overwrite(0, 0), &channel));
    }
}
