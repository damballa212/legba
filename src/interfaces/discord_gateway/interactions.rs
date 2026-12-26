//! Native /setup and private buttons. Scope and identity always come from Discord.
use super::GatewayRuntime;
use crate::core::{
    conversation,
    errors::AppResult,
    link::{self, Menu, Target},
};
use serde_json::{Value, json};
use twilight_model::{
    application::{
        command::CommandType,
        interaction::{
            Interaction, InteractionData, InteractionType, application_command::CommandOptionValue,
        },
    },
    channel::message::{MessageFlags, component::ComponentType},
    guild::Permissions,
};

struct Request<'a> {
    target: Target,
    key: String,
    admin: bool,
    action: &'a str,
    code: Option<&'a str>,
    update: bool,
}

fn parse<'a>(runtime: &GatewayRuntime, event: &'a Interaction) -> Option<Request<'a>> {
    let guild = event.guild_id?;
    #[allow(deprecated)]
    let channel = event.channel.as_ref().map(|c| c.id).or(event.channel_id)?;
    let member = event.member.as_ref()?;
    let user = member.user.as_ref()?;
    // Re-evaluate every click. A previously rendered button is never proof of authority.
    let admin = member
        .permissions
        .is_some_and(|p| p.contains(Permissions::ADMINISTRATOR))
        || runtime.permissions.is_admin(guild, user.id, &[]);
    let (action, code, update) = match (event.kind, event.data.as_ref()?) {
        (InteractionType::ApplicationCommand, InteractionData::ApplicationCommand(cmd))
            if cmd.kind == CommandType::ChatInput && cmd.name == "setup" =>
        {
            let code = match cmd.options.as_slice() {
                [] => None,
                [opt] if opt.name == "code" => match &opt.value {
                    CommandOptionValue::String(code) => Some(code.as_str()),
                    _ => return None,
                },
                _ => return None,
            };
            ("home", code, false)
        }
        (InteractionType::MessageComponent, InteractionData::MessageComponent(button))
            if button.component_type == ComponentType::Button
                && button.custom_id.starts_with("q:")
                && event
                    .message
                    .as_ref()?
                    .flags?
                    .contains(MessageFlags::EPHEMERAL) =>
        {
            (button.custom_id.as_str(), None, true)
        }
        _ => return None,
    };
    let (guild, channel) = (guild.to_string(), channel.to_string());
    Some(Request {
        key: conversation::discord(&guild, &channel),
        target: Target::Discord { guild, channel },
        admin,
        action,
        code,
        update,
    })
}

fn components(menu: &Menu) -> Vec<Value> {
    menu.rows
        .iter()
        .map(|row| {
            let buttons: Vec<_> = row
                .iter()
                .map(|button| {
                    json!({
                        "type": 2, "style": 2,
                        "custom_id": button.action, "label": button.label
                    })
                })
                .collect();
            json!({"type":1,"components":buttons})
        })
        .collect()
}

// App permissions describe the bot, never the person clicking the button.
fn permission_notice(event: &Interaction) -> String {
    let Some(granted) = event.app_permissions else {
        return "\nDiscord did not report Quip’s channel permissions.".into();
    };
    if granted.contains(Permissions::ADMINISTRATOR) {
        return String::new();
    }
    let send = if event.channel.as_ref().is_some_and(|c| c.kind.is_thread()) {
        (
            Permissions::SEND_MESSAGES_IN_THREADS,
            "Send Messages in Threads",
        )
    } else {
        (Permissions::SEND_MESSAGES, "Send Messages")
    };
    let missing = [
        (Permissions::VIEW_CHANNEL, "View Channel"),
        send,
        (Permissions::EMBED_LINKS, "Embed Links"),
        (Permissions::ATTACH_FILES, "Attach Files (voice replies)"),
    ]
    .into_iter()
    .filter_map(|(permission, label)| (!granted.contains(permission)).then_some(label))
    .collect::<Vec<_>>();
    if missing.is_empty() {
        String::new()
    } else {
        format!(
            "\nQuip lacks these permissions here: {}.",
            missing.join(", ")
        )
    }
}

