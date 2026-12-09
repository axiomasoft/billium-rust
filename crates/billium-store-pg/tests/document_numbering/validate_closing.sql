-- a3910f4 database/maintenance/validate-closing-documents.sql, scoped to the source fixture.
ALTER TABLE pg_temp.billium_document_finalization
    VALIDATE CONSTRAINT billium_document_finalization_document_type_check;
ALTER TABLE pg_temp.billium_document_series
    VALIDATE CONSTRAINT billium_document_series_document_type_check;
ALTER TABLE pg_temp.billium_document_legal
    VALIDATE CONSTRAINT billium_document_legal_document_type_check,
    VALIDATE CONSTRAINT billium_document_legal_invoice_fk,
    VALIDATE CONSTRAINT billium_document_legal_closing_type_check,
    VALIDATE CONSTRAINT billium_document_legal_invoice_link_check;
