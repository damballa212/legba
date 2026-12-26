#![cfg(feature = "discord-admin")]

use legba::core::{
    discord::{
        Channel, ChannelType, Guild, GuildStructure, Role, has_permission, parse_permissions,
        permissions,
    },
    safety::{Severity, audit_guild_structure},
};

#[test]
fn parse_permissions_converts_string_to_u64() {
    let perms = parse_permissions("8"); // Administrator
    assert_eq!(perms, 8);

    let perms = parse_permissions("0");
    assert_eq!(perms, 0);

    let perms = parse_permissions("2147483647");
    assert_eq!(perms, 2147483647);
}

#[test]
fn has_permission_checks_permission_bits() {
    let perms = permissions::ADMINISTRATOR | permissions::MANAGE_CHANNELS;

    assert!(has_permission(perms, permissions::ADMINISTRATOR));
    assert!(has_permission(perms, permissions::MANAGE_CHANNELS));
    assert!(!has_permission(perms, permissions::BAN_MEMBERS));
}

#[test]
fn guild_structure_separates_categories_from_channels() {
    let guild = Guild {
        id: "123".to_owned(),
        name: "Test Guild".to_owned(),
        owner_id: "456".to_owned(),
        roles: vec![],
        channels: vec![
            Channel {
                id: "1".to_owned(),
                name: "Category 1".to_owned(),
                channel_type: ChannelType::GuildCategory,
                position: 0,
                parent_id: None,
                topic: None,
                permission_overwrites: vec![],
            },
            Channel {
                id: "2".to_owned(),
                name: "text-channel".to_owned(),
                channel_type: ChannelType::GuildText,
                position: 0,
                parent_id: Some("1".to_owned()),
                topic: None,
                permission_overwrites: vec![],
            },
        ],
    };

    let structure = GuildStructure::from_guild(guild, "bot123".to_owned());

    assert_eq!(structure.categories.len(), 1);
    assert_eq!(structure.channels.len(), 1);
    assert_eq!(structure.categories[0].name, "Category 1");
    assert_eq!(structure.channels[0].name, "text-channel");
}

#[test]
fn guild_structure_finds_everyone_role() {
    let guild = Guild {
        id: "123".to_owned(),
        name: "Test Guild".to_owned(),
        owner_id: "456".to_owned(),
        roles: vec![
            Role {
                id: "123".to_owned(), // @everyone has same ID as guild
                name: "@everyone".to_owned(),
                permissions: "0".to_owned(),
                position: 0,
                color: 0,
                hoist: false,
                managed: false,
                mentionable: false,
            },
            Role {
                id: "789".to_owned(),
                name: "Member".to_owned(),
                permissions: "0".to_owned(),
                position: 1,
                color: 0,
                hoist: false,
                managed: false,
                mentionable: false,
            },
        ],
        channels: vec![],
    };

    let structure = GuildStructure::from_guild(guild, "bot123".to_owned());
    let everyone = structure.everyone_role();

    assert!(everyone.is_some());
    assert_eq!(everyone.unwrap().name, "@everyone");
}

#[test]
fn audit_detects_channels_without_category() {
    let structure = GuildStructure {
        guild_id: "123".to_owned(),
        guild_name: "Test Guild".to_owned(),
        owner_id: "456".to_owned(),
        bot_id: "bot123".to_owned(),
        roles: vec![],
        channels: vec![Channel {
            id: "1".to_owned(),
            name: "orphan-channel".to_owned(),
            channel_type: ChannelType::GuildText,
            position: 0,
            parent_id: None,
            topic: None,
            permission_overwrites: vec![],
        }],
        categories: vec![],
    };

    let report = audit_guild_structure(&structure);

    let orphan_findings: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.title == "Channel without category")
        .collect();

    assert_eq!(orphan_findings.len(), 1);
    assert_eq!(orphan_findings[0].severity, Severity::Low);
}

#[test]
fn audit_detects_empty_categories() {
    let structure = GuildStructure {
        guild_id: "123".to_owned(),
        guild_name: "Test Guild".to_owned(),
        owner_id: "456".to_owned(),
        bot_id: "bot123".to_owned(),
        roles: vec![],
        channels: vec![],
        categories: vec![Channel {
            id: "1".to_owned(),
            name: "Empty Category".to_owned(),
            channel_type: ChannelType::GuildCategory,
            position: 0,
            parent_id: None,
            topic: None,
            permission_overwrites: vec![],
        }],
    };

    let report = audit_guild_structure(&structure);

    let empty_findings: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.title == "Empty category")
        .collect();

    assert_eq!(empty_findings.len(), 1);
    assert_eq!(empty_findings[0].severity, Severity::Info);
}

