use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use twilight_model::{
    guild::{Permissions, Role},
    id::{
        Id,
        marker::{GuildMarker, RoleMarker, UserMarker},
    },
};

#[derive(Debug, Clone)]
struct GuildRoles {
    owner_id: Id<UserMarker>,
    permissions_by_role: HashMap<Id<RoleMarker>, Permissions>,
}

/// In-memory cache of guild owner + role permissions, kept up to date from
/// `GuildCreate`/`RoleCreate`/`RoleUpdate`/`RoleDelete` gateway events.
///
/// Replaces RedBot's `admin_or_permissions(administrator=True)` check: a member
/// is treated as admin if they own the guild or hold any role with the
/// `ADMINISTRATOR` bit.
#[derive(Debug, Default, Clone)]
pub struct PermissionCache {
    guilds: Arc<RwLock<HashMap<Id<GuildMarker>, GuildRoles>>>,
}

impl PermissionCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&self) {
        self.guilds
            .write()
            .expect("permission cache lock poisoned")
            .clear();
    }

    pub fn remove_guild(&self, guild_id: Id<GuildMarker>) {
        self.guilds
            .write()
            .expect("permission cache lock poisoned")
            .remove(&guild_id);
    }

    pub fn set_guild(&self, guild_id: Id<GuildMarker>, owner_id: Id<UserMarker>, roles: &[Role]) {
        let permissions_by_role = roles
            .iter()
            .map(|role| (role.id, role.permissions))
            .collect();
        self.guilds
            .write()
            .expect("permission cache lock poisoned")
            .insert(
                guild_id,
                GuildRoles {
                    owner_id,
                    permissions_by_role,
                },
            );
    }

    pub fn upsert_role(&self, guild_id: Id<GuildMarker>, role: &Role) {
        if let Some(guild) = self
            .guilds
            .write()
            .expect("permission cache lock poisoned")
            .get_mut(&guild_id)
        {
            guild.permissions_by_role.insert(role.id, role.permissions);
        }
    }

    pub fn remove_role(&self, guild_id: Id<GuildMarker>, role_id: Id<RoleMarker>) {
        if let Some(guild) = self
            .guilds
            .write()
            .expect("permission cache lock poisoned")
            .get_mut(&guild_id)
        {
            guild.permissions_by_role.remove(&role_id);
        }
    }

    /// Whether a member should be treated as a server admin: guild owner, or
    /// holds any role with the `ADMINISTRATOR` permission bit.
    pub fn is_admin(
        &self,
        guild_id: Id<GuildMarker>,
        user_id: Id<UserMarker>,
        member_role_ids: &[Id<RoleMarker>],
    ) -> bool {
        let guilds = self.guilds.read().expect("permission cache lock poisoned");
        let Some(guild) = guilds.get(&guild_id) else {
            return false;
        };

        if guild.owner_id == user_id {
            return true;
        }

        member_role_ids.iter().any(|role_id| {
            guild
                .permissions_by_role
                .get(role_id)
                .is_some_and(|perms| perms.contains(Permissions::ADMINISTRATOR))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(id: u64, permissions: Permissions) -> Role {
        Role {
            #[allow(deprecated)]
            color: 0,
            colors: twilight_model::guild::RoleColors {
                primary_color: 0,
                secondary_color: None,
                tertiary_color: None,
            },
            hoist: false,
            icon: None,
            id: Id::new(id),
            managed: false,
            mentionable: false,
            name: "role".to_owned(),
            permissions,
            position: 0,
            flags: twilight_model::guild::RoleFlags::empty(),
            tags: None,
            unicode_emoji: None,
        }
    }

    #[test]
    fn owner_is_always_admin_even_without_roles() {
        let cache = PermissionCache::new();
        let guild_id = Id::new(1);
        let owner_id = Id::new(2);
        cache.set_guild(guild_id, owner_id, &[]);

        assert!(cache.is_admin(guild_id, owner_id, &[]));
    }

    #[test]
    fn member_with_administrator_role_is_admin() {
        let cache = PermissionCache::new();
        let guild_id = Id::new(1);
        let owner_id = Id::new(2);
        let admin_role = role(10, Permissions::ADMINISTRATOR);
        cache.set_guild(guild_id, owner_id, &[admin_role]);

        assert!(cache.is_admin(guild_id, Id::new(99), &[Id::new(10)]));
    }

    #[test]
    fn member_without_administrator_role_is_not_admin() {
        let cache = PermissionCache::new();
        let guild_id = Id::new(1);
        let owner_id = Id::new(2);
        let plain_role = role(11, Permissions::SEND_MESSAGES);
        cache.set_guild(guild_id, owner_id, &[plain_role]);

        assert!(!cache.is_admin(guild_id, Id::new(99), &[Id::new(11)]));
    }

    #[test]
    fn unknown_guild_is_never_admin() {
        let cache = PermissionCache::new();
        assert!(!cache.is_admin(Id::new(1), Id::new(2), &[]));
    }

    #[test]
    fn role_removed_via_role_delete_no_longer_grants_admin() {
        let cache = PermissionCache::new();
        let guild_id = Id::new(1);
        let owner_id = Id::new(2);
        let admin_role = role(10, Permissions::ADMINISTRATOR);
        cache.set_guild(guild_id, owner_id, &[admin_role]);
        cache.remove_role(guild_id, Id::new(10));

        assert!(!cache.is_admin(guild_id, Id::new(99), &[Id::new(10)]));
    }

    #[test]
    fn ownership_and_role_changes_are_scoped_to_each_guild() {
        let cache = PermissionCache::new();
        let (a, b) = (Id::new(1), Id::new(2));
        let (alice, bob) = (Id::new(3), Id::new(4));
        let roles = [Id::new(10)];
        cache.set_guild(a, alice, &[role(10, Permissions::ADMINISTRATOR)]);
        cache.set_guild(b, bob, &[role(11, Permissions::ADMINISTRATOR)]);
        assert!(cache.is_admin(a, bob, &roles));
        assert!(!cache.is_admin(b, alice, &roles));
        cache.upsert_role(a, &role(10, Permissions::MANAGE_MESSAGES));
        assert!(!cache.is_admin(a, bob, &roles));
        cache.set_guild(a, bob, &[]);
        assert!(!cache.is_admin(a, alice, &[]));
        cache.remove_guild(a);
        assert!(!cache.is_admin(a, bob, &[]));
        assert!(cache.is_admin(b, bob, &[]));
        cache.clear();
        assert!(!cache.is_admin(b, bob, &[]));
    }
}
