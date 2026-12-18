//! Pages admin (scolarité) et superadmin.

use std::collections::{BTreeMap, HashMap};

use askama::Template;
use axum::extract::{Multipart, Path, Query, State as AxState};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use chrono::{DateTime, Datelike, Duration, Utc};
use chrono_tz::Europe::Paris;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::auth::{AdminUser, CurrentUser, SuperadminUser};
use crate::db::{self, ActivityRow, Changed, Counts, NewFile};
use crate::domain::{self, email_in_domain, normalize_email, State, Window};
use crate::qfq::{Activity, QfqError, Student};
use crate::routes::screen;
use crate::web::{
    check_csrf, day_bounds, flash_text, fmt_activity_when, fmt_date, fmt_datetime, fmt_day_long,
    fmt_size, fmt_time, fmt_time_seconds, non_empty, parse_date, render, state_options,
    today_paris, AppError, AppResult, AppState, Badge, Client, Nav, Opt,
};

#[derive(Deserialize, Default)]
pub struct SheetQuery {
    msg: Option<String>,
    supprimes: Option<String>,
    date: Option<String>,
    filtre: Option<String>,
}

fn show_deleted(user: &CurrentUser, q: &Option<String>) -> bool {
    user.role.is_superadmin() && q.as_deref() == Some("1")
}

fn valid_source(s: &str) -> AppResult<&'static str> {
    match s {
        "seance" => Ok("seance"),
        "prestation" => Ok("prestation"),
        _ => Err(AppError::NotFound),
    }
}

fn sheet_url(source: &str, id: i32) -> String {
    format!("/admin/activites/{source}/{id}")
}

/// Copie en base → activité (pour les écritures sur une feuille déjà connue).
fn activity_from_row(r: &ActivityRow) -> Activity {
    Activity {
        source: r.source.clone(),
        id: r.source_id,
        start: r.start_at,
        end: r.end_at,
        end_estimated: r.end_estimated,
        label: r.label.clone(),
        module: r.module.clone(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Upcoming,
    Open,
    Closing,
    Closed,
    Deleted,
}

impl Phase {
    fn label(self) -> &'static str {
        match self {
            Phase::Upcoming => "À venir",
            Phase::Open => "Déclarations ouvertes",
            Phase::Closing => "Clôture en cours",
            Phase::Closed => "Clôturée",
            Phase::Deleted => "Supprimée",
        }
    }
    fn class(self) -> &'static str {
        match self {
            Phase::Upcoming => "avenir",
            Phase::Open => "ouverte",
            Phase::Closing => "attente",
            Phase::Closed => "cloturee",
            Phase::Deleted => "deleted",
        }
    }
}

fn time_phase(state: &AppState, start: DateTime<Utc>, end: DateTime<Utc>, now: DateTime<Utc>) -> Phase {
    match domain::window(now, start, end, state.config.opening_minutes) {
        Window::TooEarly => Phase::Upcoming,
        Window::Open => Phase::Open,
        Window::Closed => Phase::Closing,
    }
}

fn phase(state: &AppState, start: DateTime<Utc>, end: DateTime<Utc>, now: DateTime<Utc>) -> &'static str {
    time_phase(state, start, end, now).label()
}

/// Un morceau de la barre de répartition.
pub struct Segment {
    pub class: &'static str,
    pub pct: String,
    pub n: i64,
    pub title: &'static str,
}

fn bar(counts: &Counts, waiting: i64) -> Vec<Segment> {
    let base = (counts.total + waiting).max(1) as f64;
    [
        ("present", counts.present, "Présents"),
        ("retard", counts.retard, "Retards"),
        ("absence_injustifiee", counts.absence_injustifiee, "Absences injustifiées"),
        ("absence_justifiee", counts.absence_justifiee, "Absences justifiées"),
        ("attente", waiting, "Pas encore déclarés"),
    ]
    .into_iter()
    .filter(|(_, n, _)| *n > 0)
    .map(|(class, n, title)| Segment { class, pct: format!("{:.2}", n as f64 * 100.0 / base), n, title })
    .collect()
}

/// Taux de présence (présents + retards) sur les lignes enregistrées, « — » sans ligne.
fn rate(counts: &Counts) -> String {
    if counts.total == 0 {
        "—".into()
    } else {
        format!("{} %", ((counts.present + counts.retard) * 100 + counts.total / 2) / counts.total)
    }
}

// ---------------------------------------------------------------- activités du jour

pub struct DayRow {
    pub url: String,
    pub label: String,
    pub module: String,
    pub start_time: String,
    pub end_time: String,
    pub phase: Phase,
    pub expected: i64,
    pub waiting: i64,
    pub counts: Counts,
    pub bar: Vec<Segment>,
    pub rate: String,
    start: DateTime<Utc>,
}

impl DayRow {
    pub fn phase_label(&self) -> &'static str {
        self.phase.label()
    }
    pub fn phase_class(&self) -> &'static str {
        self.phase.class()
    }
    pub fn deleted(&self) -> bool {
        self.phase == Phase::Deleted
    }
    pub fn open(&self) -> bool {
        self.phase == Phase::Open
    }
}

pub struct Chip {
    pub label: &'static str,
    pub url: String,
    pub n: usize,
    pub active: bool,
}

#[derive(Template)]
#[template(path = "admin_day.html")]
struct DayPage {
    nav: Option<Nav>,
    flash: Option<&'static str>,
    day: String,
    date: String,
    prev: String,
    next: String,
    today: String,
    is_today: bool,
    rows: Vec<DayRow>,
    chips: Vec<Chip>,
    total_activities: usize,
    total_rate: String,
    total_counts: Counts,
    total_waiting: i64,
    planning_error: Option<&'static str>,
    superadmin: bool,
    showing_deleted: bool,
}

