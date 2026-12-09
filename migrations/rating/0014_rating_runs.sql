ALTER TABLE __SCHEMA__.billium_idempotency_receipt
    DROP CONSTRAINT billium_receipt_session_kind,
    ADD CONSTRAINT billium_receipt_session_kind CHECK (
        (session_epoch IS NOT NULL) = (outcome = 'accepted' AND command_kind NOT IN (
            'platform.module.transition', 'platform.authority.route',
            'usage.fact_submit', 'usage.completeness.record.v1', 'usage.finality.register',
            'usage.aggregate.freeze.v1', 'rating.price_version.publish.v1', 'rating.book.v1'
        ))
    );

-- One immutable booking per occurrence. Its run contains the complete frozen basis and result.
CREATE TABLE __SCHEMA__.billium_rating_run (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^rat_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    occurrence_ref text COLLATE "C" NOT NULL CHECK (octet_length(occurrence_ref) BETWEEN 1 AND 200),
    receipt_id text COLLATE "C" NOT NULL UNIQUE,
    input_digest text NOT NULL CHECK (input_digest ~ '^sha256:[0-9a-f]{64}$'),
    body text NOT NULL CHECK (
        (body::jsonb->>'runRef' = id
         AND body::jsonb#>>'{basis,sellerRef}' = seller_ref
         AND body::jsonb#>>'{basis,environment}' = environment
         AND body::jsonb#>>'{basis,occurrence,occurrenceRef}' = occurrence_ref) IS TRUE
    ),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,occurrence_ref),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id)
);

GRANT SELECT, INSERT (id,occurrence_ref,receipt_id,input_digest,body)
    ON __SCHEMA__.billium_rating_run TO billium_app;
ALTER TABLE __SCHEMA__.billium_rating_run ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_rating_run FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_rating_run AS RESTRICTIVE TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')));
CREATE POLICY axg_scope_seller ON __SCHEMA__.billium_rating_run AS PERMISSIVE TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), ''))
       AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref', true), ''))
       AND environment = (SELECT nullif(current_setting('billium.environment', true), '')));
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.billium_rating_run
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only();
