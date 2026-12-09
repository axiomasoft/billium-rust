-- Constraint expansion from documents 600005 at a3910f4, on the source fixture.
ALTER TABLE pg_temp.billium_document_finalization
    DROP CONSTRAINT billium_document_finalization_document_type_check,
    ADD CONSTRAINT billium_document_finalization_document_type_check
        CHECK (document_type IN ('invoice', 'credit_note', 'correction', 'act', 'upd')) NOT VALID;
ALTER TABLE pg_temp.billium_document_series
    DROP CONSTRAINT billium_document_series_document_type_check,
    ADD CONSTRAINT billium_document_series_document_type_check
        CHECK (document_type IN ('invoice', 'credit_note', 'correction', 'act', 'upd')) NOT VALID;
ALTER TABLE pg_temp.billium_document_legal
    DROP CONSTRAINT billium_document_legal_document_type_check,
    ADD CONSTRAINT billium_document_legal_document_type_check
        CHECK (document_type IN ('invoice', 'credit_note', 'correction', 'act', 'upd')) NOT VALID;

ALTER TABLE pg_temp.billium_document_legal
    ADD CONSTRAINT billium_document_legal_invoice_fk FOREIGN KEY (linked_invoice_document_id) REFERENCES pg_temp.billium_document_legal(id) ON DELETE RESTRICT NOT VALID,
    ADD CONSTRAINT billium_document_legal_closing_type_check CHECK ((document_type IN ('act','upd')) = (linked_invoice_document_id IS NOT NULL)) NOT VALID,
    ADD CONSTRAINT billium_document_legal_invoice_link_check CHECK ((linked_invoice_document_id IS NULL) = (linked_invoice_ref IS NULL)) NOT VALID;
