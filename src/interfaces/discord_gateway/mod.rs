//! Native Discord Gateway client: listens for `MESSAGE_CREATE` and related
//! events, replacing the RedBot-based listener. Runs alongside the Axum HTTP
//! server as a background task (see `main.rs`).

pub mod commands;
pub mod message_handler;
pub mod permissions;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

use tokio::sync::Mutex as AsyncMutex;
use tracing::{info, warn};
use twilight_gateway::{Config, Event, EventTypeFlags, Intents, Shard, ShardId, StreamExt as _};
use twilight_model::{
    gateway::payload::incoming::GuildCreate,
    id::{
        Id,
        marker::{GuildMarker, MessageMarker, UserMarker},
    },
};

use crate::{app::AppState, core::errors::AppResult};
use permissions::PermissionCache;

/// How many recently-seen message IDs to remember for de-duplication.
const DEDUP_CAPACITY: usize = 500;
/// Minimum time between translated messages from the same user in one guild.
const TRANSLATION_COOLDOWN: Duration = Duration::from_secs(1);

type CooldownKey = (Id<GuildMarker>, Id<UserMarker>);

/// Shared, mutable state for the lifetime of the gateway connection: the bot's
/// own user id (known only after `Ready`), the role/permission cache, message
/// de-duplication, and per-user cooldowns. Kept separate from [`AppState`]
/// because none of this is meaningful to the HTTP surface.
pub struct GatewayRuntime {
    pub state: AppState,
    pub permissions: PermissionCache,
    bot_user_id: RwLock<Option<Id<UserMarker>>>,
    dedup: AsyncMutex<Dedup>,
    cooldowns: AsyncMutex<HashMap<CooldownKey, Instant>>,
}

struct Dedup {
    order: VecDeque<Id<MessageMarker>>,
    seen: HashSet<Id<MessageMarker>>,
}

impl Dedup {
    fn new() -> Self {
        Self {
            order: VecDeque::new(),
            seen: HashSet::new(),
        }
    }

    /// Returns `true` the first time this message id is seen.
    fn insert_if_new(&mut self, id: Id<MessageMarker>) -> bool {
        if !self.seen.insert(id) {
            return false;
        }
        self.order.push_back(id);
        if self.order.len() > DEDUP_CAPACITY
            && let Some(oldest) = self.order.pop_front()
        {
            self.seen.remove(&oldest);
        }
        true
    }
}

impl GatewayRuntime {
    fn new(state: AppState) -> Self {
        Self {
            state,
            permissions: PermissionCache::new(),
            bot_user_id: RwLock::new(None),
            dedup: AsyncMutex::new(Dedup::new()),
            cooldowns: AsyncMutex::new(HashMap::new()),
        }
    }

    pub fn bot_user_id(&self) -> Option<Id<UserMarker>> {
        *self.bot_user_id.read().expect("bot_user_id lock poisoned")
    }

    /// Returns `true` if this message id has not been processed yet.
    async fn claim_message(&self, id: Id<MessageMarker>) -> bool {
        self.dedup.lock().await.insert_if_new(id)
    }

    /// Returns `true` if this user is currently within the translation cooldown window.
    async fn is_on_cooldown(&self, key: CooldownKey) -> bool {
        let mut cooldowns = self.cooldowns.lock().await;
        let now = Instant::now();
        if let Some(last) = cooldowns.get(&key)
            && now.duration_since(*last) < TRANSLATION_COOLDOWN
        {
            return true;
        }
        cooldowns.insert(key, now);
        false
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

    info!("discord gateway connecting");

    while let Some(item) = shard.next_event(EventTypeFlags::all()).await {
        let event = match item {
            Ok(event) => event,
            Err(_) => {
                warn!("gateway receive error");
                continue;
            }
        };

        match event {
            Event::Ready(ready) => {
                runtime.permissions.clear();
                *runtime
                    .bot_user_id
                    .write()
                    .expect("bot_user_id lock poisoned") = Some(ready.user.id);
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
            Event::MessageCreate(message_create) => {
                let runtime = Arc::clone(&runtime);
                tokio::spawn(async move {
                    if message_handler::handle(&runtime, &message_create.0)
                        .await
                        .is_err()
                    {
                        warn!("gateway message handling failed");
                    }
                });
            }
            _ => {}
        }
    }

    warn!("discord gateway loop ended");
    Ok(())
}
