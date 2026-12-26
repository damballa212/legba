#![cfg(feature = "discord-admin")]

use legba::core::agent::{AgentIntent, AgentTool, ParsedAgentDecision, parse_agent_decision};
use legba::core::plans::{
    ActionKind, Plan, PlanStatus, PlannedAction, prepare_plan_for_confirmation,
};

#[test]
fn parses_generate_plan_decision_from_strict_json() {
    let parsed = parse_agent_decision(
        r#"{
            "intent": "generate_plan",
            "confidence": 0.94,
            "tool": "plans.ask",
            "arguments": {"prompt": "crea una categoria para bots"},
            "response": null
        }"#,
    )
    .expect("valid decision should parse");

    assert_eq!(parsed.intent, AgentIntent::GeneratePlan);
    assert_eq!(parsed.tool, Some(AgentTool::PlansAsk));
    assert_eq!(
        parsed.arguments.prompt.as_deref(),
        Some("crea una categoria para bots")
    );
}

#[test]
fn parses_clarify_decision_without_tool() {
    let parsed = parse_agent_decision(
        r#"{
            "intent": "clarify",
            "confidence": 0.42,
            "tool": null,
            "arguments": {},
            "response": "Quieres que lo audite o que genere un plan?"
        }"#,
    )
    .expect("clarify decision should parse");

    assert_eq!(parsed.intent, AgentIntent::Clarify);
    assert_eq!(parsed.tool, None);
    assert_eq!(
        parsed.response.as_deref(),
        Some("Quieres que lo audite o que genere un plan?")
    );
}

#[test]
fn rejects_unknown_intents_and_tools() {
    let err = parse_agent_decision(
        r#"{
            "intent": "delete_everything",
            "confidence": 1.0,
            "tool": "server.nuke",
            "arguments": {},
            "response": null
        }"#,
    )
    .expect_err("unknown variants should fail");

    assert!(err.to_string().contains("agent decision"));
}

#[test]
fn rejects_action_decisions_below_confidence_threshold() {
    let err = parse_agent_decision(
        r#"{
            "intent": "generate_plan",
            "confidence": 0.51,
            "tool": "plans.ask",
            "arguments": {"prompt": "mueve canales"},
            "response": null
        }"#,
    )
    .expect_err("low-confidence actions should fail");

    assert!(err.to_string().contains("confidence"));
}

#[test]
fn accepts_low_confidence_clarification() {
    let parsed: ParsedAgentDecision = parse_agent_decision(
        r#"{
            "intent": "clarify",
            "confidence": 0.2,
            "tool": null,
            "arguments": {},
            "response": "Necesito mas detalle."
        }"#,
    )
    .expect("clarification is allowed at low confidence");

    assert_eq!(parsed.intent, AgentIntent::Clarify);
}

#[test]
fn prepares_generated_plan_for_confirmation() {
    let mut plan = Plan::new("guild-1", Some("actualiza reglas".to_owned())).with_actions(vec![
        PlannedAction::new(ActionKind::UpdateTopic {
            channel_id: "channel-1".to_owned(),
            old_topic: None,
            new_topic: "Reglas del servidor".to_owned(),
        }),
    ]);

    assert_eq!(plan.status, PlanStatus::Draft);
    assert!(
        plan.actions
            .iter()
            .all(|action| action.dry_run_note.is_none())
    );

    prepare_plan_for_confirmation(&mut plan);

    assert_eq!(plan.status, PlanStatus::DryRun);
    assert!(
        plan.actions
            .iter()
            .all(|action| action.dry_run_note.is_some())
    );
}
