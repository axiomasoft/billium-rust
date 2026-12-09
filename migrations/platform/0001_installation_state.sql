-- Source parity: Billium a3910f4 platform migrations 100001 (installation and
-- module state, group C) and 100002 (seller-scoped feed command lease, group A).
-- Preserve external references and SQL guards. Qualify natural keys by tenant,
-- use prefixed ULIDs for internal keys, and force both policies for billium_app.
SET LOCAL search_path = pg_catalog, pg_temp;

DO $$
BEGIN
    IF current_user = 'billium_app' OR NOT EXISTS (
        SELECT 1 FROM pg_roles WHERE rolname = 'billium_app' AND NOT rolsuper AND NOT rolbypassrls
    ) THEN
        RAISE EXCEPTION 'platform migration requires a distinct owner and restricted billium_app';
    END IF;
END $$;

GRANT USAGE ON SCHEMA __SCHEMA__ TO billium_app;

CREATE DOMAIN __SCHEMA__.billium_tenant_id AS text COLLATE "C"
    CHECK (VALUE ~ '^ten_[0-7][0-9A-HJKMNP-TV-Z]{25}$');

CREATE OR REPLACE FUNCTION __SCHEMA__.billium_append_only() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, __SCHEMA__ AS $$
BEGIN
    RAISE EXCEPTION 'billium: % is append-only (% refused)', TG_TABLE_NAME, TG_OP USING ERRCODE = '55000';
END $$;
REVOKE ALL ON FUNCTION __SCHEMA__.billium_append_only() FROM PUBLIC;