pub async fn day(
    AxState(state): AxState<AppState>,
    AdminUser(user): AdminUser,
    Query(q): Query<SheetQuery>,
) -> AppResult<Response> {
    let date = parse_date(&q.date).unwrap_or_else(today_paris);
    let deleted = show_deleted(&user, &q.supprimes);
    let now = Utc::now();
    let (from, to) = day_bounds(date);
    let end_text = |t: DateTime<Utc>, est: bool| if est { format!("~{}", fmt_time(t)) } else { fmt_time(t) };

    let mut rows: BTreeMap<String, DayRow> = BTreeMap::new();
    let mut planning_error = None;
    match state.qfq.activities(date, date).await {
        Ok(list) => {
            for (a, students) in list {
                // Une activité recoupant la journée mais commencée la veille est listée la veille.
                if students.is_empty() || a.start < from || a.start >= to {
                    continue;
                }
                rows.insert(a.key(), DayRow {
                    url: sheet_url(&a.source, a.id),
                    label: a.label.clone(),
                    module: a.module.clone().filter(|m| *m != a.label).unwrap_or_default(),
                    start_time: fmt_time(a.start),
                    end_time: end_text(a.end, a.end_estimated),
                    phase: time_phase(&state, a.start, a.end, now),
                    expected: students.len() as i64,
                    waiting: 0,
                    counts: Counts::default(),
                    bar: vec![],
                    rate: String::new(),
                    start: a.start,
                });
            }
        }
        Err(QfqError::Unavailable(e)) => {
            tracing::error!("{e}");
            planning_error = Some("Le planning est indisponible : seules les feuilles déjà enregistrées sont affichées.");
        }
        Err(QfqError::NotFound) => {}
    }
    for (a, counts) in db::activities_between(&state.pool, from, to).await? {
        if a.deleted_at.is_some() && !deleted {
            rows.remove(&a.key());
            continue;
        }
        let phase = if a.deleted_at.is_some() {
            Phase::Deleted
        } else if a.closed_at.is_some() {
            Phase::Closed
        } else {
            time_phase(&state, a.start_at, a.end_at, now)
        };
        let expected = match (phase, rows.get(&a.key())) {
            (Phase::Closed, _) | (_, None) => counts.total,
            (_, Some(r)) => r.expected.max(counts.total),
        };
        rows.insert(a.key(), DayRow {
            url: sheet_url(&a.source, a.source_id),
            label: a.label.clone(),
            module: a.module.clone().filter(|m| *m != a.label).unwrap_or_default(),
            start_time: fmt_time(a.start_at),
            end_time: end_text(a.end_at, a.end_estimated),
            phase,
            expected,
            waiting: 0,
            counts,
            bar: vec![],
            rate: String::new(),
            start: a.start_at,
        });
    }
    // Activité du planning dont la feuille enregistrée est datée d'un autre jour (horaire changé
    // dans l'ERP après la clôture) : on affiche l'état de la feuille, pas « clôture en cours ».
    for (key, r) in rows.iter_mut() {
        if r.counts.total > 0 || r.phase != Phase::Closing {
            continue;
        }
        if let Some((source, id)) = key.split_once(':').and_then(|(s, i)| Some((s, i.parse::<i32>().ok()?)))
            && let Some(a) = db::get_activity(&state.pool, source, id).await?
        {
            if a.deleted_at.is_some() {
                r.phase = Phase::Deleted;
            } else if a.closed_at.is_some() {
                r.phase = Phase::Closed;
                r.counts = db::counts(&state.pool, a.id).await?;
                r.expected = r.counts.total;
            }
        }
    }
    rows.retain(|_, r| r.phase != Phase::Deleted || deleted);
    let mut rows: Vec<DayRow> = rows.into_values().collect();
    rows.sort_by(|a, b| a.start.cmp(&b.start).then(a.label.cmp(&b.label)));

    let mut total = Counts::default();
    let mut total_waiting = 0;
    for r in rows.iter_mut() {
        r.waiting = if matches!(r.phase, Phase::Closed | Phase::Deleted) { 0 } else { (r.expected - r.counts.total).max(0) };
        r.bar = bar(&r.counts, r.waiting);
        r.rate = rate(&r.counts);
        if r.phase != Phase::Deleted {
            total.present += r.counts.present;
            total.retard += r.counts.retard;
            total.absence_injustifiee += r.counts.absence_injustifiee;
            total.absence_justifiee += r.counts.absence_justifiee;
            total.total += r.counts.total;
            total_waiting += r.waiting;
        }
    }

    // Filtres rapides.
    let filter = q.filtre.as_deref().unwrap_or("");
    let base_url = |f: &str| {
        let mut u = format!("/admin/activites?date={date}");
        if !f.is_empty() {
            u.push_str(&format!("&filtre={f}"));
        }
        if deleted {
            u.push_str("&supprimes=1");
        }
        u
    };
    let n_open = rows.iter().filter(|r| r.open()).count();
    let n_todo = rows.iter().filter(|r| r.counts.absence_injustifiee > 0 && !r.deleted()).count();
    let chips = vec![
        Chip { label: "Toutes", url: base_url(""), n: rows.len(), active: filter.is_empty() },
        Chip { label: "Ouvertes", url: base_url("ouvertes"), n: n_open, active: filter == "ouvertes" },
        Chip { label: "Absences à traiter", url: base_url("a_traiter"), n: n_todo, active: filter == "a_traiter" },
    ];
    let total_activities = rows.iter().filter(|r| !r.deleted()).count();
    match filter {
        "ouvertes" => rows.retain(|r| r.open()),
        "a_traiter" => rows.retain(|r| r.counts.absence_injustifiee > 0 && !r.deleted()),
        _ => {}
    }

    render(&DayPage {
        nav: Nav::of(&user),
        flash: flash_text(q.msg.as_deref()),
        day: fmt_day_long(date),
        date: date.to_string(),
        prev: (date - Duration::days(1)).to_string(),
        next: (date + Duration::days(1)).to_string(),
        today: today_paris().to_string(),
        is_today: date == today_paris(),
        rows,
        chips,
        total_activities,
        total_rate: rate(&total),
        total_counts: total,
        total_waiting,
        planning_error,
        superadmin: user.role.is_superadmin(),
        showing_deleted: deleted,
    })
}

// ---------------------------------------------------------------- feuille de présence

pub struct FileView {
    pub id: u32,
    pub name: String,
    pub size: String,
    pub added: String,
}

pub struct LineView {
    pub anchor: String,
    pub attendance_id: Option<u32>,
    pub email: String,
    pub name: String,
    pub badge: Badge,
    pub declared: String,
    pub origin: &'static str,
    pub comment: String,
    pub updated_by: String,
    pub deleted: String,
    pub files: Vec<FileView>,
    pub options: Vec<Opt>,
}

pub struct EventView {
    pub when: String,
    pub actor: String,
    pub student: String,
    pub text: String,
    pub comment: String,
}

#[derive(Template)]
#[template(path = "admin_sheet.html")]
struct SheetPage {
    nav: Option<Nav>,
    flash: Option<&'static str>,
    source: String,
    id: i32,
    label: String,
    module: String,
    when: String,
    end_estimated: bool,
    day: String,
    status: String,
    deleted: String,
    planning_note: Option<&'static str>,
    lines: Vec<LineView>,
    counts: Counts,
    waiting: usize,
    rate: String,
    bar: Vec<Segment>,
    events: Vec<EventView>,
    superadmin: bool,
    showing_deleted: bool,
    editable: bool,
    max_mb: usize,
    edit_url: String,
    back: String,
}

