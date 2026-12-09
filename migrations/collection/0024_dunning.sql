CREATE TABLE __SCHEMA__.billium_collection_dunning_policy (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^dpl_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    policy_ref text COLLATE "C" NOT NULL,
    version bigint NOT NULL CHECK (version > 0),
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, namespace, policy_ref, version),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, namespace, id)
);

CREATE TABLE __SCHEMA__.billium_collection_dunning_case (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^dnc_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    obligation_ref text COLLATE "C" NOT NULL,
    policy_id text COLLATE "C" NOT NULL,
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, obligation_ref),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, namespace, id),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, obligation_ref)
        REFERENCES __SCHEMA__.billium_obligation (tenant_id, installation_ref, seller_ref, environment, obligation_ref),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, namespace, policy_id)
        REFERENCES __SCHEMA__.billium_collection_dunning_policy (tenant_id, installation_ref, seller_ref, environment, namespace, id)
);

-- A reminder has one step, one durable notification and one lease. Reclaims
-- replace only lease ownership and keep the original message id and payload.
CREATE TABLE __SCHEMA__.billium_collection_step (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^ntf_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    case_id text COLLATE "C" NOT NULL,
    step_no integer NOT NULL CHECK (step_no BETWEEN 1 AND 100),
    message text NOT NULL CHECK (jsonb_typeof(message::jsonb) = 'object'),
    lease_id text COLLATE "C" NOT NULL CHECK (lease_id ~ '^cmd_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    lease_until timestamptz NOT NULL,
    delivered_at timestamptz,
    UNIQUE (case_id, step_no),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, namespace, case_id)
        REFERENCES __SCHEMA__.billium_collection_dunning_case (tenant_id, installation_ref, seller_ref, environment, namespace, id)
);

DO $$
DECLARE tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY[
        'billium_collection_dunning_policy', 'billium_collection_dunning_case', 'billium_collection_step'
    ] LOOP
        EXECUTE format('ALTER TABLE __SCHEMA__.%I ENABLE ROW LEVEL SECURITY', tab);
        EXECUTE format('ALTER TABLE __SCHEMA__.%I FORCE ROW LEVEL SECURITY', tab);
        EXECUTE format('CREATE POLICY axg_tenant ON __SCHEMA__.%I AS RESTRICTIVE TO billium_app
            USING (tenant_id = (SELECT nullif(current_setting(''billium.tenant_id'',true),'''')))', tab);
        EXECUTE format('CREATE POLICY axg_scope_seller ON __SCHEMA__.%I AS PERMISSIVE TO billium_app
            USING (installation_ref = (SELECT nullif(current_setting(''billium.installation_ref'',true),''''))
               AND seller_ref = (SELECT nullif(current_setting(''billium.seller_ref'',true),''''))
               AND environment = (SELECT nullif(current_setting(''billium.environment'',true),'''')))', tab);
        EXECUTE format('GRANT SELECT ON __SCHEMA__.%I TO billium_app', tab);
    END LOOP;
END $$;

CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.billium_collection_dunning_policy
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only();
GRANT INSERT (id,namespace,policy_ref,version,body)
    ON __SCHEMA__.billium_collection_dunning_policy TO billium_app;
GRANT INSERT (id,namespace,obligation_ref,policy_id,body), UPDATE (policy_id,body)
    ON __SCHEMA__.billium_collection_dunning_case TO billium_app;
GRANT INSERT (id,namespace,case_id,step_no,message,lease_id,lease_until), UPDATE (lease_id,lease_until,delivered_at)
    ON __SCHEMA__.billium_collection_step TO billium_app;
