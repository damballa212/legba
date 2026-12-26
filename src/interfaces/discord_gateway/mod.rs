//! Native Discord Gateway client: listens for `MESSAGE_CREATE` and related
//! events, replacing the RedBot-based listener. Runs alongside the Axum HTTP
//! server as a background task (see `main.rs`).

pub mod commands;
mod interactions;
pub mod message_handler;
pub mod permissions;

use std::sync::{Arc, RwLock};

use tracing::{info, warn};
use twilight_gateway::{Config, Event, EventTypeFlags, Intents, Shard, ShardId, StreamExt as _};
use twilight_model::{
    gateway::payload::incoming::GuildCreate,
    id::{Id, marker::UserMarker},
};

use crate::{app::AppState, core::errors::AppResult};
use permissions::PermissionCache;

/// Connection state. Only persistent delivery claims suppress duplicate messages.
pub struct GatewayRuntime {
    pub state: AppState,
    pub permissions: PermissionCache,
    bot_user_id: RwLock<Option<Id<UserMarker>>>,
}

impl GatewayRuntime {
    fn new(state: AppState) -> Self {
        Self {
            state,
            permissions: PermissionCache::new(),
            bot_user_id: RwLock::new(None),
        }
    }

    pub fn bot_user_id(&self) -> Option<Id<UserMarker>> {
        *self.bot_user_id.read().expect("bot_user_id lock poisoned")
    }
}

/// Connect to the Discord Gateway and process events until the connection is
/// closed or fails. Intended to be raced against `axum::serve` in `main.rs`.
pub async fn run(state: AppState) -> AppResult<()> {
    let intents = Intents::GUILDS | Intents::GUILD_MESSAGES | Intents::MESSAGE_CONTENT;
    let token = state
        .config
        .discord_bot_token
        .as_ref()
        .ok_or_else(|| {
            crate::core::errors::AppError::Config("Discord gateway requires a bot token".into())
        })?
        .expose_secret()
        .to_owned();
    let config = Config::new(token, intents);
    let mut shard = Shard::with_config(ShardId::ONE, config);

    let runtime = Arc::new(GatewayRuntime::new(state));

    // Keep short-lived interaction acknowledgements independent of queued AI work.
    let setup_slots = Arc::new(tokio::sync::Semaphore::new(16));
    info!("discord gateway connecting");

    while let Some(item) = shard.next_event(EventTypeFlags::all()).await {
        let event = match item {
            Ok(event) => event,
            Err(_) => {
                crate::core::logging::connection("discord", false, None);
                warn!("gateway receive error");
                continue;
            }
        };

        match event {
            Event::GatewayHeartbeatAck => crate::core::logging::connection("discord", true, None),
            Event::GatewayClose(_) => crate::core::logging::connection("discord", false, None),
            Event::Ready(ready) => {
                crate::core::logging::connection("discord", true, Some(&ready.user.name));
                runtime.permissions.clear();
                *runtime
                    .bot_user_id
                    .write()
                    .expect("bot_user_id lock poisoned") = Some(ready.user.id);
                if let Some(client) = runtime.state.discord.clone() {
                    let application = ready.application.id.get();
                    tokio::spawn(async move {
                        if client.register_setup(application).await.is_err() {
                            warn!("discord /setup registration failed");
                        }
                    });
                }
                info!(bot_id = %ready.user.id, "discord gateway ready");
            }
            Event::GuildCreate(guild_create) => match *guild_create {
                GuildCreate::Available(guild) => {
                    runtime
                        .permissions
                        .set_guild(guild.id, guild.owner_id, &guild.roles)
                }
                GuildCreate::Unavailable(guild) => runtime.permissions.remove_guild(guild.id),
            },
            Event::GuildUpdate(guild) => {
                runtime
                    .permissions
                    .set_guild(guild.id, guild.owner_id, &guild.roles)
            }
            Event::GuildDelete(guild) => runtime.permissions.remove_guild(guild.id),
            Event::RoleCreate(e) => runtime.permissions.upsert_role(e.guild_id, &e.role),
            Event::RoleUpdate(e) => runtime.permissions.upsert_role(e.guild_id, &e.role),
            Event::RoleDelete(e) => runtime.permissions.remove_role(e.guild_id, e.role_id),
            Event::InteractionCreate(event) => {
                let Ok(slot) = setup_slots.clone().try_acquire_owned() else {
                    warn!("discord setup busy");
                    continue;
                };
                let job = Arc::clone(&runtime);
                tokio::spawn(async move {
                    let _slot = slot;
                    if interactions::handle(&job, &event).await.is_err() {
                        warn!("discord interaction failed");
                    }
                });
            }
            Event::MessageCreate(message_create) => {
                use crate::core::work::Kind;
                let msg = message_create.0;
                let Some(guild) = msg.guild_id else { continue };
                if msg.author.bot {
                    continue;
                }
                let kind = if runtime.bot_user_id().is_some_and(|id| {
                    msg.content.contains(&format!("<@{id}>"))
                        || msg.content.contains(&format!("<@!{id}>"))
                }) {
                    Kind::Mention
                } else if message_handler::first_audio(&msg).is_some()
                    && runtime.state.config.whisper_credentials().is_some()
                {
                    Kind::Voice
                } else {
                    Kind::Translation
                };
                let job = Arc::clone(&runtime);
                if !runtime.state.work.submit(
                    format!("discord:{guild}"),
                    crate::core::conversation::discord(
                        &guild.to_string(),
                        &msg.channel_id.to_string(),
                    ),
                    format!("discord:{}", msg.author.id),
                    kind,
                    async move {
                        if message_handler::handle(&job, &msg).await.is_err() {
                            warn!("gateway message handling failed");
                        }
                    },
                ) {
                    warn!("Discord event rejected by admission limits");
                }
            }
            _ => {}
        }
    }

    warn!("discord gateway loop ended");
    Ok(())
}
