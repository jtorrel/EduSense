//! Pages étudiant : scan du QR code, déclaration, historique.

use askama::Template;
use axum::extract::{Path, Query, State as AxState};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use axum_extra::extract::cookie::{Key, PrivateCookieJar};
use chrono::{DateTime, Utc};
use serde::Deserialize;

use crate::auth::{current_user, CurrentUser};
use crate::db::{self, Declared, Trace};
use crate::domain::{self, State, Window};
use crate::qfq::{Activity, QfqError};
use crate::web::{
    check_csrf, clear_scan, device_id, ensure_device, flash_text, fmt_activity_when,
    fmt_time, fresh_scan, render, render_status, set_scan, today_paris, AppError, AppResult,
    AppState, Badge, Client, Nav, ScanProof,
};

const NOT_STUDENT: &str = "Votre compte n'est pas rattaché à un dossier étudiant dans l'ERP : vous ne pouvez pas vous déclarer présent. Contactez la scolarité si c'est une erreur.";
const PLANNING_DOWN: &str = "Le planning est momentanément indisponible. Réessayez dans quelques instants.";
const OFF_NETWORK: &str = "Connectez-vous au Wi-Fi de l'école (avec votre compte de l'école) pour vous déclarer présent, puis scannez de nouveau le QR code.";

#[derive(Deserialize)]
pub struct FlashQuery {
    msg: Option<String>,
}

fn page(code: StatusCode, title: &'static str, message: &str) -> AppError {
    AppError::Page(code, title, message.to_string())
}

/// Heure retenue pour une activité : celle du scan si la déclaration était déjà ouverte à ce
/// moment-là, sinon maintenant (scan un peu trop tôt, confirmé après l'ouverture).
fn decision_time(a: &Activity, scan_at: DateTime<Utc>, now: DateTime<Utc>, opening: i64) -> DateTime<Utc> {
    if domain::window(scan_at, a.start, a.end, opening) == Window::Open { scan_at } else { now }
}

// ---------------------------------------------------------------- accueil

#[derive(Template)]
#[template(path = "login.html")]
struct LoginPage {
    nav: Option<Nav>,
    domain: String,
    scanned: bool,
    dev_login: bool,
}

#[derive(Template)]
#[template(path = "scan_needed.html")]
struct ScanNeededPage {
    nav: Option<Nav>,
}

pub struct OpenActivity {
    pub key: String,
    pub label: String,
    pub module: String,
    pub when: String,
    /// Déjà une ligne : état et heure.
    pub done: Option<(Badge, String)>,
    /// État que donnerait une déclaration maintenant.
    pub expected: Badge,
}

pub struct LaterActivity {
    pub label: String,
    pub when: String,
    pub opens_at: String,
}

#[derive(Template)]
#[template(path = "declare.html")]
struct DeclarePage {
    nav: Option<Nav>,
    blocking: Option<&'static str>,
    open: Vec<OpenActivity>,
    later: Vec<LaterActivity>,
    scanned_at: String,
}

pub async fn home(
    AxState(state): AxState<AppState>,
    jar: PrivateCookieJar<Key>,
    client: Client,
) -> AppResult<Response> {
    let now = Utc::now();
    let scan = fresh_scan(&state, &jar, now);
    let Some(user) = current_user(&state, &jar).await? else {
        return render(&LoginPage {
            nav: None,
            domain: state.config.allowed_domain.clone(),
            scanned: scan.is_some(),
            dev_login: state.config.dev_login,
        });
    };
    let Some(scan) = scan else {
        if user.role.is_admin() {
            return Ok(Redirect::to("/admin/activites").into_response());
        }
        return render(&ScanNeededPage { nav: Nav::of(&user) });
    };
    if !client.in_school(&state.config) {
        return Err(page(StatusCode::FORBIDDEN, "Hors du réseau de l'école", OFF_NETWORK));
    }
    declare_page(&state, &user, scan, now).await
}

