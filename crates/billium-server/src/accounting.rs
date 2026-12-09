use billium_api::AccountingSubscriber;
use billium_wire::WIRE_SIGNATURE_HEADER;
use reqwest::{Client, Url};
use serde::Deserialize;
use std::{error::Error, fs, path::PathBuf, sync::Arc, time::Duration};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExportConfig {
    pub subscriber: String,
    pub kid: String,
    pub public_key: String,
    pub wakeup_url: Option<String>,
    pub wakeup_ca_pem: Option<PathBuf>,
}

/// A wakeup is a hint. Retry the newest committed head independently of pull and ack.
pub(super) fn start_wakeups(
    service: Arc<AccountingSubscriber>,
    endpoint: &str,
    ca: Option<PathBuf>,
) -> Result<(), Box<dyn Error>> {
    let url = Url::parse(endpoint)?;
    if url.path() != "/api/v1/seams/finbridge/wakeup"
        || !(url.scheme() == "https"
            || (url.scheme() == "http"
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
    {
        return Err("invalid accounting wakeup endpoint".into());
    }
    if url.scheme() == "https" && ca.is_none() {
        return Err("wakeup_ca_pem is required for HTTPS with the manual trust store".into());
    }
    let mut client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5));
    if let Some(path) = ca {
        client = client.add_root_certificate(reqwest::Certificate::from_pem(&fs::read(path)?)?);
    }
    let client = client.build()?;
    tokio::spawn(async move {
        let mut delivered = 0;
        loop {
            match service.wakeup().await {
                Ok((head, bytes, signature)) if head > delivered => {
                    let result = client
                        .post(url.clone())
                        .header("content-type", "application/json")
                        .header(WIRE_SIGNATURE_HEADER, signature)
                        .body(bytes)
                        .send()
                        .await;
                    if result.is_ok_and(|r| r.status().is_success()) {
                        delivered = head;
                    } else {
                        eprintln!("accounting wakeup delivery failed for committed cursor {head}");
                    }
                }
                Err(problem) => eprintln!("accounting wakeup read failed: {}", problem.title),
                _ => {}
            }
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    });
    Ok(())
}
