//! État partagé, erreurs HTTP, adresse du client, cookies d'appareil et de scan, mise en forme.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use askama::Template;
use axum::extract::{ConnectInfo, FromRef, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum_extra::extract::cookie::{Key, PrivateCookieJar};
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use chrono_tz::Europe::Paris;
use serde::{Deserialize, Serialize};
use sqlx::MySqlPool;

use crate::auth::{base_cookie, random_token, CurrentUser};
use crate::config::Config;
use crate::domain::{self, State};
use crate::qfq::QfqClient;

#[derive(Clone)]
pub struct AppState {
    pub pool: MySqlPool,
    pub config: Arc<Config>,
    pub qfq: QfqClient,
    pub http: reqwest::Client,
    pub key: Key,
}

impl FromRef<AppState> for Key {
    fn from_ref(s: &AppState) -> Key {
        s.key.clone()
    }
}

// ---------------------------------------------------------------- erreurs

#[derive(Debug)]
pub enum AppError {
    NotFound,
    Forbidden,
    BadRequest(String),
    /// Page d'explication avec un code HTTP précis (hors réseau, QR expiré…).
    Page(StatusCode, &'static str, String),
    Internal(String),
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        AppError::Internal(format!("base de données : {e}"))
    }
}

impl From<askama::Error> for AppError {
    fn from(e: askama::Error) -> Self {
        AppError::Internal(format!("template : {e}"))
    }
}

#[derive(Template)]
#[template(path = "error.html")]
struct ErrorPage<'a> {
    nav: Option<Nav>,
    title: &'a str,
    message: &'a str,
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (code, title, message) = match &self {
            AppError::NotFound => (StatusCode::NOT_FOUND, "Introuvable", "Cette page n'existe pas."),
            AppError::Forbidden => (
                StatusCode::FORBIDDEN,
                "Accès refusé",
                "Vous n'avez pas les droits pour cette action.",
            ),
            AppError::BadRequest(m) => (StatusCode::BAD_REQUEST, "Requête invalide", m.as_str()),
            AppError::Page(code, title, m) => (*code, *title, m.as_str()),
            AppError::Internal(m) => {
                tracing::error!("{m}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Erreur",
                    "Une erreur est survenue. Réessayez dans un instant.",
                )
            }
        };
        let page = ErrorPage { nav: None, title, message };
        match page.render() {
            Ok(html) => (code, Html(html)).into_response(),
            Err(_) => (code, message.to_string()).into_response(),
        }
    }
}

pub type AppResult<T> = Result<T, AppError>;

pub fn render<T: Template>(t: &T) -> AppResult<Response> {
    Ok(Html(t.render()?).into_response())
}

pub fn render_status<T: Template>(code: StatusCode, t: &T) -> AppResult<Response> {
    Ok((code, Html(t.render()?)).into_response())
}

pub fn check_csrf(user: &CurrentUser, token: &str) -> AppResult<()> {
    if domain::constant_time_eq(user.csrf.as_bytes(), token.as_bytes()) {
        Ok(())
    } else {
        Err(AppError::BadRequest(
            "Le formulaire a expiré. Rechargez la page et recommencez.".into(),
        ))
    }
}

// ---------------------------------------------------------------- client

/// Adresse IP et navigateur du client.
pub struct Client {
    /// `None` si l'en-tête X-Forwarded-For est illisible.
    pub ip: Option<IpAddr>,
    pub user_agent: Option<String>,
}

impl Client {
    pub fn in_school(&self, config: &Config) -> bool {
        self.ip.is_some_and(|ip| domain::ip_allowed(ip, &config.school_networks))
    }
    pub fn ip_text(&self) -> Option<String> {
        self.ip.map(|ip| ip.to_string())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Client {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0.ip())
            .unwrap_or(IpAddr::from([0, 0, 0, 0]));
        // Plusieurs en-têtes X-Forwarded-For équivalent à une liste : seul le dernier élément compte.
        // Un en-tête illisible (non ASCII) rend l'adresse inconnue : traité comme hors réseau.
        let values: Option<Vec<&str>> = parts
            .headers
            .get_all("x-forwarded-for")
            .iter()
            .map(|v| v.to_str().ok())
            .collect();
        let ip = match values {
            None => None,
            Some(v) if v.is_empty() => domain::client_ip(None, peer),
            Some(v) => domain::client_ip(Some(&v.join(",")), peer),
        };
        let user_agent = parts
            .headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .map(String::from);
        Ok(Client { ip, user_agent })
    }
}

