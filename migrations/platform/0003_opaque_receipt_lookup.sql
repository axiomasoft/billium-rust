-- Billium a3910f4, platform 100005–100007. Install the live projection before
-- any historical scan. A backfill page reads at most 1000 immutable candidates.
SET LOCAL search_path = pg_catalog, pg_temp;
SET LOCAL lock_timeout = '2s';

CREATE TABLE __SCHEMA__.billium_opaque_receipt_lookup (
    receipt_id text COLLATE "C" PRIMARY KEY,
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL,
    installation_ref text NOT NULL,
    seller_ref text NOT NULL,
    environment text NOT NULL,
    receipt_class text NOT NULL CHECK (octet_length(receipt_class) BETWEEN 1 AND 200),
    receipt_ref text NOT NULL CHECK (octet_length(receipt_ref) BETWEEN 1 AND 200),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id, installation_ref, seller_ref, environment, id)
);
CREATE INDEX billium_opaque_receipt_lookup_key ON __SCHEMA__.billium_opaque_receipt_lookup
    (tenant_id, installation_ref, seller_ref, environment, receipt_class, receipt_ref);

-- Share eligibility and extraction between the completion trigger and repair batches.
CREATE VIEW __SCHEMA__.billium_opaque_receipt_source WITH (security_invoker = true) AS
    SELECT id AS receipt_id, tenant_id, installation_ref, seller_ref, environment,
           result::jsonb->>'class' AS receipt_class, result::jsonb#>>'{body,receiptRef}' AS receipt_ref
    FROM __SCHEMA__.billium_idempotency_receipt
    WHERE outcome = 'accepted' AND jsonb_typeof(result::jsonb#>'{body,receiptRef}') = 'string'
      AND octet_length(result::jsonb->>'class') BETWEEN 1 AND 200
      AND octet_length(result::jsonb#>>'{body,receiptRef}') BETWEEN 1 AND 200;

ALTER TABLE __SCHEMA__.billium_opaque_receipt_lookup ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_opaque_receipt_lookup FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_opaque_receipt_lookup AS RESTRICTIVE TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')));
CREATE POLICY axg_scope_seller ON __SCHEMA__.billium_opaque_receipt_lookup AS PERMISSIVE TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), ''))
       AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref', true), ''))
       AND environment = (SELECT nullif(current_setting('billium.environment', true), '')));
CREATE POLICY match_original ON __SCHEMA__.billium_opaque_receipt_lookup AS RESTRICTIVE FOR INSERT TO billium_app
    WITH CHECK (EXISTS (SELECT FROM __SCHEMA__.billium_opaque_receipt_source r WHERE
        (r.receipt_id, r.receipt_class, r.receipt_ref) = (billium_opaque_receipt_lookup.receipt_id,
         billium_opaque_receipt_lookup.receipt_class, billium_opaque_receipt_lookup.receipt_ref)));

GRANT SELECT ON __SCHEMA__.billium_opaque_receipt_source TO billium_app;
GRANT SELECT, INSERT ON __SCHEMA__.billium_opaque_receipt_lookup TO billium_app;
CREATE FUNCTION __SCHEMA__.billium_index_opaque_receipt() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    INSERT INTO __SCHEMA__.billium_opaque_receipt_lookup
        SELECT * FROM __SCHEMA__.billium_opaque_receipt_source WHERE receipt_id = NEW.id
        ON CONFLICT (receipt_id) DO NOTHING;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION __SCHEMA__.billium_index_opaque_receipt() FROM PUBLIC;
CREATE TRIGGER billium_index_opaque_receipt AFTER INSERT OR UPDATE OF outcome ON __SCHEMA__.billium_idempotency_receipt
    FOR EACH ROW WHEN (NEW.outcome = 'accepted') EXECUTE FUNCTION __SCHEMA__.billium_index_opaque_receipt();
