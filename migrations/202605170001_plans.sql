-- Fase 3: plans y planned_actions

CREATE TABLE plans (
    id          UUID        PRIMARY KEY,
    guild_id    TEXT        NOT NULL,
    description TEXT,
    status      TEXT        NOT NULL DEFAULT 'draft',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX plans_guild_id_idx ON plans (guild_id);

CREATE TABLE planned_actions (
    id          UUID        PRIMARY KEY,
    plan_id     UUID        NOT NULL REFERENCES plans(id) ON DELETE CASCADE,
    position    INT         NOT NULL,   -- order within the plan
    kind        TEXT        NOT NULL,   -- ActionKind discriminant
    payload     JSONB       NOT NULL,   -- full ActionKind as JSON
    dry_run_note TEXT,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX planned_actions_plan_id_idx ON planned_actions (plan_id, position);
