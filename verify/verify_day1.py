#!/usr/bin/env python3
"""
VaniFinOps Day 1 — Docker-free verification harness.

Runs the real ClickHouse engine embedded (via `chdb`), so the schema and the
analytics queries can be validated without a running server or Docker:

    pip install chdb
    python3 verify/verify_day1.py

It (1) creates the schema from sql/01_schema.sql, (2) seeds 50 synthetic calls
using the rate model below, (3) runs sql/02_queries.sql and prints the results.

The Rust seeder in crates/seeder/ uses the SAME rate model but targets a real
ClickHouse server (the Docker one). This harness is only a local proof.

Rate model (INR) — PROJECT WORKING ASSUMPTIONS, not quoted provider prices.
Verify against primary sources before any external use.
"""
import os
import random
import uuid
from datetime import datetime, timedelta

from chdb import session as chs

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
DB_PATH = os.environ.get("VANI_CH_PATH", "/tmp/vani_ch")

# --- Rate model -------------------------------------------------------------
# Per-leg rates calibrated so a typical call lands near the project's targets:
#   US stack    ~ Rs 9-11 / min
#   India stack ~ Rs 2.5  / min
# telephony + stt are per-minute; llm is per-1k-tokens; tts is per-1k-chars.
RATES = {
    "us": {
        "telephony_per_min": 1.20,   # Twilio-class
        "stt_per_min":       1.00,   # Deepgram-class
        "llm_in_per_1k":     8.00,   # frontier LLM input
        "llm_out_per_1k":   12.00,   # frontier LLM output
        "tts_per_1k_char":   8.00,   # ElevenLabs-class
        "providers": ("Twilio", "Deepgram", "Frontier-LLM", "ElevenLabs"),
    },
    "india": {
        "telephony_per_min": 0.60,   # Plivo/Exotel
        "stt_per_min":       0.50,   # Sarvam Saaras
        "llm_in_per_1k":     1.20,   # cheap/open LLM
        "llm_out_per_1k":    2.10,
        "tts_per_1k_char":   1.43,   # Sarvam Bulbul
        "providers": ("Plivo", "Sarvam-Saaras", "DeepSeek-Flash", "Sarvam-Bulbul"),
    },
}

# Per-minute conversational density (drives token/char counts).
IN_TOK_PER_MIN = 400
OUT_TOK_PER_MIN = 200
TTS_CHAR_PER_MIN = 350

TENANTS = ["acme_voice", "demo_bpo", "support_co", "collections_ai"]


def make_call(ts, stack, tenant, duration_sec, burn_mult=1.0):
    r = RATES[stack]
    minutes = duration_sec / 60.0
    in_tok = int(OUT := IN_TOK_PER_MIN * minutes * random.uniform(0.85, 1.15) * burn_mult)
    out_tok = int(OUT_TOK_PER_MIN * minutes * random.uniform(0.85, 1.15) * burn_mult)
    tts_chars = int(TTS_CHAR_PER_MIN * minutes * random.uniform(0.85, 1.15) * burn_mult)

    telephony = r["telephony_per_min"] * minutes
    stt = r["stt_per_min"] * minutes
    llm = (in_tok / 1000.0) * r["llm_in_per_1k"] + (out_tok / 1000.0) * r["llm_out_per_1k"]
    tts = (tts_chars / 1000.0) * r["tts_per_1k_char"]

    tp, sp, lp, vp = r["providers"]
    return (
        str(uuid.uuid4()),
        ts.strftime("%Y-%m-%d %H:%M:%S.%f")[:-3],
        tenant, stack, tp, sp, lp, vp,
        duration_sec, in_tok, out_tok, tts_chars,
        round(telephony, 4), round(stt, 4), round(llm, 4), round(tts, 4),
    )


def build_rows(seed=7):
    random.seed(seed)
    rows = []
    base = datetime(2026, 12, 3, 9, 0, 0)
    for i in range(48):
        stack = "us" if i % 2 == 0 else "india"
        tenant = random.choice(TENANTS)
        dur = random.randint(45, 420)          # 45s - 7min
        ts = base + timedelta(minutes=i * 7)
        rows.append(make_call(ts, stack, tenant, dur))
    # Two deliberate high-burn outliers (runaway LLM / very long call).
    rows.append(make_call(base + timedelta(hours=6), "us", "collections_ai", 540, burn_mult=2.6))
    rows.append(make_call(base + timedelta(hours=7), "india", "support_co", 600, burn_mult=3.0))
    return rows


def strip_sql_comments(sql):
    out = []
    for line in sql.splitlines():
        i = line.find("--")
        out.append(line if i == -1 else line[:i])
    return "\n".join(out)


def run_sql_file(sess, path, show=False):
    sql = strip_sql_comments(open(path).read())
    stmts = [s.strip() for s in sql.split(";") if s.strip()]
    for s in stmts:
        res = sess.query(s, "PrettyCompact")
        if show:
            print(res)


def main():
    import shutil
    shutil.rmtree(DB_PATH, ignore_errors=True)
    sess = chs.Session(DB_PATH)

    print("=== schema ===")
    run_sql_file(sess, os.path.join(ROOT, "sql", "01_schema.sql"))
    print("schema applied.\n")

    rows = build_rows()
    cols = ("call_id, ts, tenant_id, stack, telephony_provider, stt_provider, "
            "llm_provider, tts_provider, duration_sec, llm_input_tokens, "
            "llm_output_tokens, tts_chars, telephony_cost_inr, stt_cost_inr, "
            "llm_cost_inr, tts_cost_inr")

    def fmt(v):
        return f"'{v}'" if isinstance(v, str) else str(v)

    values = ",\n".join("(" + ", ".join(fmt(v) for v in r) + ")" for r in rows)
    sess.query(f"INSERT INTO vani.voice_call_ledger ({cols}) VALUES {values}")
    print(f"seeded {len(rows)} calls.\n")

    # Run each query block of 02_queries.sql in order with labels.
    labels = ["Q1 arbitrage", "Q2 per-leg INR/min", "Q3 burn percentiles", "Q4 high-burn outliers"]
    sql = strip_sql_comments(open(os.path.join(ROOT, "sql", "02_queries.sql")).read())
    stmts = [s.strip() for s in sql.split(";") if s.strip()]
    for label, stmt in zip(labels, stmts):
        print(f"\n=== {label} ===")
        print(sess.query(stmt, "PrettyCompact"))

    # Savings headline.
    import json
    j = sess.query(
        "SELECT stack, sum(total_cost_inr)/(sum(duration_sec)/60) AS cpm "
        "FROM vani.voice_call_ledger GROUP BY stack FORMAT JSONEachRow")
    cpm = {}
    for line in str(j).strip().splitlines():
        o = json.loads(line)
        cpm[o["stack"]] = float(o["cpm"])
    if "us" in cpm and "india" in cpm:
        save = (1 - cpm["india"] / cpm["us"]) * 100
        print(f"\n=== headline ===")
        print(f"US   : Rs {cpm['us']:.2f}/min")
        print(f"India: Rs {cpm['india']:.2f}/min")
        print(f"saving: {save:.1f}%")


if __name__ == "__main__":
    main()
