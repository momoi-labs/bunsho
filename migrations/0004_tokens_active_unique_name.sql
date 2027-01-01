-- SQLx runs this migration in a transaction, where CONCURRENTLY is unavailable.
-- squawk-ignore require-concurrent-index-creation
CREATE UNIQUE INDEX api_tokens_active_operator_name_idx ON api_tokens (operator_id, name)
    WHERE revoked_at IS NULL;

-- The partial index already protects every unrevoked name.
-- squawk-ignore ban-drop-constraint
ALTER TABLE api_tokens DROP CONSTRAINT api_tokens_operator_id_name_key;
