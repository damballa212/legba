use std::collections::HashMap;

use crate::core::discord::GuildStructure;
use crate::core::plans::models::{
    ActionKind, DryRunAction, DryRunResult, DryRunSummary, Plan, PlanStatus, PlannedAction,
};

/// Simulate a plan without touching Discord.
///
/// For each `PlannedAction` we generate a human-readable note describing
/// exactly what *would* happen, any caveats, and whether the action is
/// sensitive.  No external calls are made — this is 100% deterministic.
pub fn dry_run_plan(plan: &Plan) -> DryRunResult {
    dry_run_plan_with_lookup(plan, &DisplayLookup::default())
}

pub fn dry_run_plan_with_structure(plan: &Plan, structure: &GuildStructure) -> DryRunResult {
    dry_run_plan_with_lookup(plan, &DisplayLookup::from_structure(structure))
}

fn dry_run_plan_with_lookup(plan: &Plan, lookup: &DisplayLookup) -> DryRunResult {
    let actions: Vec<DryRunAction> = plan
        .actions
        .iter()
        .map(|action| simulate_action(action, lookup))
        .collect();

    let sensitive_actions = actions.iter().filter(|a| a.is_sensitive).count();

    DryRunResult {
        plan_id: plan.id,
        guild_id: plan.guild_id.clone(),
        description: plan.description.clone(),
        summary: DryRunSummary {
            total_actions: actions.len(),
            sensitive_actions,
        },
        has_sensitive_actions: sensitive_actions > 0,
        actions,
    }
}

/// Populate dry-run notes and advance a valid generated plan to confirmation-ready state.
pub fn prepare_plan_for_confirmation(plan: &mut Plan) -> DryRunResult {
    let result = dry_run_plan(plan);

    apply_dry_run_result(plan, &result);
    result
}

pub fn prepare_plan_for_confirmation_with_structure(
    plan: &mut Plan,
    structure: &GuildStructure,
) -> DryRunResult {
    let result = dry_run_plan_with_structure(plan, structure);

    apply_dry_run_result(plan, &result);
    result
}

fn apply_dry_run_result(plan: &mut Plan, result: &DryRunResult) {
    plan.status = PlanStatus::DryRun;
    plan.updated_at = time::OffsetDateTime::now_utc();

    for action in &mut plan.actions {
        if let Some(dry_run_action) = result.actions.iter().find(|item| item.id == action.id) {
            action.dry_run_note = Some(dry_run_action.note.clone());
        }
    }
}

fn simulate_action(planned: &PlannedAction, lookup: &DisplayLookup) -> DryRunAction {
    let described = describe_action(&planned.action, lookup);
    let is_sensitive = planned.action.is_sensitive();

    DryRunAction {
        id: planned.id,
        label: described.label,
        kind: described.kind,
        note: described.note,
        is_sensitive,
    }
}

#[derive(Default)]
struct DisplayLookup {
    channels: HashMap<String, String>,
}

impl DisplayLookup {
    fn from_structure(structure: &GuildStructure) -> Self {
        let channels = structure
            .channels
            .iter()
            .chain(structure.categories.iter())
            .map(|channel| (channel.id.clone(), format!("#{}", channel.name)))
            .collect();
        Self { channels }
    }

    fn channel(&self, id: &str) -> String {
        self.channels
            .get(id)
            .cloned()
            .unwrap_or_else(|| "el canal indicado".to_owned())
    }

    fn category(&self, id: &str) -> String {
        self.channels
            .get(id)
            .cloned()
            .unwrap_or_else(|| "la categoría indicada".to_owned())
    }
}

struct DescribedAction {
    label: String,
    kind: String,
    note: String,
}

