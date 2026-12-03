//! Seed N synthetic calls into vani.voice_call_ledger over the ClickHouse HTTP
//! interface. Mirrors verify/verify_day1.py but targets a real server.
//!
//! Env:
//!   CH_URL  (default http://localhost:8123)
//!   CH_USER (default vani)
//!   CH_PASS (default vani_dev_only)
//!   N       (default 50)

use anyhow::{Context, Result};
use chrono::{Duration, TimeZone, Utc};
use rand::{rngs::StdRng, Rng, SeedableRng};
use uuid::Uuid;
use vani_common::{attribute_cost, rate_card, CallUsage, Stack};

const IN_TOK_PER_MIN: f64 = 400.0;
const OUT_TOK_PER_MIN: f64 = 200.0;
const TTS_CHAR_PER_MIN: f64 = 350.0;
const TENANTS: [&str; 4] = ["acme_voice", "demo_bpo", "support_co", "collections_ai"];

struct Row {
    call_id: Uuid,
    ts: String,
    tenant: &'static str,
    stack: Stack,
    usage: CallUsage,
}

fn make_row(rng: &mut StdRng, ts: String, stack: Stack, tenant: &'static str, dur: u32, burn: f64) -> Row {
    let minutes = dur as f64 / 60.0;
    let jitter = |rng: &mut StdRng| rng.gen_range(0.85..1.15);
    Row {
        call_id: Uuid::new_v4(),
        ts,
        tenant,
        stack,
        usage: CallUsage {
            duration_sec: dur,
            llm_input_tokens: (IN_TOK_PER_MIN * minutes * jitter(rng) * burn) as u32,
            llm_output_tokens: (OUT_TOK_PER_MIN * minutes * jitter(rng) * burn) as u32,
            tts_chars: (TTS_CHAR_PER_MIN * minutes * jitter(rng) * burn) as u32,
        },
    }
}

fn build_rows(n: usize) -> Vec<Row> {
    let mut rng = StdRng::seed_from_u64(7);
    let base = Utc.with_ymd_and_hms(2026, 12, 3, 9, 0, 0).unwrap();
    let mut rows = Vec::with_capacity(n);
    let bulk = n.saturating_sub(2);
    for i in 0..bulk {
        let stack = if i % 2 == 0 { Stack::Us } else { Stack::India };
        let tenant = TENANTS[rng.gen_range(0..TENANTS.len())];
        let dur = rng.gen_range(45..=420);
        let ts = (base + Duration::minutes((i * 7) as i64))
            .format("%Y-%m-%d %H:%M:%S%.3f")
            .to_string();
        rows.push(make_row(&mut rng, ts, stack, tenant, dur, 1.0));
    }
    // Two deliberate high-burn outliers.
    let t1 = (base + Duration::hours(6)).format("%Y-%m-%d %H:%M:%S%.3f").to_string();
    let t2 = (base + Duration::hours(7)).format("%Y-%m-%d %H:%M:%S%.3f").to_string();
    rows.push(make_row(&mut rng, t1, Stack::Us, "collections_ai", 540, 2.6));
    rows.push(make_row(&mut rng, t2, Stack::India, "support_co", 600, 3.0));
    rows
}

fn values_sql(rows: &[Row]) -> String {
    let mut parts = Vec::with_capacity(rows.len());
    for r in rows {
        let rc = rate_card(r.stack);
        let c = attribute_cost(r.stack, &r.usage);
        parts.push(format!(
            "('{}','{}','{}','{}','{}','{}','{}','{}',{},{},{},{},{:.4},{:.4},{:.4},{:.4})",
            r.call_id, r.ts, r.tenant, r.stack.as_str(),
            rc.telephony_provider, rc.stt_provider, rc.llm_provider, rc.tts_provider,
            r.usage.duration_sec, r.usage.llm_input_tokens, r.usage.llm_output_tokens,
            r.usage.tts_chars, c.telephony_inr, c.stt_inr, c.llm_inr, c.tts_inr,
        ));
    }
    parts.join(",")
}

#[tokio::main]
async fn main() -> Result<()> {
    let url = std::env::var("CH_URL").unwrap_or_else(|_| "http://localhost:8123".into());
    let user = std::env::var("CH_USER").unwrap_or_else(|_| "vani".into());
    let pass = std::env::var("CH_PASS").unwrap_or_else(|_| "vani_dev_only".into());
    let n: usize = std::env::var("N").ok().and_then(|s| s.parse().ok()).unwrap_or(50);

    let rows = build_rows(n);
    let cols = "call_id, ts, tenant_id, stack, telephony_provider, stt_provider, \
                llm_provider, tts_provider, duration_sec, llm_input_tokens, \
                llm_output_tokens, tts_chars, telephony_cost_inr, stt_cost_inr, \
                llm_cost_inr, tts_cost_inr";
    let sql = format!(
        "INSERT INTO vani.voice_call_ledger ({cols}) VALUES {}",
        values_sql(&rows)
    );

    let client = reqwest::Client::new();
    let resp = client
        .post(&url)
        .basic_auth(&user, Some(&pass))
        .body(sql)
        .send()
        .await
        .context("POST to ClickHouse failed")?;

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("ClickHouse returned {status}: {text}");
    }
    println!("seeded {} calls into vani.voice_call_ledger", rows.len());
    Ok(())
}
