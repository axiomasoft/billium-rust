use super::lifecycle::Readiness;
use crate::HostConfig;
use billium_api::AccountingSubscriber;
use billium_store_pg::{
    ObservationContext, OperationalMetrics, ReadOperationalMetrics, SemanticQuery,
};
use billium_wire::WIRE_SIGNATURE_HEADER;
use reqwest::{Client, Url};
use serde_json::{Value, json};
use std::{
    error::Error,
    fs,
    path::Path,
    sync::{Arc, atomic::Ordering},
    time::{Duration, SystemTime},
};
use tokio::{sync::watch, task::JoinSet};

const POLL: Duration = Duration::from_secs(10);
const ROUND_TIMEOUT: Duration = Duration::from_secs(8);

pub(crate) struct Workers {
    wakeup: Option<Destination>,
    metrics: Option<Destination>,
}

struct Destination {
    client: Client,
    url: Url,
}

impl Destination {
    fn new(endpoint: &str, ca: Option<&Path>, path: &str) -> Result<Self, Box<dyn Error>> {
        let url = Url::parse(endpoint).map_err(|_| "invalid worker endpoint URL")?;
        let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if url.path() != path
            || !(url.scheme() == "https" || (url.scheme() == "http" && loopback))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err("invalid worker endpoint".into());
        }
        if url.scheme() == "https" && ca.is_none() {
            return Err("worker HTTPS requires a trusted CA file".into());
        }
        let mut client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .no_proxy();
        if let Some(path) = ca {
            client = client.add_root_certificate(reqwest::Certificate::from_pem(&fs::read(path)?)?);
        }
        Ok(Self {
            client: client.build()?,
            url,
        })
    }
}

pub(crate) fn prepare(config: &HostConfig) -> Result<Workers, Box<dyn Error>> {
    let wakeup = config
        .accounting_subscriber
        .as_ref()
        .and_then(|settings| {
            settings.wakeup_url.as_ref().map(|url| {
                Destination::new(
                    url,
                    settings.wakeup_ca_pem.as_deref(),
                    "/api/v1/seams/finbridge/wakeup",
                )
            })
        })
        .transpose()?;
    let metrics = config
        .otlp_metrics
        .as_ref()
        .map(|settings| {
            Destination::new(
                &settings.endpoint,
                settings.ca_pem.as_deref(),
                "/v1/metrics",
            )
        })
        .transpose()?;
    Ok(Workers { wakeup, metrics })
}

impl Workers {
    pub(crate) fn start(
        self,
        mut workers: JoinSet<()>,
        readiness: Readiness,
        subscriber: Option<Arc<AccountingSubscriber>>,
        context: ObservationContext,
        accounting: bool,
    ) -> JoinSet<()> {
        if let (Some(dest), Some(service)) = (self.wakeup, subscriber) {
            let state = readiness.clone();
            workers.spawn(async move {
                let mut delivered = 0;
                let mut stop = state.drain.clone();
                while !*stop.borrow() {
                    let result = tokio::time::timeout(ROUND_TIMEOUT, async {
                        state.check_store().await.map_err(|_| ())?;
                        let (head, bytes, signature) = service.wakeup().await.map_err(|_| ())?;
                        // Wakeups are repeatable hints. Pull and ack own the durable cursor.
                        if head > delivered {
                            let response = dest
                                .client
                                .post(dest.url.clone())
                                .header("content-type", "application/json")
                                .header(WIRE_SIGNATURE_HEADER, signature)
                                .body(bytes)
                                .send()
                                .await
                                .map_err(|_| ())?;
                            if !response.status().is_success() {
                                return Err(());
                            }
                            delivered = head;
                        }
                        Ok::<(), ()>(())
                    })
                    .await;
                    let healthy = matches!(result, Ok(Ok(())));
                    if state.wakeup_healthy.swap(healthy, Ordering::AcqRel) && !healthy {
                        eprintln!("billium.server.accounting_wakeup_unavailable");
                    }
                    if !wait(&mut stop).await {
                        break;
                    }
                }
            });
        }
        if let Some(dest) = self.metrics {
            workers.spawn(async move {
                let mut stop = readiness.drain.clone();
                while !*stop.borrow() {
                    let result = tokio::time::timeout(ROUND_TIMEOUT, async {
                        let metrics = readiness
                            .store
                            .execute(
                                &context,
                                ReadOperationalMetrics {
                                    execution: readiness.composition.remote(),
                                    accounting,
                                },
                            )
                            .await
                            .map_err(|_| ())?;
                        let body = otlp(metrics)?;
                        let response = dest
                            .client
                            .post(dest.url.clone())
                            .header("content-type", "application/json")
                            .body(body)
                            .send()
                            .await
                            .map_err(|_| ())?;
                        if !response.status().is_success() {
                            return Err(());
                        }
                        Ok::<(), ()>(())
                    })
                    .await;
                    if !matches!(result, Ok(Ok(()))) {
                        eprintln!("billium.server.metrics_unavailable");
                    }
                    if !wait(&mut stop).await {
                        break;
                    }
                }
            });
        }
        workers
    }
}

async fn wait(stop: &mut watch::Receiver<bool>) -> bool {
    tokio::select! {
        biased;
        _ = stop.wait_for(|requested| *requested) => false,
        _ = tokio::time::sleep(POLL) => true,
    }
}

fn otlp(metrics: OperationalMetrics) -> Result<String, ()> {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| ())?;
    let timestamp = now.as_nanos().to_string();
    let mut gauges = Vec::new();
    for (name, unit, value) in [
        ("billium_outbox_lag_seconds", "s", Some(metrics.lag_seconds)),
        ("billium_outbox_parked_total", "1", Some(metrics.parked)),
        (
            "billium_outbox_expired_claims",
            "1",
            Some(metrics.expired_claims),
        ),
        ("billium_execution_unknown", "1", metrics.unknown),
        (
            "billium_execution_expired_windows",
            "1",
            metrics.expired_attempts,
        ),
    ] {
        if let Some(value) = value {
            gauges.push(gauge(
                name,
                unit,
                vec![json!({"asInt": value.to_string(), "timeUnixNano": timestamp})],
            ));
        }
    }
    let mut deltas = Vec::new();
    for balance in metrics.balances {
        for (kind, minor) in [
            ("receivables", balance.receivables),
            ("unapplied_cash", balance.cash),
            ("exposure", balance.exposure),
        ] {
            deltas.push(json!({
                "asInt": minor.to_string(),
                "timeUnixNano": timestamp,
                "attributes": [
                    {"key": "currency", "value": {"stringValue": balance.currency}},
                    {"key": "balance", "value": {"stringValue": kind}}
                ]
            }));
        }
    }
    if !deltas.is_empty() {
        gauges.push(gauge("billium_reconciliation_delta", "1", deltas));
    }
    Ok(json!({"resourceMetrics": [{
        "resource": {"attributes": [{"key": "service.name", "value": {"stringValue": "billium-server"}}]},
        "scopeMetrics": [{"scope": {"name": "billium.operations"}, "metrics": gauges}]
    }]}).to_string())
}

fn gauge(name: &str, unit: &str, points: Vec<Value>) -> Value {
    json!({"name": name, "unit": unit, "gauge": {"dataPoints": points}})
}
