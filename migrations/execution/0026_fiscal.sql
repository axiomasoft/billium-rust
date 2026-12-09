SET LOCAL search_path = pg_catalog, pg_temp;

CREATE TABLE __SCHEMA__.billium_fiscal_policy (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^fpl_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    execution_profile text NOT NULL CHECK (execution_profile IN ('standalone-billium','remote-billium','embedded-commerz')),
    operation_kind text NOT NULL CHECK (operation_kind IN ('charge','capture','refund')),
    policy_version bigint NOT NULL CHECK (policy_version BETWEEN 1 AND 4294967295),
    body text NOT NULL,
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,namespace,execution_profile,operation_kind,policy_version)
);

CREATE TABLE __SCHEMA__.billium_fiscal_intent (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^fis_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    attempt_ref text COLLATE "C" NOT NULL,
    correction_revision bigint NOT NULL CHECK (correction_revision BETWEEN 0 AND 4294967295),
    external_id text COLLATE "C" NOT NULL CHECK (external_id ~ '^fext:[a-f0-9]{48}$'),
    body text NOT NULL,
    outcome text NOT NULL DEFAULT '{"state":"prepared"}',
    state text GENERATED ALWAYS AS (outcome::jsonb->>'state') STORED NOT NULL
        CHECK (state IN ('prepared','submitted','unknown','registered','rejected_terminal')),
    next_lookup_at timestamptz,
    claim_ref text COLLATE "C",
    CHECK ((next_lookup_at IS NOT NULL) = (state IN ('submitted','unknown'))),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,namespace,id),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,namespace,attempt_ref,correction_revision),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,external_id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,namespace,attempt_ref)
        REFERENCES __SCHEMA__.billium_execution_attempt
        (tenant_id,installation_ref,seller_ref,environment,namespace,id)
);
CREATE INDEX billium_fiscal_intent_due_lookup ON __SCHEMA__.billium_fiscal_intent
    (tenant_id,installation_ref,seller_ref,environment,namespace,next_lookup_at,id)
    WHERE state IN ('submitted','unknown');

CREATE TABLE __SCHEMA__.billium_fiscal_evidence (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^fev_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    intent_ref text COLLATE "C" NOT NULL,
    evidence_kind text NOT NULL CHECK (evidence_kind IN ('register_response','lookup_response','callback','transport_failure')),
    archive_ref text COLLATE "C",
    recorded_at timestamptz NOT NULL,
    body text NOT NULL,
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,namespace,intent_ref,archive_ref),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,namespace,intent_ref)
        REFERENCES __SCHEMA__.billium_fiscal_intent
        (tenant_id,installation_ref,seller_ref,environment,namespace,id)
);

CREATE TABLE __SCHEMA__.billium_fiscal_projection (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^fpr_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    attempt_ref text COLLATE "C" NOT NULL,
    body text NOT NULL,
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,namespace,attempt_ref),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,namespace,attempt_ref)
        REFERENCES __SCHEMA__.billium_execution_attempt
        (tenant_id,installation_ref,seller_ref,environment,namespace,id)
);

DO $$
DECLARE tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_fiscal_policy','billium_fiscal_intent','billium_fiscal_evidence','billium_fiscal_projection'] LOOP
        EXECUTE format('ALTER TABLE __SCHEMA__.%I ENABLE ROW LEVEL SECURITY',tab);
        EXECUTE format('ALTER TABLE __SCHEMA__.%I FORCE ROW LEVEL SECURITY',tab);
        EXECUTE format('CREATE POLICY axg_tenant ON __SCHEMA__.%I AS RESTRICTIVE TO billium_app
            USING (tenant_id = (SELECT nullif(current_setting(''billium.tenant_id'',true),'''')))',tab);
        EXECUTE format('CREATE POLICY axg_scope_seller ON __SCHEMA__.%I AS PERMISSIVE TO billium_app
            USING (installation_ref = (SELECT nullif(current_setting(''billium.installation_ref'',true),''''))
               AND seller_ref = (SELECT nullif(current_setting(''billium.seller_ref'',true),''''))
               AND environment = (SELECT nullif(current_setting(''billium.environment'',true),'''')))',tab);
        EXECUTE format('GRANT SELECT ON __SCHEMA__.%I TO billium_app',tab);
    END LOOP;
END $$;

GRANT INSERT (id,namespace,execution_profile,operation_kind,policy_version,body) ON __SCHEMA__.billium_fiscal_policy TO billium_app;
GRANT INSERT (id,namespace,attempt_ref,correction_revision,external_id,body), UPDATE (outcome,next_lookup_at,claim_ref)
    ON __SCHEMA__.billium_fiscal_intent TO billium_app;
GRANT INSERT (id,namespace,intent_ref,evidence_kind,archive_ref,recorded_at,body) ON __SCHEMA__.billium_fiscal_evidence TO billium_app;
GRANT INSERT (id,namespace,attempt_ref,body) ON __SCHEMA__.billium_fiscal_projection TO billium_app;
