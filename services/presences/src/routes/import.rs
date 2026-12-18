//! Page superadmin « Import » : reprise unique de l'ancien pointage (spec § 11).
//!
//! On dépose l'export CSV de `auto-pointage`.`Pointages`. La page lit le planning de la période
//! auprès de qui-fait-quoi, construit le plan (`crate::import`), puis affiche un rapport.
//! Rien n'est écrit tant que la case « Simulation » est cochée.

use std::time::Duration as StdDuration;

use askama::Template;
use axum::extract::{Multipart, State as AxState};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use chrono_tz::Europe::Paris;

use crate::auth::SuperadminUser;
use crate::db;
use crate::import::{self, half_day, Plan};
use crate::qfq::QfqError;
use crate::web::{check_csrf, day_bounds, fmt_datetime, render, today_paris, AppError, AppResult, AppState, Nav};

/// Taille maximale du fichier déposé.
pub const MAX_CSV_BYTES: usize = 20 * 1024 * 1024;
/// Début de l'année universitaire importée (décision du 18/12/2026).
const DEFAULT_FROM: &str = "2026-09-01";
/// Pointages non rattachés affichés dans le rapport.
const MAX_UNMATCHED_SHOWN: usize = 500;

#[derive(Template)]
#[template(path = "admin_import.html")]
struct ImportPage {
    nav: Option<Nav>,
    du: String,
    before: String,
    report: Option<Report>,
    error: Option<String>,
}

pub struct UnmatchedView {
    pub when: String,
    pub email: String,
    pub state: &'static str,
    pub reason: &'static str,
}

pub struct Report {
    pub applied: bool,
    pub only_used: bool,
    pub file_errors: Vec<String>,
    pub stats: import::Stats,
    /// Même calcul avec l'autre réglage de l'option « cours utilisés », pour comparer.
    pub other_sheets: usize,
    pub other_absences: i64,
    pub unmatched_total: usize,
    pub unmatched: Vec<UnmatchedView>,
    pub created: usize,
    pub skipped_on_write: usize,
    pub period: String,
}

fn old_state_label(code: i32) -> &'static str {
    match code {
        0 => "Absent",
        1 => "Absence justifiée",
        2 => "Retard",
        3 => "Présent",
        4 => "Visio",
        5 => "Visio retard",
        _ => "?",
    }
}