async fn declare_page(
    state: &AppState,
    user: &CurrentUser,
    scan: ScanProof,
    now: DateTime<Utc>,
) -> AppResult<Response> {
    let scan_at = DateTime::from_timestamp(scan.at, 0).unwrap_or(now);
    let opening = state.config.opening_minutes;
    let today = today_paris();
    let mut view = DeclarePage {
        nav: Nav::of(user),
        blocking: None,
        open: vec![],
        later: vec![],
        scanned_at: fmt_time(scan_at),
    };
    let activities = match state.qfq.student_activities(&user.email, today, today).await {
        Ok((_, list)) => list,
        Err(QfqError::NotFound) => {
            view.blocking = Some(NOT_STUDENT);
            return render(&view);
        }
        Err(QfqError::Unavailable(e)) => {
            tracing::error!("{e}");
            view.blocking = Some(PLANNING_DOWN);
            return render(&view);
        }
    };
    let keys: Vec<(String, i32)> = activities.iter().map(|a| (a.source.clone(), a.id)).collect();
    let done = db::states_for_student(&state.pool, &user.email, &keys).await?;

    let mut sorted = activities;
    sorted.sort_by_key(|a| (a.start, a.id));
    for a in sorted {
        let at = decision_time(&a, scan_at, now, opening);
        match domain::window(at, a.start, a.end, opening) {
            Window::Open => view.open.push(OpenActivity {
                key: a.key(),
                label: a.label.clone(),
                module: a.module.clone().filter(|m| *m != a.label).unwrap_or_default(),
                when: fmt_activity_when(a.start, a.end, a.end_estimated),
                done: done.get(&a.key()).map(|(s, t)| {
                    (Badge::of(Some(*s)), t.map(fmt_time).unwrap_or_default())
                }),
                expected: Badge::of(Some(domain::state_for_declaration(at, a.start, state.config.tolerance_seconds))),
            }),
            Window::TooEarly => view.later.push(LaterActivity {
                label: a.label.clone(),
                when: fmt_activity_when(a.start, a.end, a.end_estimated),
                opens_at: fmt_time(a.start - chrono::Duration::minutes(opening)),
            }),
            Window::Closed => {}
        }
    }
    render(&view)
}

// ---------------------------------------------------------------- scan du QR code

/// `/d/{code}` : ouvert par l'appareil photo du téléphone.
pub async fn scan(
    AxState(state): AxState<AppState>,
    jar: PrivateCookieJar<Key>,
    client: Client,
    Path(code): Path<String>,
) -> AppResult<Response> {
    let now = Utc::now();
    let user = current_user(&state, &jar).await?;
    let email = user.as_ref().map(|u| u.email.as_str());
    let mut trace = Trace {
        email,
        activity: None,
        outcome: "scan",
        ip: client.ip_text(),
        user_agent: client.user_agent.as_deref(),
        device_id: None,
        device_new: false,
        code: Some(&code),
    };
    let known_device = device_id(&jar);
    trace.device_id = known_device.as_deref();

    if !client.in_school(&state.config) {
        trace.outcome = "hors_reseau";
        db::insert_trace(&state.pool, &trace).await;
        return Err(page(StatusCode::FORBIDDEN, "Hors du réseau de l'école", OFF_NETWORK));
    }
    let c = &state.config;
    if !domain::qr_code_valid(&c.qr_secret, c.qr_period_seconds, now.timestamp(), &code) {
        trace.outcome = "code_expire";
        db::insert_trace(&state.pool, &trace).await;
        return Err(page(
            StatusCode::BAD_REQUEST,
            "QR code expiré",
            "Ce QR code n'est plus valable. Scannez celui qui est affiché en ce moment sur un écran de l'école.",
        ));
    }
    let (jar, device, new_device) = ensure_device(&state, jar);
    trace.device_id = Some(&device);
    trace.device_new = new_device;
    db::insert_trace(&state.pool, &trace).await;
    let jar = set_scan(&state, jar, ScanProof { at: now.timestamp(), new_device });
    Ok((jar, Redirect::to("/")).into_response())
}

