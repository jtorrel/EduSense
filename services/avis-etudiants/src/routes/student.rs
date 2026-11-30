use askama::Template;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use axum_extra::extract::cookie::{Key, PrivateCookieJar};
use serde::Deserialize;

use crate::auth::{current_user, CsrfForm, CurrentUser};
use crate::db::{self, Outcome};
use chrono::Utc;

use crate::domain::{self, validate_ticket_form, ActivityRef, NewTicket};
use crate::qfq::{self, Activity, QfqError};
use crate::web::{
    category_options, check_csrf, flash_text, fmt_activity_when, render, today_paris, AppError,
    AppResult, AppState, Nav, Opt, TicketView,
};

#[derive(Deserialize)]
pub struct FlashQuery {
    msg: Option<String>,
}

// ---------------------------------------------------------------- accueil

#[derive(Template)]
#[template(path = "login.html")]
struct LoginPage {
    nav: Option<Nav>,
    domain: String,
    dev_login: bool,
}

pub async fn home(State(state): State<AppState>, jar: PrivateCookieJar<Key>) -> AppResult<Response> {
    match current_user(&state, &jar).await? {
        Some(u) if u.role.is_admin() => Ok(Redirect::to("/admin/tickets").into_response()),
        Some(_) => Ok(Redirect::to("/tickets").into_response()),
        None => render(&LoginPage {
            nav: None,
            domain: state.config.allowed_domain.clone(),
            dev_login: state.config.dev_login,
        }),
    }
}

// ---------------------------------------------------------------- mes tickets

#[derive(Template)]
#[template(path = "my_tickets.html")]
struct MyTicketsPage {
    nav: Option<Nav>,
    flash: Option<&'static str>,
    tickets: Vec<TicketView>,
}

pub async fn my_tickets(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<FlashQuery>,
) -> AppResult<Response> {
    let rows = db::list_tickets_for_author(&state.pool, &user.email).await?;
    render(&MyTicketsPage {
        nav: Nav::of(&user),
        flash: flash_text(q.msg.as_deref()),
        tickets: rows.iter().map(TicketView::from_row).collect(),
    })
}

// ---------------------------------------------------------------- nouveau ticket

/// Une activité proposée dans le formulaire.
pub struct ActivityOpt {
    pub value: String,
    pub label: String,
    pub selected: bool,
}

#[derive(Template)]
#[template(path = "new_ticket.html")]
struct NewTicketPage {
    nav: Option<Nav>,
    errors: Vec<String>,
    /// Empêche de créer un ticket (pas étudiant, planning indisponible).
    blocking: Option<String>,
    window_days: i64,
    activities: Vec<ActivityOpt>,
    categories: Vec<Opt>,
    ratings: Vec<(u8, bool)>,
    comment: String,
}

#[derive(Deserialize, Default)]
pub struct NewTicketForm {
    #[serde(default)]
    csrf: String,
    #[serde(default)]
    activity: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    rating: String,
    #[serde(default)]
    comment: String,
}

const NOT_STUDENT: &str = "Votre compte n'est pas rattaché à un dossier étudiant dans l'ERP : vous ne pouvez pas créer de ticket. Contactez l'équipe pédagogique si c'est une erreur.";
const PLANNING_DOWN: &str = "Le planning est momentanément indisponible. Réessayez dans quelques minutes.";

/// Activités notables par l'utilisateur : celles de son planning, terminées depuis moins de
/// ACTIVITY_WINDOW_DAYS jours. `Err` = message à afficher.
async fn ratable_activities(state: &AppState, user: &CurrentUser) -> Result<Vec<Activity>, &'static str> {
    let today = today_paris();
    let from = today - chrono::Duration::days(domain::ACTIVITY_WINDOW_DAYS);
    match state.qfq.activities(&user.email, from, today).await {
        Ok(list) => Ok(qfq::ratable(list, Utc::now())),
        Err(QfqError::NotStudent) => Err(NOT_STUDENT),
        Err(QfqError::Unavailable(e)) => {
            tracing::error!("{e}");
            Err(PLANNING_DOWN)
        }
    }
}

