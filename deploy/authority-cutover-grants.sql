-- Run as the migration owner with psql -v ON_ERROR_STOP=1 -v schema=your_schema.
-- Provision billium_cutover LOGIN NOSUPERUSER NOBYPASSRLS separately.
BEGIN;
GRANT USAGE ON SCHEMA :"schema" TO billium_cutover;
GRANT SELECT, INSERT (id, tenant_id, installation_ref, epoch, external_owner_session_ref,
    deployment_generation, external_attachment_generation, authority_epoch, state),
    UPDATE (state, sealed_at, activation_certificate_ref)
    ON :"schema".billium_financial_session TO billium_cutover;
GRANT SELECT, INSERT (source_epoch, phase, plan_digest, freeze_digest, retirement_digest, certificate_digest)
    ON :"schema".billium_authority_cutover TO billium_cutover;
COMMIT;
