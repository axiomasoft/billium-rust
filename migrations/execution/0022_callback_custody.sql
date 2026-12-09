SET LOCAL search_path = pg_catalog, pg_temp;

ALTER TABLE __SCHEMA__.billium_idempotency_receipt
    DROP CONSTRAINT billium_receipt_session_kind,
    ADD CONSTRAINT billium_receipt_session_kind CHECK (
        (session_epoch IS NOT NULL) = (outcome = 'accepted' AND command_kind NOT IN (
            'platform.module.transition', 'platform.authority.route',
            'usage.fact_submit', 'usage.completeness.record.v1', 'usage.finality.register',
            'usage.aggregate.freeze.v1', 'rating.price_version.publish.v1', 'rating.book.v1',
            'execution.callback_custody'
        ))
    );

ALTER TABLE __SCHEMA__.billium_execution_attempt ADD UNIQUE
    (tenant_id,installation_ref,seller_ref,environment,namespace,id);

CREATE TABLE __SCHEMA__.billium_execution_provider_evidence (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^evd_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    revision_ref text COLLATE "C" NOT NULL,
    provider_event_id text COLLATE "C" NOT NULL,
    secure_payload_ref text NOT NULL,
    payload_digest text NOT NULL CHECK (payload_digest ~ '^sha256:[0-9a-f]{64}$'),
    received_at timestamptz NOT NULL,
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,namespace,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,namespace,revision_ref)
        REFERENCES __SCHEMA__.billium_execution_merchant_revision
        (tenant_id,installation_ref,seller_ref,environment,namespace,revision_ref)
);

CREATE TABLE __SCHEMA__.billium_execution_cash_effect (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^fct_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    driver_ref text NOT NULL,
    account_ref text NOT NULL,
    stable_effect_id text COLLATE "C" NOT NULL,
    attempt_ref text COLLATE "C" NOT NULL UNIQUE,
    evidence_ref text COLLATE "C" NOT NULL,
    actual_minor bigint NOT NULL CHECK (actual_minor > 0),
    currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    observation text NOT NULL CHECK ((observation::jsonb->>'schema') IS NOT DISTINCT FROM 'payment.observation.v1'),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,namespace,driver_ref,account_ref,stable_effect_id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,namespace,attempt_ref)
        REFERENCES __SCHEMA__.billium_execution_attempt
        (tenant_id,installation_ref,seller_ref,environment,namespace,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,namespace,evidence_ref)
        REFERENCES __SCHEMA__.billium_execution_provider_evidence
        (tenant_id,installation_ref,seller_ref,environment,namespace,id)
);

DO $$
DECLARE tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_execution_provider_evidence','billium_execution_cash_effect'] LOOP
        EXECUTE format('ALTER TABLE __SCHEMA__.%I ENABLE ROW LEVEL SECURITY', tab);
        EXECUTE format('ALTER TABLE __SCHEMA__.%I FORCE ROW LEVEL SECURITY', tab);
        EXECUTE format('CREATE POLICY axg_tenant ON __SCHEMA__.%I AS RESTRICTIVE TO billium_app
            USING (tenant_id = (SELECT nullif(current_setting(''billium.tenant_id'',true),'''')))', tab);
        EXECUTE format('CREATE POLICY axg_scope_seller ON __SCHEMA__.%I AS PERMISSIVE TO billium_app
            USING (installation_ref = (SELECT nullif(current_setting(''billium.installation_ref'',true),''''))
               AND seller_ref = (SELECT nullif(current_setting(''billium.seller_ref'',true),''''))
               AND environment = (SELECT nullif(current_setting(''billium.environment'',true),'''')))', tab);
        EXECUTE format('CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.%I
            FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only()', tab);
        EXECUTE format('GRANT SELECT ON __SCHEMA__.%I TO billium_app', tab);
    END LOOP;
END $$;
GRANT INSERT (id,namespace,revision_ref,provider_event_id,secure_payload_ref,payload_digest,received_at)
    ON __SCHEMA__.billium_execution_provider_evidence TO billium_app;
GRANT INSERT (id,namespace,driver_ref,account_ref,stable_effect_id,attempt_ref,evidence_ref,actual_minor,currency,observation)
    ON __SCHEMA__.billium_execution_cash_effect TO billium_app;
