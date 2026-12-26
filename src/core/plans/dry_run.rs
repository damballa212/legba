use std::collections::HashMap;

use super::validate::validate_plan;
use crate::core::discord::{Channel, GuildStructure, Role};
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
    if plan.guild_id != structure.guild_id {
        return dry_run_plan(plan);
    }
    dry_run_plan_with_lookup(plan, &DisplayLookup::from_structure(structure))
}

fn dry_run_plan_with_lookup(plan: &Plan, lookup: &DisplayLookup<'_>) -> DryRunResult {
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
    if plan.guild_id != structure.guild_id {
        return dry_run_plan(plan);
    }
    let result = dry_run_plan_with_structure(plan, structure);

    apply_dry_run_result(plan, &result);
    result
}

fn apply_dry_run_result(plan: &mut Plan, result: &DryRunResult) {
    if !matches!(plan.status, PlanStatus::Draft | PlanStatus::Validated)
        || !validate_plan(plan).valid
    {
        return;
    }
    plan.status = PlanStatus::DryRun;
    plan.updated_at = time::OffsetDateTime::now_utc();
    for (action, preview) in plan.actions.iter_mut().zip(&result.actions) {
        action.dry_run_note = Some(preview.note.clone());
    }
}

fn simulate_action(planned: &PlannedAction, lookup: &DisplayLookup<'_>) -> DryRunAction {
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
struct DisplayLookup<'a> {
    channels: HashMap<&'a str, &'a Channel>,
    roles: HashMap<&'a str, &'a Role>,
}

impl<'a> DisplayLookup<'a> {
    fn from_structure(structure: &'a GuildStructure) -> Self {
        let channels = structure
            .channels
            .iter()
            .chain(structure.categories.iter())
            .map(|channel| (channel.id.as_str(), channel))
            .collect();
        let roles = structure
            .roles
            .iter()
            .map(|role| (role.id.as_str(), role))
            .collect();
        Self { channels, roles }
    }

    fn channel(&self, id: &str) -> String {
        self.channels
            .get(id)
            .map(|channel| format!("#{}", channel.name))
            .unwrap_or_else(|| "el canal indicado".to_owned())
    }

    fn category(&self, id: &str) -> String {
        self.channels
            .get(id)
            .map(|channel| format!("#{}", channel.name))
            .unwrap_or_else(|| "la categoría indicada".to_owned())
    }
}

struct DescribedAction {
    label: String,
    kind: String,
    note: String,
}

fn describe_action(action: &ActionKind, lookup: &DisplayLookup<'_>) -> DescribedAction {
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
                     Al revertir se elimina el canal y su contenido."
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
                     Al revertir se elimina el canal y su contenido."
                ),
            }
        }

        ActionKind::RenameChannel {
            channel_id,
            old_name,
            new_name,
        } => {
            let old_name = lookup
                .channels
                .get(channel_id.as_str())
                .map_or(old_name, |ch| &ch.name);
            DescribedAction {
                label: format!("Renombrar #{old_name} a #{new_name}"),
                kind: "rename_channel".to_owned(),
                note: format!(
                    "Renombraría el canal #{old_name} a #{new_name}. \
                 Se puede revertir restaurando el nombre #{old_name}."
                ),
            }
        }

        ActionKind::MoveChannel {
            channel_name,
            new_category_name,
            old_category_id,
            channel_id,
            new_category_id,
        } => {
            let current = lookup.channels.get(channel_id.as_str());
            let channel_name = current.map_or(channel_name, |ch| &ch.name);
            let new_category_name = lookup
                .channels
                .get(new_category_id.as_str())
                .map_or(new_category_name, |ch| &ch.name);
            let from_info = current
                .map_or(old_category_id, |ch| &ch.parent_id)
                .as_deref()
                .map(|id| format!(" (en {})", lookup.category(id)))
                .unwrap_or_else(|| " (sin categoría)".to_owned());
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
            let from_info = lookup
                .channels
                .get(channel_id.as_str())
                .map_or(old_topic, |ch| &ch.topic)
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
            role_id,
        } => {
            let current = lookup.roles.get(role_id.as_str());
            let role_name = current.map_or(role_name, |role| &role.name);
            let old_permissions = current
                .and_then(|role| role.permissions.parse::<u64>().ok())
                .unwrap_or(*old_permissions);
            DescribedAction {
                label: format!("Modificar permisos de «{role_name}»"),
                kind: "modify_role_permissions".to_owned(),
                note: format!(
                    "Modificaría los permisos del rol «{role_name}» de {old_permissions} a {new_permissions}. \
                 ⚠ Acción sensible. Bits añadidos={}, retirados={}. \
                 Se puede revertir restaurando los permisos previos.",
                    new_permissions & !old_permissions,
                    old_permissions & !new_permissions
                ),
            }
        }

        ActionKind::SetChannelPermissions {
            channel_id,
            channel_name,
            overwrite_id,
            overwrite_name,
            overwrite_type,
            allow,
            deny,
        } => {
            let current = lookup.channels.get(channel_id.as_str());
            let channel_name = current.map_or(channel_name, |ch| &ch.name);
            let before = match current {
                None => "estado previo desconocido".to_owned(),
                Some(channel) => channel
                    .permission_overwrites
                    .iter()
                    .find(|entry| {
                        entry.id == *overwrite_id && entry.overwrite_type == *overwrite_type
                    })
                    .map(|entry| format!("permitir={}, denegar={}", entry.allow, entry.deny))
                    .unwrap_or_else(|| "sin excepción".to_owned()),
            };
            DescribedAction {
                label: format!("Permisos en #{channel_name} para {overwrite_name}"),
                kind: "set_channel_permissions".to_owned(),
                note: format!(
                    "⚠ Acción sensible. En #{channel_name}, los permisos de {overwrite_name} cambiarían de {before} a permitir={allow}, denegar={deny}. \
                     Al revertir se restaura la excepción anterior o se elimina la nueva."
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::discord::{ChannelType, PermissionOverwrite};

    #[test]
    fn overwrite_preview_shows_current_and_proposed_permissions() {
        let structure = GuildStructure {
            guild_id: "1".into(),
            guild_name: "Test".into(),
            owner_id: "4".into(),
            bot_id: "5".into(),
            roles: vec![],
            categories: vec![],
            channels: vec![Channel {
                id: "2".into(),
                name: "chat".into(),
                channel_type: ChannelType::GuildText,
                position: 0,
                parent_id: None,
                topic: None,
                permission_overwrites: vec![PermissionOverwrite {
                    id: "3".into(),
                    overwrite_type: 0,
                    allow: "32".into(),
                    deny: "16".into(),
                }],
            }],
        };
        let plan = Plan::new("1", None).with_actions(vec![PlannedAction::new(
            ActionKind::SetChannelPermissions {
                channel_id: "2".into(),
                channel_name: "stale".into(),
                overwrite_id: "3".into(),
                overwrite_name: "staff".into(),
                overwrite_type: 0,
                allow: 128,
                deny: 64,
            },
        )]);
        let preview = dry_run_plan_with_structure(&plan, &structure);
        assert_eq!(preview.summary.sensitive_actions, 1);
        let note = &preview.actions[0].note;
        for part in ["#chat", "=32", "=16", "=128", "=64", "revertir"] {
            assert!(note.contains(part));
        }
    }
}