fn origin_label(o: &str) -> &'static str {
    match o {
        "declaration" => "déclaration",
        "cloture" => "clôture",
        "admin" => "scolarité",
        "import" => "ancien pointage",
        _ => "",
    }
}

fn event_text(e: &db::EventRow) -> String {
    let st = |v: &Option<String>| v.as_deref().and_then(State::parse).map(State::label).unwrap_or("—");
    match e.kind.as_str() {
        "declaration" => format!("Déclaration : {}", st(&e.new_value)),
        "cloture" => format!("Clôture ({})", e.new_value.clone().unwrap_or_default()),
        "requalification" => match e.old_value {
            Some(_) => format!("État : {} → {}", st(&e.old_value), st(&e.new_value)),
            None => format!("État fixé : {}", st(&e.new_value)),
        },
        "commentaire" => "Commentaire ajouté".into(),
        "piece_ajoutee" => format!("Pièce jointe ajoutée : {}", e.new_value.clone().unwrap_or_default()),
        "piece_supprimee" => format!("Pièce jointe supprimée définitivement : {}", e.old_value.clone().unwrap_or_default()),
        "piece_purgee" => format!("Justificatif effacé (fin de conservation) : {}", e.old_value.clone().unwrap_or_default()),
        "ligne_supprimee" => "Ligne supprimée".into(),
        "ligne_restauree" => "Ligne restaurée".into(),
        "feuille_supprimee" => "Feuille supprimée".into(),
        "feuille_restauree" => "Feuille restaurée".into(),
        "import" => format!("Importée de l'ancien pointage ({})", e.new_value.clone().unwrap_or_default()),
        other => other.into(),
    }
}

/// Planning et étudiants attendus, si l'activité est encore dans l'ERP.
async fn planned(state: &AppState, source: &str, id: i32) -> Result<Option<(Activity, Vec<Student>)>, &'static str> {
    match state.qfq.activity_students(source, id).await {
        Ok(r) => Ok(Some(r)),
        Err(QfqError::NotFound) => Ok(None),
        Err(QfqError::Unavailable(e)) => {
            tracing::error!("{e}");
            Err("Le planning est indisponible : la liste des étudiants attendus n'a pas pu être chargée.")
        }
    }
}

pub async fn sheet(
    AxState(state): AxState<AppState>,
    AdminUser(user): AdminUser,
    Path((source, id)): Path<(String, i32)>,
    Query(q): Query<SheetQuery>,
) -> AppResult<Response> {
    let source = valid_source(&source)?;
    let superadmin = user.role.is_superadmin();
    let showing_deleted = show_deleted(&user, &q.supprimes);
    let row = db::get_activity(&state.pool, source, id).await?;
    if row.as_ref().is_some_and(|r| r.deleted_at.is_some()) && !superadmin {
        return Err(AppError::NotFound);
    }
    let closed = row.as_ref().is_some_and(|r| r.closed_at.is_some());

    // Avant la clôture, la liste des attendus vient du planning.
    let mut planning_note = None;
    let plan = if closed {
        None
    } else {
        match planned(&state, source, id).await {
            Ok(p) => p,
            Err(msg) => {
                planning_note = Some(msg);
                None
            }
        }
    };
    if row.is_none() && plan.is_none() {
        return match planning_note {
            Some(m) => Err(AppError::Page(StatusCode::SERVICE_UNAVAILABLE, "Planning indisponible", m.into())),
            None => Err(AppError::NotFound),
        };
    }
    if !closed && row.is_some() && plan.is_none() && planning_note.is_none() {
        planning_note = Some("Cette activité n'est plus dans le planning (supprimée dans l'ERP) : elle ne sera pas clôturée automatiquement.");
    }

    let now = Utc::now();
    let (label, module, start, end, estimated) = match (&row, &plan) {
        (Some(r), _) => (r.label.clone(), r.module.clone(), r.start_at, r.end_at, r.end_estimated),
        (None, Some((a, _))) => (a.label.clone(), a.module.clone(), a.start, a.end, a.end_estimated),
        (None, None) => unreachable!(),
    };
    let status = match &row {
        Some(r) if r.deleted_at.is_some() => "Feuille supprimée".to_string(),
        Some(r) if r.closed_at.is_some() => format!("Clôturée le {}", fmt_datetime(r.closed_at.unwrap_or(now))),
        _ => phase(&state, start, end, now).to_string(),
    };

    // Toutes les lignes, supprimées comprises : un étudiant dont la ligne est supprimée
    // n'est pas « pas encore déclaré ».
    let all_lines = match &row {
        Some(r) => db::attendances_for_activity(&state.pool, r.id, true).await?,
        None => vec![],
    };
    let known: std::collections::HashSet<String> = all_lines.iter().map(|l| l.student_email.clone()).collect();
    let lines: Vec<_> = all_lines.into_iter().filter(|l| showing_deleted || l.deleted_at.is_none()).collect();
    let files = match &row {
        Some(r) => db::attachments_for_activity(&state.pool, r.id).await?,
        None => vec![],
    };
    let mut files_by_line: HashMap<u32, Vec<FileView>> = HashMap::new();
    for f in files {
        files_by_line.entry(f.attendance_id).or_default().push(FileView {
            id: f.id,
            name: f.filename,
            size: fmt_size(f.size_bytes),
            added: format!("{} par {}", fmt_datetime(f.added_at), f.added_by),
        });
    }
    let mut views: Vec<LineView> = lines
        .iter()
        .map(|l| LineView {
            anchor: format!("l{}", l.id),
            attendance_id: Some(l.id),
            email: l.student_email.clone(),
            name: l.student_name.clone(),
            badge: Badge::of(l.state()),
            declared: l.declared_at.map(fmt_time_seconds).unwrap_or_default(),
            origin: origin_label(&l.origin),
            comment: l.comment.clone().unwrap_or_default(),
            updated_by: l.updated_by.clone().unwrap_or_default(),
            deleted: match (&l.deleted_at, &l.deleted_by) {
                (Some(at), by) => format!("supprimée le {} par {}", fmt_datetime(*at), by.clone().unwrap_or_default()),
                _ => String::new(),
            },
            files: files_by_line.remove(&l.id).unwrap_or_default(),
            options: state_options(l.state()),
        })
        .collect();
    let mut waiting = 0;
    if let Some((_, students)) = &plan {
        let mut seen = std::collections::HashSet::new();
        for s in students {
            let email = normalize_email(&s.email);
            if email.is_empty() || known.contains(&email) || !seen.insert(email.clone()) {
                continue;
            }
            waiting += 1;
            views.push(LineView {
                anchor: format!("n{waiting}"),
                attendance_id: None,
                email,
                name: s.display_name(),
                badge: Badge::of(None),
                declared: String::new(),
                origin: "",
                comment: String::new(),
                updated_by: String::new(),
                deleted: String::new(),
                files: vec![],
                options: state_options(None),
            });
        }
    }
    views.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.email.cmp(&b.email)));

    let events = match &row {
        Some(r) => {
            let names: HashMap<u32, String> = lines.iter().map(|l| (l.id, l.student_name.clone())).collect();
            db::events_for_activity(&state.pool, r.id)
                .await?
                .iter()
                .map(|e| EventView {
                    when: fmt_datetime(e.created_at),
                    actor: e.actor_email.clone(),
                    student: e.attendance_id.and_then(|i| names.get(&i).cloned()).unwrap_or_default(),
                    text: event_text(e),
                    comment: e.comment.clone().unwrap_or_default(),
                })
                .collect()
        }
        None => vec![],
    };
    let counts = match &row {
        Some(r) => db::counts(&state.pool, r.id).await?,
        None => Counts::default(),
    };
    let deleted = match &row {
        Some(r) if r.deleted_at.is_some() => format!(
            "Supprimée le {} par {}",
            fmt_datetime(r.deleted_at.unwrap_or(now)),
            r.deleted_by.clone().unwrap_or_default()
        ),
        _ => String::new(),
    };

    render(&SheetPage {
        nav: Nav::of(&user),
        flash: flash_text(q.msg.as_deref()),
        source: source.to_string(),
        id,
        module: module.filter(|m| *m != label).unwrap_or_default(),
        label,
        when: fmt_activity_when(start, end, estimated),
        end_estimated: estimated,
        day: start.with_timezone(&Paris).date_naive().to_string(),
        editable: deleted.is_empty(),
        deleted,
        status,
        planning_note,
        lines: views,
        rate: rate(&counts),
        bar: bar(&counts, waiting as i64),
        counts,
        waiting,
        events,
        superadmin,
        showing_deleted,
        max_mb: domain::MAX_ATTACHMENT_BYTES / (1024 * 1024),
        edit_url: format!("{}/modifier", sheet_url(source, id)),
        back: if showing_deleted { format!("{}?supprimes=1", sheet_url(source, id)) } else { sheet_url(source, id) },
    })
}