fn describe_action(action: &ActionKind, lookup: &DisplayLookup) -> DescribedAction {
    match action {
        ActionKind::CreateCategory { name, position } => {
            let pos_info = position
                .map(|p| format!(" en la posición {p}"))
                .unwrap_or_default();
            DescribedAction {
                label: format!("Crear categoría «{name}»"),
                kind: "create_category".to_owned(),
                note: format!(
                    "Crearía una nueva categoría llamada «{name}»{pos_info}. \
                     Es una acción no destructiva; se puede revertir eliminando la categoría."
                ),
            }
        }

        ActionKind::CreateTextChannel {
            name,
            category_id,
            topic,
            position,
        } => {
            let topic_info = topic
                .as_deref()
                .map(|t| format!(" con descripción «{t}»"))
                .unwrap_or_default();
            let pos_info = position
                .map(|p| format!(" en la posición {p}"))
                .unwrap_or_default();
            let category = lookup.category(category_id);
            DescribedAction {
                label: format!("Crear canal de texto #{name}"),
                kind: "create_text_channel".to_owned(),
                note: format!(
                    "Crearía el canal de texto #{name}{topic_info}{pos_info} dentro de {category}. \
                     Se puede revertir eliminando el canal."
                ),
            }
        }

        ActionKind::CreateVoiceChannel {
            name,
            category_id,
            position,
        } => {
            let pos_info = position
                .map(|p| format!(" en la posición {p}"))
                .unwrap_or_default();
            let category = lookup.category(category_id);
            DescribedAction {
                label: format!("Crear canal de voz «{name}»"),
                kind: "create_voice_channel".to_owned(),
                note: format!(
                    "Crearía el canal de voz «{name}»{pos_info} dentro de {category}. \
                     Se puede revertir eliminando el canal."
                ),
            }
        }

        ActionKind::RenameChannel {
            old_name, new_name, ..
        } => DescribedAction {
            label: format!("Renombrar #{old_name} a #{new_name}"),
            kind: "rename_channel".to_owned(),
            note: format!(
                "Renombraría el canal #{old_name} a #{new_name}. \
                 Se puede revertir restaurando el nombre #{old_name}."
            ),
        },

        ActionKind::MoveChannel {
            channel_name,
            new_category_name,
            old_category_id,
            ..
        } => {
            let from_info = if old_category_id.is_some() {
                " (actualmente en otra categoría)".to_owned()
            } else {
                " (sin categoría)".to_owned()
            };
            DescribedAction {
                label: format!("Mover #{channel_name} a «{new_category_name}»"),
                kind: "move_channel".to_owned(),
                note: format!(
                    "Movería #{channel_name}{from_info} a la categoría «{new_category_name}». \
                     Se puede revertir moviéndolo de vuelta."
                ),
            }
        }

        ActionKind::CreateRole {
            name,
            permissions,
            color,
            hoist,
            mentionable,
        } => {
            let sensitive_note = if *permissions != 0 {
                format!(
                    " ⚠ El rol incluye permisos distintos de cero ({permissions}); revísalo con cuidado."
                )
            } else {
                String::new()
            };
            DescribedAction {
                label: format!("Crear rol «{name}»"),
                kind: "create_role".to_owned(),
                note: format!(
                    "Crearía el rol «{name}» con color {color}, destacado={hoist}, \
                     mencionable={mentionable}.{sensitive_note} \
                     Se puede revertir eliminando el rol."
                ),
            }
        }

        ActionKind::UpdateTopic {
            channel_id,
            old_topic,
            new_topic,
        } => {
            let from_info = old_topic
                .as_deref()
                .map(|t| format!("«{t}»"))
                .unwrap_or_else(|| "sin descripción".to_owned());
            let channel = lookup.channel(channel_id);
            DescribedAction {
                label: format!("Actualizar descripción de {channel}"),
                kind: "update_topic".to_owned(),
                note: format!(
                    "Actualizaría la descripción de {channel} de {from_info} a «{new_topic}». \
                     Se puede revertir restaurando la descripción anterior."
                ),
            }
        }

        ActionKind::ModifyRolePermissions {
            role_name,
            old_permissions,
            new_permissions,
            ..
        } => DescribedAction {
            label: format!("Modificar permisos de «{role_name}»"),
            kind: "modify_role_permissions".to_owned(),
            note: format!(
                "Modificaría los permisos del rol «{role_name}» de {old_permissions} a {new_permissions}. \
                 ⚠ Acción sensible: cambia permisos de rol. \
                 Se puede revertir restaurando el valor original ({old_permissions})."
            ),
        },

        ActionKind::SetChannelPermissions {
            channel_name,
            overwrite_name,
            allow,
            deny,
            ..
        } => {
            let mut parts = Vec::new();
            if *allow != 0 {
                parts.push(format!("permite bits={allow}"));
            }
            if *deny != 0 {
                parts.push(format!("deniega bits={deny}"));
            }
            let summary = if parts.is_empty() {
                "sin cambios de bits".to_owned()
            } else {
                parts.join(", ")
            };
            DescribedAction {
                label: format!("Permisos en #{channel_name} para {overwrite_name}"),
                kind: "set_channel_permissions".to_owned(),
                note: format!(
                    "Establecería overrides de permisos en #{channel_name} para {overwrite_name}: {summary}. \
                     ⚠ Acción sensible: cambia acceso al canal. \
                     Se puede revertir eliminando el override."
                ),
            }
        }
    }
}
