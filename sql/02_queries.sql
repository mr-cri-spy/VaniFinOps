-- VaniFinOps :: Milestone 3 :: analytics queries
-- Run against vani.voice_call_ledger after seeding.

-- Q1 :: Arbitrage — cost per minute by stack.
-- cost_per_min = total INR spent / total billed minutes (not avg of ratios,
-- which would over-weight short calls).
SELECT
    stack,
    count()                                               AS calls,
    round(sum(duration_sec) / 60, 1)                      AS billed_min,
    round(sum(total_cost_inr), 2)                         AS total_inr,
    round(sum(total_cost_inr) / (sum(duration_sec) / 60), 2) AS inr_per_min
FROM vani.voice_call_ledger
GROUP BY stack
ORDER BY stack;

-- Q2 :: Where the money goes — per-minute cost per pipeline leg, by stack.
SELECT
    stack,
    round(sum(telephony_cost_inr) / (sum(duration_sec) / 60), 2) AS telephony,
    round(sum(stt_cost_inr)       / (sum(duration_sec) / 60), 2) AS stt,
    round(sum(llm_cost_inr)       / (sum(duration_sec) / 60), 2) AS llm,
    round(sum(tts_cost_inr)       / (sum(duration_sec) / 60), 2) AS tts
FROM vani.voice_call_ledger
GROUP BY stack
ORDER BY stack;

-- Q3 :: Burn distribution per stack (per-call INR/min percentiles).
WITH per_call AS (
    SELECT stack, total_cost_inr / (duration_sec / 60) AS cpm
    FROM vani.voice_call_ledger
)
SELECT
    stack,
    round(quantile(0.50)(cpm), 2) AS p50,
    round(quantile(0.95)(cpm), 2) AS p95,
    round(max(cpm), 2)            AS max
FROM per_call
GROUP BY stack
ORDER BY stack;

-- Q4 :: High-burn outliers — calls whose INR/min exceeds 1.5x their stack's
-- average. These are the calls eating the margin.
WITH
    per_call AS (
        SELECT call_id, tenant_id, stack, duration_sec,
               total_cost_inr,
               total_cost_inr / (duration_sec / 60) AS cpm
        FROM vani.voice_call_ledger
    ),
    stack_avg AS (
        SELECT stack, avg(cpm) AS avg_cpm
        FROM per_call GROUP BY stack
    )
SELECT
    c.tenant_id                     AS tenant,
    c.stack                         AS stack,
    c.duration_sec                  AS dur_s,
    round(c.total_cost_inr, 2)      AS inr,
    round(c.cpm, 2)                 AS inr_per_min,
    round(c.cpm / s.avg_cpm, 2)     AS x_over_stack_avg
FROM per_call AS c
INNER JOIN stack_avg AS s ON c.stack = s.stack
WHERE c.cpm > 1.5 * s.avg_cpm
ORDER BY x_over_stack_avg DESC;