// ---------------------------------------------------------------- modification d'une ligne

struct ChangeForm {
    csrf: String,
    email: String,
    state: String,
    comment: String,
    file: Option<(String, Vec<u8>)>,
    /// Page où revenir après l'enregistrement (feuille ou fiche étudiant).
    back: String,
    /// Ancre de la ligne modifiée, pour retomber au même endroit.
    anchor: String,
}

/// Adresse de retour acceptée : une page admin du service (jamais un autre site).
fn safe_back(back: &str, anchor: &str, fallback: String) -> String {
    let ok_path = (back.starts_with("/admin/activites/") || back.starts_with("/admin/etudiants/"))
        && !back.contains("//")
        && back.chars().all(|c| c.is_ascii_graphic() && c != '\\' && c != '#');
    let mut url = if ok_path { back.to_string() } else { fallback };
    url.push(if url.contains('?') { '&' } else { '?' });
    url.push_str("msg=changed");
    if !anchor.is_empty() && anchor.len() <= 40 && anchor.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        url.push('#');
        url.push_str(anchor);
    }
    url
}

async fn read_change_form(mut mp: Multipart) -> AppResult<ChangeForm> {
    let mut f = ChangeForm {
        csrf: String::new(),
        email: String::new(),
        state: String::new(),
        comment: String::new(),
        file: None,
        back: String::new(),
        anchor: String::new(),
    };
    let too_big = || {
        AppError::BadRequest(format!(
            "La pièce jointe dépasse {} Mo.",
            domain::MAX_ATTACHMENT_BYTES / (1024 * 1024)
        ))
    };
    while let Some(field) = mp.next_field().await.map_err(|_| too_big())? {
        let name = field.name().unwrap_or_default().to_string();
        match name.as_str() {
            "file" => {
                let filename = field.file_name().unwrap_or_default().to_string();
                let bytes = field.bytes().await.map_err(|_| too_big())?;
                if !bytes.is_empty() {
                    f.file = Some((filename, bytes.to_vec()));
                }
            }
            "csrf" | "email" | "state" | "comment" | "retour" | "ancre" => {
                let v = field.text().await.map_err(|_| AppError::BadRequest("Formulaire illisible.".into()))?;
                match name.as_str() {
                    "csrf" => f.csrf = v,
                    "email" => f.email = v,
                    "state" => f.state = v,
                    "retour" => f.back = v,
                    "ancre" => f.anchor = v,
                    _ => f.comment = v,
                }
            }
            _ => {}
        }
    }
    Ok(f)
}

fn invalid(msg: String) -> AppError {
    AppError::Page(StatusCode::UNPROCESSABLE_ENTITY, "Modification refusée", msg)
}

pub async fn change(
    AxState(state): AxState<AppState>,
    AdminUser(user): AdminUser,
    Path((source, id)): Path<(String, i32)>,
    mp: Multipart,
) -> AppResult<Response> {
    let source = valid_source(&source)?;
    let f = read_change_form(mp).await?;
    check_csrf(&user, &f.csrf)?;
    let target = State::parse(&f.state).ok_or_else(|| invalid("Choisissez un état.".into()))?;
    let email = normalize_email(&f.email);

    let file = match f.file {
        None => None,
        Some((name, bytes)) => {
            if bytes.len() > domain::MAX_ATTACHMENT_BYTES {
                return Err(invalid(format!("La pièce jointe dépasse {} Mo.", domain::MAX_ATTACHMENT_BYTES / (1024 * 1024))));
            }
            let mime = domain::detect_mime(&bytes)
                .ok_or_else(|| invalid("Pièce jointe refusée : seuls les fichiers PDF, JPEG et PNG sont acceptés.".into()))?;
            let sha256 = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
            Some(NewFile { filename: domain::clean_filename(&name), mime, content: bytes, sha256 })
        }
    };

    // Activité : la copie en base si elle existe, sinon le planning.
    let row = db::get_activity(&state.pool, source, id).await?;
    let existing_line = match &row {
        Some(r) => db::attendances_for_activity(&state.pool, r.id, true)
            .await?
            .into_iter()
            .find(|l| l.student_email == email),
        None => None,
    };
    let (activity, name, profile) = match (&row, &existing_line) {
        (Some(r), Some(l)) => (activity_from_row(r), l.student_name.clone(), None),
        _ => {
            // Nouvelle ligne : l'étudiant doit être attendu à cette activité.
            let plan = planned(&state, source, id)
                .await
                .map_err(|m| AppError::Page(StatusCode::SERVICE_UNAVAILABLE, "Planning indisponible", m.into()))?;
            let Some((a, students)) = plan else { return Err(AppError::NotFound) };
            let Some(s) = students.iter().find(|s| normalize_email(&s.email) == email) else {
                return Err(invalid("Cet étudiant n'est pas attendu à cette activité.".into()));
            };
            let a = match &row {
                Some(r) => activity_from_row(r),
                None => a,
            };
            (a, s.display_name(), Some(s.id_profil))
        }
    };

    match db::admin_change(&state.pool, &activity, &email, &name, profile, target, &f.comment, file, &user.email).await? {
        Changed::Ok => Ok(Redirect::to(&safe_back(&f.back, &f.anchor, sheet_url(source, id))).into_response()),
        Changed::Invalid(m) => Err(invalid(m)),
        Changed::Deleted => Err(invalid("Cette ligne ou cette feuille a été supprimée.".into())),
    }
}

