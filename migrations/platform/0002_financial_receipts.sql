-- Billium a3910f4, platform 100001. Financial-session barrier and durable root claim.
SET LOCAL search_path = pg_catalog, pg_temp;

CREATE TABLE __SCHEMA__.billium_financial_session (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^ses_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL CHECK (installation_ref <> '' AND length(installation_ref) <= 200),
    epoch bigint NOT NULL CHECK (epoch >= 1),
    external_owner_session_ref text NOT NULL CHECK (external_owner_session_ref <> '' AND length(external_owner_session_ref) <= 200),
    deployment_generation bigint NOT NULL CHECK (deployment_generation >= 1),
    external_attachment_generation bigint NOT NULL CHECK (external_attachment_generation >= 1),
    authority_epoch bigint NOT NULL CHECK (authority_epoch >= 1),
    state text NOT NULL CHECK (state IN ('recovery', 'active', 'sealing', 'sealed')),
    activation_certificate_ref text NULL CHECK (activation_certificate_ref IS NULL OR (activation_certificate_ref <> '' AND length(activation_certificate_ref) <= 200)),
    sealed_at timestamptz NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT billium_financial_session_epoch_key UNIQUE (tenant_id, installation_ref, epoch),
    CONSTRAINT billium_financial_session_sealed CHECK ((state = 'sealed') = (sealed_at IS NOT NULL)),
    CONSTRAINT billium_financial_session_certified CHECK (state = 'recovery' OR activation_certificate_ref IS NOT NULL)
);

CREATE UNIQUE INDEX billium_financial_session_one_live ON __SCHEMA__.billium_financial_session (tenant_id, installation_ref)
    WHERE state IN ('active', 'sealing');

CREATE OR REPLACE FUNCTION __SCHEMA__.billium_financial_session_guard() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, __SCHEMA__ AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.state <> 'recovery' OR NEW.activation_certificate_ref IS NOT NULL OR NEW.sealed_at IS NOT NULL
           OR NEW.epoch <> coalesce((SELECT max(s.epoch) FROM __SCHEMA__.billium_financial_session s WHERE s.tenant_id = NEW.tenant_id AND s.installation_ref=NEW.installation_ref),0)+1
        THEN RAISE EXCEPTION 'billium: a new epoch opens in recovery and requires activation' USING ERRCODE='55000'; END IF;
        RETURN NEW;
    END IF;
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'billium: financial sessions are never deleted' USING ERRCODE = '55000';
    END IF;
    IF (NEW.id, NEW.tenant_id, NEW.installation_ref, NEW.epoch, NEW.external_owner_session_ref, NEW.deployment_generation,
        NEW.external_attachment_generation, NEW.authority_epoch, NEW.created_at)
       IS DISTINCT FROM
       (OLD.id, OLD.tenant_id, OLD.installation_ref, OLD.epoch, OLD.external_owner_session_ref, OLD.deployment_generation,
        OLD.external_attachment_generation, OLD.authority_epoch, OLD.created_at)
       OR (OLD.activation_certificate_ref IS NOT NULL AND NEW.activation_certificate_ref IS DISTINCT FROM OLD.activation_certificate_ref)
       OR (OLD.sealed_at IS NOT NULL AND NEW.sealed_at IS DISTINCT FROM OLD.sealed_at) THEN
        RAISE EXCEPTION 'billium: financial session identity is immutable' USING ERRCODE = '55000';
    END IF;
    IF NEW.state IS DISTINCT FROM OLD.state AND NOT (
           (OLD.state = 'recovery' AND NEW.state = 'active')
        OR (OLD.state = 'active' AND NEW.state IN ('sealing', 'sealed', 'recovery'))
        OR (OLD.state = 'sealing' AND NEW.state IN ('sealed', 'recovery'))
    ) THEN
        RAISE EXCEPTION 'billium: financial session % -> % is not a transition', OLD.state, NEW.state USING ERRCODE = '55000';
    END IF;
    IF NEW.state = 'active' AND OLD.state = 'recovery' AND EXISTS (
        SELECT 1 FROM __SCHEMA__.billium_financial_session s
        WHERE s.tenant_id = NEW.tenant_id AND s.installation_ref = NEW.installation_ref AND s.epoch > NEW.epoch
    ) THEN
        RAISE EXCEPTION 'billium: only the latest epoch may be activated' USING ERRCODE = '55000';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION __SCHEMA__.billium_financial_session_guard() FROM PUBLIC;

