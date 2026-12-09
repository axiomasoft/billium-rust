SET LOCAL search_path = pg_catalog, pg_temp;

CREATE TABLE __SCHEMA__.billium_accounting_fact (
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    id text COLLATE "C" NOT NULL CHECK (id ~ '^fct_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    receipt_id text COLLATE "C" NOT NULL,
    event_id text COLLATE "C" NOT NULL CHECK (event_id ~ '^evt_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    cursor_seq bigint NOT NULL CHECK (cursor_seq > 0),
    fact_type text NOT NULL,
    aggregate_ref text COLLATE "C" NOT NULL,
    source_fact_ref text COLLATE "C" NOT NULL CHECK (source_fact_ref ~ '^sha256:[0-9a-f]{64}$'),
    original_fact_ref text COLLATE "C",
    digest text NOT NULL CHECK (digest ~ '^sha256:[0-9a-f]{64}$'),
    economic_sha256 text NOT NULL CHECK (economic_sha256 ~ '^sha256:[0-9a-f]{64}$'),
    envelope bytea NOT NULL,
    PRIMARY KEY (tenant_id,installation_ref,seller_ref,environment,id),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,cursor_seq),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,source_fact_ref),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,original_fact_ref)
        REFERENCES __SCHEMA__.billium_accounting_fact (tenant_id,installation_ref,seller_ref,environment,source_fact_ref)
);
CREATE INDEX ON __SCHEMA__.billium_accounting_fact
    (tenant_id,installation_ref,seller_ref,environment,aggregate_ref,fact_type);
ALTER TABLE __SCHEMA__.billium_accounting_fact ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_accounting_fact FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_accounting_fact AS RESTRICTIVE TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id',true),'')));
CREATE POLICY axg_scope_seller ON __SCHEMA__.billium_accounting_fact AS PERMISSIVE TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref',true),''))
       AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref',true),''))
       AND environment = (SELECT nullif(current_setting('billium.environment',true),'')));
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.billium_accounting_fact
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only();
GRANT SELECT, INSERT (id,receipt_id,event_id,cursor_seq,fact_type,aggregate_ref,source_fact_ref,
    original_fact_ref,digest,economic_sha256,envelope) ON __SCHEMA__.billium_accounting_fact TO billium_app;