#[test]
fn audit_detects_roles_with_administrator() {
    let structure = GuildStructure {
        guild_id: "123".to_owned(),
        guild_name: "Test Guild".to_owned(),
        owner_id: "456".to_owned(),
        bot_id: "bot123".to_owned(),
        roles: vec![Role {
            id: "1".to_owned(),
            name: "Admin".to_owned(),
            permissions: "8".to_owned(), // Administrator
            position: 1,
            color: 0,
            hoist: false,
            managed: false,
            mentionable: false,
        }],
        channels: vec![],
        categories: vec![],
    };

    let report = audit_guild_structure(&structure);

    let admin_findings: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.title == "Role with Administrator permission")
        .collect();

    assert_eq!(admin_findings.len(), 1);
    assert_eq!(admin_findings[0].severity, Severity::High);
}

#[test]
fn audit_detects_everyone_dangerous_permissions() {
    let structure = GuildStructure {
        guild_id: "123".to_owned(),
        guild_name: "Test Guild".to_owned(),
        owner_id: "456".to_owned(),
        bot_id: "bot123".to_owned(),
        roles: vec![Role {
            id: "123".to_owned(), // @everyone
            name: "@everyone".to_owned(),
            permissions: format!("{}", permissions::MANAGE_CHANNELS), // Dangerous
            position: 0,
            color: 0,
            hoist: false,
            managed: false,
            mentionable: false,
        }],
        channels: vec![],
        categories: vec![],
    };

    let report = audit_guild_structure(&structure);

    let everyone_findings: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.title == "@everyone has dangerous permission")
        .collect();

    assert_eq!(everyone_findings.len(), 1);
    assert_eq!(everyone_findings[0].severity, Severity::Critical);
}

#[test]
fn audit_detects_bot_missing_permissions() {
    let structure = GuildStructure {
        guild_id: "123".to_owned(),
        guild_name: "Test Guild".to_owned(),
        owner_id: "456".to_owned(),
        bot_id: "bot123".to_owned(),
        roles: vec![Role {
            id: "1".to_owned(),
            name: "Bot Role".to_owned(),
            permissions: "0".to_owned(), // No permissions
            position: 1,
            color: 0,
            hoist: false,
            managed: true, // Bot role
            mentionable: false,
        }],
        channels: vec![],
        categories: vec![],
    };

    let report = audit_guild_structure(&structure);

    let bot_findings: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.title == "Bot missing required permission")
        .collect();

    assert_eq!(bot_findings.len(), 2); // Missing MANAGE_CHANNELS and MANAGE_ROLES
    assert!(bot_findings.iter().all(|f| f.severity == Severity::High));
}

#[test]
fn audit_detects_unmanageable_roles() {
    let structure = GuildStructure {
        guild_id: "123".to_owned(),
        guild_name: "Test Guild".to_owned(),
        owner_id: "456".to_owned(),
        bot_id: "bot123".to_owned(),
        roles: vec![
            Role {
                id: "1".to_owned(),
                name: "Bot Role".to_owned(),
                permissions: "0".to_owned(),
                position: 5,
                color: 0,
                hoist: false,
                managed: true,
                mentionable: false,
            },
            Role {
                id: "2".to_owned(),
                name: "High Role".to_owned(),
                permissions: "0".to_owned(),
                position: 10, // Above bot
                color: 0,
                hoist: false,
                managed: false,
                mentionable: false,
            },
        ],
        channels: vec![],
        categories: vec![],
    };

    let report = audit_guild_structure(&structure);

    let hierarchy_findings: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.title == "Role above bot in hierarchy")
        .collect();

    assert_eq!(hierarchy_findings.len(), 1);
    assert_eq!(hierarchy_findings[0].severity, Severity::Medium);
}

#[test]
fn audit_summary_counts_findings_by_severity() {
    let structure = GuildStructure {
        guild_id: "123".to_owned(),
        guild_name: "Test Guild".to_owned(),
        owner_id: "456".to_owned(),
        bot_id: "bot123".to_owned(),
        roles: vec![
            Role {
                id: "123".to_owned(),
                name: "@everyone".to_owned(),
                permissions: format!("{}", permissions::ADMINISTRATOR), // Critical
                position: 0,
                color: 0,
                hoist: false,
                managed: false,
                mentionable: false,
            },
            Role {
                id: "1".to_owned(),
                name: "Admin".to_owned(),
                permissions: "8".to_owned(), // High
                position: 1,
                color: 0,
                hoist: false,
                managed: false,
                mentionable: false,
            },
        ],
        channels: vec![Channel {
            id: "1".to_owned(),
            name: "orphan".to_owned(),
            channel_type: ChannelType::GuildText,
            position: 0,
            parent_id: None, // Low
            topic: None,
            permission_overwrites: vec![],
        }],
        categories: vec![Channel {
            id: "2".to_owned(),
            name: "empty".to_owned(),
            channel_type: ChannelType::GuildCategory,
            position: 0,
            parent_id: None, // Info
            topic: None,
            permission_overwrites: vec![],
        }],
    };

    let report = audit_guild_structure(&structure);

    assert!(report.summary.critical >= 1);
    assert!(report.summary.high >= 1);
    assert!(report.summary.low >= 1);
    assert!(report.summary.info >= 1);
    assert_eq!(
        report.summary.total_findings,
        report.summary.critical
            + report.summary.high
            + report.summary.medium
            + report.summary.low
            + report.summary.info
    );
}
