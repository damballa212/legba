use tracing::{debug, info};

use crate::core::{
    discord::{ChannelType, GuildStructure, Role, models::permissions, parse_permissions},
    plans::{ActionKind, Plan, PlannedAction},
    safety::{ActionableFinding, AuditFinding, AuditReport, Severity},
};

/// Generate a plan from an audit report.
///
/// Pass `structure` when available so the generator can look up current
/// permission values and category IDs. Without it, findings that require
/// that context are silently skipped.
pub fn generate_plan_from_audit(
    guild_id: impl Into<String>,
    report: &AuditReport,
    options: GenerationOptions,
    structure: Option<&GuildStructure>,
) -> Plan {
    let guild_id = guild_id.into();
    info!(
        guild_id = %guild_id,
        findings = report.findings.len(),
        "generating plan from audit report"
    );

    let structure =
        structure.filter(|snapshot| snapshot.guild_id == guild_id && report.guild_id == guild_id);
    let mut actions = Vec::new();
    let mut targets = std::collections::HashSet::new();

    let filtered_findings: Vec<&AuditFinding> = report
        .findings
        .iter()
        .filter(|f| severity_level(&f.severity) >= severity_level(&options.min_severity))
        .collect();

    debug!(
        total_findings = report.findings.len(),
        filtered_findings = filtered_findings.len(),
        min_severity = ?options.min_severity,
        "filtered findings by severity"
    );

    let mut sorted_findings = filtered_findings;
    sorted_findings.sort_by_key(|b| std::cmp::Reverse(severity_level(&b.severity)));

    for finding in sorted_findings {
        if let Some(max) = options.max_actions
            && actions.len() >= max
        {
            break;
        }
        if let Some(snapshot) = structure
            && let Some(action) = finding_to_action(finding, &options, snapshot)
            && targets.insert(finding.resource_id.as_deref())
        {
            actions.push(PlannedAction::new(action));
        }
    }

    info!(
        actions_generated = actions.len(),
        "plan generation complete"
    );

    let description = format!("Audit plan with {} proposed changes", actions.len());

    Plan::new(guild_id, Some(description)).with_actions(actions)
}

fn finding_to_action(
    finding: &AuditFinding,
    options: &GenerationOptions,
    structure: &GuildStructure,
) -> Option<ActionKind> {
    match finding.actionable(structure)? {
        ActionableFinding::Uncategorized(channel) if options.fix_organization => {
            let target = structure.categories.iter().find(|category| {
                category.channel_type == ChannelType::GuildCategory && category.id != channel.id
            })?;
            Some(ActionKind::MoveChannel {
                channel_id: channel.id.clone(),
                channel_name: channel.name.clone(),
                old_category_id: None,
                new_category_id: target.id.clone(),
                new_category_name: target.name.clone(),
            })
        }
        // Protected roles stay in the audit for manual review.
        ActionableFinding::EveryonePermissions(role, mask) => {
            debug!(role_id = %role.id, mask, "manual permission review required");
            None
        }
        ActionableFinding::Administrator(role)
            if options.fix_admin_roles && !role.managed && role.id != structure.guild_id =>
        {
            Some(remove_permissions(role, permissions::ADMINISTRATOR))
        }
        _ => None,
    }
}

fn remove_permissions(role: &Role, mask: u64) -> ActionKind {
    let old_permissions = parse_permissions(&role.permissions);
    ActionKind::ModifyRolePermissions {
        role_id: role.id.clone(),
        role_name: role.name.clone(),
        old_permissions,
        new_permissions: old_permissions & !mask,
    }
}

/// Options for plan generation
#[derive(Debug, Clone)]
pub struct GenerationOptions {
    /// Minimum severity level to include
    pub min_severity: Severity,
    /// Whether to fix organization issues (channels without category, etc.)
    pub fix_organization: bool,
    /// Whether to fix roles with Administrator permission
    pub fix_admin_roles: bool,
    /// Maximum number of actions to generate
    pub max_actions: Option<usize>,
}

impl Default for GenerationOptions {
    fn default() -> Self {
        Self {
            min_severity: Severity::Low,
            fix_organization: true,
            fix_admin_roles: false,
            max_actions: Some(50),
        }
    }
}

impl GenerationOptions {
    /// Create options for conservative generation (only safe, low-risk actions)
    pub fn conservative() -> Self {
        Self {
            min_severity: Severity::Medium,
            fix_organization: true,
            fix_admin_roles: false,
            max_actions: Some(20),
        }
    }

    /// Create options for aggressive generation (fix everything possible)
    pub fn aggressive() -> Self {
        Self {
            min_severity: Severity::Info,
            fix_organization: true,
            fix_admin_roles: true,
            max_actions: Some(100),
        }
    }

    /// Create options that only address critical and high severity issues
    pub fn critical_only() -> Self {
        Self {
            min_severity: Severity::High,
            fix_organization: false,
            fix_admin_roles: true,
            max_actions: Some(30),
        }
    }
}

/// Convert severity to numeric level for comparison
fn severity_level(severity: &Severity) -> u8 {
    match severity {
        Severity::Critical => 5,
        Severity::High => 4,
        Severity::Medium => 3,
        Severity::Low => 2,
        Severity::Info => 1,
    }
}