fn page(
    user: &crate::auth::CurrentUser,
    du: String,
    before: DateTime<Utc>,
    report: Option<Report>,
    error: Option<String>,
) -> AppResult<Response> {
    let has_error = error.is_some();
    let mut resp = render(&ImportPage { nav: Nav::of(user), du, before: fmt_datetime(before), report, error })?;
    if has_error {
        *resp.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(resp)
}

pub async fn form(AxState(state): AxState<AppState>, SuperadminUser(user): SuperadminUser) -> AppResult<Response> {
    let since = db::in_service_since(&state.pool).await?;
    page(&user, DEFAULT_FROM.into(), since, None, None)
}

struct ImportForm {
    csrf: String,
    du: String,
    simulation: bool,
    all_courses: bool,
    file: Vec<u8>,
}

async fn read_form(mut mp: Multipart) -> AppResult<ImportForm> {
    let mut f = ImportForm { csrf: String::new(), du: DEFAULT_FROM.into(), simulation: false, all_courses: false, file: vec![] };
    while let Some(field) = mp
        .next_field()
        .await
        .map_err(|_| AppError::BadRequest(format!("Fichier trop gros ({} Mo au plus).", MAX_CSV_BYTES / (1024 * 1024))))?
    {
        let name = field.name().unwrap_or_default().to_string();
        if name == "file" {
            f.file = field.bytes().await.map_err(|_| AppError::BadRequest("Fichier illisible.".into()))?.to_vec();
            continue;
        }
        let v = field.text().await.map_err(|_| AppError::BadRequest("Formulaire illisible.".into()))?;
        match name.as_str() {
            "csrf" => f.csrf = v,
            "du" => f.du = v,
            "simulation" => f.simulation = v == "1",
            "tous_les_cours" => f.all_courses = v == "1",
            _ => {}
        }
    }
    Ok(f)
}

pub async fn run(AxState(state): AxState<AppState>, SuperadminUser(user): SuperadminUser, mp: Multipart) -> AppResult<Response> {
    let f = read_form(mp).await?;
    check_csrf(&user, &f.csrf)?;
    let du_text = f.du.trim().to_string();
    // Période : du début demandé jusqu'à la mise en service de presences (exclue).
    let before = db::in_service_since(&state.pool).await?;
    let fail = |msg: String| page(&user, du_text.clone(), before, None, Some(msg));

    let Ok(du) = NaiveDate::parse_from_str(&du_text, "%Y-%m-%d") else {
        return fail("Date de début invalide.".into());
    };
    if f.file.is_empty() {
        return fail("Choisissez le fichier CSV exporté depuis phpMyAdmin.".into());
    }
    let (pointages, row_errors) = match import::parse_csv(&f.file) {
        Ok(r) => r,
        Err(e) => return fail(format!("Fichier refusé : {e}.")),
    };

    let (from, _) = day_bounds(du);
    if from >= before {
        return fail(format!(
            "Rien à importer : presences est en service depuis le {}, avant la date de début choisie.",
            fmt_datetime(before)
        ));
    }
    let last_day = before.with_timezone(&Paris).date_naive().min(today_paris());

    // Planning de la période, par semaines (limite de qui-fait-quoi : 7 jours par appel).
    let mut activities = vec![];
    let mut d = du;
    while d <= last_day {
        let end = (d + Duration::days(6)).min(last_day);
        match state.qfq.activities_with_timeout(d, end, Some(StdDuration::from_secs(180))).await {
            Ok(mut list) => activities.append(&mut list),
            Err(QfqError::Unavailable(e)) => return fail(format!("Planning indisponible ({e}). Rien n'a été importé.")),
            Err(QfqError::NotFound) => return fail(format!("qui-fait-quoi a refusé la période du {d} au {end}.")),
        }
        d = end + Duration::days(1);
    }

    let existing = db::existing_sheet_keys(&state.pool, from, before).await?;
    let only_used = !f.all_courses;
    let other: Plan = import::build_plan(pointages.clone(), activities.clone(), from, before, &existing, !only_used);
    let plan: Plan = import::build_plan(pointages, activities, from, before, &existing, only_used);

    let mut created = 0;
    let mut skipped_on_write = 0;
    if !f.simulation {
        let now = Utc::now();
        for sheet in &plan.sheets {
            if db::import_sheet(&state.pool, sheet, &user.email, now).await? {
                created += 1;
            } else {
                skipped_on_write += 1;
            }
        }
        tracing::info!(
            "import de l'ancien pointage par {} : {created} feuille(s), {} ligne(s)",
            user.email,
            plan.stats.lines
        );
    }

    let unmatched = plan
        .unmatched
        .iter()
        .take(MAX_UNMATCHED_SHOWN)
        .map(|(p, reason)| {
            let (day, half) = half_day(p.created);
            UnmatchedView {
                when: format!("{} {} ({})", day.format("%d/%m/%Y"), p.created.with_timezone(&Paris).format("%H:%M"), half.label()),
                email: p.email.clone().unwrap_or_else(|| "—".into()),
                state: old_state_label(p.code),
                reason: reason.label(),
            }
        })
        .collect();
    let absences = |p: &Plan| p.stats.absence_injustifiee as i64;
    let report = Report {
        applied: !f.simulation,
        only_used,
        file_errors: row_errors.iter().map(|e| format!("ligne {} : {}", e.line, e.message)).collect(),
        other_sheets: other.stats.sheets,
        other_absences: absences(&other) - absences(&plan),
        unmatched_total: plan.unmatched.len(),
        unmatched,
        created,
        skipped_on_write,
        period: format!("du {} au {} (mise en service de presences)", du.format("%d/%m/%Y"), fmt_datetime(before)),
        stats: plan.stats,
    };
    page(&user, du_text, before, Some(report), None)
}
