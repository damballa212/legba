use serde::Serialize;

use crate::core::discord::{
    ChannelType, GuildStructure, has_permission, parse_permissions, permissions,
};

/// Severity level for audit findings
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    High,
    Medium,
    Low,
    Info,
}

/// Audit finding
#[derive(Debug, Clone, Serialize)]
pub struct AuditFinding {
    pub severity: Severity,
    pub category: String,
    pub title: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_name: Option<String>,
}

impl AuditFinding {
    pub fn new(
        severity: Severity,
        category: impl Into<String>,
        title: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            category: category.into(),
            title: title.into(),
            description: description.into(),
            resource_id: None,
            resource_name: None,
        }
    }

    pub fn with_resource(mut self, id: impl Into<String>, name: impl Into<String>) -> Self {
        self.resource_id = Some(id.into());
        self.resource_name = Some(name.into());
        self
    }
}

/// Complete audit report
#[derive(Debug, Clone, Serialize)]
pub struct AuditReport {
    pub guild_id: String,
    pub guild_name: String,
    pub findings: Vec<AuditFinding>,
    pub summary: AuditSummary,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuditSummary {
    pub total_findings: usize,
    pub critical: usize,
    pub high: usize,
    pub medium: usize,
    pub low: usize,
    pub info: usize,
}

impl AuditReport {
    pub fn new(guild_id: String, guild_name: String, findings: Vec<AuditFinding>) -> Self {
        let summary = AuditSummary {
            total_findings: findings.len(),
            critical: findings
                .iter()
                .filter(|f| f.severity == Severity::Critical)
                .count(),
            high: findings
                .iter()
                .filter(|f| f.severity == Severity::High)
                .count(),
            medium: findings
                .iter()
                .filter(|f| f.severity == Severity::Medium)
                .count(),
            low: findings
                .iter()
                .filter(|f| f.severity == Severity::Low)
                .count(),
            info: findings
                .iter()
                .filter(|f| f.severity == Severity::Info)
                .count(),
        };

        Self {
            guild_id,
            guild_name,
            findings,
            summary,
        }
    }
}

/// Run all security checks on a guild structure
pub fn audit_guild_structure(structure: &GuildStructure) -> AuditReport {
    let mut findings = Vec::new();

    findings.extend(check_channels_without_category(structure));
    findings.extend(check_empty_categories(structure));
    findings.extend(check_roles_with_administrator(structure));
    findings.extend(check_everyone_dangerous_permissions(structure));
    findings.extend(check_bot_permissions(structure));
    findings.extend(check_unmanageable_roles(structure));

    AuditReport::new(
        structure.guild_id.clone(),
        structure.guild_name.clone(),
        findings,
    )
}

/// Check for channels without a category
fn check_channels_without_category(structure: &GuildStructure) -> Vec<AuditFinding> {
    structure
        .channels
        .iter()
        .filter(|ch| ch.parent_id.is_none() && ch.channel_type != ChannelType::GuildCategory)
        .map(|ch| {
            AuditFinding::new(
                Severity::Low,
                "organization",
                "Channel without category",
                format!("Channel '{}' is not organized under any category", ch.name),
            )
            .with_resource(ch.id.clone(), ch.name.clone())
        })
        .collect()
}

/// Check for empty categories
fn check_empty_categories(structure: &GuildStructure) -> Vec<AuditFinding> {
    structure
        .categories
        .iter()
        .filter(|cat| {
            !structure
                .channels
                .iter()
                .any(|ch| ch.parent_id.as_ref() == Some(&cat.id))
        })
        .map(|cat| {
            AuditFinding::new(
                Severity::Info,
                "organization",
                "Empty category",
                format!("Category '{}' contains no channels", cat.name),
            )
            .with_resource(cat.id.clone(), cat.name.clone())
        })
        .collect()
}

/// Check for roles with Administrator permission
fn check_roles_with_administrator(structure: &GuildStructure) -> Vec<AuditFinding> {
    structure
        .roles
        .iter()
        .filter(|role| {
            let perms = parse_permissions(&role.permissions);
            has_permission(perms, permissions::ADMINISTRATOR)
        })
        .map(|role| {
            AuditFinding::new(
                Severity::High,
                "permissions",
                "Role with Administrator permission",
                format!(
                    "Role '{}' has Administrator permission, granting all permissions",
                    role.name
                ),
            )
            .with_resource(role.id.clone(), role.name.clone())
        })
        .collect()
}

/// Check @everyone role for dangerous permissions
fn check_everyone_dangerous_permissions(structure: &GuildStructure) -> Vec<AuditFinding> {
    let Some(everyone) = structure.everyone_role() else {
        return vec![];
    };

    let perms = parse_permissions(&everyone.permissions);
    let mut findings = Vec::new();

    let dangerous_perms = [
        (permissions::ADMINISTRATOR, "Administrator"),
        (permissions::MANAGE_CHANNELS, "Manage Channels"),
        (permissions::MANAGE_GUILD, "Manage Server"),
        (permissions::MANAGE_ROLES, "Manage Roles"),
        (permissions::MANAGE_WEBHOOKS, "Manage Webhooks"),
        (permissions::KICK_MEMBERS, "Kick Members"),
        (permissions::BAN_MEMBERS, "Ban Members"),
        (permissions::MENTION_EVERYONE, "Mention Everyone"),
    ];

    for (perm_bit, perm_name) in dangerous_perms {
        if has_permission(perms, perm_bit) {
            findings.push(
                AuditFinding::new(
                    Severity::Critical,
                    "permissions",
                    "@everyone has dangerous permission",
                    format!(
                        "@everyone role has '{}' permission, affecting all server members",
                        perm_name
                    ),
                )
                .with_resource(everyone.id.clone(), "@everyone".to_owned()),
            );
        }
    }

    findings
}

/// Check if bot has necessary permissions
fn check_bot_permissions(structure: &GuildStructure) -> Vec<AuditFinding> {
    let bot_role = structure
        .roles
        .iter()
        .filter(|role| role.managed)
        .max_by_key(|role| role.position);

    let Some(bot_role) = bot_role else {
        return vec![AuditFinding::new(
            Severity::Critical,
            "bot",
            "Bot role not found",
            "Could not identify bot's managed role in the server",
        )];
    };

    let perms = parse_permissions(&bot_role.permissions);
    let mut findings = Vec::new();

    let required_perms = [
        (permissions::MANAGE_CHANNELS, "Manage Channels"),
        (permissions::MANAGE_ROLES, "Manage Roles"),
    ];

    for (perm_bit, perm_name) in required_perms {
        if !has_permission(perms, perm_bit) {
            findings.push(
                AuditFinding::new(
                    Severity::High,
                    "bot",
                    "Bot missing required permission",
                    format!(
                        "Bot role '{}' lacks '{}' permission needed for full functionality",
                        bot_role.name, perm_name
                    ),
                )
                .with_resource(bot_role.id.clone(), bot_role.name.clone()),
            );
        }
    }

    findings
}

/// Check for roles the bot cannot manage (higher position)
fn check_unmanageable_roles(structure: &GuildStructure) -> Vec<AuditFinding> {
    let bot_position = structure.bot_role_position();

    structure
        .roles
        .iter()
        .filter(|role| role.position >= bot_position && !role.managed && role.name != "@everyone")
        .map(|role| {
            AuditFinding::new(
                Severity::Medium,
                "bot",
                "Role above bot in hierarchy",
                format!(
                    "Role '{}' (position {}) is at or above bot's position ({}), bot cannot manage it",
                    role.name, role.position, bot_position
                ),
            )
            .with_resource(role.id.clone(), role.name.clone())
        })
        .collect()
}
