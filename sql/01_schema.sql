-- VaniFinOps :: Milestone 2 :: voice_call_ledger
-- One row per completed voice call. Costs are attributed per pipeline leg
-- (telephony / STT / LLM / TTS) in INR, so cost-per-minute can be sliced by
-- stack, tenant, provider, and time.

CREATE DATABASE IF NOT EXISTS vani;

CREATE TABLE IF NOT EXISTS vani.voice_call_ledger
(
    call_id              UUID,
    ts                   DateTime64(3),              -- call start (ms precision)
    tenant_id            LowCardinality(String),     -- the client startup
    stack                LowCardinality(String),     -- 'us' | 'india'

    telephony_provider   LowCardinality(String),
    stt_provider         LowCardinality(String),
    llm_provider         LowCardinality(String),
    tts_provider         LowCardinality(String),

    duration_sec         UInt32,                     -- billed call length
    llm_input_tokens     UInt32,
    llm_output_tokens    UInt32,
    tts_chars            UInt32,

    telephony_cost_inr   Decimal(12, 4),
    stt_cost_inr         Decimal(12, 4),
    llm_cost_inr         Decimal(12, 4),
    tts_cost_inr         Decimal(12, 4),

    -- Stored, not computed at query time: the sum is read constantly.
    total_cost_inr       Decimal(12, 4)
        MATERIALIZED telephony_cost_inr + stt_cost_inr + llm_cost_inr + tts_cost_inr
)
ENGINE = MergeTree
PARTITION BY toYYYYMM(ts)
ORDER BY (tenant_id, stack, ts);

-- Sort-key reasoning:
--   ORDER BY (tenant_id, stack, ts)
--   The ledger is almost always read as "this tenant, this stack, over time".
--   Putting tenant_id and stack first lets ClickHouse skip whole granules for
--   any other tenant/stack via the sparse primary index; ts last keeps each
--   tenant's rows time-ordered for range scans. Columns NOT in the key still
--   compress and scan fine - the key is about which granules we can skip, not
--   which columns exist.
--
--   PARTITION BY month keeps old months in separate parts so a "last 30 days"
--   query never touches historical data, and dropping a month is instant.