// ---------------------------------------------------------------- pièces jointes

pub async fn download(
    AxState(state): AxState<AppState>,
    AdminUser(user): AdminUser,
    Path(id): Path<u32>,
) -> AppResult<Response> {
    let f = db::attachment_file(&state.pool, id, user.role.is_superadmin())
        .await?
        .ok_or(AppError::NotFound)?;
    let ascii: String = f.filename.chars().map(|c| if c.is_ascii_graphic() || c == ' ' { c } else { '_' }).collect();
    let encoded = url::form_urlencoded::byte_serialize(f.filename.as_bytes()).collect::<String>().replace('+', "%20");
    let disposition = format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}");
    let mime = f.mime_static();
    let mut resp = f.content.into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    h.insert(header::CONTENT_DISPOSITION, HeaderValue::from_str(&disposition).unwrap_or(HeaderValue::from_static("attachment")));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    Ok(resp)
}

impl db::AttachmentFile {
    fn mime_static(&self) -> &'static str {
        match self.mime.as_str() {
            "application/pdf" => "application/pdf",
            "image/jpeg" => "image/jpeg",
            "image/png" => "image/png",
            _ => "application/octet-stream",
        }
    }
}

#[derive(Deserialize)]
pub struct CsrfForm {
    csrf: String,
}

pub async fn delete_file(
    AxState(state): AxState<AppState>,
    SuperadminUser(user): SuperadminUser,
    Path(id): Path<u32>,
    Form(f): Form<CsrfForm>,
) -> AppResult<Response> {
    check_csrf(&user, &f.csrf)?;
    let (source, sid) = db::delete_attachment(&state.pool, id, &user.email).await?.ok_or(AppError::NotFound)?;
    tracing::info!("pièce jointe #{id} supprimée par {}", user.email);
    Ok(Redirect::to(&format!("{}?msg=file_deleted", sheet_url(&source, sid))).into_response())
}

// ---------------------------------------------------------------- suppressions (superadmin)

async fn line_deleted(state: &AppState, user: &CurrentUser, id: u32, delete: bool) -> AppResult<Response> {
    let (source, sid) = db::set_line_deleted(&state.pool, id, delete, &user.email, Utc::now())
        .await?
        .ok_or(AppError::NotFound)?;
    let msg = if delete { "line_deleted" } else { "line_restored" };
    Ok(Redirect::to(&format!("{}?supprimes=1&msg={msg}", sheet_url(&source, sid))).into_response())
}

pub async fn delete_line(
    AxState(state): AxState<AppState>,
    SuperadminUser(user): SuperadminUser,
    Path(id): Path<u32>,
    Form(f): Form<CsrfForm>,
) -> AppResult<Response> {
    check_csrf(&user, &f.csrf)?;
    line_deleted(&state, &user, id, true).await
}

pub async fn restore_line(
    AxState(state): AxState<AppState>,
    SuperadminUser(user): SuperadminUser,
    Path(id): Path<u32>,
    Form(f): Form<CsrfForm>,
) -> AppResult<Response> {
    check_csrf(&user, &f.csrf)?;
    line_deleted(&state, &user, id, false).await
}

async fn sheet_deleted(state: &AppState, user: &CurrentUser, source: &str, id: i32, delete: bool) -> AppResult<Response> {
    let source = valid_source(source)?;
    let now = Utc::now();
    match db::get_activity(&state.pool, source, id).await? {
        Some(r) => db::set_sheet_deleted_by_id(&state.pool, r.id, delete, &user.email, now).await?,
        None => {
            // Pas encore de feuille en base (aucune déclaration) : on la crée depuis le planning.
            let plan = planned(state, source, id)
                .await
                .map_err(|m| AppError::Page(StatusCode::SERVICE_UNAVAILABLE, "Planning indisponible", m.into()))?;
            let (a, _) = plan.ok_or(AppError::NotFound)?;
            db::set_sheet_deleted(&state.pool, &a, delete, &user.email, now).await?;
        }
    }
    let msg = if delete { "sheet_deleted" } else { "sheet_restored" };
    Ok(Redirect::to(&format!("{}?supprimes=1&msg={msg}", sheet_url(source, id))).into_response())
}

pub async fn delete_sheet(
    AxState(state): AxState<AppState>,
    SuperadminUser(user): SuperadminUser,
    Path((source, id)): Path<(String, i32)>,
    Form(f): Form<CsrfForm>,
) -> AppResult<Response> {
    check_csrf(&user, &f.csrf)?;
    sheet_deleted(&state, &user, &source, id, true).await
}

pub async fn restore_sheet(
    AxState(state): AxState<AppState>,
    SuperadminUser(user): SuperadminUser,
    Path((source, id)): Path<(String, i32)>,
    Form(f): Form<CsrfForm>,
) -> AppResult<Response> {
    check_csrf(&user, &f.csrf)?;
    sheet_deleted(&state, &user, &source, id, false).await
}

// ---------------------------------------------------------------- étudiants

/// Années universitaires proposées : de la première activité enregistrée à l'année en cours.
async fn year_choices(state: &AppState, selected: i32) -> AppResult<Vec<Opt>> {
    let current = domain::academic_year(Utc::now());
    let (first, last) = match db::activity_range(&state.pool).await? {
        Some((a, b)) => (domain::academic_year(a).min(current), domain::academic_year(b).max(current)),
        None => (current, current),
    };
    Ok((first..=last)
        .rev()
        .map(|n| Opt { value: n.to_string(), label: domain::academic_year_label(n), selected: n == selected })
        .collect())
}

