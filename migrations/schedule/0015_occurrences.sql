CREATE TABLE __SCHEMA__.billium_schedule_revision (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^rev_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    schedule_ref text COLLATE "C" NOT NULL CHECK (schedule_ref ~ '^sch_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    revision bigint NOT NULL CHECK (revision > 0),
    receipt_id text COLLATE "C" NOT NULL UNIQUE,
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,schedule_ref,revision),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,schedule_ref,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id)
);

ALTER TABLE __SCHEMA__.billium_rating_run
    ADD UNIQUE (tenant_id,installation_ref,seller_ref,environment,occurrence_ref,id);

CREATE TABLE __SCHEMA__.billium_schedule_occurrence (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^occ_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    occurrence_ref text COLLATE "C" NOT NULL CHECK (occurrence_ref ~ '^occ_[0-9a-f]{48}$'),
    schedule_ref text COLLATE "C" NOT NULL,
    revision_id text COLLATE "C" NOT NULL,
    component_ref text COLLATE "C" NOT NULL CHECK (octet_length(component_ref) BETWEEN 1 AND 200),
    purpose text NOT NULL CHECK (purpose IN ('recurring_charge','usage_settlement')),
    ordinal bigint NOT NULL CHECK (ordinal BETWEEN 0 AND 100000),
    period_start timestamptz NOT NULL,
    period_end timestamptz NOT NULL CHECK (period_end > period_start),
    inputs_digest text NOT NULL CHECK (inputs_digest ~ '^sha256:[0-9a-f]{64}$'),
    rated_basis_ref text COLLATE "C" NOT NULL,
    receipt_id text COLLATE "C" NOT NULL UNIQUE,
    body text NOT NULL CHECK ((
        body::jsonb->>'id'=id
        AND body::jsonb->>'occurrenceRef'=occurrence_ref
        AND body::jsonb->>'scheduleRef'=schedule_ref
        AND body::jsonb->>'ratedBasisRef'=rated_basis_ref
        AND (body::jsonb#>>'{period,servicePeriod,start}')::timestamptz=period_start
        AND (body::jsonb#>>'{period,servicePeriod,end}')::timestamptz=period_end
    ) IS TRUE),
    no_charge_receipt text CHECK ((
        CASE body::jsonb#>>'{outcome,state}'
            WHEN 'obligated' THEN no_charge_receipt IS NULL
            WHEN 'no_charge' THEN no_charge_receipt::jsonb->>'schema' = 'occurrence.no_charge.v1'
                AND no_charge_receipt::jsonb->>'digest' = body::jsonb#>>'{outcome,digest}'
                AND no_charge_receipt::jsonb->>'billingOccurrenceRef' = occurrence_ref
                AND no_charge_receipt::jsonb->>'sellerRef' = seller_ref
            ELSE false
        END
    ) IS TRUE),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,occurrence_ref),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,id),
    UNIQUE (revision_id,ordinal),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,schedule_ref,revision_id)
        REFERENCES __SCHEMA__.billium_schedule_revision (tenant_id,installation_ref,seller_ref,environment,schedule_ref,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,occurrence_ref,rated_basis_ref)
        REFERENCES __SCHEMA__.billium_rating_run (tenant_id,installation_ref,seller_ref,environment,occurrence_ref,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id)
);

-- Component advisory locks serialize this overlap lookup across schedules.
CREATE INDEX billium_schedule_period_lookup ON __SCHEMA__.billium_schedule_occurrence
    (tenant_id,installation_ref,seller_ref,environment,component_ref,purpose,period_start);

CREATE TABLE __SCHEMA__.billium_schedule_occurrence_amendment (
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    occurrence_id text COLLATE "C" NOT NULL,
    revision bigint NOT NULL CHECK (revision > 1),
    receipt_id text COLLATE "C" NOT NULL,
    body text NOT NULL CHECK ((
        body::jsonb->>'scheduleRevision'=revision::text
        AND body::jsonb->>'kind' IN ('revision_confirmed','amendment_required')
    ) IS TRUE),
    PRIMARY KEY (occurrence_id,revision),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,occurrence_id)
        REFERENCES __SCHEMA__.billium_schedule_occurrence (tenant_id,installation_ref,seller_ref,environment,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id)
);

GRANT SELECT, INSERT (id,schedule_ref,revision,receipt_id,body)
    ON __SCHEMA__.billium_schedule_revision TO billium_app;
GRANT SELECT, INSERT (id,occurrence_ref,schedule_ref,revision_id,component_ref,purpose,ordinal,
    period_start,period_end,inputs_digest,rated_basis_ref,receipt_id,body,no_charge_receipt)
    ON __SCHEMA__.billium_schedule_occurrence TO billium_app;
GRANT SELECT, INSERT (occurrence_id,revision,receipt_id,body)
    ON __SCHEMA__.billium_schedule_occurrence_amendment TO billium_app;

DO $$
DECLARE relation regclass;
BEGIN
    FOREACH relation IN ARRAY ARRAY[
        '__SCHEMA__.billium_schedule_revision'::regclass,
        '__SCHEMA__.billium_schedule_occurrence'::regclass,
        '__SCHEMA__.billium_schedule_occurrence_amendment'::regclass
    ] LOOP
        EXECUTE format('ALTER TABLE %s ENABLE ROW LEVEL SECURITY', relation);
        EXECUTE format('ALTER TABLE %s FORCE ROW LEVEL SECURITY', relation);
        EXECUTE format($policy$CREATE POLICY axg_tenant ON %s AS RESTRICTIVE TO billium_app
            USING (tenant_id = (SELECT nullif(current_setting('billium.tenant_id', true), '')))$policy$, relation);
        EXECUTE format($policy$CREATE POLICY axg_scope_seller ON %s AS PERMISSIVE TO billium_app
            USING (installation_ref = (SELECT nullif(current_setting('billium.installation_ref', true), ''))
               AND seller_ref = (SELECT nullif(current_setting('billium.seller_ref', true), ''))
               AND environment = (SELECT nullif(current_setting('billium.environment', true), '')))$policy$, relation);
        EXECUTE format('CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON %s
            FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_append_only()', relation);
    END LOOP;
END $$;
