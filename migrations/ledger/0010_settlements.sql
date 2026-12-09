-- Billium a3910f4 ledger 200002/200004. Zero backfill for pre-allocation ledgers.
SET LOCAL search_path = pg_catalog, pg_temp;

ALTER TABLE __SCHEMA__.billium_obligation
    ADD COLUMN allocated_minor bigint NOT NULL DEFAULT 0 CHECK (allocated_minor >= 0);
DROP VIEW __SCHEMA__.billium_obligation_view;
ALTER TABLE __SCHEMA__.billium_obligation ALTER COLUMN open_minor SET EXPRESSION AS
    (((amount_due_minor::numeric + adjusted_minor) - credited_minor - allocated_minor)::bigint);
ALTER TABLE __SCHEMA__.billium_obligation ADD CHECK (open_minor >= 0);
CREATE VIEW __SCHEMA__.billium_obligation_view WITH (security_invoker = true) AS
    SELECT o.id, o.tenant_id, o.installation_ref, o.seller_ref, o.environment, o.billing_account_ref,
           o.obligation_ref, o.basis_ref, o.customer_ref, o.component_ref, o.terms_digest,
           o.price_version_ref, o.tax_snapshot_ref, o.currency, o.amount_due_minor, o.due_at,
           o.collection_eligible_at, o.due_policy, o.revision, i.invoice_ref,
           CASE WHEN o.open_minor=0 THEN 'settled' ELSE 'open' END AS status, o.open_minor
    FROM __SCHEMA__.billium_obligation o
    LEFT JOIN __SCHEMA__.billium_invoice_line l ON l.obligation_id=o.id
    LEFT JOIN __SCHEMA__.billium_invoice i ON i.id=l.invoice_id;
GRANT SELECT ON __SCHEMA__.billium_obligation_view TO billium_app;
ALTER TABLE __SCHEMA__.billium_observed_payment
    ADD COLUMN allocated_minor bigint NOT NULL DEFAULT 0 CHECK (allocated_minor >= 0);
ALTER TABLE __SCHEMA__.billium_invoice
    ADD COLUMN allocated_minor bigint NOT NULL DEFAULT 0 CHECK (allocated_minor BETWEEN 0 AND total_minor-credited_minor);
GRANT UPDATE (allocated_minor) ON __SCHEMA__.billium_obligation, __SCHEMA__.billium_invoice,
    __SCHEMA__.billium_observed_payment TO billium_app;
GRANT UPDATE (remaining_minor) ON __SCHEMA__.billium_customer_credit TO billium_app;

CREATE FUNCTION __SCHEMA__.billium_collection_status(gross bigint, settled bigint) RETURNS text
LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT CASE WHEN settled=gross THEN 'paid' WHEN settled>0 THEN 'partially_paid' ELSE 'issued' END
$$;

CREATE OR REPLACE FUNCTION __SCHEMA__.billium_freeze_invoice() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    IF TG_OP='INSERT' THEN
        IF NEW.status<>'draft' OR NEW.revision<>1 OR NEW.credited_minor<>0 THEN
            RAISE EXCEPTION 'billium.invoice.transition_invalid' USING ERRCODE='55000';
        END IF;
    ELSIF NEW.revision <= OLD.revision THEN
        RAISE EXCEPTION 'billium.invoice.frozen' USING ERRCODE='55000';
    ELSIF OLD.status <> 'draft' THEN
        IF (NEW.total_minor,NEW.tax_minor,NEW.issued_at) IS DISTINCT FROM
           (OLD.total_minor,OLD.tax_minor,OLD.issued_at) OR NEW.credited_minor < OLD.credited_minor OR NOT (
             (NEW.status='uncollectible' AND OLD.status IN ('issued','partially_paid','uncollectible')
                AND NEW.credited_minor=OLD.credited_minor AND NEW.allocated_minor<=OLD.allocated_minor)
             OR ((NEW.allocated_minor,NEW.credited_minor) IS DISTINCT FROM (OLD.allocated_minor,OLD.credited_minor)
                AND NEW.status=__SCHEMA__.billium_collection_status(NEW.total_minor,NEW.allocated_minor+NEW.credited_minor))
        ) THEN
            RAISE EXCEPTION 'billium.invoice.frozen' USING ERRCODE='55000';
        END IF;
    ELSIF NEW.credited_minor<>0 OR NEW.revision<>OLD.revision+1 OR
        (NEW.status<>'draft' AND NOT (
            NEW.status=CASE WHEN NEW.allocated_minor=0 THEN 'issued' ELSE
                __SCHEMA__.billium_collection_status(NEW.total_minor,NEW.allocated_minor) END
            AND EXISTS (SELECT FROM __SCHEMA__.billium_invoice_line l WHERE l.invoice_id=OLD.id
                GROUP BY l.invoice_id HAVING sum(l.amount_minor)=NEW.total_minor AND sum(l.tax_minor)=NEW.tax_minor)
        )) THEN
        RAISE EXCEPTION 'billium.invoice.transition_invalid' USING ERRCODE='55000';
    END IF;
    RETURN NEW;
