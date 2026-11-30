//! QR code tournant pour les écrans de planning.

use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use qrcode::render::svg;
use qrcode::{EcLevel, QrCode};
use serde::Deserialize;

use crate::domain;
use crate::web::{AppState, Client};

/// Adresse encodée dans le QR code à l'instant `now`.
pub fn current_url(state: &AppState, now: i64) -> String {
    let c = &state.config;
    format!("{}/d/{}", c.public_base_url, domain::qr_code(&c.qr_secret, c.qr_period_seconds, now))
}

pub fn qr_svg(data: &str) -> String {
    match QrCode::with_error_correction_level(data.as_bytes(), EcLevel::M) {
        Ok(code) => code
            .render::<svg::Color>()
            .min_dimensions(320, 320)
            .quiet_zone(true)
            .build(),
        Err(e) => {
            tracing::error!("QR code impossible : {e}");
            String::new()
        }
    }
}

#[derive(Deserialize)]
pub struct ScreenQuery {
    #[serde(default)]
    cle: String,
}

/// `GET /ecran/qr.svg?cle=…` : réservé au réseau de l'école, avec la clé des écrans.
/// La clé passe dans l'adresse car une balise <img> ne peut pas envoyer d'en-tête.
pub async fn qr(State(state): State<AppState>, client: Client, Query(q): Query<ScreenQuery>) -> Response {
    if !client.in_school(&state.config) {
        return (StatusCode::FORBIDDEN, "réservé au réseau de l'école").into_response();
    }
    if !domain::constant_time_eq(q.cle.as_bytes(), state.config.screen_api_key.as_bytes()) {
        return (StatusCode::FORBIDDEN, "clé invalide").into_response();
    }
    let svg = qr_svg(&current_url(&state, Utc::now().timestamp()));
    (
        [
            (header::CONTENT_TYPE, "image/svg+xml; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        svg,
    )
        .into_response()
}
