-- Billium a3910f4, documents 600001, 600002 and 600004.
SET LOCAL search_path = pg_catalog, pg_temp;

CREATE TABLE __SCHEMA__.billium_document_profile (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^dpr_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    profile_ref text COLLATE "C" NOT NULL CHECK (profile_ref ~ '^dpr_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    version bigint NOT NULL CHECK (version > 0),
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,profile_ref,version)
);

CREATE TABLE __SCHEMA__.billium_document_finalization (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^fin_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    profile_ref text COLLATE "C" NOT NULL,
    profile_version bigint NOT NULL,
    approved_snapshot_digest text NOT NULL CHECK (approved_snapshot_digest ~ '^sha256:[0-9a-f]{64}$'),
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,id,approved_snapshot_digest),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,profile_ref,profile_version)
        REFERENCES __SCHEMA__.billium_document_profile (tenant_id,installation_ref,seller_ref,environment,profile_ref,version)
);

CREATE TABLE __SCHEMA__.billium_document_series (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^ser_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    series_ref text COLLATE "C" NOT NULL CHECK (series_ref ~ '^ser_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    period_key text COLLATE "C" NOT NULL CHECK (period_key ~ '^(NONE|[0-9]{4}(-((0[1-9])|(1[0-2])))?)$'),
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    next_number bigint NOT NULL DEFAULT 1 CHECK (next_number > 0),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,series_ref,period_key)
);

-- This sequence assigns opaque legacy IDs. Legal numbers use the transactional series row.
CREATE SEQUENCE __SCHEMA__.billium_legal_doc_id AS bigint;

CREATE TABLE __SCHEMA__.billium_document_legal (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^doc_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    billium_legal_doc_id bigint NOT NULL UNIQUE CHECK (billium_legal_doc_id > 0),
    document_type text NOT NULL CHECK (document_type IN ('invoice','credit_note')),
    economic_ref text COLLATE "C" NOT NULL CHECK (octet_length(economic_ref) BETWEEN 1 AND 200),
    document_revision bigint NOT NULL CHECK (document_revision > 0),
    original_legal_document_ref text COLLATE "C",
    finalization_id text COLLATE "C" NOT NULL,
    approved_snapshot_digest text NOT NULL,
    receipt_id text COLLATE "C" NOT NULL UNIQUE,
    legal_number text COLLATE "C" NOT NULL,
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    CHECK ((document_type = 'credit_note') = (original_legal_document_ref IS NOT NULL)),
    CHECK (id IS DISTINCT FROM original_legal_document_ref),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,id),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,document_type,economic_ref,document_revision),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,legal_number),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,original_legal_document_ref)
        REFERENCES __SCHEMA__.billium_document_legal (tenant_id,installation_ref,seller_ref,environment,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,finalization_id,approved_snapshot_digest)
        REFERENCES __SCHEMA__.billium_document_finalization (tenant_id,installation_ref,seller_ref,environment,id,approved_snapshot_digest),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id)
);

CREATE TABLE __SCHEMA__.billium_document_number_journal (
    document_id text COLLATE "C" PRIMARY KEY,
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    series_ref text COLLATE "C" NOT NULL,
    period_key text COLLATE "C" NOT NULL,
    sequence_number bigint NOT NULL CHECK (sequence_number > 0),
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,series_ref,period_key,sequence_number),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,series_ref,period_key)
        REFERENCES __SCHEMA__.billium_document_series (tenant_id,installation_ref,seller_ref,environment,series_ref,period_key),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,document_id)
        REFERENCES __SCHEMA__.billium_document_legal (tenant_id,installation_ref,seller_ref,environment,id)
);

DO $$
DECLARE tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_document_profile','billium_document_finalization',
        'billium_document_series','billium_document_legal','billium_document_number_journal'] LOOP
        EXECUTE format('ALTER TABLE __SCHEMA__.%I ENABLE ROW LEVEL SECURITY', tab);
        EXECUTE format('ALTER TABLE __SCHEMA__.%I FORCE ROW LEVEL SECURITY', tab);
        EXECUTE format('CREATE POLICY axg_tenant ON __SCHEMA__.%I AS RESTRICTIVE TO billium_app
            USING (tenant_id = (SELECT nullif(current_setting(''billium.tenant_id'',true),'''')))', tab);
        EXECUTE format('CREATE POLICY axg_scope_seller ON __SCHEMA__.%I AS PERMISSIVE TO billium_app
            USING (installation_ref = (SELECT nullif(current_setting(''billium.installation_ref'',true),''''))
               AND seller_ref = (SELECT nullif(current_setting(''billium.seller_ref'',true),''''))
               AND environment = (SELECT nullif(current_setting(''billium.environment'',true),'''')))', tab);
        IF tab <> 'billium_document_series' THEN
            EXECUTE format('CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.%I
                FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only()', tab);
        END IF;
        EXECUTE format('GRANT SELECT ON __SCHEMA__.%I TO billium_app', tab);
    END LOOP;
END $$;

GRANT INSERT (id,profile_ref,version,body) ON __SCHEMA__.billium_document_profile TO billium_app;
GRANT INSERT (id,profile_ref,profile_version,approved_snapshot_digest,body)
    ON __SCHEMA__.billium_document_finalization TO billium_app;
GRANT INSERT (id,series_ref,period_key,body), UPDATE (next_number) ON __SCHEMA__.billium_document_series TO billium_app;
GRANT INSERT (id,billium_legal_doc_id,document_type,economic_ref,document_revision,original_legal_document_ref,
    finalization_id,approved_snapshot_digest,receipt_id,legal_number,body)
    ON __SCHEMA__.billium_document_legal TO billium_app;
GRANT INSERT (document_id,series_ref,period_key,sequence_number,body)
    ON __SCHEMA__.billium_document_number_journal TO billium_app;
GRANT USAGE ON SEQUENCE __SCHEMA__.billium_legal_doc_id TO billium_app;
