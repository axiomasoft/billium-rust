-- Billium a3910f4, platform 100002: two relay lanes, immutable custody and a safe event floor.
SET LOCAL search_path = pg_catalog, pg_temp;

ALTER TABLE __SCHEMA__.billium_outbox_event
    ADD COLUMN tx_id xid8 NOT NULL DEFAULT pg_current_xact_id(),
    ADD COLUMN ordinal bigint GENERATED ALWAYS AS IDENTITY,
    ADD UNIQUE (tenant_id, installation_ref, seller_ref, environment, id);
CREATE INDEX billium_outbox_event_cursor ON __SCHEMA__.billium_outbox_event
    (tenant_id, installation_ref, seller_ref, environment, tx_id, ordinal);

-- Public events may be pruned through the scoped prefix operation. Commands and
-- inbox evidence have indefinite retention; no runtime DELETE grant applies to them.
DROP TRIGGER append_only ON __SCHEMA__.billium_outbox_event;
CREATE TRIGGER immutable_event BEFORE UPDATE ON __SCHEMA__.billium_outbox_event
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only();
CREATE FUNCTION __SCHEMA__.billium_guard_event_prune() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    IF current_user <> 'billium_app'
       OR current_setting('billium.outbox_prune', true) IS DISTINCT FROM 'on'
       OR OLD.tx_id >= pg_snapshot_xmin(pg_current_snapshot())
       OR EXISTS (SELECT FROM __SCHEMA__.billium_outbox_delivery d
                  WHERE d.event_id = OLD.id AND d.status <> 'delivered') THEN
        RAISE EXCEPTION 'billium: event deletion requires a safe prefix prune' USING ERRCODE = '55000';
    END IF;
    RETURN OLD;
END $$;
CREATE TRIGGER guard_event_prune BEFORE DELETE ON __SCHEMA__.billium_outbox_event
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_guard_event_prune();
REVOKE ALL ON FUNCTION __SCHEMA__.billium_guard_event_prune() FROM PUBLIC;
REVOKE INSERT ON __SCHEMA__.billium_outbox_event FROM billium_app;
GRANT INSERT (id, receipt_id, type, occurred_at, payload) ON __SCHEMA__.billium_outbox_event TO billium_app;

CREATE TABLE __SCHEMA__.billium_outbox_command (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^cmd_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    receipt_id text COLLATE "C" NOT NULL,
    command_ref text COLLATE "C" NOT NULL,
    owner_module_id text NOT NULL,
    envelope text NOT NULL CHECK (octet_length(envelope) <= 65536),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, id),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, command_ref),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id, installation_ref, seller_ref, environment, id)
);
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.billium_outbox_command
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only();

CREATE TABLE __SCHEMA__.billium_outbox_delivery (
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    message_id text COLLATE "C" NOT NULL,
    destination_ref text COLLATE "C" NOT NULL CHECK (octet_length(destination_ref) BETWEEN 1 AND 200),
    lane text GENERATED ALWAYS AS (left(message_id, 3)) STORED,
    event_id text COLLATE "C" GENERATED ALWAYS AS (CASE WHEN left(message_id, 3) = 'evt' THEN message_id END) STORED,
    command_id text COLLATE "C" GENERATED ALWAYS AS (CASE WHEN left(message_id, 3) = 'cmd' THEN message_id END) STORED,
    status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','in_flight','delivered','parked')),
    available_at timestamptz NOT NULL DEFAULT transaction_timestamp(),
    claim_token text COLLATE "C",
    claim_until timestamptz,
    attempts bigint NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    consecutive_failures integer NOT NULL DEFAULT 0 CHECK (consecutive_failures >= 0),
    last_error_class text,
    delivered_at timestamptz,
    PRIMARY KEY (tenant_id, installation_ref, seller_ref, environment, message_id, destination_ref),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, event_id)
        REFERENCES __SCHEMA__.billium_outbox_event (tenant_id, installation_ref, seller_ref, environment, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, command_id)
        REFERENCES __SCHEMA__.billium_outbox_command (tenant_id, installation_ref, seller_ref, environment, id),
    CHECK (lane IN ('evt','cmd')),
    CHECK ((status = 'in_flight') = (claim_token IS NOT NULL AND claim_until IS NOT NULL)),
    CHECK ((status = 'delivered') = (delivered_at IS NOT NULL))
);
CREATE INDEX billium_outbox_delivery_due ON __SCHEMA__.billium_outbox_delivery
    (tenant_id, installation_ref, seller_ref, environment, destination_ref, lane, available_at, message_id)
    WHERE status IN ('pending','in_flight');
CREATE INDEX billium_outbox_delivery_event ON __SCHEMA__.billium_outbox_delivery (event_id)
    WHERE event_id IS NOT NULL;

CREATE TABLE __SCHEMA__.billium_outbox_watermark (
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    pruned_tx_id xid8 NOT NULL DEFAULT '0',
    pruned_ordinal bigint NOT NULL DEFAULT 0,
    PRIMARY KEY (tenant_id, installation_ref, seller_ref, environment)
);

CREATE TABLE __SCHEMA__.billium_feed_partition (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^prt_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    observation_scope text NOT NULL DEFAULT current_setting('billium.observation_scope'),
    channel text NOT NULL,
    source_authority text NOT NULL,
    source_lineage text NOT NULL,
    partition_ref text NOT NULL,
    accounted_sequence bigint NOT NULL DEFAULT 0 CHECK (accounted_sequence >= 0),
    custody_sequence bigint NOT NULL DEFAULT 0 CHECK (custody_sequence >= accounted_sequence),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, channel, source_authority, partition_ref),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, id, observation_scope)
);