END $$;

CREATE TABLE __SCHEMA__.billium_settlement_intent (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^sti_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    billing_account_ref text NOT NULL,
    currency text NOT NULL,
    business_intent_ref text NOT NULL,
    status text NOT NULL DEFAULT 'open' CHECK (status IN ('open','applied','closed_no_effect')),
    revision integer NOT NULL DEFAULT 1 CHECK (revision>0),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,business_intent_ref),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,id)
);
CREATE TABLE __SCHEMA__.billium_settlement_target (
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    billing_account_ref text NOT NULL,
    currency text NOT NULL,
    intent_id text COLLATE "C" NOT NULL,
    obligation_id text COLLATE "C" NOT NULL,
    position integer NOT NULL CHECK (position>=0),
    PRIMARY KEY (intent_id,obligation_id),
    UNIQUE (intent_id,position),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,intent_id)
        REFERENCES __SCHEMA__.billium_settlement_intent (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,obligation_id)
        REFERENCES __SCHEMA__.billium_obligation (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,id)
);
CREATE TABLE __SCHEMA__.billium_settlement_intent_closure (
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    billing_account_ref text NOT NULL,
    currency text NOT NULL,
    intent_id text COLLATE "C" PRIMARY KEY,
    receipt_id text COLLATE "C" NOT NULL UNIQUE,
    evidence text NOT NULL CHECK (jsonb_typeof(evidence::jsonb)='object'),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,intent_id)
        REFERENCES __SCHEMA__.billium_settlement_intent (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id)
);

ALTER TABLE __SCHEMA__.billium_customer_credit ADD UNIQUE
    (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,id);

-- A reversal stores both legs, the full original amount and any new placement.
-- Their net is posted once. Each remaining placement can itself be reversed once.
CREATE SEQUENCE __SCHEMA__.billium_allocation_posting_order;
GRANT USAGE ON SEQUENCE __SCHEMA__.billium_allocation_posting_order TO billium_app;
CREATE TABLE __SCHEMA__.billium_allocation (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^alc_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    part integer NOT NULL CHECK (part>=0),
    posted_seq bigint NOT NULL UNIQUE,
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    billing_account_ref text NOT NULL,
    currency text NOT NULL,
    entry_ref text NOT NULL,
    receipt_id text COLLATE "C" NOT NULL,
    obligation_id text COLLATE "C" NOT NULL,
    payment_id text COLLATE "C",
    credit_id text COLLATE "C",
    reverses_id text COLLATE "C" UNIQUE REFERENCES __SCHEMA__.billium_allocation(id),
    placed_minor bigint NOT NULL CHECK (placed_minor>=0),
    reversed_minor bigint NOT NULL CHECK (reversed_minor>=0),
    cause text NOT NULL,
    occurred_at timestamptz NOT NULL,
    UNIQUE (receipt_id,part),
    UNIQUE (tenant_id,installation_ref,seller_ref,environment,entry_ref),
    CHECK (num_nonnulls(payment_id,credit_id)=1),
    CHECK (CASE WHEN reverses_id IS NULL THEN reversed_minor=0 AND placed_minor>0
                ELSE reversed_minor>placed_minor END),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id,installation_ref,seller_ref,environment,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,obligation_id)
        REFERENCES __SCHEMA__.billium_obligation (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,payment_id)
        REFERENCES __SCHEMA__.billium_observed_payment (tenant_id,installation_ref,seller_ref,environment,id),
    FOREIGN KEY (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,credit_id)
        REFERENCES __SCHEMA__.billium_customer_credit (tenant_id,installation_ref,seller_ref,environment,billing_account_ref,currency,id)
);
CREATE INDEX billium_allocation_payment ON __SCHEMA__.billium_allocation(payment_id,posted_seq) WHERE payment_id IS NOT NULL;
CREATE INDEX billium_allocation_obligation ON __SCHEMA__.billium_allocation(obligation_id,posted_seq);

