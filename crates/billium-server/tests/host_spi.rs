#![cfg(test)]

//! Billium a3910f4 replacement-account and disabled-renderer scenarios via signed HTTP.
use std::{
    collections::HashMap,
    error::Error,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use billium_core::scan_json_strict;
use billium_store_pg::TenantScope;
use billium_testkit::TestPg19;
use billium_wire::{Ed25519Signer, Ed25519Verifier, WIRE_SIGNATURE_HEADER, sign_json, verify_json};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

#[path = "../../billium-store-pg/tests/support/active_session.rs"]
mod active_session;
mod http_server;
#[path = "../../billium-store-pg/tests/support/mod.rs"]
mod support;

const DIGEST: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const DOCUMENT: &str = "doc_01J00000000000000000000001";

struct Provider {
    signer: Mutex<Ed25519Signer>,
    verifier: Ed25519Verifier,
    calls: Mutex<Vec<Value>>,
}

fn merchant(revision: &str) -> Value {
    json!({
        "accountRef": format!("account-{revision}"), "revisionRef":revision,
        "route":{"executorRef":"host","routingEpoch":"1"},
        "credentialRevisionRef": format!("credential-{revision}"),
        "credentialRef":format!("secret://fixture/{revision}"), "driverRef":revision,
        "qualificationEvidenceRef":"qualification-1",
    })
}

async fn partner(
    State(provider): State<Arc<Provider>>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let (_, signed) = verify_json(
        &provider.verifier,
        headers[WIRE_SIGNATURE_HEADER].to_str().unwrap(),
        &bytes,
    )
    .unwrap();
    let frame: Value = signed.decode().unwrap();
    assert_eq!(frame["schema"], "billium.host.spi.request.v1");
    assert_eq!(
        frame["scope"],
        json!({
            "tenantRef":support::TENANT, "installationRef":"inst-test", "sellerRef":"seller-a", "environment":"test"
        })
    );
    if let Some(key) = frame["idempotencyKey"].as_str() {
        assert_eq!(headers["Idempotency-Key"], key);
    }
    provider.calls.lock().unwrap().push(frame.clone());
    let binding = frame["binding"].as_str().unwrap();
    let result = match frame["operation"].as_str().unwrap() {
        "payment.admit" => json!({
            "leaseRef":"lease-1", "ownerSessionRef":frame["input"]["ownerSessionRef"],
            "authorityEpoch":frame["input"]["authorityEpoch"], "expiresAt":"2099-12-01T00:00:00Z",
            "merchant":merchant(frame["input"]["intent"]["merchantRevisionRef"].as_str().unwrap()),
        }),
        "payment.perform" if binding == "v1" => {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        "payment.perform" | "payment.find" => json!("confirmed"),
        "document.render"
            if binding == "v1"
                && provider
                    .calls
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|call| {
                        call["operation"] == "document.render" && call["binding"] == "v1"
                    })
                    .count()
                    == 1 =>
        {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        "document.render" => {
            assert_eq!(frame["input"]["document"]["legalNumber"], "INV-2026-000001");
            assert_eq!(frame["input"]["request"]["renderer"]["version"], binding);
            json!({"contentType":"text/plain","bytes": if binding == "v1" { "djE" } else { "djI" }})
        }
        "document.store" => Value::Null,
        operation => panic!("unexpected SPI call {operation}"),
    };
    let reply =
        json!({"schema":"billium.host.spi.result.v1","nonce":frame["nonce"],"result":result});
    let raw = scan_json_strict(reply.to_string().as_bytes())
        .unwrap()
        .canonical_bytes()
        .unwrap();
    let signature = sign_json(&*provider.signer.lock().unwrap(), &raw).unwrap();
    (
        [
            (WIRE_SIGNATURE_HEADER, signature.as_str()),
            ("Content-Type", "application/json"),
        ],
        raw,
    )
        .into_response()
}

struct Client {
    http: reqwest::Client,
    origin: String,
    signer: Ed25519Signer,
    verifier: Ed25519Verifier,
}

impl Client {
    async fn command(&self, lane: &str, key: &str, operation: &str, input: Value) -> (u16, Value) {
        let schema = match lane {
            "execution" => "execution.host.command.v1",
            "render" => "documents.host.render.v1",
            "legal-document" => "documents.legal.command.v1",
            "receivable" => "ledger.receivable.command.v1",
            _ => panic!("unknown command lane"),
        };
        let request = json!({
            "schema":schema,"sellerRef":"seller-a","installationRef":"inst-test","environment":"test",
            "commandKey":key,"command":{"operation":operation,"input":input},
        }).to_string();
        let reply = self
            .http
            .post(format!(
                "{}/billium/v1/sellers/seller-a/{lane}-commands",
                self.origin
            ))
            .header("Content-Type", "application/json")
            .header("Idempotency-Key", key)
            .header(
                WIRE_SIGNATURE_HEADER,
                sign_json(&self.signer, request.as_bytes()).unwrap(),
            )
            .body(request)
            .send()
            .await
            .unwrap();
        let status = reply.status().as_u16();
        let signature = reply.headers()[WIRE_SIGNATURE_HEADER]
            .to_str()
            .unwrap()
            .to_owned();
        let bytes = reply.bytes().await.unwrap();
        let (_, document) = verify_json(&self.verifier, &signature, &bytes).unwrap();
        (status, document.decode().unwrap())
    }

    async fn accept(&self, lane: &str, key: &str, operation: &str, input: Value) -> Value {
        let (status, reply) = self.command(lane, key, operation, input).await;
        assert_eq!(status, 200, "{reply}");
        reply["result"].clone()
    }
}

fn version(name: &str, revision: &str) -> Value {
    json!({"name":name,"version":revision,"digest":DIGEST})
}

async fn issue(client: &Client) {
    // Same independently sourced legal number, basis and minor amounts as the Laravel invoice fixture.
    let account = "account-1";
    let invoice = "inv-char-issue";
    let obligation = "obl_01J00000000000000000000001";
    let profile = "dpr_01J00000000000000000000001";
    let series = "ser_01J00000000000000000000001";
    let finalization = "fin_01J00000000000000000000001";
    let digest = DIGEST;
    client.accept("receivable", "obligation", "recordObligation", json!({
        "billingAccountRef":account,"obligationRef":obligation,"basisRef":"basis-char-issue","customerRef":"buyer-1",
        "componentRef":"item","termsDigest":digest,"money":{"minor":"12000","currency":"RUB"},
    })).await;
    client.accept("receivable", "draft", "createInvoice", json!({
        "billingAccountRef":account,"invoiceRef":invoice,"customerRef":"buyer-1","lines":[{"obligationRef":obligation,"taxMinor":"2000"}],
    })).await;
    client.accept("legal-document", "profile", "registerProfile", json!({
        "profileRef":profile,"version":"1","legalEntityRevision":"1","supportedTypes":["invoice"],"sellerSnapshot":{"legalName":"Seller"},
    })).await;
    client.accept("legal-document", "series", "createSeries", json!({
        "seriesRef":series,"documentType":"invoice","periodKey":"2026","periodPolicy":"yearly","timezone":"Europe/Moscow",
        "prefix":"INV","padding":6,"legalEntityRevision":"1",
    })).await;
    let approval = client.accept("legal-document", "approve", "approveFinalization", json!({
        "finalizationRef":finalization,"documentType":"invoice","economicRef":invoice,"basisRevision":"1","basisDigest":digest,
        "profileRef":profile,"profileVersion":"1","buyerSnapshot":{"legalName":"Buyer"},"termsSnapshot":{"payment":"immediate"},
        "taxSnapshot":{"evidenceRef":"approved-tax"},"roundingMode":"HALF_UP",
        "lines":[{"obligationRef":obligation,"net":{"minor":"10000","currency":"RUB"},"tax":{"minor":"2000","currency":"RUB"}}],
    })).await;
    client.accept("legal-document", "issue", "issueInvoiceDocument", json!({
        "document":{
            "legalDocumentRef":DOCUMENT,"documentRevision":"1","finalizationRef":finalization,
            "approvedSnapshotDigest":approval["approvedSnapshotDigest"],"seriesRef":series,"periodKey":"2026",
        },
        "ledger":{"billingAccountRef":account,"invoiceRef":invoice,"expectedRevision":1},
    })).await;
}

async fn reserve(client: &Client, revision: &str) -> Value {
    let root = format!("root-{revision}");
    let money = json!({"minor":"100","currency":"RUB"});
    let reservation = client.accept("execution", &format!("reserve-{revision}"), "reserve", json!({
        "sourceContext":"checkout","intentRef":root,"operationRef":root,"merchantRevisionRef":revision,"money":money,
    })).await;
    json!({"reservationRef":reservation["reservationRef"],"operationRef":root,"action":"execute","money":money})
}

#[tokio::test]
async fn rotation_keeps_the_frozen_payment_and_renderer_bindings() -> Result<(), Box<dyn Error>> {
    let pg = TestPg19::shared()?;
    let fixture = support::Fixture::install(pg).await?;
    let (_, store) = fixture.connect().await?;
    let scope = TenantScope::new(support::TENANT, "inst-test", "seller-a", "test")?;
    active_session::install_active_session(pg, &store, &scope).await?;
    let mut setup = store.begin_write(&scope).await?;
    sqlx::query(
        "INSERT INTO billium_module_state (id,tenant_id,installation_ref,module_id,state,config_revision,schema_version,generation)
         VALUES ('mod_01J00000000000000000000002',current_setting('billium.tenant_id'),current_setting('billium.installation_ref'),'execution','accepting',1,1,1),
                ('mod_01J00000000000000000000003',current_setting('billium.tenant_id'),current_setting('billium.installation_ref'),'documents','accepting',1,1,1)",
    ).execute(setup.conn()).await?;
    setup.commit().await?;

    let start = Instant::now();
    let provider_key = SigningKey::from_bytes(&[37; 32]);
    let client_key = SigningKey::from_bytes(&[11; 32]);
    let server_key = SigningKey::from_bytes(&[23; 32]);
    let endpoint_verifier = |kid: &str, key: &SigningKey| {
        Ed25519Verifier::new(HashMap::from([(kid.into(), key.verifying_key())]))
    };
    let provider = Arc::new(Provider {
        signer: Mutex::new(Ed25519Signer::new("provider".into(), provider_key.clone())),
        verifier: endpoint_verifier("server", &server_key),
        calls: Mutex::new(Vec::new()),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/spi", listener.local_addr()?);
    let router = Router::new()
        .route("/spi", post(partner))
        .with_state(provider.clone());
    let partner_task = tokio::spawn(async move { axum::serve(listener, router).await });
    let endpoint = json!({"url":url,"kid":"provider","public_key":hex::encode(provider_key.verifying_key().as_bytes())});
    let driver = json!({"endpoint":endpoint,"actions":["execute"]});
    let mut config = json!({
        "listen":"127.0.0.1:0","schema":"billing_test","tenant":support::TENANT,
        "installation":"inst-test","seller":"seller-a","environment":"test","client_kid":"client",
        "client_key":hex::encode(client_key.verifying_key().as_bytes()),"server_kid":"server",
        "source":"embedded-commerz","lineage":"L1","partition":"part-1","owner_session_ref":"owner-1",
        "deployment_generation":1,"attachment_generation":1,"authority_epoch":1,"epoch":1,
        "certificate":"certificate:1","expires_at":"2099-12-01T00:00:00Z",
        "host_operations":{"receivables":true,"documents":true},
        "host_spi":{
            "payment":{"namespace":"checkout","manage":true,"active":"v1","writer":endpoint,"drivers":{"v1":driver,"v2":driver}},
            "rendering":{"active":"v1","storage":endpoint,"delivery_channel":"render-delivery",
                "renderers":{"v1":{"revision":version("pdf","v1"),"endpoint":endpoint},"v2":{"revision":version("pdf","v2"),"endpoint":endpoint}}},
        },
    });
    let (server, origin) = http_server::start(pg, &config, &server_key)?;
    let mut client = Client {
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(3))
            .build()?,
        origin,
        signer: Ed25519Signer::new("client".into(), client_key),
        verifier: endpoint_verifier("server", &server_key),
    };
    let money = json!({"minor":"1000","currency":"RUB"});
    client
        .accept(
            "execution",
            "register-v1",
            "registerMerchant",
            json!({"merchant":merchant("v1"),"capacity":money}),
        )
        .await;
    let old = reserve(&client, "v1").await;
    let (status, reply) = client
        .command("execution", "old-charge", "dispatch", old.clone())
        .await;
    assert_eq!(
        (status, &reply["code"]),
        (503, &json!("billium.lookup.unavailable"))
    );
    issue(&client).await;
    let render =
        json!({"legalDocumentRef":DOCUMENT,"template":version("invoice","v1"),"locale":"en-US"});
    assert_eq!(
        client
            .command("render", "old-render", "requestRender", render.clone())
            .await
            .0,
        503
    );

    drop(server);
    let restart_started = Instant::now();
    pg.restart()?;
    let restart_time = restart_started.elapsed();
    config["host_spi"]["payment"]["active"] = json!("v2");
    config["host_spi"]["rendering"]["active"] = json!("v2");
    let successor_key = SigningKey::from_bytes(&[39; 32]);
    let successor_endpoint = json!({"url":url,"kid":"successor",
        "public_key":hex::encode(successor_key.verifying_key().as_bytes())});
    *provider.signer.lock().unwrap() = Ed25519Signer::new("successor".into(), successor_key);
    config["host_spi"]["payment"]["writer"] = successor_endpoint.clone();
    config["host_spi"]["rendering"]["storage"] = successor_endpoint.clone();
    for version in ["v1", "v2"] {
        config["host_spi"]["payment"]["drivers"][version]["endpoint"] = successor_endpoint.clone();
        config["host_spi"]["rendering"]["renderers"][version]["endpoint"] =
            successor_endpoint.clone();
    }
    let mut laravel = None;
    if std::env::var("BILLIUM_HOST_SPI_CLIENT").as_deref() == Ok("laravel") {
        let address = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;
        let child = std::process::Command::new("php")
            .args([
                "-S",
                &address.to_string(),
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../conformance/clients/laravel/host-spi.php"
                ),
            ])
            .env("BILLIUM_FIXTURE_PROVIDER", &url)
            .env("BILLIUM_SPI_TENANT_REF", support::TENANT)
            .env("BILLIUM_INSTALLATION_REF", "inst-test")
            .env("BILLIUM_SELLER_REF", "seller-a")
            .env("BILLIUM_ENVIRONMENT", "test")
            .env("BILLIUM_SPI_NAMESPACE", "checkout")
            .env("BILLIUM_SPI_KID", "successor")
            .env("BILLIUM_SPI_SEED", hex::encode([39; 32]))
            .env("BILLIUM_SERVER_KID", "server")
            .env(
                "BILLIUM_SERVER_PUBLIC_KEY",
                hex::encode(server_key.verifying_key().as_bytes()),
            )
            .spawn()?;
        laravel = Some(http_server::Server(child));
        tokio::time::timeout(Duration::from_secs(3), async {
            while tokio::net::TcpStream::connect(address).await.is_err() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        config["host_spi"]["payment"]["drivers"]["v1"]["endpoint"]["url"] =
            json!(format!("http://{address}/billium/host-spi/v1"));
    }
    let (_server, origin) = http_server::start(pg, &config, &server_key)?;
    client.origin = origin;
    client
        .accept(
            "execution",
            "register-v2",
            "registerMerchant",
            json!({
                "previousRevisionRef":"v1","merchant":merchant("v2"),"capacity":money,
            }),
        )
        .await;
    let resolved = client
        .accept("execution", "old-charge", "dispatch", old)
        .await;
    assert_eq!(resolved["outcome"], "confirmed");
    let new = reserve(&client, "v2").await;
    assert_eq!(
        client
            .accept("execution", "new-charge", "dispatch", new)
            .await["outcome"],
        "confirmed"
    );
    let previous = client
        .accept("render", "old-render", "requestRender", render.clone())
        .await;
    let current = client
        .accept("render", "new-render", "requestRender", render)
        .await;
    assert_eq!(previous["blob"]["byteSize"], "2");
    assert_eq!(current["blob"]["byteSize"], "2");
    assert_ne!(previous["renderRequestRef"], current["renderRequestRef"]);

    let calls = provider.calls.lock().unwrap();
    let effects: Vec<_> = calls
        .iter()
        .filter(|call| {
            matches!(
                call["operation"].as_str(),
                Some("payment.perform" | "payment.find")
            )
        })
        .collect();
    assert_eq!(
        effects
            .iter()
            .map(|call| (&call["operation"], &call["binding"]))
            .collect::<Vec<_>>(),
        [
            (&json!("payment.perform"), &json!("v1")),
            (&json!("payment.find"), &json!("v1")),
            (&json!("payment.perform"), &json!("v2"))
        ]
    );
    assert_eq!(effects[0]["input"], effects[1]["input"]);
    assert_eq!(effects[0]["idempotencyKey"], resolved["attemptRef"]);
    assert_eq!(effects[0]["input"]["operation"]["money"]["minor"], "100");
    let renderers: Vec<_> = calls
        .iter()
        .filter(|call| call["operation"] == "document.render")
        .map(|call| &call["binding"])
        .collect();
    assert_eq!(renderers, [&json!("v1"), &json!("v1"), &json!("v2")]);
    println!(
        "host SPI smoke completed in {:.3?} after fixture setup",
        start.elapsed()
    );
    assert!(start.elapsed() - restart_time < Duration::from_secs(5));
    drop(laravel);
    partner_task.abort();
    Ok(())
}