CREATE TRIGGER billium_financial_session_guard BEFORE INSERT OR UPDATE OR DELETE ON __SCHEMA__.billium_financial_session
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_financial_session_guard();

-- Only the control-plane owner provisions/activates sessions. The runtime can lock them.
GRANT SELECT, UPDATE (updated_at) ON __SCHEMA__.billium_financial_session TO billium_app;
ALTER TABLE __SCHEMA__.billium_financial_session ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_financial_session FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_financial_session AS RESTRICTIVE TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')));
CREATE POLICY axg_scope_installation ON __SCHEMA__.billium_financial_session AS PERMISSIVE TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), '')));

-- Provisioning uses the separate installation authority, scoped even for a non-bypass owner.
CREATE POLICY session_control ON __SCHEMA__.billium_financial_session TO CURRENT_USER
    USING (tenant_id = current_setting('billium.tenant_id', true)
       AND installation_ref = current_setting('billium.installation_ref', true));

CREATE TABLE __SCHEMA__.billium_idempotency_receipt (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^cmd_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment') CHECK (environment IN ('live','test')),
    command_kind text NOT NULL CHECK (command_kind ~ '^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*)+$'),
    command_key text NOT NULL CHECK (octet_length(command_key) BETWEEN 1 AND 200),
    digest text NOT NULL CHECK (digest ~ '^sha256:[0-9a-f]{64}$'),
    outcome text NOT NULL DEFAULT 'in_progress' CHECK (outcome IN ('in_progress','accepted','refused')),
    -- Store exact RFC 8785 bytes as UTF-8 text. SQL only interprets them to derive the opaque index.
    result text CHECK (octet_length(result) <= 65536 AND jsonb_typeof(result::jsonb) = 'object'),
    created_at timestamptz NOT NULL DEFAULT transaction_timestamp(),
    completed_at timestamptz,
    session_epoch bigint,
    UNIQUE (tenant_id, seller_ref, environment, command_kind, command_key),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, id),
    FOREIGN KEY (tenant_id, installation_ref, session_epoch)
        REFERENCES __SCHEMA__.billium_financial_session (tenant_id, installation_ref, epoch),
    CHECK ((outcome = 'in_progress') = (result IS NULL) AND (outcome = 'in_progress') = (completed_at IS NULL)),
    CHECK ((outcome = 'accepted') = (session_epoch IS NOT NULL))
);

CREATE FUNCTION __SCHEMA__.billium_receipt_guard() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    IF TG_OP = 'DELETE' OR OLD.outcome <> 'in_progress' OR NEW.outcome = 'in_progress'
       OR (NEW.id, NEW.tenant_id, NEW.installation_ref, NEW.seller_ref, NEW.environment,
           NEW.command_kind, NEW.command_key, NEW.digest, NEW.created_at) IS DISTINCT FROM
          (OLD.id, OLD.tenant_id, OLD.installation_ref, OLD.seller_ref, OLD.environment,
           OLD.command_kind, OLD.command_key, OLD.digest, OLD.created_at) THEN
        RAISE EXCEPTION 'billium: completed receipt and identity are immutable' USING ERRCODE = '55000';
    END IF;
    IF NEW.outcome = 'accepted' AND NOT EXISTS (
        SELECT FROM __SCHEMA__.billium_financial_session s
         WHERE s.tenant_id = NEW.tenant_id AND s.installation_ref = NEW.installation_ref
           AND s.epoch = NEW.session_epoch AND s.state = 'active' FOR SHARE
    ) THEN
        RAISE EXCEPTION 'billium: money commit requires an admitted session' USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER billium_receipt_guard BEFORE UPDATE OR DELETE ON __SCHEMA__.billium_idempotency_receipt
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_receipt_guard();
REVOKE ALL ON FUNCTION __SCHEMA__.billium_receipt_guard() FROM PUBLIC;

