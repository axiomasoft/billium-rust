use std::{
    error::Error,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use billium_core::{DecimalId, ProblemCode, UtcTimestamp};
use billium_documents::{
    DocumentDelivery, DocumentRenderer, DocumentScope, DocumentStorage, LegalDocument, ReadRender,
    RecordDocumentDeliveryAttempt, RenderDocument, RenderDocumentInput, RenderSelector,
    RenderVersion, RenderedArtifact, RequestRender, StoredBlob, TaxSnapshotPort,
};
use billium_platform::{Delivery, DeliveryLane, EventPublisher, JsonObject};
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use billium_store_pg::{FinancialContext, PgDocumentRendering, PgStore};

use super::command;
use billium_store_pg::PgRelay;

const BYTES: &[u8] = b"%PDF-1.4 fixture";
const DIGEST: &str = "sha256:c5c2e8be6ad0825a56ded1f1a153ceaf11dc060ab44b120a94406a08207babc2";

struct DocumentHost {
    legal_number: String,
    version: RenderVersion,
    renders: AtomicUsize,
    retry_barrier: tokio::sync::Barrier,
    uploaded: Mutex<Option<StoredBlob>>,
    grants: AtomicUsize,
}

impl DocumentRenderer for DocumentHost {
    fn version(&self) -> &RenderVersion {
        &self.version
    }

    fn render<'a>(
        &'a self,
        scope: DocumentScope<'a>,
        input: &'a RenderDocumentInput,
    ) -> PortFuture<'a, RenderedArtifact> {
        Box::pin(async move {
            assert_eq!(scope.seller, "seller-a");
            assert_eq!(input.document.number.legal_number, self.legal_number);
            assert_eq!(input.document.total.minor, 12_000);
            assert_eq!(input.profile.version, input.finalization.profile_version);
            if self.renders.fetch_add(1, Ordering::Relaxed) > 0 {
                tokio::time::timeout(Duration::from_secs(3), self.retry_barrier.wait())
                    .await
                    .map_err(|_| ProblemCode::LookupUnavailable)?;
            }
            Ok(RenderedArtifact {
                content_type: "application/pdf".into(),
                bytes: BYTES.into(),
            })
        })
    }
}

impl DocumentStorage for DocumentHost {
    fn store<'a>(
        &'a self,
        scope: DocumentScope<'a>,
        blob: &'a StoredBlob,
        bytes: &'a [u8],
    ) -> PortFuture<'a, ()> {
        Box::pin(async move {
            assert_eq!(scope.tenant, super::support::TENANT);
            assert_eq!(scope.environment, "test");
            assert_eq!(blob.output_digest, DIGEST);
            assert_eq!(bytes, BYTES);
            let mut uploaded = self
                .uploaded
                .lock()
                .map_err(|_| ProblemCode::LookupUnavailable)?;
            if let Some(first) = uploaded.as_ref() {
                assert_eq!(first, blob);
            } else {
                *uploaded = Some(blob.clone());
                return Err(ProblemCode::LookupUnavailable.into());
            }
            Ok(())
        })
    }

    fn issue_read_grant<'a>(
        &'a self,
        scope: DocumentScope<'a>,
        blob: &'a StoredBlob,
        expiry: UtcTimestamp,
    ) -> PortFuture<'a, String> {
        Box::pin(async move {
            assert_eq!(scope.seller, "seller-a");
            assert_eq!(blob.output_digest, DIGEST);
            self.grants.fetch_add(1, Ordering::Relaxed);
            Ok(format!(
                "https://storage.local/read/{}?expires={expiry}",
                blob.blob_ref
            ))
        })
    }
}

impl TaxSnapshotPort for DocumentHost {
    fn resolve<'a>(
        &'a self,
        _: DocumentScope<'a>,
        input: &'a RenderDocumentInput,
    ) -> PortFuture<'a, JsonObject> {
        Box::pin(async move { Ok(input.finalization.tax_snapshot.clone()) })
    }
}

impl DocumentDelivery for DocumentHost {
    fn channel(&self) -> &str {
        "document-delivery"
    }
}

struct Webhook<'a>(&'a billium_documents::DeliveryAttempt);

