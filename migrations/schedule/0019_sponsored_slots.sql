ALTER TABLE __SCHEMA__.billium_rating_run
    DROP CONSTRAINT billium_rating_run_receipt_id_key,
    ADD COLUMN booking_part smallint NOT NULL DEFAULT 0 CHECK (booking_part IN (0,1)),
    ADD UNIQUE (receipt_id,booking_part);
GRANT INSERT (booking_part) ON __SCHEMA__.billium_rating_run TO billium_app;

ALTER TABLE __SCHEMA__.billium_schedule_occurrence
    DROP CONSTRAINT billium_schedule_occurrence_receipt_id_key,
    ADD COLUMN booking_part smallint NOT NULL DEFAULT 0 CHECK (booking_part IN (0,1)),
    ADD UNIQUE (receipt_id,booking_part);
GRANT INSERT (booking_part) ON __SCHEMA__.billium_schedule_occurrence TO billium_app;

CREATE TABLE __SCHEMA__.billium_sponsored_slot (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^slt_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    assignment_ref text COLLATE "C" NOT NULL CHECK (octet_length(assignment_ref) BETWEEN 1 AND 200),
    period_start timestamptz NOT NULL,
    base_occurrence_ref text COLLATE "C" NOT NULL,
    overage_occurrence_ref text COLLATE "C" NOT NULL,
    commercial_basis_ref text NOT NULL,
    normalization_ref text NOT NULL,
    receipt_id text COLLATE "C" NOT NULL UNIQUE,
    input_digest text NOT NULL CHECK (input_digest ~ '^sha256:[0-9a-f]{64}$'),
    body text NOT NULL CHECK ((
        body::jsonb->>'id'=id
        AND body::jsonb->>'assignmentRef'=assignment_ref
        AND body::jsonb#>>'{base,occurrenceRef}'=base_occurrence_ref
        AND body::jsonb#>>'{overage,occurrenceRef}'=overage_occurrence_ref
        AND body::jsonb#>'{base,period,servicePeriod}'=body::jsonb#>'{overage,period,servicePeriod}'
        AND (body::jsonb#>>'{base,period,servicePeriod,start}')::timestamptz=period_start
    ) IS TRUE),
    CHECK (base_occurrence_ref <> overage_occurrence_ref),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,assignment_ref,period_start),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,base_occurrence_ref),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,overage_occurrence_ref),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,base_occurrence_ref)
        REFERENCES __SCHEMA__.billium_schedule_occurrence
            (tenant_id,installation_ref,seller_ref,environment,occurrence_ref),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,overage_occurrence_ref)
        REFERENCES __SCHEMA__.billium_schedule_occurrence
            (tenant_id,installation_ref,seller_ref,environment,occurrence_ref),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt
            (tenant_id,installation_ref,seller_ref,environment,id)
);

GRANT SELECT, INSERT (id,assignment_ref,period_start,base_occurrence_ref,overage_occurrence_ref,
                      commercial_basis_ref,normalization_ref,receipt_id,input_digest,body)
    ON __SCHEMA__.billium_sponsored_slot TO billium_app;
ALTER TABLE __SCHEMA__.billium_sponsored_slot ENABLE ROW LEVEL SECURITY;
ALTER TABLE __SCHEMA__.billium_sponsored_slot FORCE ROW LEVEL SECURITY;
CREATE POLICY axg_tenant ON __SCHEMA__.billium_sponsored_slot AS RESTRICTIVE TO billium_app
    USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')));
CREATE POLICY axg_scope_seller ON __SCHEMA__.billium_sponsored_slot AS PERMISSIVE TO billium_app
    USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), ''))
       AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref', true), ''))
       AND environment = (SELECT nullif(current_setting('billium.environment', true), '')));
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON __SCHEMA__.billium_sponsored_slot
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only();
