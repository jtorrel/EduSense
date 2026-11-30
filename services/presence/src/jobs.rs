//! Tâches de fond : clôture des activités terminées, purge des données (RGPD).

use std::time::Duration;

use chrono::Utc;

use crate::db;
use crate::qfq::QfqError;
use crate::web::{today_paris, AppState};

/// Clôture, à intervalle régulier, les activités dont la fin est passée.
/// Au premier passage, on rattrape les 6 derniers jours (service arrêté, redéploiement…),
/// ensuite la veille et le jour même suffisent (activités qui finissent après minuit).
pub async fn closing_loop(state: AppState) {
    let mut first = true;
    let mut interval = tokio::time::interval(Duration::from_secs(state.config.closing_interval_seconds));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        let days_back = if first { 6 } else { 1 };
        match close_finished(&state, days_back).await {
            Ok(n) => {
                first = false;
                if n > 0 {
                    tracing::info!("clôture : {n} activité(s) clôturée(s)");
                }
            }
            Err(e) => tracing::warn!("clôture reportée : {e}"),
        }
    }
}

async fn close_finished(state: &AppState, days_back: i64) -> Result<usize, String> {
    let today = today_paris();
    let from = today - chrono::Duration::days(days_back);
    let list = state.qfq.activities(from, today).await.map_err(|e| match e {
        QfqError::Unavailable(m) => m,
        QfqError::NotFound => "qui-fait-quoi a refusé la période".to_string(),
    })?;
    let since = db::in_service_since(&state.pool).await.map_err(|e| format!("base de données : {e}"))?;
    let now = Utc::now();
    let mut closed = 0;
    for (activity, students) in list {
        // Pas d'étudiant attendu, ou activité commencée avant la mise en service : pas de feuille.
        if activity.end > now || students.is_empty() || activity.start < since {
            continue;
        }
        match db::close_activity(&state.pool, &activity, &students, now).await {
            Ok(Some(n)) => {
                closed += 1;
                tracing::info!("clôture de {} : {n} absence(s)", activity.key());
            }
            Ok(None) => {}
            Err(e) => return Err(format!("base de données : {e}")),
        }
    }
    Ok(closed)
}

/// Purge horaire : traces techniques de plus de 6 mois, justificatifs arrivés à échéance.
pub async fn purge_loop(state: AppState) {
    let mut interval = tokio::time::interval(Duration::from_secs(3600));
    loop {
        interval.tick().await;
        let now = Utc::now();
        match db::purge_traces(&state.pool, now).await {
            Ok(n) if n > 0 => tracing::info!("purge : {n} trace(s) technique(s) effacée(s)"),
            Ok(_) => {}
            Err(e) => tracing::error!("purge des traces : {e}"),
        }
        match db::purge_attachments(&state.pool, now).await {
            Ok(n) if n > 0 => tracing::info!("purge : {n} justificatif(s) effacé(s)"),
            Ok(_) => {}
            Err(e) => tracing::error!("purge des justificatifs : {e}"),
        }
    }
}