// ---------------------------------------------------------------- déclaration

#[derive(Deserialize)]
pub struct DeclareForm {
    #[serde(default)]
    csrf: String,
    #[serde(default)]
    activity: String,
}

pub async fn declare(
    AxState(state): AxState<AppState>,
    user: CurrentUser,
    jar: PrivateCookieJar<Key>,
    client: Client,
    Form(f): Form<DeclareForm>,
) -> AppResult<Response> {
    check_csrf(&user, &f.csrf)?;
    let now = Utc::now();
    let device = device_id(&jar);
    let parsed = parse_key(&f.activity);
    let mut trace = Trace {
        email: Some(&user.email),
        activity: parsed.as_ref().map(|(s, id)| (s.as_str(), *id)),
        outcome: "ok",
        ip: client.ip_text(),
        user_agent: client.user_agent.as_deref(),
        device_id: device.as_deref(),
        device_new: false,
        code: None,
    };
    macro_rules! refuse {
        ($outcome:expr, $code:expr, $title:expr, $msg:expr) => {{
            trace.outcome = $outcome;
            db::insert_trace(&state.pool, &trace).await;
            return Err(page($code, $title, &$msg));
        }};
    }

    if !client.in_school(&state.config) {
        refuse!("hors_reseau", StatusCode::FORBIDDEN, "Hors du réseau de l'école", OFF_NETWORK);
    }
    let (Some(scan), Some(device)) = (fresh_scan(&state, &jar, now), device.clone()) else {
        refuse!(
            "scan_absent",
            StatusCode::BAD_REQUEST,
            "Scannez le QR code",
            format!(
                "Pour vous déclarer présent, scannez le QR code affiché sur un écran de l'école, puis confirmez dans les {} minutes.",
                state.config.scan_validity_minutes
            )
        );
    };
    trace.device_new = scan.new_device;
    let Some((source, id)) = parsed.clone() else {
        refuse!("pas_au_planning", StatusCode::BAD_REQUEST, "Activité inconnue", "Choisissez une activité dans la liste.");
    };

    let today = today_paris();
    let (student, activities) = match state.qfq.student_activities(&user.email, today, today).await {
        Ok(r) => r,
        Err(QfqError::NotFound) => refuse!("pas_etudiant", StatusCode::FORBIDDEN, "Compte non étudiant", NOT_STUDENT),
        Err(QfqError::Unavailable(e)) => {
            tracing::error!("{e}");
            refuse!("planning_indisponible", StatusCode::SERVICE_UNAVAILABLE, "Planning indisponible", PLANNING_DOWN);
        }
    };
    // L'activité doit faire partie du planning de l'étudiant, revérifié ici (le formulaire n'est pas cru).
    let Some(a) = activities.into_iter().find(|a| a.source == source && a.id == id) else {
        refuse!("pas_au_planning", StatusCode::BAD_REQUEST, "Activité hors de votre planning", "Cette activité ne fait pas partie de votre planning du jour.");
    };
    let scan_at = DateTime::from_timestamp(scan.at, 0).unwrap_or(now);
    let opening = state.config.opening_minutes;
    let at = decision_time(&a, scan_at, now, opening);
    match domain::window(at, a.start, a.end, opening) {
        Window::Open => {}
        Window::TooEarly => refuse!(
            "trop_tot",
            StatusCode::BAD_REQUEST,
            "Trop tôt",
            format!(
                "La déclaration ouvre à {} ({opening} minutes avant le début). Scannez de nouveau le QR code à ce moment-là.",
                fmt_time(a.start - chrono::Duration::minutes(opening))
            )
        ),
        Window::Closed => refuse!("trop_tard", StatusCode::BAD_REQUEST, "Trop tard", "Cette activité est terminée : il n'est plus possible de se déclarer. Adressez-vous à la scolarité."),
    }
    let st = domain::state_for_declaration(at, a.start, state.config.tolerance_seconds);
    match db::declare(&state.pool, &a, &student, &user.email, st, at, now, &device).await? {
        Declared::Ok => {
            db::insert_trace(&state.pool, &trace).await;
            tracing::info!("présence {} : {} ({})", a.key(), st.as_str(), mask(&user.email));
            Ok((clear_scan(jar), Redirect::to("/historique?msg=declared")).into_response())
        }
        Declared::Already => refuse!("deja_declare", StatusCode::CONFLICT, "Déjà enregistré", "Votre présence à cette activité est déjà enregistrée (voir « Mes présences »)."),
        Declared::DeviceUsed => refuse!("appareil_deja_utilise", StatusCode::CONFLICT, "Appareil déjà utilisé", "Cet appareil a déjà servi à déclarer un autre étudiant pour cette activité. Chacun se déclare avec son propre appareil ; en cas de problème, adressez-vous à la scolarité."),
        Declared::SheetDeleted => refuse!("feuille_supprimee", StatusCode::GONE, "Feuille fermée", "La feuille de présence de cette activité a été fermée par la scolarité."),
    }
}

