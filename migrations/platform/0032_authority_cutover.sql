SET LOCAL search_path = pg_catalog, pg_temp;

-- The optional control role receives grants separately from the migration owner.
-- PUBLIC policies permit future role provisioning while still checking the exact role.
CREATE POLICY session_cutover ON __SCHEMA__.billium_financial_session
    USING (current_user = 'billium_cutover'
       AND tenant_id = current_setting('billium.tenant_id', true)
       AND installation_ref = current_setting('billium.installation_ref', true));

CREATE TABLE __SCHEMA__.billium_authority_cutover (
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment') CHECK (environment IN ('live','test')),
    source_epoch bigint NOT NULL,
    phase text NOT NULL CHECK (phase IN ('seal', 'activate')),
    plan_digest text NOT NULL CHECK (plan_digest ~ '^sha256:[0-9a-f]{64}$'),
    freeze_digest text NOT NULL CHECK (freeze_digest ~ '^sha256:[0-9a-f]{64}$'),
    retirement_digest text CHECK (retirement_digest ~ '^sha256:[0-9a-f]{64}$'),
    certificate_digest text CHECK (certificate_digest ~ '^sha256:[0-9a-f]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (tenant_id, installation_ref, source_epoch, phase),
    FOREIGN KEY (tenant_id, installation_ref, source_epoch)
        REFERENCES __SCHEMA__.billium_financial_session (tenant_id, installation_ref, epoch),
    CHECK ((phase = 'activate') = (retirement_digest IS NOT NULL)),
    CHECK ((phase = 'activate') = (certificate_digest IS NOT NULL))
);

ALTER TABLE __SCHEMA__.billium_authority_cutover ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_authority_cutover FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_authority_cutover AS RESTRICTIVE TO billium_app
    USING (tenant_id = current_setting('billium.tenant_id', true));
CREATE POLICY axg_scope_cutover ON __SCHEMA__.billium_authority_cutover TO billium_app
    USING (installation_ref = current_setting('billium.installation_ref', true)
       AND seller_ref = current_setting('billium.seller_ref', true)
       AND environment = current_setting('billium.environment', true));
CREATE POLICY cutover_control ON __SCHEMA__.billium_authority_cutover
    USING (current_user = 'billium_cutover'
       AND tenant_id = current_setting('billium.tenant_id', true)
       AND installation_ref = current_setting('billium.installation_ref', true)
       AND seller_ref = current_setting('billium.seller_ref', true)
       AND environment = current_setting('billium.environment', true));

GRANT SELECT ON __SCHEMA__.billium_authority_cutover TO billium_app;
