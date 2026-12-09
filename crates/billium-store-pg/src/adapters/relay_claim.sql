    WITH due AS (
        SELECT message_id, (status = 'in_flight')::int AS expiry
        FROM billium_outbox_delivery
        WHERE destination_ref = $1 AND lane = $2 AND status IN ('pending', 'in_flight')
          AND available_at <= $3::text::timestamptz
          AND (status = 'pending' OR claim_until <= $3::text::timestamptz)
        ORDER BY available_at, message_id LIMIT $4 FOR UPDATE SKIP LOCKED
    ), claims AS (
        UPDATE billium_outbox_delivery d
        SET status = CASE WHEN consecutive_failures + expiry >= $6 THEN 'parked' ELSE 'in_flight' END,
            claim_token = CASE WHEN consecutive_failures + expiry < $6 THEN $7 END,
            claim_until = CASE WHEN consecutive_failures + expiry < $6
                THEN $3::text::timestamptz + $5::integer * interval '1 second' END,
            attempts = attempts + 1, consecutive_failures = consecutive_failures + expiry,
            last_error_class = CASE WHEN expiry = 1 THEN 'claim_expired' ELSE last_error_class END
        FROM due WHERE d.message_id = due.message_id AND d.destination_ref = $1
        RETURNING d.message_id, d.event_id, d.command_id, d.attempts, d.status, d.available_at
    )
    SELECT claims.message_id, attempts, e.type,
        to_char(e.occurred_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS occurred,
        coalesce(e.payload, c.envelope) AS bytes
    FROM claims LEFT JOIN billium_outbox_event e ON e.id = claims.event_id
                LEFT JOIN billium_outbox_command c ON c.id = claims.command_id
    WHERE claims.status = 'in_flight'
    ORDER BY claims.available_at, claims.message_id
