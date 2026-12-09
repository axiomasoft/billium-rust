SET LOCAL search_path = pg_catalog, pg_temp;

-- Historical attempts lack a provable egress window and remain lookup-only.
ALTER TABLE __SCHEMA__.billium_execution_attempt
    ADD COLUMN started_at timestamptz,
    ADD COLUMN request_deadline timestamptz,
    ADD COLUMN replay_deadline timestamptz,
    ADD COLUMN retry_at timestamptz,
    ADD COLUMN last_replay_ref text COLLATE "C",
    ADD COLUMN last_review_ref text COLLATE "C",
    ADD CHECK ((started_at IS NULL) = (request_deadline IS NULL)),
    ADD CHECK (started_at <= request_deadline);
GRANT INSERT (started_at, request_deadline), UPDATE (retry_at, last_review_ref, last_replay_ref, replay_deadline)
    ON __SCHEMA__.billium_execution_attempt TO billium_app;

CREATE TABLE __SCHEMA__.billium_execution_recon_page (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^rev_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    attempt_ref text COLLATE "C" NOT NULL,
    archive_ref text COLLATE "C" NOT NULL,
    -- The complete authenticated page includes its ordered items and certificate.
    page_body text NOT NULL,
    review_body text NOT NULL,
    UNIQUE (attempt_ref, archive_ref),
    UNIQUE (attempt_ref,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,namespace,attempt_ref)
        REFERENCES __SCHEMA__.billium_execution_attempt
        (tenant_id,installation_ref,seller_ref,environment,namespace,id)
);
ALTER TABLE __SCHEMA__.billium_execution_attempt ADD FOREIGN KEY (id,last_review_ref)
    REFERENCES __SCHEMA__.billium_execution_recon_page (attempt_ref,id);

CREATE TABLE __SCHEMA__.billium_execution_original_replay (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^rpl_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    attempt_ref text COLLATE "C" NOT NULL,
    review_ref text COLLATE "C" NOT NULL,
    approval_ref text COLLATE "C" NOT NULL,
    grant_body text NOT NULL,
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,namespace,approval_ref),
    UNIQUE (attempt_ref,review_ref),
    UNIQUE (attempt_ref,id),
    FOREIGN KEY (attempt_ref,review_ref) REFERENCES __SCHEMA__.billium_execution_recon_page(attempt_ref,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,namespace,attempt_ref)
        REFERENCES __SCHEMA__.billium_execution_attempt
        (tenant_id,installation_ref,seller_ref,environment,namespace,id)
);
ALTER TABLE __SCHEMA__.billium_execution_attempt ADD FOREIGN KEY (id,last_replay_ref)
    REFERENCES __SCHEMA__.billium_execution_original_replay (attempt_ref,id);

DO $$
DECLARE tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_execution_recon_page','billium_execution_original_replay'] LOOP
        EXECUTE format('ALTER TABLE __SCHEMA__.%I ENABLE ROW LEVEL SECURITY', tab);
        EXECUTE format('ALTER TABLE __SCHEMA__.%I FORCE ROW LEVEL SECURITY', tab);
        EXECUTE format('CREATE POLICY axg_tenant ON __SCHEMA__.%I AS RESTRICTIVE TO billium_app
            USING (tenant_id = (SELECT nullif(current_setting(''billium.tenant_id'',true),'''')))', tab);
        EXECUTE format('CREATE POLICY axg_scope_seller ON __SCHEMA__.%I AS PERMISSIVE TO billium_app
            USING (installation_ref = (SELECT nullif(current_setting(''billium.installation_ref'',true),''''))
               AND seller_ref = (SELECT nullif(current_setting(''billium.seller_ref'',true),''''))
               AND environment = (SELECT nullif(current_setting(''billium.environment'',true),'''')))', tab);
        EXECUTE format('CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.%I
            FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only()', tab);
        EXECUTE format('GRANT SELECT ON __SCHEMA__.%I TO billium_app', tab);
    END LOOP;
END $$;
GRANT INSERT (id,namespace,attempt_ref,archive_ref,page_body,review_body)
    ON __SCHEMA__.billium_execution_recon_page TO billium_app;
GRANT INSERT (id,namespace,attempt_ref,review_ref,approval_ref,grant_body)
    ON __SCHEMA__.billium_execution_original_replay TO billium_app;
