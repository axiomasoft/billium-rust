-- Public feed selections and bootstrap pins. The outbox remains the source of the tail.
SET LOCAL search_path = pg_catalog, pg_temp;

CREATE TABLE __SCHEMA__.billium_feed_subscription (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^sub_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    command_key text COLLATE "C" NOT NULL CHECK (octet_length(command_key) BETWEEN 1 AND 200),
    selection_digest text NOT NULL CHECK (selection_digest ~ '^sha256:[0-9a-f]{64}$'),
    selection text NOT NULL CHECK (jsonb_typeof(selection::jsonb) = 'object'),
    source_keys text[] NOT NULL,
    replay_only boolean NOT NULL,
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, command_key),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, id)
);

CREATE TABLE __SCHEMA__.billium_feed_bootstrap_lease (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^lse_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    subscription_id text COLLATE "C" NOT NULL,
    command_key text COLLATE "C" NOT NULL CHECK (octet_length(command_key) BETWEEN 1 AND 200),
    base_tx_id xid8 NOT NULL,
    base_ordinal bigint NOT NULL CHECK (base_ordinal >= 0),
    snapshot_digest text NOT NULL CHECK (snapshot_digest ~ '^sha256:[0-9a-f]{64}$'),
    bootstrap text NOT NULL CHECK (jsonb_typeof(bootstrap::jsonb) = 'object'),
    expires_at timestamptz NOT NULL,
    acknowledged_at timestamptz,
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, command_key),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, subscription_id)
        REFERENCES __SCHEMA__.billium_feed_subscription (tenant_id, installation_ref, seller_ref, environment, id)
);

CREATE INDEX billium_feed_bootstrap_active ON __SCHEMA__.billium_feed_bootstrap_lease
    (tenant_id, installation_ref, seller_ref, environment, expires_at) WHERE acknowledged_at IS NULL;

DO $$
DECLARE
    tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_feed_subscription', 'billium_feed_bootstrap_lease'] LOOP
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

GRANT SELECT ON __SCHEMA__.billium_feed_subscription, __SCHEMA__.billium_feed_bootstrap_lease TO billium_app;
GRANT INSERT (id, command_key, selection_digest, selection, source_keys, replay_only)
    ON __SCHEMA__.billium_feed_subscription TO billium_app;
GRANT INSERT (id, subscription_id, command_key, base_tx_id, base_ordinal, snapshot_digest, bootstrap, expires_at),
    UPDATE (acknowledged_at) ON __SCHEMA__.billium_feed_bootstrap_lease TO billium_app;