-- Seller-visible pending identities only. Keep the custody payload behind its partition policy.
CREATE TABLE __SCHEMA__.billium_pending_payment_observation (
    id text COLLATE "C" PRIMARY KEY REFERENCES __SCHEMA__.billium_inbox_message(id),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL,
    installation_ref text NOT NULL,
    seller_ref text NOT NULL,
    environment text NOT NULL,
    source_authority text NOT NULL,
    operation_ref text NOT NULL
);
CREATE INDEX billium_pending_payment_lookup ON __SCHEMA__.billium_pending_payment_observation
    (tenant_id,installation_ref,seller_ref,environment,source_authority,operation_ref);
-- The migration owner must see rows written under every observation grant during backfill.
CREATE POLICY settlement_pending_backfill ON __SCHEMA__.billium_inbox_message FOR SELECT TO CURRENT_USER USING (true);
INSERT INTO __SCHEMA__.billium_pending_payment_observation
    SELECT id,tenant_id,installation_ref,seller_ref,environment,source_authority,
        coalesce(payload::jsonb->>'originalPaymentRef',operation_ref)
    FROM __SCHEMA__.billium_inbox_message WHERE channel='payment.observation' AND status IN ('parked_gap','parked_dependency');
DROP POLICY settlement_pending_backfill ON __SCHEMA__.billium_inbox_message;

CREATE FUNCTION __SCHEMA__.billium_track_pending_payment() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    IF NEW.status IN ('parked_gap','parked_dependency') THEN
        INSERT INTO __SCHEMA__.billium_pending_payment_observation
            VALUES (NEW.id,NEW.tenant_id,NEW.installation_ref,NEW.seller_ref,NEW.environment,NEW.source_authority,
                    coalesce(NEW.payload::jsonb->>'originalPaymentRef',NEW.operation_ref))
            ON CONFLICT (id) DO NOTHING;
    ELSE
        DELETE FROM __SCHEMA__.billium_pending_payment_observation WHERE id=NEW.id;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER track_pending_payment AFTER INSERT OR UPDATE OF status ON __SCHEMA__.billium_inbox_message
    FOR EACH ROW WHEN (NEW.channel='payment.observation') EXECUTE FUNCTION __SCHEMA__.billium_track_pending_payment();
GRANT DELETE ON __SCHEMA__.billium_pending_payment_observation TO billium_app;

DO $$
DECLARE tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_settlement_intent','billium_settlement_target',
            'billium_settlement_intent_closure','billium_allocation','billium_pending_payment_observation'] LOOP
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
GRANT UPDATE (status,revision) ON __SCHEMA__.billium_settlement_intent TO billium_app;

-- All postings (including refund and credit-note releases) share these backstops.
CREATE FUNCTION __SCHEMA__.billium_post_allocation() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
DECLARE
    delta bigint := NEW.placed_minor-NEW.reversed_minor;
    debt __SCHEMA__.billium_obligation;
    payment __SCHEMA__.billium_observed_payment;
    intent __SCHEMA__.billium_settlement_intent;
    credit __SCHEMA__.billium_customer_credit;
    capacity bigint;
    invoice text;
