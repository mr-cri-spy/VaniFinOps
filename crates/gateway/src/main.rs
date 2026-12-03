//! VaniFinOps telemetry gateway (Day 1 skeleton).
//!
//! Goal: accept call-cost events off the voice provider's callback path, attribute
//! cost, and persist to ClickHouse WITHOUT blocking the caller. The HTTP handler
//! does only cheap work (stamp, attribute, enqueue) and returns; a background task
//! batches rows and writes them. We measure *gateway overhead* — the time spent in
//! our handler — which should stay well under 15ms (provider TTFB is separate and
//! not ours to control).
//!
//! Endpoints:
//!   GET  /healthz        -> "ok"
//!   POST /v1/call-event  -> { accepted, gateway_overhead_us }
//!
//! Env: CH_URL, CH_USER, CH_PASS, BIND (default 0.0.0.0:8080),
//!      BATCH_MAX (default 100), FLUSH_MS (default 500).

use std::time::Instant;

use axum::{
    extract::State,
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use uuid::Uuid;
use vani_common::{attribute_cost, rate_card, CallUsage, CostBreakdown, Stack};

#[derive(Debug, Deserialize)]
struct CallEvent {
    tenant_id: String,
    stack: Stack,
    #[serde(flatten)]
    usage: CallUsage,
}

#[derive(Debug, Serialize)]
struct Accepted {
    accepted: bool,
    call_id: Uuid,
    gateway_overhead_us: u128,
}

/// One row queued for the ClickHouse writer.
#[derive(Debug, Clone)]
struct LedgerRow {
    call_id: Uuid,
    ts: String,
    tenant_id: String,
    stack: Stack,
    usage: CallUsage,
    cost: CostBreakdown,
}

#[derive(Clone)]
struct AppState {
    tx: mpsc::Sender<LedgerRow>,
}

async fn healthz() -> &'static str {
    "ok"
}

async fn call_event(State(state): State<AppState>, Json(ev): Json<CallEvent>) -> impl IntoResponse {
    let start = Instant::now();

    let call_id = Uuid::new_v4();
    let cost = attribute_cost(ev.stack, &ev.usage);
    let row = LedgerRow {
        call_id,
        ts: Utc::now().format("%Y-%m-%d %H:%M:%S%.3f").to_string(),
        tenant_id: ev.tenant_id,
        stack: ev.stack,
        usage: ev.usage,
        cost,
    };

    // Non-blocking enqueue. If the buffer is full we shed load rather than stall
    // the provider callback — telemetry must never back-pressure a live call.
    let accepted = state.tx.try_send(row).is_ok();
    let overhead_us = start.elapsed().as_micros();

    (
        StatusCode::ACCEPTED,
        Json(Accepted { accepted, call_id, gateway_overhead_us: overhead_us }),
    )
}

fn row_to_values(r: &LedgerRow) -> String {
    let rc = rate_card(r.stack);
    format!(
        "('{}','{}','{}','{}','{}','{}','{}','{}',{},{},{},{},{:.4},{:.4},{:.4},{:.4})",
        r.call_id, r.ts, r.tenant_id, r.stack.as_str(),
        rc.telephony_provider, rc.stt_provider, rc.llm_provider, rc.tts_provider,
        r.usage.duration_sec, r.usage.llm_input_tokens, r.usage.llm_output_tokens,
        r.usage.tts_chars, r.cost.telephony_inr, r.cost.stt_inr, r.cost.llm_inr, r.cost.tts_inr,
    )
}

/// Background writer: drains the channel, batches by size or time, inserts.
async fn flusher(mut rx: mpsc::Receiver<LedgerRow>) {
    let url = std::env::var("CH_URL").unwrap_or_else(|_| "http://localhost:8123".into());
    let user = std::env::var("CH_USER").unwrap_or_else(|_| "vani".into());
    let pass = std::env::var("CH_PASS").unwrap_or_else(|_| "vani_dev_only".into());
    let batch_max: usize = std::env::var("BATCH_MAX").ok().and_then(|s| s.parse().ok()).unwrap_or(100);
    let flush_ms: u64 = std::env::var("FLUSH_MS").ok().and_then(|s| s.parse().ok()).unwrap_or(500);

    let cols = "call_id, ts, tenant_id, stack, telephony_provider, stt_provider, \
                llm_provider, tts_provider, duration_sec, llm_input_tokens, \
                llm_output_tokens, tts_chars, telephony_cost_inr, stt_cost_inr, \
                llm_cost_inr, tts_cost_inr";
    let client = reqwest::Client::new();
    let mut buf: Vec<LedgerRow> = Vec::with_capacity(batch_max);
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(flush_ms));

    loop {
        tokio::select! {
            maybe = rx.recv() => {
                match maybe {
                    Some(row) => {
                        buf.push(row);
                        if buf.len() >= batch_max {
                            flush(&client, &url, &user, &pass, cols, &mut buf).await;
                        }
                    }
                    None => {
                        flush(&client, &url, &user, &pass, cols, &mut buf).await;
                        break;
                    }
                }
            }
            _ = tick.tick() => {
                flush(&client, &url, &user, &pass, cols, &mut buf).await;
            }
        }
    }
}

async fn flush(
    client: &reqwest::Client,
    url: &str,
    user: &str,
    pass: &str,
    cols: &str,
    buf: &mut Vec<LedgerRow>,
) {
    if buf.is_empty() {
        return;
    }
    let values: Vec<String> = buf.iter().map(row_to_values).collect();
    let sql = format!("INSERT INTO vani.voice_call_ledger ({cols}) VALUES {}", values.join(","));
    match client.post(url).basic_auth(user, Some(pass)).body(sql).send().await {
        Ok(resp) if resp.status().is_success() => {
            tracing::info!(rows = buf.len(), "flushed batch");
            buf.clear();
        }
        Ok(resp) => {
            let status = resp.status();
            tracing::error!(%status, "clickhouse rejected batch; keeping rows for retry");
        }
        Err(e) => {
            tracing::error!(error = %e, "clickhouse insert failed; keeping rows for retry");
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter("info").init();

    let (tx, rx) = mpsc::channel::<LedgerRow>(10_000);
    tokio::spawn(flusher(rx));

    let app = Router::new()
        .route("/healthz", get(healthz))
        .route("/v1/call-event", post(call_event))
        .with_state(AppState { tx });

    let bind = std::env::var("BIND").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    tracing::info!(%bind, "vani-gateway listening");
    axum::serve(listener, app).await?;
    Ok(())
}
