-- Separate price for 1-hour cache writes; cache_write_1m_usd remains the 5-minute price.
-- Fallbacks when NULL: base 1h -> base cache write;
-- long context 1h -> long context cache write -> base 1h -> base cache write.
ALTER TABLE models ADD COLUMN cache_write_1h_1m_usd FLOAT8;
ALTER TABLE models ADD COLUMN long_context_cache_write_1h_1m_usd FLOAT8;

-- Subset of cache_creation_tokens written with a 1-hour TTL. NULL when not reported.
ALTER TABLE token_usage_logs ADD COLUMN cache_creation_1h_tokens INTEGER;
