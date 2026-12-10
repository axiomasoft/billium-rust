SET LOCAL search_path = pg_catalog, pg_temp;

-- billium_usage_fact_metric_idx indexed jsonb expressions, but under FORCE RLS a qual that
-- contains the non-leakproof jsonb operators cannot be an index condition, so the aggregate
-- freeze scanned every fact of the seller. Stored generated columns expose the same values as
-- plain columns whose comparisons are leakproof. Adding them rewrites billium_usage_fact once.
ALTER TABLE __SCHEMA__.billium_usage_fact
    ADD COLUMN metric_ref text GENERATED ALWAYS AS (body::jsonb->>'metricRef') STORED,
    ADD COLUMN metric_version text GENERATED ALWAYS AS (body::jsonb->>'metricVersion') STORED;
CREATE INDEX billium_usage_fact_metric_cols_idx ON __SCHEMA__.billium_usage_fact
    (tenant_id, installation_ref, seller_ref, environment, metric_ref, metric_version, source, fact_id, revision DESC);
DROP INDEX __SCHEMA__.billium_usage_fact_metric_idx;
