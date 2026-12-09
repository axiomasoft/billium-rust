SET LOCAL search_path = pg_catalog, pg_temp;

CREATE TABLE __SCHEMA__.billium_accounting_ack (
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    subscriber text COLLATE "C" NOT NULL CHECK (octet_length(subscriber) BETWEEN 1 AND 200),
    through_seq bigint NOT NULL CHECK (through_seq > 0),
    PRIMARY KEY (tenant_id,installation_ref,seller_ref,environment,subscriber),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,through_seq)
        REFERENCES __SCHEMA__.billium_accounting_fact (tenant_id,installation_ref,seller_ref,environment,cursor_seq)
);
ALTER TABLE __SCHEMA__.billium_accounting_ack ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_accounting_ack FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_accounting_ack AS RESTRICTIVE TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id',true),'')));
CREATE POLICY axg_scope_seller ON __SCHEMA__.billium_accounting_ack AS PERMISSIVE TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref',true),''))
       AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref',true),''))
       AND environment = (SELECT nullif(current_setting('billium.environment',true),'')));
GRANT SELECT, INSERT (subscriber, through_seq), UPDATE (through_seq) ON __SCHEMA__.billium_accounting_ack TO billium_app;
