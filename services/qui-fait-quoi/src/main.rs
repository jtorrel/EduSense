use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use qui_fait_quoi::api::{AppState, router};
use qui_fait_quoi::config::Config;
use qui_fait_quoi::erp;
use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn")),
        )
        .init();

    if let Err(e) = run().await {
        tracing::error!("{e}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let config = Config::from_env()?;

    // Les TIMESTAMP de l'ERP sont lus en UTC.
    let options = MySqlConnectOptions::from_str(&config.erp_database_url)
        .map_err(|e| format!("ERP_DATABASE_URL invalide : {e}"))?
        .timezone(Some("+00:00".to_string()));
    // Connexion paresseuse : le service démarre même si le tunnel vers l'ERP n'est pas encore prêt.
    let pool = MySqlPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(5))
        .connect_lazy_with(options);
    match erp::ping(&pool).await {
        Ok(()) => tracing::info!("ERP joignable"),
        Err(e) => tracing::warn!(
            "ERP injoignable au démarrage ({e}) : le service démarre quand même, voir /health"
        ),
    }

    let bind = config.bind_addr.clone();
    tracing::info!("{} consommateur(s) autorisé(s)", config.api_keys.len());
    let app = router(AppState {
        pool,
        config: Arc::new(config),
    });
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .map_err(|e| format!("impossible d'écouter sur {bind} : {e}"))?;
    tracing::info!("QuiFaitQuoi écoute sur {bind}");
    axum::serve(listener, app)
        .with_graceful_shutdown(arret())
        .await
        .map_err(|e| e.to_string())
}

async fn arret() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
}
