SET LOCAL search_path = pg_catalog, pg_temp;

ALTER TABLE __SCHEMA__.billium_idempotency_receipt
    DROP CONSTRAINT billium_receipt_session_kind,
    ADD CONSTRAINT billium_receipt_session_kind CHECK (
        (session_epoch IS NOT NULL) = (outcome = 'accepted' AND command_kind NOT IN (
            'platform.module.transition', 'platform.authority.route',
            'usage.fact_submit', 'usage.completeness.record.v1', 'usage.finality.register',
            'usage.aggregate.freeze.v1', 'rating.price_version.publish.v1', 'rating.book.v1',
            'execution.callback_custody', 'platform.history.apply'
        ))
    );

CREATE TABLE __SCHEMA__.billium_history_archive (
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    receipt_id text COLLATE "C" NOT NULL,
    archive_digest text NOT NULL CHECK (archive_digest ~ '^sha256:[0-9a-f]{64}$'),
    archive_jcs text NOT NULL,
    signature text NOT NULL,
    PRIMARY KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id)
);

CREATE TABLE __SCHEMA__.billium_history_row (
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    source_installation text NOT NULL,
    source_book text NOT NULL,
    source_table text NOT NULL,
    source_id text NOT NULL,
    revision bigint NOT NULL CHECK (revision >= 0),
    alias text COLLATE "C" NOT NULL CHECK (alias ~ '^[a-z]{3}_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    source_columns text NOT NULL,
    quarantine_reason text,
    receipt_id text COLLATE "C" NOT NULL,
    PRIMARY KEY (tenant_id,installation_ref,seller_ref,environment,source_installation,source_book,source_table,source_id,revision),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,alias,revision),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_history_archive
);

DO $$
DECLARE
    tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_history_archive', 'billium_history_row'] LOOP
        EXECUTE format('ALTER TABLE __SCHEMA__.%I ENABLE ROW LEVEL SECURITY', tab);
        EXECUTE format('ALTER TABLE __SCHEMA__.%I FORCE ROW LEVEL SECURITY', tab);
        EXECUTE format($policy$CREATE POLICY axg_tenant ON __SCHEMA__.%I AS RESTRICTIVE TO billium_app
            USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')))$policy$, tab);
        EXECUTE format($policy$CREATE POLICY axg_scope_seller ON __SCHEMA__.%I AS PERMISSIVE TO billium_app
            USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), ''))
               AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref', true), ''))
               AND environment = (SELECT nullif(current_setting('billium.environment', true), '')))$policy$, tab);
    END LOOP;
END $$;

GRANT SELECT, INSERT (receipt_id, archive_digest, archive_jcs, signature)
    ON __SCHEMA__.billium_history_archive TO billium_app;
GRANT SELECT, INSERT (source_installation, source_book, source_table, source_id, revision, alias,
                      source_columns, quarantine_reason, receipt_id)
    ON __SCHEMA__.billium_history_row TO billium_app;
