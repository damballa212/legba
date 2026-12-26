#![cfg(feature = "discord-admin")]

// Fase 5: Historial de Auditorías
// Tests for audit log models and functionality

use legba::core::audit::{AuditAction, AuditLog, AuditLogQuery, AuditStatus, PaginationInfo};
use serde_json::json;

#[test]
fn audit_log_new_creates_with_defaults() {
    let log = AuditLog::new(
        "guild123",
        AuditAction::FetchStructure,
        AuditStatus::Success,
    );

    assert_eq!(log.guild_id, "guild123");
    assert_eq!(log.action, AuditAction::FetchStructure);
    assert_eq!(log.status, AuditStatus::Success);
    assert!(log.actor_user_id.is_none());
    assert!(log.metadata.is_object());
}

#[test]
fn audit_log_with_actor_sets_user_id() {
    let log = AuditLog::new("guild123", AuditAction::PerformAudit, AuditStatus::Success)
        .with_actor("user456");

    assert_eq!(log.actor_user_id, Some("user456".to_string()));
}

#[test]
fn audit_log_with_metadata_sets_json() {
    let metadata = json!({
        "findings_count": 5,
        "critical": 1
    });

    let log = AuditLog::new("guild123", AuditAction::PerformAudit, AuditStatus::Success)
        .with_metadata(metadata.clone());

    assert_eq!(log.metadata, metadata);
}

#[test]
fn audit_action_label_returns_human_readable_text() {
    assert_eq!(AuditAction::FetchStructure.label(), "Fetch Guild Structure");
    assert_eq!(AuditAction::PerformAudit.label(), "Perform Security Audit");
    assert_eq!(AuditAction::CreatePlan.label(), "Create Plan");
    assert_eq!(AuditAction::ValidatePlan.label(), "Validate Plan");
    assert_eq!(AuditAction::DryRunPlan.label(), "Dry-Run Plan");
    assert_eq!(AuditAction::ConfirmPlan.label(), "Confirm Plan");
    assert_eq!(AuditAction::ApplyPlan.label(), "Apply Plan");
    assert_eq!(AuditAction::RollbackPlan.label(), "Rollback Plan");
    assert_eq!(AuditAction::CreateChannel.label(), "Create Channel");
    assert_eq!(AuditAction::ModifyChannel.label(), "Modify Channel");
    assert_eq!(AuditAction::DeleteChannel.label(), "Delete Channel");
    assert_eq!(AuditAction::CreateRole.label(), "Create Role");
    assert_eq!(AuditAction::ModifyRole.label(), "Modify Role");
    assert_eq!(AuditAction::DeleteRole.label(), "Delete Role");
}

#[test]
fn audit_status_has_all_states() {
    let success = AuditStatus::Success;
    let failed = AuditStatus::Failed;
    let in_progress = AuditStatus::InProgress;

    assert_eq!(format!("{:?}", success), "Success");
    assert_eq!(format!("{:?}", failed), "Failed");
    assert_eq!(format!("{:?}", in_progress), "InProgress");
}

#[test]
fn audit_log_query_default_page_is_one() {
    let query: AuditLogQuery = serde_json::from_str("{}").unwrap();
    assert_eq!(query.page, 1);
}

#[test]
fn audit_log_query_default_page_size_is_fifty() {
    let query: AuditLogQuery = serde_json::from_str("{}").unwrap();
    assert_eq!(query.page_size, 50);
}

#[test]
fn audit_log_query_offset_calculates_correctly() {
    let query = AuditLogQuery {
        action: None,
        status: None,
        actor_user_id: None,
        start_date: None,
        end_date: None,
        page: 1,
        page_size: 50,
    };
    assert_eq!(query.offset(), 0);

    let query2 = AuditLogQuery {
        action: None,
        status: None,
        actor_user_id: None,
        start_date: None,
        end_date: None,
        page: 2,
        page_size: 50,
    };
    assert_eq!(query2.offset(), 50);

    let query3 = AuditLogQuery {
        action: None,
        status: None,
        actor_user_id: None,
        start_date: None,
        end_date: None,
        page: 3,
        page_size: 25,
    };
    assert_eq!(query3.offset(), 50);
}

#[test]
fn audit_log_query_limit_caps_at_100() {
    let query = AuditLogQuery {
        action: None,
        status: None,
        actor_user_id: None,
        start_date: None,
        end_date: None,
        page: 1,
        page_size: 150,
    };
    assert_eq!(query.limit(), 100);

    let query2 = AuditLogQuery {
        action: None,
        status: None,
        actor_user_id: None,
        start_date: None,
        end_date: None,
        page: 1,
        page_size: 50,
    };
    assert_eq!(query2.limit(), 50);
}

#[test]
fn pagination_info_calculates_total_pages() {
    let pagination = PaginationInfo::new(1, 50, 150);
    assert_eq!(pagination.total_pages, 3);
    assert_eq!(pagination.total_count, 150);
}

#[test]
fn pagination_info_has_next_when_not_last_page() {
    let pagination = PaginationInfo::new(1, 50, 150);
    assert!(pagination.has_next);
    assert!(!pagination.has_prev);
}

#[test]
fn pagination_info_has_prev_when_not_first_page() {
    let pagination = PaginationInfo::new(2, 50, 150);
    assert!(pagination.has_next);
    assert!(pagination.has_prev);
}

#[test]
fn pagination_info_no_next_on_last_page() {
    let pagination = PaginationInfo::new(3, 50, 150);
    assert!(!pagination.has_next);
    assert!(pagination.has_prev);
}

#[test]
fn pagination_info_handles_partial_last_page() {
    let pagination = PaginationInfo::new(1, 50, 75);
    assert_eq!(pagination.total_pages, 2);
    assert!(pagination.has_next);
}

#[test]
fn audit_action_serializes_to_snake_case() {
    let action = AuditAction::FetchStructure;
    let json = serde_json::to_string(&action).unwrap();
    assert!(json.contains("fetch_structure"));
}

#[test]
fn audit_status_serializes_to_snake_case() {
    let status = AuditStatus::InProgress;
    let json = serde_json::to_string(&status).unwrap();
    assert!(json.contains("in_progress"));
}

#[test]
fn audit_log_query_can_filter_by_action() {
    let json = r#"{"action": "perform_audit"}"#;
    let query: AuditLogQuery = serde_json::from_str(json).unwrap();
    assert!(query.action.is_some());
    assert_eq!(query.action.unwrap(), AuditAction::PerformAudit);
}

#[test]
fn audit_log_query_can_filter_by_status() {
    let json = r#"{"status": "success"}"#;
    let query: AuditLogQuery = serde_json::from_str(json).unwrap();
    assert!(query.status.is_some());
    assert_eq!(query.status.unwrap(), AuditStatus::Success);
}

#[test]
fn audit_log_query_can_filter_by_actor() {
    let json = r#"{"actor_user_id": "user123"}"#;
    let query: AuditLogQuery = serde_json::from_str(json).unwrap();
    assert_eq!(query.actor_user_id, Some("user123".to_string()));
}

#[test]
fn audit_log_query_can_set_custom_page_size() {
    let json = r#"{"page": 2, "page_size": 25}"#;
    let query: AuditLogQuery = serde_json::from_str(json).unwrap();
    assert_eq!(query.page, 2);
    assert_eq!(query.page_size, 25);
}
