use tracing::{debug, info};

use crate::core::{
    discord::{GuildStructure, models::permissions, parse_permissions},
    plans::{ActionKind, Plan, PlannedAction},
    safety::{AuditFinding, AuditReport, Severity},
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

    let mut actions = Vec::new();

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
        if let Some(action) = finding_to_action(finding, &options, structure) {
            actions.push(PlannedAction::new(action));
        }
    }

    info!(
        actions_generated = actions.len(),
        "plan generation complete"
    );

    let description = format!(
        "Auto-generated plan from audit: {} findings addressed",
        actions.len()
    );

    Plan::new(guild_id, Some(description)).with_actions(actions)
}

fn finding_to_action(
    finding: &AuditFinding,
    options: &GenerationOptions,
    structure: Option<&GuildStructure>,
) -> Option<ActionKind> {
    match finding.category.as_str() {
        "organization" => handle_organization_finding(finding, options, structure),
        "permissions" => handle_permissions_finding(finding, options, structure),
        "bot" => None, // Hierarchy changes require manual Discord UI intervention
        _ => {
            debug!(category = %finding.category, title = %finding.title, "unknown category, skipping");
            None
        }
    }
}

fn handle_organization_finding(
    finding: &AuditFinding,
    options: &GenerationOptions,
    structure: Option<&GuildStructure>,
) -> Option<ActionKind> {
    if finding.title.contains("Channel without category") && options.fix_organization {
        let channel_id = finding.resource_id.as_ref()?;
        let structure = structure?;
        // Pick the first available category as the target
        let target = structure.categories.first()?;
        let channel_name = structure
            .channels
            .iter()
            .find(|ch| &ch.id == channel_id)
            .map(|ch| ch.name.clone())
            .unwrap_or_else(|| channel_id.clone());
        debug!(
            channel_id = %channel_id,
            target_category = %target.id,
            "generating MoveChannel action"
        );
        Some(ActionKind::MoveChannel {
            channel_id: channel_id.clone(),
            channel_name,
            old_category_id: None,
            new_category_id: target.id.clone(),
            new_category_name: target.name.clone(),
        })
    } else {
        // Empty-category deletion is not supported via the Discord REST API
        None
    }
}

fn handle_permissions_finding(
    finding: &AuditFinding,
    options: &GenerationOptions,
    structure: Option<&GuildStructure>,
) -> Option<ActionKind> {
    let structure = structure?;

    if finding.title.contains("@everyone has dangerous permission")
        && options.fix_dangerous_permissions
    {
        let role_id = finding.resource_id.as_ref()?;
        let role = structure.roles.iter().find(|r| &r.id == role_id)?;
        let old_perms = parse_permissions(&role.permissions);
        let new_perms = old_perms & !permissions::MENTION_EVERYONE;
        debug!(
            role_id = %role_id,
            old_perms,
            new_perms,
            "generating ModifyRolePermissions: remove MENTION_EVERYONE"
        );
        Some(ActionKind::ModifyRolePermissions {
            role_id: role_id.clone(),
            role_name: role.name.clone(),
            old_permissions: old_perms,
            new_permissions: new_perms,
        })
    } else if finding.title.contains("Role with Administrator permission")
        && options.fix_admin_roles
    {
        let role_id = finding.resource_id.as_ref()?;
        let role = structure.roles.iter().find(|r| &r.id == role_id)?;
        // Managed roles (e.g. bot integration roles) cannot be modified via the API
        if role.managed {
            debug!(role_id = %role_id, role_name = %role.name, "skipping managed role");
            return None;
        }
        let old_perms = parse_permissions(&role.permissions);
        let new_perms = old_perms & !permissions::ADMINISTRATOR;
        debug!(
            role_id = %role_id,
            old_perms,
            new_perms,
            "generating ModifyRolePermissions: remove ADMINISTRATOR"
        );
        Some(ActionKind::ModifyRolePermissions {
            role_id: role_id.clone(),
            role_name: role.name.clone(),
            old_permissions: old_perms,
            new_permissions: new_perms,
        })
    } else {
        None
    }
}

