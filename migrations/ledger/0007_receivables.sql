-- Billium a3910f4 ledger migrations 200001–200003. Legacy refs are aliases;
-- the originating root command supplies the ULID for each new aggregate.
SET LOCAL search_path = pg_catalog, pg_temp;

-- Retain the donor's size and sensitive-field guards on issuer-supplied snapshots.
CREATE DOMAIN __SCHEMA__.billium_ledger_snapshot AS text CHECK (
    jsonb_typeof(VALUE::jsonb) = 'object' AND octet_length(VALUE) <= 65536
    AND VALUE::jsonb::text !~* '"(password|secret|token|authorization|card_?number|pan|cvv2?|cvc2?|api_?key|access_?token|refresh_?token|client_?secret|provider_?token|card_?cvv)"[[:space:]]*:'
);

CREATE TABLE __SCHEMA__.billium_ledger_origin (
    id text COLLATE "C" PRIMARY KEY,
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    receipt_ref text NOT NULL,
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id, installation_ref, seller_ref, environment, id),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, receipt_ref)
);

CREATE TABLE __SCHEMA__.billium_invoice (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^inv_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    billing_account_ref text NOT NULL CHECK (octet_length(billing_account_ref) BETWEEN 1 AND 200),
    invoice_ref text NOT NULL CHECK (octet_length(invoice_ref) BETWEEN 1 AND 200),
    customer_ref text NOT NULL,
    currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    total_minor bigint NOT NULL CHECK (total_minor >= 0),
    tax_minor bigint NOT NULL CHECK (tax_minor BETWEEN 0 AND total_minor),
    subtotal_minor bigint GENERATED ALWAYS AS (total_minor - tax_minor) STORED,
    snapshot __SCHEMA__.billium_ledger_snapshot NOT NULL,
    status text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','issued')),
    revision integer NOT NULL DEFAULT 1 CHECK (revision >= 1),
    issued_at timestamptz,
    CHECK ((status = 'issued') = (issued_at IS NOT NULL)),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, invoice_ref),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, billing_account_ref, currency, id)
);

CREATE TABLE __SCHEMA__.billium_obligation (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^obl_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    billing_account_ref text NOT NULL CHECK (octet_length(billing_account_ref) BETWEEN 1 AND 200),
    obligation_ref text NOT NULL CHECK (octet_length(obligation_ref) BETWEEN 1 AND 200),
    basis_ref text NOT NULL,
    customer_ref text NOT NULL,
    component_ref text NOT NULL,
    terms_digest text NOT NULL CHECK (terms_digest ~ '^sha256:[0-9a-f]{64}$'),
    price_version_ref text,
    tax_snapshot_ref text,
    currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    amount_due_minor bigint NOT NULL CHECK (amount_due_minor >= 0),
    due_at timestamptz,
    collection_eligible_at timestamptz,
    due_policy text CHECK (jsonb_typeof(due_policy::jsonb) = 'object'),
    revision integer NOT NULL DEFAULT 1 CHECK (revision >= 1),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, basis_ref),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, obligation_ref),
    UNIQUE (tenant_id, installation_ref, seller_ref, environment, billing_account_ref, currency, id)
);
CREATE INDEX billium_obligation_due ON __SCHEMA__.billium_obligation
    (tenant_id, installation_ref, seller_ref, environment, billing_account_ref, due_at, id)
    WHERE amount_due_minor > 0 AND due_at IS NOT NULL;

CREATE TABLE __SCHEMA__.billium_invoice_line (
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    billing_account_ref text NOT NULL,
    currency text NOT NULL,
    invoice_id text COLLATE "C" NOT NULL,
    obligation_id text COLLATE "C" NOT NULL UNIQUE,
    position integer NOT NULL CHECK (position BETWEEN 0 AND 499),
    amount_minor bigint NOT NULL CHECK (amount_minor >= 0),
    tax_minor bigint NOT NULL CHECK (tax_minor BETWEEN 0 AND amount_minor),
    snapshot __SCHEMA__.billium_ledger_snapshot NOT NULL,
    PRIMARY KEY (invoice_id, obligation_id),
    UNIQUE (invoice_id, position),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, billing_account_ref, currency, invoice_id)
        REFERENCES __SCHEMA__.billium_invoice (tenant_id, installation_ref, seller_ref, environment, billing_account_ref, currency, id),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, billing_account_ref, currency, obligation_id)
        REFERENCES __SCHEMA__.billium_obligation (tenant_id, installation_ref, seller_ref, environment, billing_account_ref, currency, id)
);