pub(super) async fn handle(runtime: &GatewayRuntime, event: &Interaction) -> AppResult<()> {
    let Some(request) = parse(runtime, event) else {
        return Ok(());
    };
    let Some(client) = &runtime.state.discord else {
        return Ok(());
    };
    // Discord accepts an interaction once. Do not mutate anything if acknowledgement fails.
    client
        .defer_setup(event.id.get(), &event.token, request.update)
        .await?;
    let result = match &runtime.state.db {
        Some(pool) => link::menu(
            pool,
            &request.target,
            &request.key,
            &runtime.state.config,
            request.admin,
            request.action,
            request.code,
        )
        .await
        .ok(),
        None => None,
    };
    let (text, rows) = match result.as_ref() {
        Some(menu) => (menu.text.as_str(), components(menu)),
        None => {
            tracing::warn!("discord setup unavailable");
            ("Quip is unavailable. Try /setup again later.", vec![])
        }
    };
    let text = format!("{text}{}", permission_notice(event));
    client
        .finish_setup(event.application_id.get(), &event.token, &text, rows)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use twilight_model::id::Id;

    fn setup() -> Interaction {
        serde_json::from_value(json!({
            "id":"1","application_id":"2","type":2,"token":"fake","guild_id":"3",
            "channel":{"id":"4","type":0},"authorizing_integration_owners":{"0":"3"},
            "member":{"deaf":false,"mute":false,"flags":0,"roles":[],"permissions":"8",
                "user":{"id":"5","username":"tester","discriminator":"0001","avatar":null}},
            "data":{"id":"6","type":1,"name":"setup","options":[{"name":"code","type":3,"value":"demo"}]}
        })).unwrap()
    }

    #[test]
    fn guild_scope_and_verified_admin_only() {
        let runtime = GatewayRuntime::new(crate::app::AppState::for_tests());
        let mut event = setup();
        let req = parse(&runtime, &event).unwrap();
        assert!(req.admin);
        assert_eq!(req.key, conversation::discord("3", "4"));
        assert_eq!(req.code, Some("demo"));
        assert!(!req.update);
        event.member.as_mut().unwrap().permissions = Some(Permissions::MANAGE_GUILD);
        assert!(!parse(&runtime, &event).unwrap().admin);
        runtime.permissions.set_guild(Id::new(3), Id::new(5), &[]);
        assert!(parse(&runtime, &event).unwrap().admin);
        event.guild_id = None;
        assert!(parse(&runtime, &event).is_none());
    }

    #[test]
    fn app_permissions_are_channel_specific_and_never_authorize_users() {
        let runtime = GatewayRuntime::new(crate::app::AppState::for_tests());
        let mut event = setup();
        event.member.as_mut().unwrap().permissions = None;
        event.app_permissions = Some(Permissions::ADMINISTRATOR);
        assert!(permission_notice(&event).is_empty());
        assert!(!parse(&runtime, &event).unwrap().admin);
        event.app_permissions =
            Some(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES | Permissions::EMBED_LINKS);
        assert!(permission_notice(&event).contains("Attach Files"));
        event.channel.as_mut().unwrap().kind = twilight_model::channel::ChannelType::PublicThread;
        assert!(permission_notice(&event).contains("Send Messages in Threads"));
    }

    #[test]
    fn button_must_be_private_and_rechecks_privileges() {
        let runtime = GatewayRuntime::new(crate::app::AppState::for_tests());
        let mut data = serde_json::to_value(setup()).unwrap();
        data["type"] = json!(3);
        data["data"] = json!({"component_type":2,"custom_id":"q:home"});
        data["message"] = json!({
            "id":"9","channel_id":"4","type":0,"flags":64,"content":"Settings",
            "author":{"id":"2","username":"Quip","discriminator":"0001","avatar":null,"bot":true},
            "timestamp":"2025-01-01T00:00:00.000000+00:00","tts":false,"pinned":false,
            "mention_everyone":false,"mentions":[],"mention_roles":[],"embeds":[],"attachments":[]
        });
        let mut event: Interaction = serde_json::from_value(data).unwrap();
        let req = parse(&runtime, &event).unwrap();
        assert!(req.update && req.admin);
        assert_eq!(req.action, "q:home");
        assert!(req.code.is_none());
        event.member.as_mut().unwrap().permissions = None;
        assert!(!parse(&runtime, &event).unwrap().admin);
        event.message.as_mut().unwrap().flags = None;
        assert!(parse(&runtime, &event).is_none());
    }
}