/// Options for plan generation
#[derive(Debug, Clone)]
pub struct GenerationOptions {
    /// Minimum severity level to include
    pub min_severity: Severity,
    /// Whether to fix organization issues (channels without category, etc.)
    pub fix_organization: bool,
    /// Whether to remove empty categories
    pub remove_empty_categories: bool,
    /// Whether to fix dangerous permissions
    pub fix_dangerous_permissions: bool,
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
            remove_empty_categories: false,
            fix_dangerous_permissions: false,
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
            remove_empty_categories: false,
            fix_dangerous_permissions: false,
            fix_admin_roles: false,
            max_actions: Some(20),
        }
    }

    /// Create options for aggressive generation (fix everything possible)
    pub fn aggressive() -> Self {
        Self {
            min_severity: Severity::Info,
            fix_organization: true,
            remove_empty_categories: true,
            fix_dangerous_permissions: true,
            fix_admin_roles: true,
            max_actions: Some(100),
        }
    }

    /// Create options that only address critical and high severity issues
    pub fn critical_only() -> Self {
        Self {
            min_severity: Severity::High,
            fix_organization: false,
            remove_empty_categories: false,
            fix_dangerous_permissions: true,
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

/// Generate a simple example plan for demonstration
pub fn generate_example_plan(guild_id: impl Into<String>) -> Plan {
    let actions = vec![
        PlannedAction::new(ActionKind::CreateCategory {
            name: "📋 INFORMACIÓN".to_string(),
            position: Some(0),
        }),
        PlannedAction::new(ActionKind::CreateTextChannel {
            name: "bienvenida".to_string(),
            category_id: "PLACEHOLDER_CATEGORY_ID".to_string(),
            topic: Some("Canal de bienvenida para nuevos miembros".to_string()),
            position: Some(0),
        }),
        PlannedAction::new(ActionKind::CreateTextChannel {
            name: "reglas".to_string(),
            category_id: "PLACEHOLDER_CATEGORY_ID".to_string(),
            topic: Some("Reglas del servidor".to_string()),
            position: Some(1),
        }),
    ];

    Plan::new(
        guild_id,
        Some("Plan de ejemplo: Organizar canales de información".to_string()),
    )
    .with_actions(actions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_options_default_is_balanced() {
        let opts = GenerationOptions::default();
        assert_eq!(opts.min_severity, Severity::Low);
        assert!(opts.fix_organization);
        assert!(!opts.remove_empty_categories);
        assert!(!opts.fix_dangerous_permissions);
    }

    #[test]
    fn generation_options_conservative_is_safe() {
        let opts = GenerationOptions::conservative();
        assert_eq!(opts.min_severity, Severity::Medium);
        assert!(opts.fix_organization);
        assert!(!opts.remove_empty_categories);
        assert!(!opts.fix_dangerous_permissions);
        assert!(!opts.fix_admin_roles);
    }

    #[test]
    fn generation_options_aggressive_fixes_everything() {
        let opts = GenerationOptions::aggressive();
        assert_eq!(opts.min_severity, Severity::Info);
        assert!(opts.fix_organization);
        assert!(opts.remove_empty_categories);
        assert!(opts.fix_dangerous_permissions);
        assert!(opts.fix_admin_roles);
    }

    #[test]
    fn generation_options_critical_only_high_severity() {
        let opts = GenerationOptions::critical_only();
        assert_eq!(opts.min_severity, Severity::High);
        assert!(!opts.fix_organization);
        assert!(opts.fix_dangerous_permissions);
        assert!(opts.fix_admin_roles);
    }

    #[test]
    fn severity_level_orders_correctly() {
        assert!(severity_level(&Severity::Critical) > severity_level(&Severity::High));
        assert!(severity_level(&Severity::High) > severity_level(&Severity::Medium));
        assert!(severity_level(&Severity::Medium) > severity_level(&Severity::Low));
        assert!(severity_level(&Severity::Low) > severity_level(&Severity::Info));
    }

    #[test]
    fn generate_example_plan_creates_valid_plan() {
        let plan = generate_example_plan("guild123");
        assert_eq!(plan.guild_id, "guild123");
        assert_eq!(plan.actions.len(), 3);
        assert!(plan.description.is_some());
    }
}