-- Keep economic evidence independently of delivery pruning or later corrections.
CREATE TABLE __SCHEMA__.billium_invoice_issue_source (
    id text COLLATE "C" PRIMARY KEY CHECK (id ~ '^fct_[0-7][0-9A-HJKMNP-TV-Z]{25}$'),
    tenant_id __SCHEMA__.billium_tenant_id NOT NULL DEFAULT current_setting('billium.tenant_id'),
    installation_ref text NOT NULL DEFAULT current_setting('billium.installation_ref'),
    seller_ref text NOT NULL DEFAULT current_setting('billium.seller_ref'),
    environment text NOT NULL DEFAULT current_setting('billium.environment'),
    receipt_id text COLLATE "C" NOT NULL UNIQUE,
    occurred_at timestamptz NOT NULL,
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    FOREIGN KEY (tenant_id, installation_ref, seller_ref, environment, receipt_id)
        REFERENCES __SCHEMA__.billium_idempotency_receipt (tenant_id, installation_ref, seller_ref, environment, id)
);

DO $$
DECLARE tab text;
BEGIN
    FOREACH tab IN ARRAY ARRAY['billium_ledger_origin','billium_invoice','billium_obligation',
                               'billium_invoice_line','billium_invoice_issue_source'] LOOP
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
GRANT UPDATE (revision) ON __SCHEMA__.billium_obligation TO billium_app;
GRANT UPDATE (total_minor,tax_minor,status,revision,issued_at) ON __SCHEMA__.billium_invoice TO billium_app;

-- Issuance is the only transition. Check the persisted line snapshot as well
-- as the Rust calculation before allowing the header to become immutable.
CREATE FUNCTION __SCHEMA__.billium_freeze_invoice() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.status <> 'draft' OR NEW.revision <> 1 THEN
            RAISE EXCEPTION 'billium.invoice.transition_invalid' USING ERRCODE = '55000';
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.status <> 'draft' OR NEW.status <> 'issued' OR NEW.revision <> OLD.revision + 1 THEN
        RAISE EXCEPTION 'billium.invoice.frozen' USING ERRCODE = '55000';
    END IF;
    IF NOT EXISTS (
        SELECT FROM __SCHEMA__.billium_invoice_line l WHERE l.invoice_id=OLD.id
        GROUP BY l.invoice_id
        HAVING sum(l.amount_minor)=NEW.total_minor AND sum(l.tax_minor)=NEW.tax_minor
    ) THEN
        RAISE EXCEPTION 'billium.validation.invalid' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER freeze_invoice BEFORE INSERT OR UPDATE ON __SCHEMA__.billium_invoice
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_freeze_invoice();

CREATE FUNCTION __SCHEMA__.billium_require_draft_line() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    IF NOT EXISTS (SELECT FROM __SCHEMA__.billium_invoice WHERE id = NEW.invoice_id AND status = 'draft' FOR UPDATE) THEN
        RAISE EXCEPTION 'billium.invoice.frozen' USING ERRCODE = '55000';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER require_draft_line BEFORE INSERT ON __SCHEMA__.billium_invoice_line
    FOR EACH ROW EXECUTE FUNCTION __SCHEMA__.billium_require_draft_line();

CREATE VIEW __SCHEMA__.billium_obligation_view WITH (security_invoker = true) AS
    SELECT o.*, i.invoice_ref, CASE WHEN o.amount_due_minor=0 THEN 'settled' ELSE 'open' END AS status
    FROM __SCHEMA__.billium_obligation o
    LEFT JOIN __SCHEMA__.billium_invoice_line l ON l.obligation_id=o.id
    LEFT JOIN __SCHEMA__.billium_invoice i ON i.id=l.invoice_id;
GRANT SELECT ON __SCHEMA__.billium_obligation_view TO billium_app;