#[cfg(test)]
pub fn generate_example_plan(guild_id: impl Into<String>) -> Plan {
    let actions = ["welcome", "rules", "announcements"]
        .into_iter()
        .map(|name| {
            PlannedAction::new(ActionKind::CreateTextChannel {
                name: name.into(),
                category_id: String::new(),
                topic: None,
                position: None,
            })
        })
        .collect();
    Plan::new(guild_id, Some("Example preview only".into())).with_actions(actions)
}

#[cfg(test)]
mod safety_tests {
    use super::*;
    use crate::core::{
        plans::{PlanStatus, prepare_plan_for_confirmation, validate_plan},
        safety::audit_guild_structure,
    };

    #[test]
    fn example_actions_cannot_advance_to_confirmation() {
        let mut plan = generate_example_plan("123");
        let validation = validate_plan(&plan);
        assert!(!validation.valid);
        for action in &plan.actions {
            assert!(
                validation
                    .errors
                    .iter()
                    .any(|error| error.action_id == Some(action.id))
            );
        }
        prepare_plan_for_confirmation(&mut plan);
        assert_eq!(plan.status, PlanStatus::Draft);
    }

    fn snapshot() -> GuildStructure {
        let role = |id: &str, position, managed| Role {
            id: id.into(),
            name: format!("Role {id}"),
            permissions: (1024 | permissions::ADMINISTRATOR).to_string(),
            position,
            color: 0,
            managed,
            hoist: false,
            mentionable: false,
        };
        GuildStructure {
            guild_id: "123".into(),
            guild_name: "Test".into(),
            bot_id: "456".into(),
            owner_id: "789".into(),
            categories: vec![],
            channels: vec![],
            roles: vec![
                role("123", 0, false),
                role("4", 1, true),
                role("5", 3, true),
            ],
        }
    }

    #[test]
    fn protected_findings_remain_manual_and_cannot_advance() {
        let structure = snapshot();
        let report = audit_guild_structure(&structure);
        for id in ["123", "4"] {
            assert!(
                report.findings.iter().any(|f| {
                    f.resource_id.as_deref() == Some(id) && f.severity == Severity::High
                })
            );
        }
        assert!(report.findings.iter().any(|f| {
            f.resource_id.as_deref() == Some("123") && f.severity == Severity::Critical
        }));
        for options in [
            GenerationOptions::aggressive(),
            GenerationOptions::critical_only(),
        ] {
            let mut plan = generate_plan_from_audit("123", &report, options, Some(&structure));
            assert!(plan.actions.is_empty());
            assert!(!validate_plan(&plan).valid);
            prepare_plan_for_confirmation(&mut plan);
            assert_eq!(plan.status, PlanStatus::Draft);
        }
    }

    #[test]
    fn manual_findings_do_not_consume_the_action_limit() {
        let mut structure = snapshot();
        let mut editable = structure.roles[1].clone();
        editable.id = "6".into();
        editable.name = "Staff".into();
        editable.managed = false;
        structure.roles.push(editable);
        let mut report = audit_guild_structure(&structure);
        for finding in &mut report.findings {
            finding.title.clear();
            finding.description.clear();
        }
        let generate = |guild: &str| {
            let mut options = GenerationOptions::aggressive();
            options.max_actions = Some(1);
            generate_plan_from_audit(guild, &report, options, Some(&structure))
        };
        assert!(generate("999").actions.is_empty());
        let plan = generate("123");
        assert!(validate_plan(&plan).valid);
        assert_eq!(plan.actions.len(), 1);
        assert_eq!(
            plan.actions[0].action,
            ActionKind::ModifyRolePermissions {
                role_id: "6".into(),
                role_name: "Staff".into(),
                old_permissions: 1024 | permissions::ADMINISTRATOR,
                new_permissions: 1024,
            }
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_options_default_is_balanced() {
        let opts = GenerationOptions::default();
        assert_eq!(opts.min_severity, Severity::Low);
        assert!(opts.fix_organization);
    }

    #[test]
    fn generation_options_conservative_is_safe() {
        let opts = GenerationOptions::conservative();
        assert_eq!(opts.min_severity, Severity::Medium);
        assert!(opts.fix_organization);
        assert!(!opts.fix_admin_roles);
    }

    #[test]
    fn generation_options_aggressive_fixes_everything() {
        let opts = GenerationOptions::aggressive();
        assert_eq!(opts.min_severity, Severity::Info);
        assert!(opts.fix_organization);
        assert!(opts.fix_admin_roles);
    }

    #[test]
    fn generation_options_critical_only_high_severity() {
        let opts = GenerationOptions::critical_only();
        assert_eq!(opts.min_severity, Severity::High);
        assert!(!opts.fix_organization);
        assert!(opts.fix_admin_roles);
    }

    #[test]
    fn severity_level_orders_correctly() {
        assert!(severity_level(&Severity::Critical) > severity_level(&Severity::High));
        assert!(severity_level(&Severity::High) > severity_level(&Severity::Medium));
        assert!(severity_level(&Severity::Medium) > severity_level(&Severity::Low));
        assert!(severity_level(&Severity::Low) > severity_level(&Severity::Info));
    }
}
