-- Billium a3910f4, migration 700001. Runtime secrets remain at the host.
SET LOCAL search_path = pg_catalog, pg_temp;

CREATE TABLE __SCHEMA__.billium_execution_merchant_revision (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^mer_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    revision_ref text COLLATE "C" NOT NULL,
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,namespace,revision_ref)
);

CREATE TABLE __SCHEMA__.billium_execution_capacity (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^cap_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    revision_ref text COLLATE "C" NOT NULL,
    currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    ceiling_minor bigint NOT NULL CHECK (ceiling_minor >= 0),
    held_minor bigint NOT NULL DEFAULT 0 CHECK (held_minor BETWEEN 0 AND ceiling_minor),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,namespace),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,namespace,revision_ref)
        REFERENCES __SCHEMA__.billium_execution_merchant_revision (tenant_id,installation_ref,seller_ref,environment,namespace,revision_ref)
);

CREATE TABLE __SCHEMA__.billium_execution_reservation (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^exe_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    revision_ref text COLLATE "C" NOT NULL,
    source_context text COLLATE "C" NOT NULL,
    intent_ref text COLLATE "C" NOT NULL,
    operation_ref text COLLATE "C" NOT NULL,
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,namespace,source_context,intent_ref),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,namespace,operation_ref),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,namespace,revision_ref)
        REFERENCES __SCHEMA__.billium_execution_merchant_revision (tenant_id,installation_ref,seller_ref,environment,namespace,revision_ref)
);

DO $$
DECLARE tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_execution_merchant_revision','billium_execution_capacity','billium_execution_reservation'] LOOP
        EXECUTE format('ALTER TABLE __SCHEMA__.%I ENABLE ROW LEVEL SECURITY', tab);
        EXECUTE format('ALTER TABLE __SCHEMA__.%I FORCE ROW LEVEL SECURITY', tab);
        EXECUTE format('CREATE POLICY axg_tenant ON __SCHEMA__.%I AS RESTRICTIVE TO billium_app
            USING (tenant_id = (SELECT nullif(current_setting(''billium.tenant_id'',true),'''')))', tab);
        EXECUTE format('CREATE POLICY axg_scope_seller ON __SCHEMA__.%I AS PERMISSIVE TO billium_app
            USING (installation_ref = (SELECT nullif(current_setting(''billium.installation_ref'',true),''''))
               AND seller_ref = (SELECT nullif(current_setting(''billium.seller_ref'',true),''''))
               AND environment = (SELECT nullif(current_setting(''billium.environment'',true),'''')))', tab);
        IF tab <> 'billium_execution_capacity' THEN
            EXECUTE format('CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.%I
            FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only()', tab);
        END IF;
        EXECUTE format('GRANT SELECT ON __SCHEMA__.%I TO billium_app', tab);
    END LOOP;
END $$;

GRANT INSERT (id,namespace,revision_ref,body) ON __SCHEMA__.billium_execution_merchant_revision TO billium_app;
GRANT INSERT (id,namespace,revision_ref,currency,ceiling_minor),
    UPDATE (revision_ref,ceiling_minor,held_minor) ON __SCHEMA__.billium_execution_capacity TO billium_app;
GRANT INSERT (id,namespace,revision_ref,source_context,intent_ref,operation_ref,body)
    ON __SCHEMA__.billium_execution_reservation TO billium_app;