CREATE TABLE __SCHEMA__.billium_inbox_message (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^ibx_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    observation_scope text NOT NULL DEFAULT current_setting('billium.observation_scope'),
    partition_id text COLLATE "C" NOT NULL,
    channel text NOT NULL,
    source_authority text NOT NULL,
    source_lineage text NOT NULL,
    external_event_id text COLLATE "C" NOT NULL,
    source_sequence bigint NOT NULL CHECK (source_sequence > 0),
    operation_ref text NOT NULL,
    operation_revision bigint NOT NULL CHECK (operation_revision >= 0),
    content_digest text NOT NULL CHECK (content_digest ~ '^sha256:[0-9a-f]{64}$'),
    payload text NOT NULL CHECK (octet_length(payload) <= 65536),
    status text NOT NULL DEFAULT 'parked_gap' CHECK (status IN ('parked_gap','applied','parked_dependency','quarantined')),
    result_ref text,
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    retry_at timestamptz,
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, channel, source_authority, source_lineage, external_event_id),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, id, observation_scope),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, partition_id, observation_scope)
        REFERENCES __SCHEMA__.billium_feed_partition (tenant_id, installation_ref, seller_ref, environment, id, observation_scope)
);
CREATE UNIQUE INDEX billium_inbox_partition_sequence ON __SCHEMA__.billium_inbox_message (partition_id, source_sequence)
    WHERE status <> 'quarantined' OR attempts > 0;
CREATE INDEX billium_inbox_dependencies ON __SCHEMA__.billium_inbox_message (partition_id, operation_ref, operation_revision)
    WHERE status = 'parked_dependency';

CREATE TABLE __SCHEMA__.billium_inbox_conflict (
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    observation_scope text NOT NULL DEFAULT current_setting('billium.observation_scope'),
    inbox_id text COLLATE "C" NOT NULL,
    conflicting_digest text NOT NULL CHECK (conflicting_digest ~ '^sha256:[0-9a-f]{64}$'),
    payload text NOT NULL CHECK (octet_length(payload) <= 65536),
    PRIMARY KEY (inbox_id, conflicting_digest),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, inbox_id, observation_scope)
        REFERENCES __SCHEMA__.billium_inbox_message (tenant_id, installation_ref, seller_ref, environment, id, observation_scope)
);
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.billium_inbox_conflict
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only();

GRANT SELECT ON __SCHEMA__.billium_outbox_command, __SCHEMA__.billium_outbox_delivery, __SCHEMA__.billium_outbox_watermark,
    __SCHEMA__.billium_feed_partition, __SCHEMA__.billium_inbox_message, __SCHEMA__.billium_inbox_conflict TO billium_app;
GRANT INSERT (id, receipt_id, command_ref, owner_module_id, envelope) ON __SCHEMA__.billium_outbox_command TO billium_app;
GRANT INSERT (message_id, destination_ref), UPDATE (status, available_at, claim_token, claim_until,
    attempts, consecutive_failures, last_error_class, delivered_at) ON __SCHEMA__.billium_outbox_delivery TO billium_app;
GRANT INSERT (pruned_tx_id, pruned_ordinal), UPDATE (pruned_tx_id, pruned_ordinal) ON __SCHEMA__.billium_outbox_watermark TO billium_app;
GRANT DELETE ON __SCHEMA__.billium_outbox_event TO billium_app;
GRANT INSERT (id, channel, source_authority, source_lineage, partition_ref),
    UPDATE (custody_sequence, accounted_sequence) ON __SCHEMA__.billium_feed_partition TO billium_app;
GRANT INSERT (id, partition_id, channel, source_authority, source_lineage, external_event_id, source_sequence,
    operation_ref, operation_revision, content_digest, payload, status),
    UPDATE (status, result_ref, attempts, retry_at) ON __SCHEMA__.billium_inbox_message TO billium_app;
GRANT INSERT (inbox_id, conflicting_digest, payload) ON __SCHEMA__.billium_inbox_conflict TO billium_app;

DO $$
DECLARE
    tab text;
    observation text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_outbox_command','billium_outbox_delivery','billium_outbox_watermark',
                               'billium_feed_partition','billium_inbox_message','billium_inbox_conflict'] LOOP
        observation := CASE WHEN tab IN ('billium_feed_partition','billium_inbox_message','billium_inbox_conflict')
            THEN $filter$ AND observation_scope = (SELECT nullif(current_setting('billium.observation_scope', true), '')) $filter$
            ELSE '' END;
        EXECUTE format('ALTER TABLE __SCHEMA__.%I ENABLE ROW LEVEL SECURITY', tab);
        EXECUTE format('ALTER TABLE __SCHEMA__.%I FORCE ROW LEVEL SECURITY', tab);
        EXECUTE format($policy$CREATE POLICY axg_tenant ON __SCHEMA__.%I AS RESTRICTIVE TO billium_app
            USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')))$policy$, tab);
        EXECUTE format($policy$CREATE POLICY axg_scope_seller ON __SCHEMA__.%I AS PERMISSIVE TO billium_app
            USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), ''))
               AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref', true), ''))
               AND environment = (SELECT nullif(current_setting('billium.environment', true), ''))%s)$policy$, tab, observation);
    END LOOP;
END $$;
