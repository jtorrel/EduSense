pub mod admin;
pub mod import;
pub mod screen;
pub mod student;

use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use axum::Router;

use crate::auth;
use crate::domain::MAX_ATTACHMENT_BYTES;
use crate::web::{AppError, AppState};

pub fn router(state: AppState) -> Router {
    let r = Router::new()
        .route("/", get(student::home))
        .route("/healthz", get(|| async { "ok" }))
        .route("/auth/login", get(auth::login))
        .route("/auth/callback", get(auth::callback))
        .route("/logout", post(auth::logout))
        // Étudiant
        .route("/d/{code}", get(student::scan))
        .route("/declarer", post(student::declare))
        .route("/historique", get(student::history))
        // Écrans de planning
        .route("/ecran/qr.svg", get(screen::qr))
        // Admin
        .route("/admin", get(|| async { axum::response::Redirect::to("/admin/activites") }))
        .route("/admin/activites", get(admin::day))
        .route("/admin/activites/{source}/{id}", get(admin::sheet))
        .route(
            "/admin/activites/{source}/{id}/modifier",
            // Marge pour les autres champs du formulaire.
            post(admin::change).layer(DefaultBodyLimit::max(MAX_ATTACHMENT_BYTES + 64 * 1024)),
        )
        .route("/admin/pieces/{id}", get(admin::download))
        .route("/admin/etudiants", get(admin::students))
        .route("/admin/etudiants/{email}", get(admin::student))
        .route("/admin/anomalies", get(admin::anomalies))
        .route("/admin/qr", get(admin::qr))
        .route("/admin/reseau", get(admin::network))
        .route("/admin/export", get(admin::export_form))
        .route("/admin/export.csv", get(admin::export_csv))
        // Superadmin
        .route("/admin/activites/{source}/{id}/supprimer", post(admin::delete_sheet))
        .route("/admin/activites/{source}/{id}/restaurer", post(admin::restore_sheet))
        .route("/admin/lignes/{id}/supprimer", post(admin::delete_line))
        .route("/admin/lignes/{id}/restaurer", post(admin::restore_line))
        .route("/admin/pieces/{id}/supprimer", post(admin::delete_file))
        .route(
            "/admin/import",
            get(import::form).post(import::run).layer(DefaultBodyLimit::max(import::MAX_CSV_BYTES + 64 * 1024)),
        )
        .route("/admin/admins", get(admin::admins).post(admin::add_admin))
        .route("/admin/admins/remove", post(admin::remove_admin));

    #[cfg(feature = "dev-login")]
    let r = r.route("/dev/login", get(auth::dev_login));

    r.fallback(|| async { AppError::NotFound }).with_state(state)
}
