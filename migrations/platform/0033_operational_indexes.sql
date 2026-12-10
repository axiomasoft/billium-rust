SET LOCAL search_path = pg_catalog, pg_temp;

-- The operational metrics poll (every 10 s) counts undelivered deliveries and parked inbox
-- messages. Delivered rows and applied messages never leave their tables, so without these
-- partial indexes each poll scans both tables in full. Both indexes only hold the open rows.
CREATE INDEX billium_outbox_delivery_open ON __SCHEMA__.billium_outbox_delivery
    (tenant_id, installation_ref, seller_ref, environment) WHERE status <> 'delivered';
CREATE INDEX billium_inbox_parked ON __SCHEMA__.billium_inbox_message
    (tenant_id, installation_ref, seller_ref, environment) WHERE status IN ('parked_gap', 'parked_dependency');