/// Année demandée (`annee=2026`), l'année en cours par défaut. `annee=toutes` : pas de filtre.
fn selected_year(raw: &Option<String>) -> Option<i32> {
    match raw.as_deref().map(str::trim) {
        Some("toutes") => None,
        Some(v) => v.parse().ok().filter(|n| (2000..=2100).contains(n)).or(Some(domain::academic_year(Utc::now()))),
        None => Some(domain::academic_year(Utc::now())),
    }
}

/// Date à laquelle on regarde la composition d'un groupe : aujourd'hui pendant l'année en cours,
/// sinon le 15 janvier de l'année choisie (milieu d'année, après les éventuels changements de rentrée).
fn group_date(year: i32) -> chrono::NaiveDate {
    let today = today_paris();
    if domain::academic_year(Utc::now()) == year {
        today
    } else {
        chrono::NaiveDate::from_ymd_opt(year + 1, 1, 15).unwrap_or(today)
    }
}

#[derive(Deserialize, Default)]
pub struct StudentsQuery {
    q: Option<String>,
    annee: Option<String>,
    groupe: Option<String>,
    tri: Option<String>,
}

pub struct StudentRow {
    pub url: String,
    pub email: String,
    pub name: String,
    pub counts: Counts,
    pub rate: String,
    pub bar: Vec<Segment>,
}

#[derive(Template)]
#[template(path = "admin_students.html")]
struct StudentsPage {
    nav: Option<Nav>,
    q: String,
    years: Vec<Opt>,
    year_param: String,
    groups: Vec<Opt>,
    groups_error: Option<&'static str>,
    group_name: String,
    sort_by_absences: bool,
    rows: Vec<StudentRow>,
    sort_url: String,
    filtered: bool,
}

pub async fn students(
    AxState(state): AxState<AppState>,
    AdminUser(user): AdminUser,
    Query(q): Query<StudentsQuery>,
) -> AppResult<Response> {
    let term = non_empty(&q.q).map(String::from);
    let year = selected_year(&q.annee).unwrap_or_else(|| domain::academic_year(Utc::now()));
    let (from, to) = domain::academic_year_bounds(year);
    let group_id: Option<i32> = non_empty(&q.groupe).and_then(|g| g.parse().ok());
    let sort_by_absences = q.tri.as_deref() == Some("absences");

    // Groupes de l'ERP (qui-fait-quoi ≥ v1.3).
    let (groups, groups_error) = match state.qfq.groups().await {
        Ok(list) => (
            list.into_iter()
                .map(|g| Opt { selected: Some(g.id) == group_id, value: g.id.to_string(), label: g.nom })
                .collect::<Vec<_>>(),
            None,
        ),
        Err(QfqError::NotFound) => (vec![], Some("La liste des groupes demande qui-fait-quoi v1.3 ou plus récent.")),
        Err(QfqError::Unavailable(e)) => {
            tracing::error!("{e}");
            (vec![], Some("Le planning est indisponible : le filtre par groupe ne fonctionne pas pour l'instant."))
        }
    };
    let group_name = groups.iter().find(|g| g.selected).map(|g| g.label.clone()).unwrap_or_default();

    let mut totals: Vec<db::StudentTotals> = match group_id {
        Some(gid) => {
            let members = match state.qfq.group_students(gid, group_date(year)).await {
                Ok(m) => m,
                Err(QfqError::NotFound) => vec![],
                Err(QfqError::Unavailable(e)) => {
                    return Err(AppError::Page(StatusCode::SERVICE_UNAVAILABLE, "Planning indisponible", e));
                }
            };
            let emails: Vec<String> = members.iter().map(|m| normalize_email(&m.email)).collect();
            let found = db::student_totals(&state.pool, from, to, db::Who::Emails(&emails)).await?;
            let mut by_email: HashMap<String, db::StudentTotals> =
                found.into_iter().map(|t| (t.student_email.clone(), t)).collect();
            // Les membres du groupe sans aucune ligne apparaissent aussi (à zéro).
            let mut seen = std::collections::HashSet::new();
            members
                .iter()
                .filter_map(|m| {
                    let email = normalize_email(&m.email);
                    if !seen.insert(email.clone()) {
                        return None;
                    }
                    Some(by_email.remove(&email).unwrap_or(db::StudentTotals {
                        student_email: email,
                        student_name: m.display_name(),
                        ..Default::default()
                    }))
                })
                .collect()
        }
        None => match &term {
            Some(t) => db::student_totals(&state.pool, from, to, db::Who::Search(t)).await?,
            None => db::student_totals(&state.pool, from, to, db::Who::All).await?,
        },
    };
    if let (Some(_), Some(t)) = (group_id, &term) {
        let t = t.to_lowercase();
        totals.retain(|r| r.student_name.to_lowercase().contains(&t) || r.student_email.contains(&t));
    }
    if sort_by_absences {
        totals.sort_by(|a, b| {
            b.absence_injustifiee
                .cmp(&a.absence_injustifiee)
                .then(b.retard.cmp(&a.retard))
                .then(a.student_name.to_lowercase().cmp(&b.student_name.to_lowercase()))
        });
    } else {
        totals.sort_by_key(|t| t.student_name.to_lowercase());
    }

    let year_param = year.to_string();
    let rows = totals
        .into_iter()
        .map(|t| {
            let counts = Counts {
                present: t.present,
                retard: t.retard,
                absence_injustifiee: t.absence_injustifiee,
                absence_justifiee: t.absence_justifiee,
                total: t.total,
            };
            StudentRow {
                url: format!("/admin/etudiants/{}?annee={year_param}", t.student_email),
                email: t.student_email,
                name: t.student_name,
                rate: rate(&counts),
                bar: bar(&counts, 0),
                counts,
            }
        })
        .collect();

    let mut sort_url = format!("/admin/etudiants?annee={year_param}");
    if let Some(g) = group_id {
        sort_url.push_str(&format!("&groupe={g}"));
    }
    if let Some(t) = &term {
        sort_url.push_str("&q=");
        sort_url.push_str(&url::form_urlencoded::byte_serialize(t.as_bytes()).collect::<String>());
    }
    if !sort_by_absences {
        sort_url.push_str("&tri=absences");
    }

    render(&StudentsPage {
        nav: Nav::of(&user),
        filtered: term.is_some() || group_id.is_some(),
        q: term.unwrap_or_default(),
        years: year_choices(&state, year).await?,
        year_param,
        groups,
        groups_error,
        group_name,
        sort_by_absences,
        rows,
        sort_url,
    })
}

