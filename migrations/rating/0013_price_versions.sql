ALTER TABLE __SCHEMA__.billium_idempotency_receipt
    DROP CONSTRAINT billium_receipt_session_kind,
    ADD CONSTRAINT billium_receipt_session_kind CHECK (
        (session_epoch IS NOT NULL) = (outcome = 'accepted' AND command_kind NOT IN (
            'platform.module.transition', 'platform.authority.route',
            'usage.fact_submit', 'usage.completeness.record.v1', 'usage.finality.register',
            'usage.aggregate.freeze.v1', 'rating.price_version.publish.v1'
        ))
    );

CREATE TABLE __SCHEMA__.billium_rating_price_version (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^rat_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    price_ref text COLLATE "C" NOT NULL CHECK (octet_length(price_ref) BETWEEN 1 AND 200),
    version bigint NOT NULL CHECK (version > 0),
    receipt_id text COLLATE "C" NOT NULL UNIQUE,
    body text NOT NULL CHECK (
        (jsonb_typeof(body::jsonb) = 'object'
         AND body::jsonb->>'sellerRef' = seller_ref
         AND body::jsonb#>>'{key,priceRef}' = price_ref
         AND body::jsonb#>>'{key,version}' = version::text) IS TRUE
    ),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,price_ref,version),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id)
);

GRANT SELECT, INSERT (id,price_ref,version,receipt_id,body)
    ON __SCHEMA__.billium_rating_price_version TO billium_app;
ALTER TABLE __SCHEMA__.billium_rating_price_version ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_rating_price_version FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_rating_price_version AS RESTRICTIVE TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')));
CREATE POLICY axg_scope_seller ON __SCHEMA__.billium_rating_price_version AS PERMISSIVE TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), ''))
       AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref', true), ''))
       AND environment = (SELECT nullif(current_setting('billium.environment', true), '')));
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.billium_rating_price_version
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only();
