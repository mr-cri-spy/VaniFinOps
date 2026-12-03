# VaniFinOps

Ultra-low-latency async telemetry and cost-attribution gateway for Indian Voice AI stacks.

VaniFinOps records per-call cost across telephony, STT, LLM, and TTS, and proves the
unit-economics gap between a USD-priced "US stack" and an India-native stack.

## Why

Indian Voice AI startups run on USD-priced APIs (Twilio, Deepgram, ElevenLabs, frontier
LLMs). With GST and the INR/USD rate, the default US stack costs roughly **₹9–₹11 per
minute**. An India-native stack (Plivo/Exotel + Sarvam ASR/TTS + a cheaper LLM) costs
around **₹2.50 per minute** — a **73–77%** reduction. VaniFinOps measures this per call
instead of asserting it.

> Figures above are the project's working assumptions. Provider prices and model
> availability change; verify against primary sources before using them in any client
> or investor material.

## Stack

| Layer      | Choice                        | Role                                              |
|------------|-------------------------------|---------------------------------------------------|
| Gateway    | Rust (axum + tokio)           | Records timing, batches writes, stays off the hot path |
| Ledger     | ClickHouse (MergeTree)        | Columnar store for per-call cost analytics        |
| Hot state  | Redis Stack                   | Per-call counters and webhook idempotency         |

## Architecture

```
 Voice call events (webhooks)
            │
            ▼
   ┌────────────────────┐        cache / dedupe / live counters
   │ Rust gateway (axum)│ ─────────────────────────────►  Redis Stack
   │  - records timing  │
   │  - forwards to ASR/│
   │    LLM/TTS         │
   └─────────┬──────────┘
             │ batched async inserts (every N rows or T ms)
             ▼
     ClickHouse: voice_call_ledger (MergeTree)
             │
             ▼
     SQL: cost per minute by stack, burn outliers
```

The gateway never blocks a call on a database write. Latency that matters is measured as
**gateway overhead p99**, kept well under 15ms — separate from provider TTFB (ASR/TTS
round trips), which dominates wall-clock time but is outside the gateway's control.

## Day 1 — Foundation

- [x] **Milestone 1** — Docker Compose for ClickHouse + Redis Stack
- [x] **Milestone 2** — `voice_call_ledger` schema, MergeTree (`sql/01_schema.sql`)
- [x] **Milestone 3** — seeder + arbitrage / burn-outlier queries (`sql/02_queries.sql`, `crates/seeder`)
- [x] **Milestone 4** — Rust axum async gateway skeleton, sub-15ms overhead (`crates/gateway`)

Verified end-to-end on the real ClickHouse engine (embedded via `chdb`, no Docker
needed) — see [`DAY1_RESULTS.md`](DAY1_RESULTS.md). Rust workspace builds clean and
`vani-common` cost-model tests pass.

## Layout

```
docker-compose.yml        ClickHouse + Redis Stack
sql/01_schema.sql         voice_call_ledger (MergeTree)
sql/02_queries.sql        arbitrage, per-leg, burn-percentile, outlier queries
verify/verify_day1.py     Docker-free proof: runs schema + 50 calls + queries via chdb
crates/common             shared rate model + cost attribution (+ unit tests)
crates/seeder             inserts N synthetic calls over ClickHouse HTTP
crates/gateway            axum telemetry gateway skeleton (non-blocking, batched writes)
```

## Running it

```bash
# 1. infra
docker compose up -d

# 2. schema
docker exec -i vanifinops-clickhouse clickhouse-client \
  --user vani --password vani_dev_only --multiquery < sql/01_schema.sql

# 3. seed (Rust, targets the ClickHouse HTTP endpoint)
cargo run -p vani-seeder          # env: CH_URL, CH_USER, CH_PASS, N

# 4. gateway (accepts call-cost events, writes in batches)
cargo run -p vani-gateway         # listens on :8080

# optional: Docker-free verification of schema + queries
pip install chdb && python3 verify/verify_day1.py
```

## Quick start

```bash
docker compose up -d
docker compose ps                                   # both should report "healthy"
curl -s http://localhost:8123/ping                  # -> Ok.
docker exec vanifinops-redis redis-cli ping         # -> PONG
docker exec vanifinops-clickhouse clickhouse-client \
  --user vani --password vani_dev_only -q "SELECT version()"
```

The `vani_dev_only` password is for local development only. Use a secrets manager before
anything leaves a laptop.