pub struct StudentLine {
    pub anchor: String,
    pub sheet_url: String,
    pub edit_url: String,
    pub email: String,
    pub label: String,
    pub when: String,
    pub badge: Badge,
    pub declared: String,
    pub origin: &'static str,
    pub comment: String,
    pub deleted: bool,
    pub files: Vec<FileView>,
    pub options: Vec<Opt>,
}

#[derive(Template)]
#[template(path = "admin_student.html")]
struct StudentPage {
    nav: Option<Nav>,
    flash: Option<&'static str>,
    email: String,
    name: String,
    years: Vec<Opt>,
    all_years: bool,
    year_param: String,
    back: String,
    rows: Vec<StudentLine>,
    counts: Counts,
    rate: String,
    bar: Vec<Segment>,
    superadmin: bool,
    showing_deleted: bool,
    max_mb: usize,
}

#[derive(Deserialize, Default)]
pub struct StudentQuery {
    msg: Option<String>,
    supprimes: Option<String>,
    annee: Option<String>,
}

pub async fn student(
    AxState(state): AxState<AppState>,
    AdminUser(user): AdminUser,
    Path(email): Path<String>,
    Query(q): Query<StudentQuery>,
) -> AppResult<Response> {
    let email = normalize_email(&email);
    let deleted = show_deleted(&user, &q.supprimes);
    let year = selected_year(&q.annee);
    let period = year.map(domain::academic_year_bounds);
    let rows = db::history_for_student(&state.pool, &email, deleted, period).await?;
    let name = match rows.first() {
        Some(r) => r.student_name.clone(),
        None => db::history_for_student(&state.pool, &email, true, None)
            .await?
            .first()
            .map(|r| r.student_name.clone())
            .unwrap_or_default(),
    };

    let mut counts = Counts::default();
    for r in rows.iter().filter(|r| !r.line_deleted && !r.sheet_deleted) {
        match State::parse(&r.state) {
            Some(State::Present) => counts.present += 1,
            Some(State::Retard) => counts.retard += 1,
            Some(State::AbsenceInjustifiee) => counts.absence_injustifiee += 1,
            Some(State::AbsenceJustifiee) => counts.absence_justifiee += 1,
            None => {}
        }
        counts.total += 1;
    }

    let ids: Vec<u32> = rows.iter().map(|r| r.attendance_id).collect();
    let mut files: HashMap<u32, Vec<FileView>> = HashMap::new();
    for f in db::attachments_for_attendances(&state.pool, &ids).await? {
        files.entry(f.attendance_id).or_default().push(FileView {
            id: f.id,
            name: f.filename,
            size: fmt_size(f.size_bytes),
            added: format!("{} par {}", fmt_datetime(f.added_at), f.added_by),
        });
    }

    // Page où revenir après une modification (même année, mêmes options).
    let year_param = year.map(|y| y.to_string()).unwrap_or_else(|| "toutes".into());
    let mut back = format!("/admin/etudiants/{email}?annee={year_param}");
    if deleted {
        back.push_str("&supprimes=1");
    }

    let lines = rows
        .iter()
        .map(|r| {
            let st = State::parse(&r.state);
            StudentLine {
                anchor: format!("l{}", r.attendance_id),
                sheet_url: sheet_url(&r.source, r.source_id),
                edit_url: format!("{}/modifier", sheet_url(&r.source, r.source_id)),
                email: email.clone(),
                label: r.label.clone(),
                when: fmt_activity_when(r.start_at, r.end_at, r.end_estimated),
                badge: Badge::of(st),
                declared: r.declared_at.map(fmt_time_seconds).unwrap_or_default(),
                origin: origin_label(&r.origin),
                comment: r.comment.clone().unwrap_or_default(),
                deleted: r.line_deleted || r.sheet_deleted,
                files: files.remove(&r.attendance_id).unwrap_or_default(),
                options: state_options(st),
            }
        })
        .collect();

    render(&StudentPage {
        nav: Nav::of(&user),
        flash: flash_text(q.msg.as_deref()),
        email,
        name,
        years: year_choices(&state, year.unwrap_or(0)).await?,
        all_years: year.is_none(),
        year_param,
        back,
        rows: lines,
        rate: rate(&counts),
        bar: bar(&counts, 0),
        counts,
        superadmin: user.role.is_superadmin(),
        showing_deleted: deleted,
        max_mb: domain::MAX_ATTACHMENT_BYTES / (1024 * 1024),
    })
}

// ---------------------------------------------------------------- export CSV

#[derive(Deserialize, Default)]
pub struct ExportQuery {
    du: Option<String>,
    au: Option<String>,
    email: Option<String>,
}

#[derive(Template)]
#[template(path = "admin_export.html")]
struct ExportPage {
    nav: Option<Nav>,
    du: String,
    au: String,
}

pub async fn export_form(AdminUser(user): AdminUser) -> AppResult<Response> {
    let today = today_paris();
    let first = today.with_day(1).unwrap_or(today);
    render(&ExportPage { nav: Nav::of(&user), du: first.to_string(), au: today.to_string() })
}

pub async fn export_csv(
    AxState(state): AxState<AppState>,
    AdminUser(_user): AdminUser,
    Query(q): Query<ExportQuery>,
) -> AppResult<Response> {
    let (Some(du), Some(au)) = (parse_date(&q.du), parse_date(&q.au)) else {
        return Err(AppError::BadRequest("Indiquez une période (du … au …).".into()));
    };
    if au < du || (au - du).num_days() > 366 {
        return Err(AppError::BadRequest("Période invalide (un an au plus).".into()));
    }
    let email = non_empty(&q.email).map(normalize_email);
    let (from, _) = day_bounds(du);
    let (_, to) = day_bounds(au);
    let rows = db::export_rows(&state.pool, from, to, email.as_deref()).await?;

    let mut out = String::from("\u{feff}date;debut;fin;fin_estimee;activite;module;source;id;email;nom;etat;heure_declaration;origine;commentaire\r\n");
    for r in rows {
        let s = r.start_at.with_timezone(&Paris);
        let fields = [
            s.format("%Y-%m-%d").to_string(),
            s.format("%H:%M").to_string(),
            fmt_time(r.end_at),
            if r.end_estimated { "oui".into() } else { "non".into() },
            r.label,
            r.module.unwrap_or_default(),
            r.source,
            r.source_id.to_string(),
            r.student_email,
            r.student_name,
            State::parse(&r.state).map(State::label).unwrap_or("?").to_string(),
            r.declared_at.map(fmt_time_seconds).unwrap_or_default(),
            origin_label(&r.origin).to_string(),
            r.comment.unwrap_or_default(),
        ];
        let line: Vec<String> = fields.iter().map(|f| domain::csv_field(f)).collect();
        out.push_str(&line.join(";"));
        out.push_str("\r\n");
    }
    let filename = format!("presences-{du}-{au}.csv");
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{filename}\"")),
            (header::CACHE_CONTROL, "private, no-store".to_string()),
        ],
        out,
    )
        .into_response())
}