CREATE TABLE __SCHEMA__.billium_installation_state (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^ins_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL,
    installation_ref text NOT NULL CHECK (installation_ref <> '' AND length(installation_ref) <= 200),
    incarnation bigint NOT NULL DEFAULT 1 CHECK (incarnation >= 1),
    routing_epoch bigint NOT NULL DEFAULT 0 CHECK (routing_epoch >= 0),
    dispatch_enabled boolean NOT NULL DEFAULT false,
    writer_checkpoint text NULL CHECK (writer_checkpoint IS NULL OR length(writer_checkpoint) <= 200),
    lease_epoch bigint NOT NULL DEFAULT 0 CHECK (lease_epoch >= 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT billium_installation_state_installation_key UNIQUE (tenant_id, installation_ref)
);

CREATE TABLE __SCHEMA__.billium_module_state (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^mod_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL,
    installation_ref text NOT NULL CHECK (installation_ref <> '' AND length(installation_ref) <= 200),
    module_id text NOT NULL CHECK (module_id ~ '^[a-z][a-z0-9_]*$' AND length(module_id) <= 64),
    state text NOT NULL CHECK (state IN ('accepting', 'draining', 'recovery_only', 'retired')),
    config_revision bigint NOT NULL CHECK (config_revision >= 1),
    schema_version integer NOT NULL CHECK (schema_version >= 0),
    generation bigint NOT NULL CHECK (generation >= 1),
    last_transition_ref text NULL CHECK (last_transition_ref IS NULL OR (last_transition_ref <> '' AND length(last_transition_ref) <= 200)),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT billium_module_state_module_key UNIQUE (tenant_id, installation_ref, module_id)
);

CREATE OR REPLACE FUNCTION __SCHEMA__.billium_module_state_guard() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, __SCHEMA__ AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'billium: module state is never deleted' USING ERRCODE = '55000';
    END IF;
    IF (NEW.id, NEW.tenant_id, NEW.installation_ref, NEW.module_id) IS DISTINCT FROM (OLD.id, OLD.tenant_id, OLD.installation_ref, OLD.module_id)
       OR NEW.generation <> OLD.generation + 1
       OR NEW.last_transition_ref IS NULL
       OR NEW.last_transition_ref IS NOT DISTINCT FROM OLD.last_transition_ref THEN
        RAISE EXCEPTION 'billium: a module change is one transition with the next generation' USING ERRCODE = '55000';
    END IF;
    IF NEW.state IS DISTINCT FROM OLD.state AND NOT (
           (OLD.state = 'accepting' AND NEW.state = 'draining')
        OR (OLD.state = 'draining' AND NEW.state IN ('recovery_only', 'accepting'))
        OR (OLD.state = 'recovery_only' AND NEW.state = 'retired')
    ) THEN
        RAISE EXCEPTION 'billium: module % -> % is not a lifecycle step', OLD.state, NEW.state USING ERRCODE = '55000';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION __SCHEMA__.billium_module_state_guard() FROM PUBLIC;

CREATE TRIGGER billium_module_state_guard BEFORE UPDATE OR DELETE ON __SCHEMA__.billium_module_state
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_module_state_guard();

-- Append-only lifecycle history; a transition never deletes facts or impersonates PSP cancellation.
CREATE TABLE __SCHEMA__.billium_module_transitions (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^mtr_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL,
    transition_ref text NOT NULL CHECK (transition_ref <> '' AND length(transition_ref) <= 200),
    installation_ref text NOT NULL CHECK (installation_ref <> '' AND length(installation_ref) <= 200),
    module_id text NOT NULL CHECK (module_id ~ '^[a-z][a-z0-9_]*$'),
    from_state text NULL CHECK (from_state IN ('accepting', 'draining', 'recovery_only', 'retired')),
    to_state text NOT NULL CHECK (to_state IN ('accepting', 'draining', 'recovery_only', 'retired')),
    from_generation bigint NULL CHECK (from_generation >= 1),
    to_generation bigint NOT NULL CHECK (to_generation >= 1),
    actor_ref text NOT NULL CHECK (actor_ref <> '' AND length(actor_ref) <= 200),
    evidence_ref text NULL CHECK (evidence_ref IS NULL OR (evidence_ref <> '' AND length(evidence_ref) <= 200)),
    reason text NOT NULL CHECK (reason <> '' AND length(reason) <= 1000),
    occurred_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT billium_module_transitions_ref_key UNIQUE (tenant_id, transition_ref),
    CONSTRAINT billium_module_transitions_generation CHECK (
        (from_generation IS NULL AND from_state IS NULL AND to_generation = 1)
        OR (from_generation IS NOT NULL AND from_state IS NOT NULL AND to_generation = from_generation + 1)
    )
);

CREATE INDEX billium_module_transitions_module ON __SCHEMA__.billium_module_transitions (tenant_id, installation_ref, module_id, to_generation);

CREATE TRIGGER billium_module_transitions_append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.billium_module_transitions
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only();

CREATE TABLE __SCHEMA__.billium_feed_command_lease (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^lse_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL,
    lease_key        text        NOT NULL CHECK (lease_key ~ '^sha256:[0-9a-f]{64}$'),
    installation_ref text        NOT NULL CHECK (installation_ref <> '' AND length(installation_ref) <= 200),
    seller_ref       text        NOT NULL CHECK (seller_ref <> '' AND length(seller_ref) <= 200),
    environment      text        NOT NULL CHECK (environment IN ('test', 'live')),
    lease_token      text        NULL CHECK (lease_token IS NULL OR length(lease_token) = 48),
    lease_epoch      bigint      NOT NULL DEFAULT 1 CHECK (lease_epoch >= 1),
    owner_ref        text        NULL CHECK (owner_ref IS NULL OR (owner_ref <> '' AND length(owner_ref) <= 200)),
    acquired_at      timestamptz NOT NULL DEFAULT clock_timestamp(),
    lease_until      timestamptz NOT NULL,
    UNIQUE (tenant_id, lease_key)
);

CREATE INDEX idx_billium_feed_command_lease_active_expiry
    ON __SCHEMA__.billium_feed_command_lease (lease_until)
    WHERE lease_token IS NOT NULL;

GRANT SELECT, INSERT ON __SCHEMA__.billium_installation_state,
    __SCHEMA__.billium_module_state, __SCHEMA__.billium_module_transitions,
    __SCHEMA__.billium_feed_command_lease TO billium_app;
GRANT UPDATE (state, config_revision, schema_version, generation, last_transition_ref, updated_at)
    ON __SCHEMA__.billium_module_state TO billium_app;
GRANT UPDATE (lease_token, lease_epoch, owner_ref, acquired_at, lease_until)
    ON __SCHEMA__.billium_feed_command_lease TO billium_app;

-- PostgreSQL uses USING as WITH CHECK for an ALL policy when WITH CHECK is omitted.

ALTER TABLE __SCHEMA__.billium_installation_state ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_installation_state FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_installation_state AS RESTRICTIVE FOR ALL TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')));
CREATE POLICY axg_scope_installation ON __SCHEMA__.billium_installation_state AS PERMISSIVE FOR ALL TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), '')));

ALTER TABLE __SCHEMA__.billium_module_state ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_module_state FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_module_state AS RESTRICTIVE FOR ALL TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')));
CREATE POLICY axg_scope_installation ON __SCHEMA__.billium_module_state AS PERMISSIVE FOR ALL TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), '')));

ALTER TABLE __SCHEMA__.billium_module_transitions ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_module_transitions FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_module_transitions AS RESTRICTIVE FOR ALL TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')));
CREATE POLICY axg_scope_installation ON __SCHEMA__.billium_module_transitions AS PERMISSIVE FOR ALL TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), '')));

ALTER TABLE __SCHEMA__.billium_feed_command_lease ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_feed_command_lease FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_feed_command_lease AS RESTRICTIVE FOR ALL TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')));
CREATE POLICY axg_scope_seller ON __SCHEMA__.billium_feed_command_lease AS PERMISSIVE FOR ALL TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), ''))
       AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref', true), ''))
       AND environment = (SELECT nullif(current_setting('billium.environment', true), '')));