GRANT SELECT, INSERT (id, command_kind, command_key, digest),
    UPDATE (outcome, result, completed_at, session_epoch)
    ON __SCHEMA__.billium_idempotency_receipt TO billium_app;

CREATE TABLE __SCHEMA__.billium_money_commit_log (
    receipt_id text COLLATE "C" PRIMARY KEY,
    commit_no bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL,
    installation_ref text NOT NULL,
    seller_ref text NOT NULL,
    environment text NOT NULL,
    kind text NOT NULL,
    session_epoch bigint NOT NULL,
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id, installation_ref, seller_ref, environment, id)
);

-- Like 100007, billium_app has no direct journal INSERT grant.
CREATE FUNCTION __SCHEMA__.billium_append_money_commit() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    INSERT INTO __SCHEMA__.billium_money_commit_log
        (receipt_id, tenant_id, installation_ref, seller_ref, environment, kind, session_epoch)
    VALUES (NEW.id, NEW.tenant_id, NEW.installation_ref, NEW.seller_ref, NEW.environment, NEW.command_kind, NEW.session_epoch);
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION __SCHEMA__.billium_append_money_commit() FROM PUBLIC;
CREATE TRIGGER billium_append_money_commit AFTER UPDATE OF outcome ON __SCHEMA__.billium_idempotency_receipt
    FOR EACH ROW WHEN (NEW.outcome = 'accepted') EXECUTE FUNCTION __SCHEMA__.billium_append_money_commit();
GRANT SELECT ON __SCHEMA__.billium_money_commit_log TO billium_app;
-- The function owner may be NOSUPERUSER/NOBYPASSRLS on a FORCE table.
CREATE POLICY journal_trigger_insert ON __SCHEMA__.billium_money_commit_log FOR INSERT TO CURRENT_USER
    WITH CHECK (tenant_id = current_setting('billium.tenant_id') AND installation_ref = current_setting('billium.installation_ref')
            AND seller_ref = current_setting('billium.seller_ref') AND environment = current_setting('billium.environment'));

CREATE TABLE __SCHEMA__.billium_outbox_event (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^evt_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    receipt_id text COLLATE "C" NOT NULL,
    type text NOT NULL CHECK (octet_length(type) BETWEEN 1 AND 200),
    occurred_at timestamptz NOT NULL,
    payload text NOT NULL CHECK (jsonb_typeof(payload::jsonb) = 'object'),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id, installation_ref, seller_ref, environment, id)
);
CREATE INDEX billium_outbox_event_receipt ON __SCHEMA__.billium_outbox_event (receipt_id);
GRANT SELECT, INSERT ON __SCHEMA__.billium_outbox_event TO billium_app;

DO $$
DECLARE
    tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_money_commit_log','billium_outbox_event'] LOOP
        EXECUTE format('CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.%I
            FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only()', tab);
    END LOOP;
    FOREACH tab IN ARRAY ARRAY['billium_idempotency_receipt','billium_money_commit_log','billium_outbox_event'] LOOP
        EXECUTE format('ALTER TABLE __SCHEMA__.%I ENABLE ROW LEVEL SECURITY', tab);
        EXECUTE format('ALTER TABLE __SCHEMA__.%I FORCE ROW LEVEL SECURITY', tab);
        EXECUTE format($policy$CREATE POLICY axg_tenant ON __SCHEMA__.%I AS RESTRICTIVE TO billium_app
            USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')))$policy$, tab);
        EXECUTE format($policy$CREATE POLICY axg_scope_seller ON __SCHEMA__.%I AS PERMISSIVE TO billium_app
            USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), ''))
               AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref', true), ''))
               AND environment = (SELECT nullif(current_setting('billium.environment', true), '')))$policy$, tab);
    END LOOP;
END $$;