impl EventPublisher for Webhook<'_> {
    async fn publish(&self, destination: &str, delivery: &Delivery) -> Result<(), ProblemCode> {
        assert_eq!(destination, self.0.channel);
        assert_eq!(
            delivery.event_type.as_deref(),
            Some("documents.delivery.queued.v1")
        );
        assert_eq!(
            JsonObject::parse(delivery.bytes.as_bytes())?
                .decode::<billium_documents::DeliveryAttempt>()?,
            *self.0
        );
        match delivery.attempt {
            1 => Err(ProblemCode::LookupUnavailable),
            2 => Ok(()),
            _ => Err(ProblemCode::ObservationConflict),
        }
    }
}

pub(super) async fn smoke(
    store: &PgStore,
    restart: &PgStore,
    ctx: &FinancialContext,
    at: UtcTimestamp,
    legal: &LegalDocument,
) -> Result<(), Box<dyn Error>> {
    let renderer = RenderVersion {
        name: "in-memory-pdf".into(),
        version: "1.0.0".into(),
        digest: DIGEST.into(),
    };
    let template = RenderVersion {
        name: "default".into(),
        version: "1.0".into(),
        digest: DIGEST.into(),
    };
    let host = Arc::new(DocumentHost {
        legal_number: legal.number.legal_number.clone(),
        version: renderer.clone(),
        renders: AtomicUsize::new(0),
        retry_barrier: tokio::sync::Barrier::new(2),
        uploaded: Mutex::default(),
        grants: AtomicUsize::new(0),
    });
    let adapter = |store: &PgStore| {
        PgDocumentRendering::new(
            store.clone(),
            host.clone(),
            host.clone(),
            host.clone(),
            host.clone(),
        )
    };
    let request = RequestRender {
        legal_document_ref: legal.legal_document_ref.clone(),
        template,
        renderer,
        locale: "en-US".into(),
    };
    let render = |n| -> Result<_, Box<dyn Error>> {
        Ok(RenderDocument {
            request: command(n, at, request.clone())?,
            completion_id: super::id(n + 1)?,
        })
    };
    let docs = adapter(store);
    assert_eq!(
        docs.dispatch(ctx, "rreq-read", render(198)?)
            .await
            .err()
            .map(|p| p.code()),
        Some(ProblemCode::LookupUnavailable)
    );
    let mut tx = store.begin_read(&ctx.scope).await?;
    let partial: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM billium_document_render_request),
                (SELECT count(*) FROM billium_document_render_blob)",
    )
    .fetch_one(tx.conn())
    .await?;
    tx.commit().await?;
    assert_eq!(partial, (1, 0));
    billium_testkit::TestPg19::shared()?.restart()?;
    let recovered = adapter(restart);
    let (a, b) = tokio::join!(
        docs.dispatch(ctx, "rreq-read", render(200)?),
        recovered.dispatch(ctx, "equivalent", render(204)?),
    );
    let first = a.map_err(|p| p.title)?;
    assert_eq!(b.map_err(|p| p.title)?, first);
    assert_eq!(first.blob.byte_size.get(), 16);
    assert_eq!(first.blob.output_digest, DIGEST);
    assert_eq!(
        docs.dispatch(ctx, "rreq-read", render(202)?)
            .await
            .map_err(|p| p.title)?,
        first
    );
    assert_eq!(
        docs.dispatch(ctx, "equivalent", render(204)?)
            .await
            .map_err(|p| p.title)?,
        first
    );
    assert_eq!(host.renders.load(Ordering::Relaxed), 3);
    assert_eq!(
        host.uploaded.lock().map_err(|_| "upload lock")?.as_ref(),
        Some(&first.blob)
    );

    let query = || ReadRender {
        selector: RenderSelector {
            document_ref: legal.legal_document_ref.clone(),
            template_id: "default".into(),
            locale: "en-US".into(),
            ttl_seconds: DecimalId::new(60).ok(),
            render_request_ref: None,
        },
        at,
    };
    let read = docs
        .execute(&ctx.scope, query())
        .await
        .map_err(|p| p.title)?
        .ok_or("missing ready render")?;
    assert_eq!(read.render, first);
    assert_eq!(
        read.expires_at.inner(),
        "2026-12-01T10:01:00Z".parse::<UtcTimestamp>()?.inner()
    );
    assert!(read.temporary_url.contains(first.blob.blob_ref.as_str()));
    for scope in super::isolation::foreign_scopes(&ctx.scope)? {
        assert!(
            docs.execute(&scope, query())
                .await
                .map_err(|p| p.title)?
                .is_none()
        );
    }
    let mut invalid_ttl = query();
    invalid_ttl.selector.ttl_seconds = Some(DecimalId::new(901)?);
    assert_eq!(
        docs.execute(&ctx.scope, invalid_ttl)
            .await
            .err()
            .map(|p| p.code()),
        Some(ProblemCode::ValidationInvalid)
    );
    assert_eq!(host.grants.load(Ordering::Relaxed), 1);

    let attempt = |n| {
        command(
            n,
            at,
            RecordDocumentDeliveryAttempt {
                render_request_ref: first.render_request_ref.clone(),
            },
        )
    };
    let queued = super::smoke(docs.dispatch(ctx, "attempt-key", attempt(210)?))
        .await?
        .map_err(|p| p.title)?;
    assert_eq!(
        docs.dispatch(ctx, "attempt-key", attempt(211)?)
            .await
            .map_err(|p| p.title)?,
        queued
    );
    assert_eq!(queued.render, first);

    let mut tx = store.begin_read(&ctx.scope).await?;
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM billium_document_render_request),
                (SELECT count(*) FROM billium_document_render_blob),
                (SELECT count(*) FROM billium_document_delivery),
                (SELECT count(*) FROM billium_outbox_delivery d
                 JOIN billium_outbox_event e ON e.id=d.message_id
                 JOIN billium_idempotency_receipt r ON r.id=e.receipt_id
                 WHERE e.type='documents.delivery.queued.v1' AND d.destination_ref=$1 AND r.id=$2)",
    )
    .bind(&queued.channel)
    .bind(super::id(210)?.as_str())
    .fetch_one(tx.conn())
    .await?;
    assert_eq!(counts, (1, 1, 1, 1));
    tx.commit().await?;

    let publisher = Webhook(&queued);
    for (n, current, expected) in [
        (1, "2099-01-01T00:00:00Z", (1, 0, 1)),
        (2, "2099-01-01T00:00:01Z", (1, 1, 0)),
        (3, "2099-01-01T00:00:02Z", (0, 0, 0)),
    ] {
        let now = current.parse()?;
        let relay = PgRelay::new(
            if n == 1 { store } else { restart }.clone(),
            queued.channel.clone(),
            30,
            1,
            3,
        )?;
        let token = super::entity("lse", n)?;
        let poll = relay.relay(
            &ctx.scope,
            &token,
            DeliveryLane::Event,
            1,
            || now,
            &publisher,
        );
        let totals = if n == 2 {
            let competing = PgRelay::new(store.clone(), queued.channel.clone(), 30, 1, 3)?;
            let other = super::entity("lse", 4)?;
            let (a, b) = tokio::join!(
                poll,
                competing.relay(
                    &ctx.scope,
                    &other,
                    DeliveryLane::Event,
                    1,
                    || now,
                    &publisher
                )
            );
            let (a, b) = (a.map_err(|p| p.title)?, b.map_err(|p| p.title)?);
            (
                a.claimed + b.claimed,
                a.delivered + b.delivered,
                a.failed + b.failed,
            )
        } else {
            let report = poll.await.map_err(|p| p.title)?;
            (report.claimed, report.delivered, report.failed)
        };
        assert_eq!(totals, expected);
        let mut tx = restart.begin_read(&ctx.scope).await?;
        let state: (String, i64) = sqlx::query_as(
            "SELECT status,attempts::bigint FROM billium_outbox_delivery WHERE destination_ref=$1",
        )
        .bind(&queued.channel)
        .fetch_one(tx.conn())
        .await?;
        tx.commit().await?;
        let expected = if n == 1 {
            ("pending", 1)
        } else {
            ("delivered", 2)
        };
        assert_eq!((state.0.as_str(), state.1), expected);
    }
    let reread = billium_store_pg::PgDocuments::new(restart.clone())
        .execute(
            &ctx.scope,
            billium_documents::ReadLegalDocument(legal.legal_document_ref.clone()),
        )
        .await
        .map_err(|p| p.title)?;
    assert_eq!(reread.as_ref(), Some(legal));
    let mut conflicting = render(220)?;
    conflicting.request.input.locale = "ru-RU".into();
    assert_eq!(
        docs.dispatch(ctx, "rreq-read", conflicting)
            .await
            .err()
            .map(|p| p.code()),
        Some(ProblemCode::IdempotencyConflict),
    );
    Ok(())
}