BEGIN
    SELECT * INTO debt FROM __SCHEMA__.billium_obligation WHERE id=NEW.obligation_id FOR UPDATE;
    IF NOT FOUND OR (debt.billing_account_ref,debt.currency) IS DISTINCT FROM (NEW.billing_account_ref,NEW.currency) THEN
        RAISE EXCEPTION 'billium.reference.unknown' USING ERRCODE='P0001';
    END IF;
    SELECT i.id INTO invoice FROM __SCHEMA__.billium_invoice_line l JOIN __SCHEMA__.billium_invoice i ON i.id=l.invoice_id
        WHERE l.obligation_id=debt.id FOR UPDATE OF i;
    IF NEW.reverses_id IS NOT NULL AND EXISTS (SELECT FROM __SCHEMA__.billium_allocation WHERE reverses_id=NEW.reverses_id) THEN
        RAISE EXCEPTION 'billium.idempotency.conflict' USING ERRCODE='P0001';
    END IF;
    IF NEW.reverses_id IS NOT NULL AND NOT EXISTS (
        SELECT FROM __SCHEMA__.billium_allocation a WHERE a.id=NEW.reverses_id AND
        (a.obligation_id,a.payment_id,a.credit_id,a.placed_minor) IS NOT DISTINCT FROM
        (NEW.obligation_id,NEW.payment_id,NEW.credit_id,NEW.reversed_minor)
    ) THEN RAISE EXCEPTION 'billium.reference.unknown' USING ERRCODE='P0001'; END IF;
    IF NEW.payment_id IS NOT NULL THEN
        SELECT i.* INTO intent FROM __SCHEMA__.billium_settlement_intent i
            JOIN __SCHEMA__.billium_settlement_target t ON t.intent_id=i.id
            JOIN __SCHEMA__.billium_observed_payment p ON p.business_intent_ref=i.business_intent_ref
            WHERE p.id=NEW.payment_id AND p.parent_id IS NULL AND p.currency=NEW.currency AND t.obligation_id=debt.id
            FOR UPDATE OF i;
        IF NOT FOUND OR intent.status='closed_no_effect' THEN
            RAISE EXCEPTION 'billium.reference.unknown' USING ERRCODE='P0001';
        END IF;
        SELECT * INTO STRICT payment FROM __SCHEMA__.billium_observed_payment WHERE id=NEW.payment_id FOR UPDATE;
        SELECT r.captured_minor-r.refunded_minor INTO capacity FROM __SCHEMA__.billium_payment_revision r
            WHERE r.payment_id=payment.id AND r.revision=payment.applied_revision AND r.mode='assign';
        IF delta>0 AND (capacity IS NULL OR payment.held OR payment.allocated_minor>capacity OR
            EXISTS (SELECT FROM __SCHEMA__.billium_observed_payment WHERE parent_id=payment.id AND held) OR
            EXISTS (SELECT FROM __SCHEMA__.billium_pending_payment_observation WHERE source_authority=payment.source_authority AND operation_ref=payment.operation_ref)) THEN
            RAISE EXCEPTION 'billium.allocation.reallocation_required' USING ERRCODE='P0001';
        END IF;
        IF delta>0 AND delta>capacity-payment.allocated_minor THEN
            RAISE EXCEPTION 'billium.allocation.exceeds_available' USING ERRCODE='P0001';
        END IF;
        UPDATE __SCHEMA__.billium_observed_payment SET allocated_minor=allocated_minor+delta WHERE id=payment.id;
        UPDATE __SCHEMA__.billium_settlement_intent SET status='applied',revision=revision+1 WHERE id=intent.id AND status='open';
    ELSE
        SELECT * INTO credit FROM __SCHEMA__.billium_customer_credit WHERE id=NEW.credit_id FOR UPDATE;
        IF NOT FOUND OR (credit.billing_account_ref,credit.currency) IS DISTINCT FROM (NEW.billing_account_ref,NEW.currency)
            THEN RAISE EXCEPTION 'billium.reference.unknown' USING ERRCODE='P0001'; END IF;
        IF delta>credit.remaining_minor THEN RAISE EXCEPTION 'billium.allocation.exceeds_available' USING ERRCODE='P0001'; END IF;
        UPDATE __SCHEMA__.billium_customer_credit SET remaining_minor=remaining_minor-delta WHERE id=credit.id;
    END IF;
    IF delta>debt.open_minor THEN RAISE EXCEPTION 'billium.allocation.exceeds_open' USING ERRCODE='P0001'; END IF;
    UPDATE __SCHEMA__.billium_obligation SET allocated_minor=allocated_minor+delta,revision=revision+1 WHERE id=debt.id;
    UPDATE __SCHEMA__.billium_invoice SET allocated_minor=allocated_minor+delta,revision=revision+1,
        status=CASE WHEN status='draft' OR (status='uncollectible' AND delta<0) THEN status
             ELSE __SCHEMA__.billium_collection_status(total_minor,credited_minor+allocated_minor+delta) END
        WHERE id=invoice;
    -- Order LIFO after the common balance locks, even if an earlier insert waited.
    NEW.posted_seq := nextval('__SCHEMA__.billium_allocation_posting_order'::regclass);
    RETURN NEW;
END $$;
CREATE TRIGGER post_allocation BEFORE INSERT ON __SCHEMA__.billium_allocation
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_post_allocation();
