-- Source: a3910f4 platform authority routing (100004) and module lifecycle (100001).
-- Control-plane records have receipts and publications independently of money commits.
SET LOCAL search_path = pg_catalog, pg_temp;

ALTER TABLE __SCHEMA__.billium_idempotency_receipt
    DROP CONSTRAINT billium_idempotency_receipt_check1,
    ADD CONSTRAINT billium_receipt_session_kind CHECK (
        (session_epoch IS NOT NULL) = (outcome = 'accepted' AND command_kind NOT IN (
            'platform.module.transition', 'platform.authority.route'
        ))
    );

CREATE OR REPLACE FUNCTION __SCHEMA__.billium_receipt_guard() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    IF TG_OP = 'DELETE' OR OLD.outcome <> 'in_progress' OR NEW.outcome = 'in_progress'
       OR (NEW.id, NEW.tenant_id, NEW.installation_ref, NEW.seller_ref, NEW.environment,
           NEW.command_kind, NEW.command_key, NEW.digest, NEW.created_at) IS DISTINCT FROM
          (OLD.id, OLD.tenant_id, OLD.installation_ref, OLD.seller_ref, OLD.environment,
           OLD.command_kind, OLD.command_key, OLD.digest, OLD.created_at) THEN
        RAISE EXCEPTION 'billium: completed receipt and identity are immutable' USING ERRCODE = '55000';
    END IF;
    IF NEW.session_epoch IS NOT NULL AND NOT EXISTS (
        SELECT FROM __SCHEMA__.billium_financial_session s
         WHERE s.tenant_id = NEW.tenant_id AND s.installation_ref = NEW.installation_ref
           AND s.epoch = NEW.session_epoch AND s.state = 'active' FOR SHARE
    ) THEN
        RAISE EXCEPTION 'billium: money commit requires an admitted session' USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END $$;
CREATE OR REPLACE TRIGGER billium_append_money_commit AFTER UPDATE OF outcome ON __SCHEMA__.billium_idempotency_receipt
    FOR EACH ROW WHEN (NEW.outcome = 'accepted' AND NEW.session_epoch IS NOT NULL)
    EXECUTE FUNCTION __SCHEMA__.billium_append_money_commit();

CREATE TABLE __SCHEMA__.billium_authority_route (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^rte_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment') CHECK (environment IN ('live','test')),
    owner_namespace text NOT NULL DEFAULT current_setting('billium.intent_owner_namespace')
        CHECK (octet_length(owner_namespace) BETWEEN 1 AND 200),
    executor_ref text NOT NULL CHECK (octet_length(executor_ref) BETWEEN 1 AND 200),
    routing_epoch bigint NOT NULL CHECK (routing_epoch >= 1),
    previous_executor_ref text,
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, owner_namespace),
    UNIQUE (tenant_id, id)
);

CREATE TABLE __SCHEMA__.billium_intent_binding (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^bnd_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    route_id text COLLATE "C" NOT NULL,
    document text NOT NULL CHECK (jsonb_typeof(document::jsonb) = 'object'),
    source_context text GENERATED ALWAYS AS (document::jsonb ->> 'sourceContext') STORED NOT NULL,
    business_intent_ref text GENERATED ALWAYS AS (document::jsonb ->> 'businessIntentRef') STORED NOT NULL,
    operation_ref text GENERATED ALWAYS AS (document::jsonb ->> 'operationRef') STORED NOT NULL,
    command_key text GENERATED ALWAYS AS (document::jsonb ->> 'commandKey') STORED NOT NULL,
    is_refund boolean GENERATED ALWAYS AS (document::jsonb ->> 'originalChargeRef' IS NOT NULL) STORED NOT NULL,
    FOREIGN KEY (tenant_id, route_id) REFERENCES __SCHEMA__.billium_authority_route (tenant_id, id),
    UNIQUE (route_id, source_context, business_intent_ref, is_refund),
    UNIQUE (route_id, operation_ref),
    UNIQUE (route_id, command_key)
);

CREATE TRIGGER billium_intent_binding_append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.billium_intent_binding
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only();

GRANT SELECT, INSERT ON __SCHEMA__.billium_authority_route, __SCHEMA__.billium_intent_binding TO billium_app;
GRANT UPDATE (executor_ref, routing_epoch, previous_executor_ref) ON __SCHEMA__.billium_authority_route TO billium_app;

ALTER TABLE __SCHEMA__.billium_authority_route ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_authority_route FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_authority_route AS RESTRICTIVE FOR ALL TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')));
CREATE POLICY axg_scope_routing ON __SCHEMA__.billium_authority_route AS PERMISSIVE FOR ALL TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), ''))
       AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref', true), ''))
       AND environment = (SELECT nullif(current_setting('billium.environment', true), ''))
       AND owner_namespace = (SELECT nullif(current_setting('billium.intent_owner_namespace', true), '')));

ALTER TABLE __SCHEMA__.billium_intent_binding ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_intent_binding FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_intent_binding AS RESTRICTIVE FOR ALL TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')));
CREATE POLICY axg_scope_binding ON __SCHEMA__.billium_intent_binding AS PERMISSIVE FOR ALL TO billium_app
    USING (EXISTS (SELECT FROM __SCHEMA__.billium_authority_route WHERE id = route_id));
