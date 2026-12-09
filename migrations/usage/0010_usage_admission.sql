-- Usage custody and finality use administrative receipts, matching a3910f4.
ALTER TABLE __SCHEMA__.billium_idempotency_receipt
    DROP CONSTRAINT billium_receipt_session_kind,
    ADD CONSTRAINT billium_receipt_session_kind CHECK (
        (session_epoch IS NOT NULL) = (outcome = 'accepted' AND command_kind NOT IN (
            'platform.module.transition', 'platform.authority.route',
            'usage.fact_submit', 'usage.completeness.record.v1', 'usage.finality.register'
        ))
    );

CREATE TABLE __SCHEMA__.billium_usage_stream (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^ust_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    commercial_basis_ref text NOT NULL,
    mode text NOT NULL CHECK (mode IN ('gross_usage','normalized_net_billable')),
    normalization_ref text NOT NULL,
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,commercial_basis_ref)
);

CREATE TABLE __SCHEMA__.billium_usage_fact (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^usg_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    receipt_id text COLLATE "C" NOT NULL UNIQUE,
    source text COLLATE "C" NOT NULL,
    fact_id text COLLATE "C" NOT NULL,
    revision bigint NOT NULL CHECK (revision BETWEEN 1 AND 9007199254740991),
    original bytea NOT NULL,
    scaled_quantity numeric(33,0) CHECK (scaled_quantity >= 0),
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    attribution_snapshot text NOT NULL CHECK (jsonb_typeof(attribution_snapshot::jsonb) = 'object'),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,source,fact_id,revision),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id)
);

CREATE TABLE __SCHEMA__.billium_usage_source_head (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^ush_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    source_ref text COLLATE "C" NOT NULL,
    row_version bigint NOT NULL DEFAULT 1 CHECK (row_version > 0),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,source_ref)
);

CREATE TABLE __SCHEMA__.billium_usage_source_completeness (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^usc_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    source_ref text COLLATE "C" NOT NULL,
    evidence_seq bigint NOT NULL CHECK (evidence_seq BETWEEN 1 AND 9007199254740991),
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,source_ref,evidence_seq),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,source_ref)
        REFERENCES __SCHEMA__.billium_usage_source_head (tenant_id,installation_ref,seller_ref,environment,source_ref)
);

CREATE TABLE __SCHEMA__.billium_usage_source_finality_contract (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^usf_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    contract_ref text COLLATE "C" NOT NULL,
    version bigint NOT NULL CHECK (version > 0),
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,contract_ref,version)
);

GRANT UPDATE (row_version) ON __SCHEMA__.billium_usage_source_head TO billium_app;
DO $$
DECLARE tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_usage_stream','billium_usage_fact','billium_usage_source_head',
        'billium_usage_source_completeness','billium_usage_source_finality_contract'] LOOP
        EXECUTE format('GRANT SELECT, INSERT ON __SCHEMA__.%I TO billium_app', tab);
        EXECUTE format('ALTER TABLE __SCHEMA__.%I ENABLE ROW LEVEL SECURITY', tab);
        EXECUTE format('ALTER TABLE __SCHEMA__.%I FORCE ROW LEVEL SECURITY', tab);
        EXECUTE format($policy$CREATE POLICY axg_tenant ON __SCHEMA__.%I AS RESTRICTIVE TO billium_app
            USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')))$policy$, tab);
        EXECUTE format($policy$CREATE POLICY axg_scope_seller ON __SCHEMA__.%I AS PERMISSIVE TO billium_app
            USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), ''))
               AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref', true), ''))
               AND environment = (SELECT nullif(current_setting('billium.environment', true), '')))$policy$, tab);
    END LOOP;
    FOREACH tab IN ARRAY ARRAY['billium_usage_stream','billium_usage_fact',
        'billium_usage_source_completeness','billium_usage_source_finality_contract'] LOOP
        EXECUTE format('CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.%I
            FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only()', tab);
    END LOOP;
END $$;