// ---------------------------------------------------------------- appareil et scan

const DEVICE_COOKIE: &str = "presence_appareil";
const SCAN_COOKIE: &str = "presence_scan";

/// Identifiant d'appareil (cookie chiffré, un an). Renvoie (jar, identifiant, nouveau ?).
pub fn ensure_device(
    state: &AppState,
    jar: PrivateCookieJar<Key>,
) -> (PrivateCookieJar<Key>, String, bool) {
    if let Some(id) = device_id(&jar) {
        return (jar, id, false);
    }
    let id = random_token();
    let mut c = base_cookie(state, DEVICE_COOKIE, id.clone());
    c.set_max_age(cookie::time::Duration::days(365));
    (jar.add(c), id, true)
}

pub fn device_id(jar: &PrivateCookieJar<Key>) -> Option<String> {
    jar.get(DEVICE_COOKIE)
        .map(|c| c.value().to_string())
        .filter(|v| v.len() == 64 && v.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Preuve d'un scan valide, posée par le serveur (cookie chiffré : infalsifiable).
#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub struct ScanProof {
    /// Heure du scan (timestamp Unix) : c'est l'heure retenue pour la déclaration.
    pub at: i64,
    /// L'appareil n'avait pas encore d'identifiant au moment du scan.
    pub new_device: bool,
}

pub fn set_scan(state: &AppState, jar: PrivateCookieJar<Key>, proof: ScanProof) -> PrivateCookieJar<Key> {
    let value = serde_json::to_string(&proof).unwrap_or_default();
    let mut c = base_cookie(state, SCAN_COOKIE, value);
    c.set_max_age(cookie::time::Duration::minutes(state.config.scan_validity_minutes));
    jar.add(c)
}

pub fn fresh_scan(state: &AppState, jar: &PrivateCookieJar<Key>, now: DateTime<Utc>) -> Option<ScanProof> {
    let proof: ScanProof = serde_json::from_str(jar.get(SCAN_COOKIE)?.value()).ok()?;
    domain::scan_fresh(proof.at, now.timestamp(), state.config.scan_validity_minutes).then_some(proof)
}

pub fn clear_scan(jar: PrivateCookieJar<Key>) -> PrivateCookieJar<Key> {
    jar.remove(crate::auth::removal(SCAN_COOKIE))
}

// ---------------------------------------------------------------- dates

pub fn today_paris() -> NaiveDate {
    Utc::now().with_timezone(&Paris).date_naive()
}

/// Bornes UTC d'un jour civil à Paris : [00:00, lendemain 00:00[.
pub fn day_bounds(d: NaiveDate) -> (DateTime<Utc>, DateTime<Utc>) {
    let at = |d: NaiveDate| {
        Paris
            .from_local_datetime(&d.and_hms_opt(0, 0, 0).expect("minuit"))
            .earliest()
            .expect("minuit existe à Paris")
            .with_timezone(&Utc)
    };
    (at(d), at(d.succ_opt().unwrap_or(d)))
}

pub fn parse_date(s: &Option<String>) -> Option<NaiveDate> {
    s.as_deref()
        .map(str::trim)
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
}

pub fn fmt_date(d: NaiveDate) -> String {
    d.format("%d/%m/%Y").to_string()
}

pub fn fmt_datetime(dt: DateTime<Utc>) -> String {
    dt.with_timezone(&Paris).format("%d/%m/%Y à %H:%M").to_string()
}

pub fn fmt_time(dt: DateTime<Utc>) -> String {
    dt.with_timezone(&Paris).format("%H:%M").to_string()
}

pub fn fmt_time_seconds(dt: DateTime<Utc>) -> String {
    dt.with_timezone(&Paris).format("%H:%M:%S").to_string()
}

const JOURS: [&str; 7] = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."];
const JOURS_LONGS: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];

pub fn fmt_day_long(d: NaiveDate) -> String {
    format!("{} {}", JOURS_LONGS[d.weekday().num_days_from_monday() as usize], fmt_date(d))
}

