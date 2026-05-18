CREATE TABLE plan_execution_steps (
    id UUID PRIMARY KEY,
    plan_id UUID NOT NULL REFERENCES plans(id) ON DELETE CASCADE,
    action_id UUID NOT NULL REFERENCES planned_actions(id) ON DELETE CASCADE,
    position INT NOT NULL,
    action_payload JSONB NOT NULL,
    resource_id TEXT,
    rollback_payload JSONB,
    status TEXT NOT NULL,
    error_message TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX plan_execution_steps_plan_action_idx
    ON plan_execution_steps (plan_id, action_id);

CREATE INDEX plan_execution_steps_plan_position_idx
    ON plan_execution_steps (plan_id, position);
