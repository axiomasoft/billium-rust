use std::{
    error::Error,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use billium_core::{DecimalId, ProblemCode, UtcTimestamp};
use billium_documents::{
    DocumentDelivery, DocumentRenderer, DocumentScope, DocumentStorage, LegalDocument, ReadRender,
    RecordDocumentDeliveryAttempt, RenderDocument, RenderDocumentInput, RenderSelector,
    RenderVersion, RenderedArtifact, RequestRender, StoredBlob, TaxSnapshotPort,
};
use billium_platform::JsonObject;
use billium_ports::{CommandBus, PortFuture, SemanticQuery};
use billium_store_pg::{FinancialContext, PgDocumentRendering, PgStore, TenantScope};

use super::command;

const BYTES: &[u8] = b"%PDF-1.4 fixture";
const DIGEST: &str = "sha256:c5c2e8be6ad0825a56ded1f1a153ceaf11dc060ab44b120a94406a08207babc2";

struct DocumentHost {
    legal_number: String,
    version: RenderVersion,
    renders: AtomicUsize,
    stores: AtomicUsize,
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
            self.renders.fetch_add(1, Ordering::Relaxed);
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
            self.stores.fetch_add(1, Ordering::Relaxed);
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

pub(super) async fn smoke(
    store: &PgStore,
    ctx: &FinancialContext,
    at: UtcTimestamp,
    legal: &LegalDocument,
    foreign: &TenantScope,
) -> Result<(), Box<dyn Error>> {
    let start = Instant::now();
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
        stores: AtomicUsize::new(0),
        grants: AtomicUsize::new(0),
    });
    let docs = PgDocumentRendering::new(
        store.clone(),
        host.clone(),
        host.clone(),
        host.clone(),
        host.clone(),
    );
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
    let first = docs
        .dispatch(ctx, "rreq-read", render(200)?)
        .await
        .map_err(|p| p.title)?;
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
    assert_eq!(host.renders.load(Ordering::Relaxed), 1);
    assert_eq!(host.stores.load(Ordering::Relaxed), 1);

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
    assert!(
        docs.execute(foreign, query())
            .await
            .map_err(|p| p.title)?
            .is_none()
    );
    let other_tenant = TenantScope::new(
        "ten_01J00000000000000000000009",
        "documents-installation",
        "seller-a",
        "test",
    )?;
    assert!(
        docs.execute(&other_tenant, query())
            .await
            .map_err(|p| p.title)?
            .is_none()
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
    let queued = docs
        .dispatch(ctx, "attempt-key", attempt(210)?)
        .await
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

    let mut conflicting = render(220)?;
    conflicting.request.input.locale = "ru-RU".into();
    assert_eq!(
        docs.dispatch(ctx, "rreq-read", conflicting)
            .await
            .err()
            .map(|p| p.code()),
        Some(ProblemCode::IdempotencyConflict),
    );
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(5),
        "render smoke took {elapsed:?}"
    );
    eprintln!("P4.2 scoped render smoke: {elapsed:?}");
    Ok(())
}
