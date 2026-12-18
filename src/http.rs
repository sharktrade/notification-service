
use crate::{Dispatcher, Notification};
use axum::extract::{Json, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::Router;
use std::net::SocketAddr;
use std::sync::Arc;

/// Lance le service HTTP : `POST /notify` avec un JSON `Notification`.
pub async fn serve(dispatcher: Arc<Dispatcher>, addr: SocketAddr) {
    let app = Router::new()
        .route("/notify", post(notify))
        .with_state(dispatcher);
    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind");
    axum::serve(listener, app).await.expect("serve");
}

async fn notify(
    State(d): State<Arc<Dispatcher>>,
    Json(n): Json<Notification>,
) -> Result<impl IntoResponse, (StatusCode, String)> {
    d.dispatch(&n)
        .await
        .map(|r| (StatusCode::OK, serde_json::to_string(&r).unwrap()))
        .map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))
}
