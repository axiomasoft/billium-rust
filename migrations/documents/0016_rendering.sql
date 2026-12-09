-- Billium a3910f4, documents 600003. Requests, attached blobs and queued attempts are immutable.
SET LOCAL search_path = pg_catalog, pg_temp;

CREATE TABLE __SCHEMA__.billium_document_render_request (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^rnd_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    document_id text COLLATE "C" NOT NULL,
    render_key_digest text NOT NULL CHECK (render_key_digest ~ '^sha256:[0-9a-f]{64}$'),
    template_id text COLLATE "C" NOT NULL,
    locale text COLLATE "C" NOT NULL,
    requested_at timestamptz NOT NULL,
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,id),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,render_key_digest),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,document_id)
        REFERENCES __SCHEMA__.billium_document_legal (tenant_id,installation_ref,seller_ref,environment,id)
);

CREATE INDEX billium_document_render_selector ON __SCHEMA__.billium_document_render_request
    (tenant_id,installation_ref,seller_ref,environment,document_id,template_id,locale,requested_at DESC,id DESC);

CREATE TABLE __SCHEMA__.billium_document_render_blob (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^blb_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    request_id text COLLATE "C" NOT NULL UNIQUE,
    output_digest text NOT NULL CHECK (output_digest ~ '^sha256:[0-9a-f]{64}$'),
    content_type text NOT NULL CHECK (octet_length(content_type) BETWEEN 1 AND 200),
    byte_size bigint NOT NULL CHECK (byte_size > 0),
    attached_at timestamptz NOT NULL,
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,request_id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,request_id)
        REFERENCES __SCHEMA__.billium_document_render_request (tenant_id,installation_ref,seller_ref,environment,id)
);

CREATE TABLE __SCHEMA__.billium_document_delivery (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^dly_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    request_id text COLLATE "C" NOT NULL,
    channel text COLLATE "C" NOT NULL CHECK (octet_length(channel) BETWEEN 1 AND 200),
    queued_at timestamptz NOT NULL,
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,request_id)
        REFERENCES __SCHEMA__.billium_document_render_blob (tenant_id,installation_ref,seller_ref,environment,request_id)
);

DO $$
DECLARE tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_document_render_request','billium_document_render_blob',
        'billium_document_delivery'] LOOP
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

GRANT INSERT (id,document_id,render_key_digest,template_id,locale,requested_at,body)
    ON __SCHEMA__.billium_document_render_request TO billium_app;
GRANT INSERT (id,request_id,output_digest,content_type,byte_size,attached_at)
    ON __SCHEMA__.billium_document_render_blob TO billium_app;
GRANT INSERT (id,request_id,channel,queued_at)
    ON __SCHEMA__.billium_document_delivery TO billium_app;
