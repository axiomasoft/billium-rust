-- Original authenticated proof travels with raw custody, including parked deliveries.
ALTER TABLE __SCHEMA__.billium_inbox_message ADD COLUMN proof_digest text
    CHECK (proof_digest ~ '^sha256:[0-9a-f]{64}$');
GRANT INSERT (proof_digest) ON __SCHEMA__.billium_inbox_message TO billium_app;

-- One immutable owner and business binding per seller/source/operation, across partitions.
CREATE TABLE __SCHEMA__.billium_observed_payment (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^pay_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    source_authority text NOT NULL,
    operation_ref text NOT NULL,
    parent_id text COLLATE "C",
    owner_namespace text,
    provider_account_ref text NOT NULL,
    business_intent_ref text NOT NULL,
    currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    applied_revision bigint,
    held boolean NOT NULL DEFAULT false,
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,source_authority,operation_ref),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,parent_id)
        REFERENCES __SCHEMA__.billium_observed_payment (tenant_id,installation_ref,seller_ref,environment,id)
);
CREATE INDEX billium_refund_parent ON __SCHEMA__.billium_observed_payment(parent_id) WHERE parent_id IS NOT NULL;

-- Immutable revision and fact source, joined to the original command and custody evidence.
CREATE TABLE __SCHEMA__.billium_payment_revision (
    receipt_id text COLLATE "C" PRIMARY KEY,
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    payment_id text COLLATE "C" NOT NULL,
    revision bigint NOT NULL CHECK (revision >= 0),
    received_at timestamptz NOT NULL DEFAULT transaction_timestamp(),
    material_digest text NOT NULL CHECK (material_digest ~ '^sha256:[0-9a-f]{64}$'),
    proof_digest text CHECK (proof_digest ~ '^sha256:[0-9a-f]{64}$'),
    receipt_ref text NOT NULL,
    state text NOT NULL,
    requested_minor bigint NOT NULL CHECK (requested_minor > 0),
    authorized_minor bigint NOT NULL CHECK (authorized_minor >= 0),
    captured_minor bigint NOT NULL CHECK (captured_minor >= 0),
    refunded_minor bigint NOT NULL CHECK (refunded_minor >= 0),
    mode text NOT NULL CHECK (mode IN ('assign','refund_detail','hold','stale')),
    hold_reason text,
    UNIQUE (payment_id, revision),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,payment_id)
        REFERENCES __SCHEMA__.billium_observed_payment (tenant_id,installation_ref,seller_ref,environment,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id)
);
ALTER TABLE __SCHEMA__.billium_observed_payment ADD FOREIGN KEY (id,applied_revision)
    REFERENCES __SCHEMA__.billium_payment_revision (payment_id,revision);

-- An immutable comparison records the basis, even after the mismatch resolves.
CREATE TABLE __SCHEMA__.billium_refund_comparison (
    receipt_id text COLLATE "C" PRIMARY KEY,
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    payment_id text COLLATE "C" NOT NULL,
    basis_digest text NOT NULL,
    mismatch boolean NOT NULL,
    resolved_by text COLLATE "C",
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,resolved_by)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id),
    UNIQUE (payment_id,basis_digest),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,payment_id)
        REFERENCES __SCHEMA__.billium_observed_payment (tenant_id,installation_ref,seller_ref,environment,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id)
);
GRANT UPDATE (resolved_by) ON __SCHEMA__.billium_refund_comparison TO billium_app;
GRANT UPDATE (applied_revision,held) ON __SCHEMA__.billium_observed_payment TO billium_app;
DO $$
DECLARE tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_observed_payment','billium_payment_revision','billium_refund_comparison'] LOOP
        EXECUTE format('GRANT SELECT, INSERT ON __SCHEMA__.%I TO billium_app', tab);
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