/// « lun. 23/11/2026, 09:00 – 12:30 » (« ~12:30 » si la fin est estimée),
/// ou « du 20/11/2026 09:00 au 23/11/2026 13:00 ».
pub fn fmt_activity_when(start: DateTime<Utc>, end: DateTime<Utc>, estimated: bool) -> String {
    let s = start.with_timezone(&Paris);
    let e = end.with_timezone(&Paris);
    let tilde = if estimated { "~" } else { "" };
    if e.date_naive() == s.date_naive() {
        let day = JOURS[s.weekday().num_days_from_monday() as usize];
        format!("{day} {}, {} – {tilde}{}", s.format("%d/%m/%Y"), s.format("%H:%M"), e.format("%H:%M"))
    } else {
        format!("du {} au {tilde}{}", s.format("%d/%m/%Y %H:%M"), e.format("%d/%m/%Y %H:%M"))
    }
}

// ---------------------------------------------------------------- vues

/// Barre de navigation (présente sur les pages connectées).
pub struct Nav {
    pub name: String,
    pub email: String,
    pub is_admin: bool,
    pub is_superadmin: bool,
    pub csrf: String,
}

impl Nav {
    pub fn of(u: &CurrentUser) -> Option<Nav> {
        Some(Nav {
            name: u.name.clone(),
            email: u.email.clone(),
            is_admin: u.role.is_admin(),
            is_superadmin: u.role.is_superadmin(),
            csrf: u.csrf.clone(),
        })
    }
}

/// Étiquette d'état pour les templates.
pub struct Badge {
    pub label: &'static str,
    pub class: &'static str,
}

impl Badge {
    pub fn of(s: Option<State>) -> Badge {
        match s {
            Some(s) => Badge { label: s.label(), class: s.as_str() },
            None => Badge { label: "Pas encore déclaré", class: "attente" },
        }
    }
}

/// Option d'un <select>.
pub struct Opt {
    pub value: String,
    pub label: String,
    pub selected: bool,
}

pub fn state_options(current: Option<State>) -> Vec<Opt> {
    State::ALL
        .iter()
        .map(|s| Opt { value: s.as_str().into(), label: s.short_label().into(), selected: Some(*s) == current })
        .collect()
}

/// Messages de confirmation passés en paramètre `?msg=` après une redirection.
pub fn flash_text(code: Option<&str>) -> Option<&'static str> {
    Some(match code? {
        "declared" => "Votre présence est enregistrée. Merci !",
        "changed" => "La modification est enregistrée.",
        "line_deleted" => "La ligne a été supprimée.",
        "line_restored" => "La ligne a été restaurée.",
        "sheet_deleted" => "La feuille a été supprimée.",
        "sheet_restored" => "La feuille a été restaurée.",
        "file_deleted" => "La pièce jointe a été définitivement supprimée.",
        "admin_added" => "L'admin a été ajouté.",
        "admin_exists" => "Cette personne est déjà admin.",
        "admin_removed" => "L'admin a été retiré.",
        _ => return None,
    })
}

pub fn non_empty(s: &Option<String>) -> Option<&str> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

pub fn fmt_size(bytes: u32) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} Mo", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} ko", bytes.div_ceil(1024))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn horaires() {
        assert_eq!(
            fmt_activity_when(t("2026-11-23T09:00:00+01:00"), t("2026-11-23T12:30:00+01:00"), false),
            "lun. 23/11/2026, 09:00 – 12:30"
        );
        assert_eq!(
            fmt_activity_when(t("2026-11-27T10:00:00+01:00"), t("2026-11-27T12:30:00+01:00"), true),
            "ven. 27/11/2026, 10:00 – ~12:30"
        );
        assert_eq!(
            fmt_activity_when(t("2026-11-20T09:00:00+01:00"), t("2026-11-23T13:00:00+01:00"), false),
            "du 20/11/2026 09:00 au 23/11/2026 13:00"
        );
    }

    #[test]
    fn jour_paris() {
        let (a, b) = day_bounds(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap());
        assert_eq!(a, t("2026-11-30T23:00:00Z"));
        assert_eq!(b, t("2026-12-01T23:00:00Z"));
        // Passage à l'heure d'hiver : journée de 25 h.
        let (a, b) = day_bounds(NaiveDate::from_ymd_opt(2026, 10, 25).unwrap());
        assert_eq!((b - a).num_hours(), 25);
    }

    #[test]
    fn tailles() {
        assert_eq!(fmt_size(500), "1 ko");
        assert_eq!(fmt_size(3 * 1024 * 1024 / 2), "1.5 Mo");
    }
}
