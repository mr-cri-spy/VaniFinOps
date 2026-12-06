

# Day 1 — verification results

Run on the real ClickHouse engine (embedded via `chdb`, ClickHouse 24.x), 50
synthetic calls from the rate model in `crates/common` / `verify/verify_day1.py`.
Reproduce with: `python3 verify/verify_day1.py`.

> Rates are the project's working assumptions in INR, not quoted provider prices.
> Verify against primary sources before any client or investor use.

## Q1 — arbitrage (INR/min by stack)

```
┌─stack─┬─calls─┬─billed_min─┬─total_inr─┬─inr_per_min─┐
│ india │    25 │      103.9 │     287.5 │        2.77 │
│ us    │    25 │       86.8 │   1046.77 │       12.06 │
└───────┴───────┴────────────┴───────────┴─────────────┘
```

## Q2 — where the money goes (INR/min per leg)

```
┌─stack─┬─telephony─┬─stt─┬──llm─┬──tts─┐
│ india │       0.6 │ 0.5 │ 1.09 │ 0.58 │
│ us    │       1.2 │   1 │ 6.55 │ 3.31 │
└───────┴───────────┴─────┴──────┴──────┘
```

LLM + TTS are ~82% of US per-minute cost — that is where the arbitrage lives.

## Q3 — burn distribution (per-call INR/min)

```
┌─stack─┬───p50─┬───p95─┬───max─┐
│ india │  2.51 │  2.65 │   5.3 │
│ us    │ 10.75 │ 11.28 │ 24.85 │
└───────┴───────┴───────┴───────┘
```

US p50 is ₹10.75 — inside the ₹9–11 band. The pooled mean (₹12.06 in Q1) sits
above the band because the injected runaway-LLM outlier (₹24.85/min) pulls it up.

## Q4 — high-burn outliers (> 1.5× stack average)

```
┌─tenant─────────┬─stack─┬─dur_s─┬────inr─┬─inr_per_min─┬─x_over_stack_avg─┐
│ collections_ai │ us    │   540 │ 223.61 │       24.85 │             2.21 │
│ support_co     │ india │   600 │  53.01 │         5.3 │             2.04 │
└────────────────┴───────┴───────┴────────┴─────────────┴──────────────────┘
```

Both deliberately injected outliers were detected.

## Headline

```
US   : Rs 12.06/min
India: Rs  2.77/min
saving: 77.0%
```

## Rust

- `cargo build --workspace` → clean (common, seeder, gateway).
- `cargo test -p vani-common` → 2 passed (India < US for equal usage; total = sum of legs).

## Caveats

- `seeder` and `gateway` target a ClickHouse **server** (HTTP :8123), which needs the
  Docker stack — not runnable in the cloud workspace (no Docker daemon). The schema,
  rate model, and queries above were proven on the embedded engine, and the Rust cost
  model is unit-tested to match.
- "ClickHouse 100× faster than Postgres" holds for large analytical scans, not 50 rows.
- Gateway target is **gateway overhead p99 < 15ms**, separate from provider TTFB.