async fn new_ticket_page(
    state: &AppState,
    user: &CurrentUser,
    f: &NewTicketForm,
    errors: Vec<String>,
    activities: Result<Vec<Activity>, &'static str>,
) -> AppResult<Response> {
    let (activities, blocking) = match activities {
        Ok(list) => {
            let used = db::used_categories(&state.pool, &user.email).await?;
            let opts = list
                .iter()
                .map(|a| {
                    let key = a.key();
                    let mut label = a.label.clone();
                    if let Some(m) = a.module.as_deref().filter(|m| *m != a.label) {
                        label.push_str(&format!(" ({m})"));
                    }
                    label.push_str(&format!(" — {}", fmt_activity_when(a.start, a.end)));
                    if let Some(cats) = used.get(&key) {
                        label.push_str(&format!(" · déjà noté : {}", cats.join(", ")));
                    }
                    ActivityOpt { selected: key == f.activity, value: key, label }
                })
                .collect();
            (opts, None)
        }
        Err(msg) => (vec![], Some(msg.to_string())),
    };
    let page = NewTicketPage {
        nav: Nav::of(user),
        errors,
        blocking,
        window_days: domain::ACTIVITY_WINDOW_DAYS,
        activities,
        categories: category_options(&state.config.categories, &f.category),
        ratings: (0..=5u8).map(|i| (i, f.rating == i.to_string())).collect(),
        comment: f.comment.clone(),
    };
    let mut resp = render(&page)?;
    if !page.errors.is_empty() {
        *resp.status_mut() = axum::http::StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(resp)
}

pub async fn new_ticket_form(State(state): State<AppState>, user: CurrentUser) -> AppResult<Response> {
    let activities = ratable_activities(&state, &user).await;
    new_ticket_page(&state, &user, &NewTicketForm::default(), vec![], activities).await
}

pub async fn create_ticket(
    State(state): State<AppState>,
    user: CurrentUser,
    Form(f): Form<NewTicketForm>,
) -> AppResult<Response> {
    check_csrf(&user, &f.csrf)?;
    let activities = ratable_activities(&state, &user).await;

    let form = match validate_ticket_form(&f.activity, &f.category, &f.rating, &f.comment, &state.config.categories) {
        Ok(form) => form,
        Err(errors) => return new_ticket_page(&state, &user, &f, errors, activities).await,
    };
    let list = match &activities {
        Ok(list) => list,
        Err(_) => return new_ticket_page(&state, &user, &f, vec![], activities).await,
    };
    // L'activité doit figurer dans le planning de l'étudiant (vérifié ici, côté serveur).
    let Some(a) = list.iter().find(|a| (a.source.as_str(), a.id) == (form.activity.0.as_str(), form.activity.1)) else {
        let msg = format!(
            "Cette activité ne fait pas partie de vos activités terminées des {} derniers jours.",
            domain::ACTIVITY_WINDOW_DAYS
        );
        return new_ticket_page(&state, &user, &f, vec![msg], activities).await;
    };
    let ticket = NewTicket {
        date: a.date_paris(),
        category: form.category.clone(),
        rating: form.rating,
        comment: form.comment,
        activity: ActivityRef {
            source: a.source.clone(),
            id: a.id,
            label: a.label.chars().take(255).collect(),
            module: a.module.as_ref().map(|m| m.chars().take(255).collect()),
            start: a.start,
            end: a.end,
        },
    };
    match db::create_ticket(&state.pool, &user.email, &ticket).await? {
        db::Created::Ok(id) => {
            tracing::info!("ticket #{id} créé par {} ({})", user.email, a.key());
            Ok(Redirect::to("/tickets?msg=created").into_response())
        }
        db::Created::Duplicate => {
            let msg = format!(
                "Vous avez déjà un ticket « {} » pour cette activité. Choisissez une autre catégorie, ou annulez d'abord l'ancien ticket.",
                form.category
            );
            new_ticket_page(&state, &user, &f, vec![msg], activities).await
        }
    }
}

// ---------------------------------------------------------------- détail & annulation

#[derive(Template)]
#[template(path = "ticket.html")]
struct TicketPage {
    nav: Option<Nav>,
    flash: Option<&'static str>,
    t: TicketView,
    can_cancel: bool,
}

pub async fn show_ticket(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(id): Path<u32>,
    Query(q): Query<FlashQuery>,
) -> AppResult<Response> {
    let row = db::get_ticket(&state.pool, id).await?.ok_or(AppError::NotFound)?;
    // Ici, seul l'auteur voit son ticket (les admins ont leur propre page).
    if row.author_email != user.email || !domain::can_view(user.role, &user.email, &row.state()) {
        return Err(AppError::NotFound);
    }
    render(&TicketPage {
        nav: Nav::of(&user),
        flash: flash_text(q.msg.as_deref()),
        can_cancel: domain::can_cancel(&user.email, &row.state()),
        t: TicketView::from_row(&row),
    })
}

pub async fn cancel_ticket(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(id): Path<u32>,
    Form(f): Form<CsrfForm>,
) -> AppResult<Response> {
    check_csrf(&user, &f.csrf)?;
    match db::cancel_ticket(&state.pool, id, &user.email).await? {
        Outcome::Done => Ok(Redirect::to(&format!("/tickets/{id}?msg=cancelled")).into_response()),
        Outcome::NotFound => Err(AppError::NotFound),
        Outcome::Forbidden => Err(AppError::BadRequest(
            "Ce ticket est déjà pris en charge : il ne peut plus être annulé.".into(),
        )),
    }
}
