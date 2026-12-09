-- Billium a3910f4, collection migrations 800001 and 800003.
SET LOCAL search_path = pg_catalog, pg_temp;

CREATE TABLE __SCHEMA__.billium_collection_consent_binding (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^cns_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    consent_ref text COLLATE "C" NOT NULL,
    consent_version bigint NOT NULL CHECK (consent_version > 0),
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    CHECK ((body::jsonb->>'paymentMethodRef') !~* '([0-9][ -]?){13}|(^|[^0-9A-Za-z_])(cvv2?|cvc2?|pan)[[:space:]]*[:=]'),
    CHECK ((body::jsonb->>'evidenceRef') !~* '([0-9][ -]?){13}|(^|[^0-9A-Za-z_])(cvv2?|cvc2?|pan)[[:space:]]*[:=]'),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, consent_ref, consent_version)
);

CREATE TABLE __SCHEMA__.billium_collection_consent_guard (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^cgd_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    consent_ref text COLLATE "C" NOT NULL,
    active_version bigint NOT NULL CHECK (active_version > 0),
    revision bigint NOT NULL DEFAULT 1 CHECK (revision > 0),
    source_revision bigint NOT NULL CHECK (source_revision >= 0),
    cancellation_generation bigint NOT NULL CHECK (cancellation_generation >= 0),
    tombstoned boolean NOT NULL DEFAULT false,
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, consent_ref),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, consent_ref, active_version)
        REFERENCES __SCHEMA__.billium_collection_consent_binding
        (tenant_id, installation_ref, seller_ref, environment, consent_ref, consent_version)
);

CREATE TABLE __SCHEMA__.billium_collection_guard_tombstone (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^tmb_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    consent_ref text COLLATE "C" NOT NULL,
    guard_revision bigint NOT NULL CHECK (guard_revision > 0),
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, consent_ref, guard_revision),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, consent_ref)
        REFERENCES __SCHEMA__.billium_collection_consent_guard
        (tenant_id, installation_ref, seller_ref, environment, consent_ref)
);

CREATE TABLE __SCHEMA__.billium_collection_authorization (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^cau_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    consent_ref text COLLATE "C" NOT NULL,
    obligation_ref text COLLATE "C" NOT NULL,
    intent_ref text COLLATE "C" NOT NULL,
    operation_ref text COLLATE "C" NOT NULL,
    guard_revision bigint NOT NULL CHECK (guard_revision > 0),
    issued_at timestamptz NOT NULL,
    currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    amount_minor bigint NOT NULL CHECK (amount_minor > 0),
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, intent_ref),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, namespace, operation_ref),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, namespace, id),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, consent_ref)
        REFERENCES __SCHEMA__.billium_collection_consent_guard
        (tenant_id, installation_ref, seller_ref, environment, consent_ref),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, obligation_ref)
        REFERENCES __SCHEMA__.billium_obligation
        (tenant_id, installation_ref, seller_ref, environment, obligation_ref),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, intent_ref)
        REFERENCES __SCHEMA__.billium_settlement_intent
        (tenant_id, installation_ref, seller_ref, environment, business_intent_ref)
);
CREATE INDEX billium_collection_obligation ON __SCHEMA__.billium_collection_authorization
    (tenant_id, installation_ref, seller_ref, environment, obligation_ref);
CREATE INDEX billium_collection_period ON __SCHEMA__.billium_collection_authorization
    (tenant_id, installation_ref, seller_ref, environment, consent_ref, currency, issued_at);

CREATE TABLE __SCHEMA__.billium_collection_refund_route (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^rfr_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    reservation_ref text COLLATE "C" NOT NULL UNIQUE,
    authorization_ref text COLLATE "C" NOT NULL UNIQUE,
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, namespace, reservation_ref)
        REFERENCES __SCHEMA__.billium_execution_reservation (tenant_id, installation_ref, seller_ref, environment, namespace, id),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, namespace, authorization_ref)
        REFERENCES __SCHEMA__.billium_collection_authorization (tenant_id, installation_ref, seller_ref, environment, namespace, id)
);

ALTER TABLE __SCHEMA__.billium_execution_attempt ADD UNIQUE
    (tenant_id, installation_ref, seller_ref, environment, namespace, id);

CREATE TABLE __SCHEMA__.billium_collection_dispatch_permit (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^prm_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    attempt_ref text COLLATE "C" NOT NULL UNIQUE,
    authorization_ref text COLLATE "C" NOT NULL UNIQUE,
    request_digest text NOT NULL CHECK (request_digest ~ '^sha256:[0-9a-f]{64}$'),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, namespace, attempt_ref)
        REFERENCES __SCHEMA__.billium_execution_attempt (tenant_id, installation_ref, seller_ref, environment, namespace, id),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, namespace, authorization_ref)
        REFERENCES __SCHEMA__.billium_collection_authorization (tenant_id, installation_ref, seller_ref, environment, namespace, id)
);

DO $$
DECLARE tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY[
        'billium_collection_consent_binding','billium_collection_consent_guard','billium_collection_guard_tombstone',
        'billium_collection_authorization','billium_collection_refund_route','billium_collection_dispatch_permit'
    ] LOOP
        EXECUTE format('ALTER TABLE __SCHEMA__.%I ENABLE ROW LEVEL SECURITY', tab);
        EXECUTE format('ALTER TABLE __SCHEMA__.%I FORCE ROW LEVEL SECURITY', tab);
        EXECUTE format('CREATE POLICY axg_tenant ON __SCHEMA__.%I AS RESTRICTIVE TO billium_app
            USING (tenant_id = (SELECT nullif(current_setting(''billium.tenant_id'',true),'''')))', tab);
        EXECUTE format('CREATE POLICY axg_scope_seller ON __SCHEMA__.%I AS PERMISSIVE TO billium_app
            USING (installation_ref = (SELECT nullif(current_setting(''billium.installation_ref'',true),''''))
               AND seller_ref = (SELECT nullif(current_setting(''billium.seller_ref'',true),''''))
               AND environment = (SELECT nullif(current_setting(''billium.environment'',true),'''')))', tab);
        IF tab <> 'billium_collection_consent_guard' THEN
            EXECUTE format('CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.%I
                FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only()', tab);
        END IF;
        EXECUTE format('GRANT SELECT ON __SCHEMA__.%I TO billium_app', tab);
    END LOOP;
END $$;
GRANT UPDATE (active_version, revision, source_revision, cancellation_generation, tombstoned)
    ON __SCHEMA__.billium_collection_consent_guard TO billium_app;

GRANT INSERT (id,namespace,consent_ref,consent_version,body)
    ON __SCHEMA__.billium_collection_consent_binding TO billium_app;
GRANT INSERT (id,consent_ref,active_version,source_revision,cancellation_generation)
    ON __SCHEMA__.billium_collection_consent_guard TO billium_app;
GRANT INSERT (id,consent_ref,guard_revision,body)
    ON __SCHEMA__.billium_collection_guard_tombstone TO billium_app;
GRANT INSERT (id,namespace,consent_ref,obligation_ref,intent_ref,operation_ref,guard_revision,issued_at,currency,amount_minor,body)
    ON __SCHEMA__.billium_collection_authorization TO billium_app;
GRANT INSERT (id,namespace,reservation_ref,authorization_ref,body)
    ON __SCHEMA__.billium_collection_refund_route TO billium_app;
GRANT INSERT (id,namespace,attempt_ref,authorization_ref,request_digest)
    ON __SCHEMA__.billium_collection_dispatch_permit TO billium_app;
