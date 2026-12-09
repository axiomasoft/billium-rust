SET LOCAL search_path = pg_catalog, pg_temp;

CREATE TABLE __SCHEMA__.billium_balance_checkpoint (
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    ar_delta bigint NOT NULL,
    cash_delta bigint NOT NULL,
    exposure_delta bigint NOT NULL,
    open_ar bigint NOT NULL,
    unapplied_cash bigint NOT NULL,
    open_exposure bigint NOT NULL,
    cursor_seq bigint NOT NULL CHECK (cursor_seq > 0),
    PRIMARY KEY (tenant_id,installation_ref,seller_ref,environment,cursor_seq),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,cursor_seq)
        REFERENCES __SCHEMA__.billium_accounting_fact (tenant_id,installation_ref,seller_ref,environment,cursor_seq)
);
ALTER TABLE __SCHEMA__.billium_balance_checkpoint ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_balance_checkpoint FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_balance_checkpoint AS RESTRICTIVE TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id',true),'')));
CREATE POLICY axg_scope_seller ON __SCHEMA__.billium_balance_checkpoint AS PERMISSIVE TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref',true),''))
       AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref',true),''))
       AND environment = (SELECT nullif(current_setting('billium.environment',true),'')));
CREATE INDEX ON __SCHEMA__.billium_balance_checkpoint
    (tenant_id,installation_ref,seller_ref,environment,currency,cursor_seq);
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.billium_balance_checkpoint
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only();
GRANT SELECT, INSERT (currency,cursor_seq,ar_delta,cash_delta,exposure_delta,open_ar,unapplied_cash,open_exposure)
    ON __SCHEMA__.billium_balance_checkpoint TO billium_app;