fn parse_key(raw: &str) -> Option<(String, i32)> {
    let (s, id) = raw.split_once(':')?;
    let s = match s {
        "seance" | "prestation" => s.to_string(),
        _ => return None,
    };
    Some((s, id.parse().ok()?))
}

/// Email masqué pour les journaux : p***@domaine.
pub fn mask(email: &str) -> String {
    match email.split_once('@') {
        Some((l, d)) => format!("{}***@{d}", l.chars().next().unwrap_or('?')),
        None => "***".into(),
    }
}

// ---------------------------------------------------------------- historique

pub struct HistoryView {
    pub label: String,
    pub when: String,
    pub badge: Badge,
    pub declared: String,
    pub comment: String,
}

#[derive(Template)]
#[template(path = "history.html")]
struct HistoryPage {
    nav: Option<Nav>,
    flash: Option<&'static str>,
    rows: Vec<HistoryView>,
    totals: Vec<(Badge, usize)>,
}

pub async fn history(
    AxState(state): AxState<AppState>,
    user: CurrentUser,
    Query(q): Query<FlashQuery>,
) -> AppResult<Response> {
    let rows = db::history_for_student(&state.pool, &user.email, false, None).await?;
    let views: Vec<HistoryView> = rows
        .iter()
        .map(|r| {
            let st = State::parse(&r.state);
            HistoryView {
                label: r.label.clone(),
                when: fmt_activity_when(r.start_at, r.end_at, r.end_estimated),
                badge: Badge::of(st),
                declared: r.declared_at.map(fmt_time).unwrap_or_default(),
                // L'étudiant voit le commentaire d'une absence justifiée, pas les pièces jointes.
                comment: if st == Some(State::AbsenceJustifiee) { r.comment.clone().unwrap_or_default() } else { String::new() },
            }
        })
        .collect();
    let totals = State::ALL
        .iter()
        .map(|s| (Badge::of(Some(*s)), rows.iter().filter(|r| r.state == s.as_str()).count()))
        .collect();
    render_status(StatusCode::OK, &HistoryPage {
        nav: Nav::of(&user),
        flash: flash_text(q.msg.as_deref()),
        rows: views,
        totals,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cles() {
        assert_eq!(parse_key("seance:12"), Some(("seance".into(), 12)));
        assert_eq!(parse_key("prestation:-3"), Some(("prestation".into(), -3)));
        assert_eq!(parse_key("autre:1"), None);
        assert_eq!(parse_key("seance:"), None);
        assert_eq!(parse_key("seance"), None);
        assert_eq!(mask("pierre.nom@normandiewebschool.fr"), "p***@normandiewebschool.fr");
    }
}
