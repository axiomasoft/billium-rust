SET LOCAL search_path = pg_catalog, pg_temp;

ALTER TABLE __SCHEMA__.billium_execution_reservation ADD UNIQUE
    (tenant_id, installation_ref, seller_ref, environment, namespace, id);

CREATE TABLE __SCHEMA__.billium_execution_attempt (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^att_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    namespace text COLLATE "C" NOT NULL,
    reservation_ref text COLLATE "C" NOT NULL,
    operation_ref text COLLATE "C" NOT NULL,
    action text NOT NULL CHECK (action IN ('execute','authorize','capture','void','refund','cancel')),
    requested_minor bigint NOT NULL CHECK (requested_minor > 0),
    outcome text CHECK (outcome IN ('confirmed','declined')),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,namespace,operation_ref),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,namespace,reservation_ref)
      REFERENCES __SCHEMA__.billium_execution_reservation
        (tenant_id,installation_ref,seller_ref,environment,namespace,id)
);
CREATE INDEX ON __SCHEMA__.billium_execution_attempt (reservation_ref);

ALTER TABLE __SCHEMA__.billium_execution_attempt ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_execution_attempt FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_execution_attempt AS RESTRICTIVE TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id',true),'')));
CREATE POLICY axg_scope_seller ON __SCHEMA__.billium_execution_attempt AS PERMISSIVE TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref',true),''))
       AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref',true),''))
       AND environment = (SELECT nullif(current_setting('billium.environment',true),'')));
GRANT SELECT, INSERT (id,namespace,reservation_ref,operation_ref,action,requested_minor),
    UPDATE (outcome) ON __SCHEMA__.billium_execution_attempt TO billium_app;
