use crate::application::Composition;
use axum::{
    Router,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use billium_core::{ProblemCode, ProblemDetails};
use billium_store_pg::{CheckServerAdmission, FinancialContext, PgStore, SemanticQuery};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{net::TcpListener, sync::watch};

#[derive(Clone)]
pub(crate) struct Readiness {
    pub store: PgStore,
    pub context: FinancialContext,
    pub composition: Composition,
    pub drain: watch::Receiver<bool>,
    pub wakeup_healthy: Arc<AtomicBool>,
}

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(30);

impl Readiness {
    pub(crate) async fn check_store(&self) -> Result<(), ProblemDetails> {
        self.store
            .execute(
                &self.context,
                CheckServerAdmission(self.composition.modules.clone()),
            )
            .await
    }

    async fn diagnostic(&self) -> &'static str {
        if *self.drain.borrow() {
            return "billium.server.draining";
        }
        match tokio::time::timeout(PROBE_TIMEOUT, self.check_store()).await {
            Err(_) => return "billium.server.database_unavailable",
            Ok(Err(problem)) => {
                return match problem.code() {
                    ProblemCode::AuthDenied => "billium.server.database_role_invalid",
                    ProblemCode::ModuleUnavailable => "billium.server.modules_not_accepting",
                    ProblemCode::RecoveryRequired | ProblemCode::InstallationQuarantined => {
                        "billium.server.session_quarantined"
                    }
                    _ => "billium.server.database_unavailable",
                };
            }
            Ok(Ok(())) => {}
        }
        self.runtime_diagnostic()
    }

    fn runtime_diagnostic(&self) -> &'static str {
        if *self.drain.borrow() {
            "billium.server.draining"
        } else if self.composition.accounting_wakeup && !self.wakeup_healthy.load(Ordering::Acquire)
        {
            "billium.server.accounting_wakeup_unavailable"
        } else if self.composition.remote() {
            "billium.server.outgoing_disabled"
        } else {
            READY
        }
    }
}

const READY: &str = "billium.server.readiness";

pub(crate) fn routes(app: Router, readiness: Readiness) -> Router {
    app.layer(middleware::from_fn_with_state(
        readiness.clone(),
        signed_ready,
    ))
    .merge(
        Router::new()
            .route(
                "/health/live",
                get(|| async { (StatusCode::OK, [(header::CACHE_CONTROL, "no-store")]) }),
            )
            .route("/health/ready", get(ready))
            .with_state(readiness),
    )
}

// Let the existing endpoint verify the request signature and preserve its wire response.
async fn signed_ready(State(state): State<Readiness>, req: Request, next: Next) -> Response {
    if req.uri().path() != "/billium/ready" {
        return next.run(req).await;
    }
    let result = tokio::time::timeout(PROBE_TIMEOUT, next.run(req)).await;
    if let Ok(response) = result
        && (response.status() != StatusCode::OK || state.diagnostic().await == READY)
    {
        return response;
    }
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::CACHE_CONTROL, "no-store")],
    )
        .into_response()
}

async fn ready(State(state): State<Readiness>) -> impl IntoResponse {
    let code = state.diagnostic().await;
    let status = if code == READY {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        [
            (header::CACHE_CONTROL.as_str(), "no-store"),
            ("x-billium-readiness", code),
        ],
    )
}

pub(crate) async fn serve(
    listener: TcpListener,
    app: Router,
    pool: sqlx::PgPool,
    drain: watch::Sender<bool>,
    mut workers: tokio::task::JoinSet<()>,
) -> io::Result<()> {
    #[cfg(unix)]
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    #[cfg(unix)]
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;

    println!("{}", listener.local_addr()?);
    let mut draining = drain.subscribe();
    let mut grace = draining.clone();
    let server = axum::serve(listener, app).with_graceful_shutdown(async move {
        let _ = grace.wait_for(|requested| *requested).await;
    });
    let server = std::future::IntoFuture::into_future(server);
    tokio::pin!(server);

    let mut worker_failed = false;
    let result = tokio::select! {
        result = &mut server => Some(result),
        _ = async {
            #[cfg(unix)]
            tokio::select! {
                _ = terminate.recv() => {},
                _ = interrupt.recv() => {},
            }
            #[cfg(not(unix))]
            let _ = tokio::signal::ctrl_c().await;
        } => None,
        _ = draining.wait_for(|requested| *requested) => None,
        _ = workers.join_next(), if !workers.is_empty() => {
            worker_failed = true;
            None
        }
    };
    drain.send_replace(true);
    tokio::time::timeout(DRAIN_TIMEOUT, async {
        let result = match result {
            Some(result) => result,
            None => (&mut server).await,
        };
        while let Some(join) = workers.join_next().await {
            worker_failed |= join.is_err();
        }
        pool.close().await;
        if worker_failed {
            return Err(io::Error::other("billium.server.worker_stopped"));
        }
        result
    })
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "billium.server.drain_timeout"))?
}
