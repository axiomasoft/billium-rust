-- Billium a3910f4 ledger 200001–200004. Preserve original terms and issue evidence.
SET LOCAL search_path = pg_catalog, pg_temp;

ALTER TABLE __SCHEMA__.billium_obligation
    ADD COLUMN adjusted_minor bigint NOT NULL DEFAULT 0,
    ADD COLUMN credited_minor bigint NOT NULL DEFAULT 0 CHECK (credited_minor >= 0),
    ADD COLUMN open_minor bigint GENERATED ALWAYS AS
        (((amount_due_minor::numeric + adjusted_minor) - credited_minor)::bigint) STORED,
    ADD CHECK (amount_due_minor::numeric + adjusted_minor BETWEEN credited_minor AND 9223372036854775807);
GRANT UPDATE (adjusted_minor, credited_minor) ON __SCHEMA__.billium_obligation TO billium_app;
DROP INDEX __SCHEMA__.billium_obligation_due;
CREATE INDEX billium_obligation_due ON __SCHEMA__.billium_obligation
    (tenant_id, installation_ref, seller_ref, environment, billing_account_ref, due_at, id)
    WHERE open_minor > 0 AND due_at IS NOT NULL;

CREATE OR REPLACE VIEW __SCHEMA__.billium_obligation_view WITH (security_invoker = true) AS
    SELECT o.id, o.tenant_id, o.installation_ref, o.seller_ref, o.environment, o.billing_account_ref,
           o.obligation_ref, o.basis_ref, o.customer_ref, o.component_ref, o.terms_digest,
           o.price_version_ref, o.tax_snapshot_ref, o.currency, o.amount_due_minor, o.due_at,
           o.collection_eligible_at, o.due_policy, o.revision, i.invoice_ref,
           CASE WHEN o.open_minor=0 THEN 'settled' ELSE 'open' END AS status, o.open_minor
    FROM __SCHEMA__.billium_obligation o
    LEFT JOIN __SCHEMA__.billium_invoice_line l ON l.obligation_id=o.id
    LEFT JOIN __SCHEMA__.billium_invoice i ON i.id=l.invoice_id;

ALTER TABLE __SCHEMA__.billium_invoice
    DROP CONSTRAINT billium_invoice_status_check,
    DROP CONSTRAINT billium_invoice_check1, -- 0007: issued_at requires issued status
    ADD COLUMN credited_minor bigint NOT NULL DEFAULT 0 CHECK (credited_minor BETWEEN 0 AND total_minor),
    ADD CHECK (status IN ('draft','issued','partially_paid','paid','uncollectible')),
    ADD CHECK ((status = 'draft') = (issued_at IS NULL));
GRANT UPDATE (credited_minor) ON __SCHEMA__.billium_invoice TO billium_app;

-- A draft tracks adjustments. After issue only collection status, credited amount
-- and revision can change. Gross, tax, line snapshots and issue instant stay frozen.
CREATE OR REPLACE FUNCTION __SCHEMA__.billium_freeze_invoice() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.status <> 'draft' OR NEW.revision <> 1 OR NEW.credited_minor <> 0 THEN
            RAISE EXCEPTION 'billium.invoice.transition_invalid' USING ERRCODE = '55000';
        END IF;
        RETURN NEW;
    END IF;
    IF NEW.revision <= OLD.revision THEN
        RAISE EXCEPTION 'billium.invoice.frozen' USING ERRCODE = '55000';
    END IF;
    IF OLD.status <> 'draft' THEN
        IF (NEW.total_minor,NEW.tax_minor,NEW.issued_at) IS DISTINCT FROM
           (OLD.total_minor,OLD.tax_minor,OLD.issued_at) OR NOT (
             (NEW.status='uncollectible' AND OLD.status IN ('issued','partially_paid') AND NEW.credited_minor=OLD.credited_minor)
             OR (NEW.credited_minor>OLD.credited_minor AND
                 NEW.status=CASE WHEN NEW.credited_minor=NEW.total_minor THEN 'paid' ELSE 'partially_paid' END)
        ) THEN
            RAISE EXCEPTION 'billium.invoice.frozen' USING ERRCODE = '55000';
        END IF;
        RETURN NEW;
    END IF;
    IF NEW.status NOT IN ('issued','draft') OR NEW.credited_minor <> 0 OR NEW.revision <> OLD.revision+1 THEN
        RAISE EXCEPTION 'billium.invoice.transition_invalid' USING ERRCODE = '55000';
    END IF;
    IF NEW.status='issued' AND NOT EXISTS (
        SELECT FROM __SCHEMA__.billium_invoice_line l WHERE l.invoice_id=OLD.id
        GROUP BY l.invoice_id HAVING sum(l.amount_minor)=NEW.total_minor AND sum(l.tax_minor)=NEW.tax_minor
    ) THEN
        RAISE EXCEPTION 'billium.validation.invalid' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER require_draft_line_update BEFORE UPDATE ON __SCHEMA__.billium_invoice_line
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_require_draft_line();
GRANT UPDATE (amount_minor) ON __SCHEMA__.billium_invoice_line TO billium_app;

-- One append-only entry per accepted correction, with a durable link to the
-- original issue receipt even after the delivery outbox has been pruned.
CREATE TABLE __SCHEMA__.billium_receivable_correction (
    receipt_id text COLLATE "C" PRIMARY KEY,
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    billing_account_ref text NOT NULL,
    currency text NOT NULL,
    invoice_id text COLLATE "C",
    obligation_id text COLLATE "C",
    issue_receipt_id text COLLATE "C" REFERENCES __SCHEMA__.billium_invoice_issue_source(receipt_id),
    kind text NOT NULL,
    occurred_at timestamptz NOT NULL,
    evidence text NOT NULL CHECK (jsonb_typeof(evidence::jsonb)='object'),
    CHECK (CASE WHEN kind='obligation.adjusted.v1' THEN obligation_id IS NOT NULL AND issue_receipt_id IS NULL
           ELSE kind IN ('credit_note.issued.v1','write_off.recorded.v1')
                AND invoice_id IS NOT NULL AND issue_receipt_id IS NOT NULL END),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,invoice_id)
        REFERENCES __SCHEMA__.billium_invoice (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,obligation_id)
        REFERENCES __SCHEMA__.billium_obligation (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,issue_receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id)
);
CREATE INDEX billium_correction_invoice ON __SCHEMA__.billium_receivable_correction(invoice_id,occurred_at,receipt_id);
CREATE INDEX billium_correction_obligation ON __SCHEMA__.billium_receivable_correction(obligation_id)
    WHERE obligation_id IS NOT NULL;

CREATE TABLE __SCHEMA__.billium_customer_credit (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^crd_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    billing_account_ref text NOT NULL,
    credit_ref text NOT NULL,
    source_ref text NOT NULL,
    currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    amount_minor bigint NOT NULL CHECK (amount_minor > 0),
    remaining_minor bigint NOT NULL CHECK (remaining_minor BETWEEN 0 AND amount_minor),
    receipt_id text COLLATE "C" NOT NULL,
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,credit_ref),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,source_ref)
);

DO $$
DECLARE tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_receivable_correction','billium_customer_credit'] LOOP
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
