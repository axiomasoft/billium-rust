ALTER TABLE __SCHEMA__.billium_schedule_occurrence
    ADD UNIQUE (tenant_id,installation_ref,seller_ref,environment,occurrence_ref,id);

ALTER TABLE __SCHEMA__.billium_usage_aggregate
    ADD UNIQUE (tenant_id,installation_ref,seller_ref,environment,id);

CREATE TABLE __SCHEMA__.billium_schedule_usage_correction (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^rat_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    occurrence_id text COLLATE "C" NOT NULL,
    occurrence_ref text COLLATE "C" NOT NULL,
    revision bigint NOT NULL CHECK (revision > 0),
    receipt_id text COLLATE "C" NOT NULL UNIQUE,
    snapshot_ref text COLLATE "C" NOT NULL,
    input_digest text NOT NULL CHECK (input_digest ~ '^sha256:[0-9a-f]{64}$'),
    body text NOT NULL,
    rated_body text NOT NULL,
    CHECK ((
        body::jsonb->>'correctedBasisRef' = id
        AND body::jsonb->>'occurrenceRef' = occurrence_ref
        AND body::jsonb->>'correctionRevision' = revision::text
        AND body::jsonb->>'correctionRef' ~ '^corr_[0-9a-f]{48}$'
        AND body::jsonb->>'ratedDigest' = rated_body::jsonb->>'ratedDigest'
        AND body::jsonb->>'sourceDigest' = rated_body::jsonb#>>'{basis,occurrence,sourceDigest}'
        AND body::jsonb->'servicePeriod' = rated_body::jsonb#>'{basis,occurrence,period}'
        AND rated_body::jsonb->>'runRef' = id
        AND rated_body::jsonb#>>'{basis,sellerRef}' = seller_ref
        AND rated_body::jsonb#>>'{basis,environment}' = environment
        AND rated_body::jsonb#>>'{basis,occurrence,occurrenceRef}' = occurrence_ref
        AND rated_body::jsonb#>>'{basis,components,0,usage,source,snapshotRef}' = snapshot_ref
    ) IS TRUE),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,occurrence_ref,revision),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,occurrence_ref,snapshot_ref),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,occurrence_ref,occurrence_id)
        REFERENCES __SCHEMA__.billium_schedule_occurrence
            (tenant_id,installation_ref,seller_ref,environment,occurrence_ref,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,snapshot_ref)
        REFERENCES __SCHEMA__.billium_usage_aggregate (tenant_id,installation_ref,seller_ref,environment,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id)
);

GRANT SELECT, INSERT (id,occurrence_id,occurrence_ref,revision,receipt_id,snapshot_ref,input_digest,body,rated_body)
    ON __SCHEMA__.billium_schedule_usage_correction TO billium_app;
ALTER TABLE __SCHEMA__.billium_schedule_usage_correction ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_schedule_usage_correction FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_schedule_usage_correction AS RESTRICTIVE TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')));
CREATE POLICY axg_scope_seller ON __SCHEMA__.billium_schedule_usage_correction AS PERMISSIVE TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), ''))
       AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref', true), ''))
       AND environment = (SELECT nullif(current_setting('billium.environment', true), '')));
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.billium_schedule_usage_correction
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only();
