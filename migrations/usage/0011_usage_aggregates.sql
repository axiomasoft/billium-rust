ALTER TABLE __SCHEMA__.billium_idempotency_receipt
    DROP CONSTRAINT billium_receipt_session_kind,
    ADD CONSTRAINT billium_receipt_session_kind CHECK (
        (session_epoch IS NOT NULL) = (outcome = 'accepted' AND command_kind NOT IN (
            'platform.module.transition', 'platform.authority.route',
            'usage.fact_submit', 'usage.completeness.record.v1', 'usage.finality.register',
            'usage.aggregate.freeze.v1'
        ))
    );

CREATE INDEX billium_usage_fact_metric_idx
    ON __SCHEMA__.billium_usage_fact (tenant_id, installation_ref, seller_ref, environment,
        (body::jsonb->>'metricRef'), (body::jsonb->>'metricVersion'), source, fact_id, revision DESC);

CREATE TABLE __SCHEMA__.billium_usage_aggregate (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^agg_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    series_digest text NOT NULL CHECK (series_digest ~ '^sha256:[0-9a-f]{64}$'),
    snapshot_revision bigint NOT NULL CHECK (snapshot_revision > 0),
    receipt_id text COLLATE "C" NOT NULL UNIQUE,
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,series_digest,snapshot_revision),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id)
);

GRANT SELECT, INSERT ON __SCHEMA__.billium_usage_aggregate TO billium_app;
ALTER TABLE __SCHEMA__.billium_usage_aggregate ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_usage_aggregate FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_usage_aggregate AS RESTRICTIVE TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')));
CREATE POLICY axg_scope_seller ON __SCHEMA__.billium_usage_aggregate AS PERMISSIVE TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), ''))
       AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref', true), ''))
       AND environment = (SELECT nullif(current_setting('billium.environment', true), '')));
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.billium_usage_aggregate
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only();