// ---------------------------------------------------------------- anomalies

pub struct SharedView {
    pub emails: String,
    pub accounts: i64,
    pub last: String,
}

pub struct NewDeviceView {
    pub when: String,
    pub email: String,
    pub activity: String,
    pub ip: String,
}

pub struct RefusalView {
    pub email: String,
    pub count: i64,
    pub outcomes: String,
    pub last: String,
}

#[derive(Template)]
#[template(path = "admin_anomalies.html")]
struct AnomaliesPage {
    nav: Option<Nav>,
    days: i64,
    shared: Vec<SharedView>,
    new_devices: Vec<NewDeviceView>,
    refusals: Vec<RefusalView>,
}

pub async fn anomalies(AxState(state): AxState<AppState>, AdminUser(user): AdminUser) -> AppResult<Response> {
    let days = 7;
    let since = Utc::now() - Duration::days(days);
    let shared = db::shared_devices(&state.pool, since)
        .await?
        .into_iter()
        .map(|s| SharedView { emails: s.emails, accounts: s.accounts, last: fmt_datetime(s.last_at) })
        .collect();
    let new_devices = db::new_device_declarations(&state.pool, since)
        .await?
        .into_iter()
        .map(|d| NewDeviceView {
            when: format!("{} {}", fmt_date(d.created_at.with_timezone(&Paris).date_naive()), fmt_time_seconds(d.created_at)),
            email: d.student_email.unwrap_or_default(),
            activity: match (d.activity_source, d.activity_source_id) {
                (Some(s), Some(i)) => sheet_url(&s, i),
                _ => String::new(),
            },
            ip: d.ip.unwrap_or_default(),
        })
        .collect();
    let refusals = db::repeated_refusals(&state.pool, since)
        .await?
        .into_iter()
        .map(|r| RefusalView { email: r.student_email, count: r.refusals, outcomes: r.outcomes, last: fmt_datetime(r.last_at) })
        .collect();
    render(&AnomaliesPage { nav: Nav::of(&user), days, shared, new_devices, refusals })
}

// ---------------------------------------------------------------- QR de secours et réseau

#[derive(Template)]
#[template(path = "admin_qr.html")]
struct QrPage {
    nav: Option<Nav>,
    svg: String,
    refresh: i64,
}

pub async fn qr(AxState(state): AxState<AppState>, AdminUser(user): AdminUser) -> AppResult<Response> {
    let now = Utc::now().timestamp();
    let svg = screen::qr_svg(&screen::current_url(&state, now));
    // Rechargement juste après le prochain changement de code (10 s au plus).
    let refresh = domain::qr_seconds_left(state.config.qr_period_seconds, now).clamp(1, 10);
    let mut resp = render(&QrPage { nav: Nav::of(&user), svg, refresh })?;
    resp.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(resp)
}

#[derive(Template)]
#[template(path = "admin_network.html")]
struct NetworkPage {
    nav: Option<Nav>,
    ip: String,
    in_school: bool,
    networks: Vec<String>,
}

pub async fn network(AxState(state): AxState<AppState>, AdminUser(user): AdminUser, client: Client) -> AppResult<Response> {
    render(&NetworkPage {
        nav: Nav::of(&user),
        ip: client.ip_text().unwrap_or_else(|| "illisible".into()),
        in_school: client.in_school(&state.config),
        networks: state.config.school_networks.iter().map(|n| n.to_string()).collect(),
    })
}

// ---------------------------------------------------------------- admins (superadmin)

pub struct AdminView {
    pub email: String,
    pub name: String,
    pub added: String,
}

#[derive(Template)]
#[template(path = "admins.html")]
struct AdminsPage {
    nav: Option<Nav>,
    flash: Option<&'static str>,
    error: Option<String>,
    email: String,
    domain: String,
    admins: Vec<AdminView>,
    superadmins: Vec<String>,
}

async fn admins_page(
    state: &AppState,
    user: &CurrentUser,
    flash: Option<&'static str>,
    error: Option<String>,
    email: String,
) -> AppResult<Response> {
    let admins = db::list_admins(&state.pool)
        .await?
        .into_iter()
        .map(|a| AdminView { name: a.display_name.unwrap_or_default(), added: fmt_datetime(a.added_at), email: a.email })
        .collect();
    let mut superadmins: Vec<String> = state.config.superadmins.iter().cloned().collect();
    superadmins.sort();
    let has_error = error.is_some();
    let mut resp = render(&AdminsPage {
        nav: Nav::of(user),
        flash,
        error,
        email,
        domain: state.config.allowed_domain.clone(),
        admins,
        superadmins,
    })?;
    if has_error {
        *resp.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(resp)
}

#[derive(Deserialize)]
pub struct FlashQuery {
    msg: Option<String>,
}

pub async fn admins(
    AxState(state): AxState<AppState>,
    SuperadminUser(user): SuperadminUser,
    Query(q): Query<FlashQuery>,
) -> AppResult<Response> {
    admins_page(&state, &user, flash_text(q.msg.as_deref()), None, String::new()).await
}

#[derive(Deserialize)]
pub struct AdminForm {
    csrf: String,
    email: String,
}

pub async fn add_admin(
    AxState(state): AxState<AppState>,
    SuperadminUser(user): SuperadminUser,
    Form(f): Form<AdminForm>,
) -> AppResult<Response> {
    check_csrf(&user, &f.csrf)?;
    let email = normalize_email(&f.email);
    if !email_in_domain(&email, &state.config.allowed_domain) {
        let msg = format!("L'adresse doit appartenir au domaine @{}.", state.config.allowed_domain);
        return admins_page(&state, &user, None, Some(msg), f.email).await;
    }
    let msg = if db::add_admin(&state.pool, &email, &user.email).await? { "admin_added" } else { "admin_exists" };
    tracing::info!("admin {email} ajouté par {}", user.email);
    Ok(Redirect::to(&format!("/admin/admins?msg={msg}")).into_response())
}

pub async fn remove_admin(
    AxState(state): AxState<AppState>,
    SuperadminUser(user): SuperadminUser,
    Form(f): Form<AdminForm>,
) -> AppResult<Response> {
    check_csrf(&user, &f.csrf)?;
    let email = normalize_email(&f.email);
    db::remove_admin(&state.pool, &email).await?;
    tracing::info!("admin {email} retiré par {}", user.email);
    Ok(Redirect::to("/admin/admins?msg=admin_removed").into_response())
}

