use serde::{Deserialize, Serialize};

/// Discord channel types
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "u8", into = "u8")]
pub enum ChannelType {
    GuildText,
    GuildVoice,
    GuildCategory,
    GuildAnnouncement,
    GuildStageVoice,
    GuildForum,
    Unknown(u8),
}

impl From<u8> for ChannelType {
    fn from(value: u8) -> Self {
        match value {
            0 => Self::GuildText,
            2 => Self::GuildVoice,
            4 => Self::GuildCategory,
            5 => Self::GuildAnnouncement,
            13 => Self::GuildStageVoice,
            15 => Self::GuildForum,
            other => Self::Unknown(other),
        }
    }
}

impl From<ChannelType> for u8 {
    fn from(value: ChannelType) -> Self {
        match value {
            ChannelType::GuildText => 0,
            ChannelType::GuildVoice => 2,
            ChannelType::GuildCategory => 4,
            ChannelType::GuildAnnouncement => 5,
            ChannelType::GuildStageVoice => 13,
            ChannelType::GuildForum => 15,
            ChannelType::Unknown(n) => n,
        }
    }
}

/// Discord channel
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Channel {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub channel_type: ChannelType,
    #[serde(default)]
    pub position: i32,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub topic: Option<String>,
    #[serde(default)]
    pub permission_overwrites: Vec<PermissionOverwrite>,
}

/// Permission overwrite for a channel
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionOverwrite {
    pub id: String,
    #[serde(rename = "type")]
    pub overwrite_type: u8, // 0 = role, 1 = member
    pub allow: String,
    pub deny: String,
}

/// Discord role
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Role {
    pub id: String,
    pub name: String,
    pub permissions: String,
    pub position: i32,
    pub color: u32,
    pub hoist: bool,
    pub managed: bool,
    pub mentionable: bool,
}

/// Discord guild (server) basic info
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Guild {
    pub id: String,
    pub name: String,
    pub owner_id: String,
    #[serde(default)]
    pub roles: Vec<Role>,
    #[serde(default)]
    pub channels: Vec<Channel>,
}

/// Bot user info
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotUser {
    pub id: String,
    pub username: String,
    pub discriminator: String,
    pub bot: bool,
}

/// Complete guild structure for analysis
#[derive(Debug, Clone, Serialize)]
pub struct GuildStructure {
    pub guild_id: String,
    pub guild_name: String,
    pub owner_id: String,
    pub bot_id: String,
    pub roles: Vec<Role>,
    pub channels: Vec<Channel>,
    pub categories: Vec<Channel>,
}

impl GuildStructure {
    pub fn from_guild(guild: Guild, bot_id: String) -> Self {
        let (categories, channels): (Vec<_>, Vec<_>) = guild
            .channels
            .into_iter()
            .partition(|ch| ch.channel_type == ChannelType::GuildCategory);

        Self {
            guild_id: guild.id,
            guild_name: guild.name,
            owner_id: guild.owner_id,
            bot_id,
            roles: guild.roles,
            channels,
            categories,
        }
    }

    /// Get bot's highest role position
    pub fn bot_role_position(&self) -> i32 {
        self.roles
            .iter()
            .filter(|role| role.name.contains("Bot") || role.managed)
            .map(|role| role.position)
            .max()
            .unwrap_or(0)
    }

    /// Get @everyone role
    pub fn everyone_role(&self) -> Option<&Role> {
        self.roles.iter().find(|role| role.id == self.guild_id)
    }
}

/// Permission bits for Discord
#[allow(dead_code)]
pub mod permissions {
    pub const ADMINISTRATOR: u64 = 1 << 3;
    pub const MANAGE_CHANNELS: u64 = 1 << 4;
    pub const MANAGE_GUILD: u64 = 1 << 5;
    pub const MANAGE_ROLES: u64 = 1 << 28;
    pub const MANAGE_WEBHOOKS: u64 = 1 << 29;
    pub const MANAGE_EMOJIS: u64 = 1 << 30;
    pub const KICK_MEMBERS: u64 = 1 << 1;
    pub const BAN_MEMBERS: u64 = 1 << 2;
    pub const MENTION_EVERYONE: u64 = 1 << 17;
}

/// Parse permission string to u64
pub fn parse_permissions(perms: &str) -> u64 {
    perms.parse().unwrap_or(0)
}

/// Check if permission bit is set
pub fn has_permission(perms: u64, permission: u64) -> bool {
    (perms & permission) == permission
}
