use std::collections::HashSet;

use axum_extra::extract::cookie::Key;
use ipnet::IpNet;

use crate::domain::{email_in_domain, normalize_email, parse_networks};

#[derive(Clone, Debug)]
pub struct Config {
    pub database_url: String,
    pub bind_addr: String,
    /// URL publique du service, sans « / » final (ex. https://presences.normandieweb.school)
    pub public_base_url: String,
    pub google_client_id: String,
    pub google_client_secret: String,
    pub allowed_domain: String,
    pub superadmins: HashSet<String>,
    pub secure_cookies: bool,
    /// Service qui-fait-quoi (planning des étudiants, ≥ v1.2)
    pub qfq_url: String,
    pub qfq_api_key: String,
    /// Réseaux (IP publiques) du Wi-Fi de l'école. Vide = aucune déclaration possible.
    pub school_networks: Vec<IpNet>,
    /// On peut se déclarer à partir de « début − ouverture ».
    pub opening_minutes: i64,
    /// Une déclaration avant « début + tolérance » compte « présent ».
    pub tolerance_seconds: i64,
    /// Secret du QR code tournant.
    pub qr_secret: Vec<u8>,
    /// Durée de validité d'un code (le précédent est encore accepté).
    pub qr_period_seconds: i64,
    /// Après un scan valide, délai pour se connecter et confirmer.
    pub scan_validity_minutes: i64,
    /// Clé du service des écrans de planning (route /ecran/qr.svg).
    pub screen_api_key: String,
    /// Intervalle de la tâche de clôture.
    pub closing_interval_seconds: u64,
    /// Connexion simulée (feature `dev-login` + DEV_LOGIN=1).
    pub dev_login: bool,
}

fn var(name: &str) -> Result<String, String> {
    std::env::var(name)
        .map(|v| v.trim().to_string())
        .ok()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("variable d'environnement manquante : {name}"))
}

fn var_or(name: &str, default: &str) -> String {
    var(name).unwrap_or_else(|_| default.to_string())
}

fn number(name: &str, default: i64, min: i64, max: i64) -> Result<i64, String> {
    let raw = var_or(name, &default.to_string());
    let n: i64 = raw.parse().map_err(|_| format!("{name} doit être un nombre entier (« {raw} »)"))?;
    if !(min..=max).contains(&n) {
        return Err(format!("{name} doit être compris entre {min} et {max}"));
    }
    Ok(n)
}

impl Config {
    pub fn from_env() -> Result<(Config, Key), String> {
        let dev_login = cfg!(feature = "dev-login") && var_or("DEV_LOGIN", "0") == "1";

        let allowed_domain = var_or("ALLOWED_DOMAIN", "normandiewebschool.fr").to_lowercase();
        let public_base_url = var("PUBLIC_BASE_URL")?.trim_end_matches('/').to_string();

        let (google_client_id, google_client_secret) = if dev_login {
            (var_or("GOOGLE_CLIENT_ID", ""), var_or("GOOGLE_CLIENT_SECRET", ""))
        } else {
            (var("GOOGLE_CLIENT_ID")?, var("GOOGLE_CLIENT_SECRET")?)
        };

        // Séparateur « ; » (spec) ou « , » (comme l'outil d'avis).
        let superadmins: HashSet<String> = var_or("SUPERADMINS", "")
            .split([';', ','])
            .map(normalize_email)
            .filter(|e| !e.is_empty())
            .collect();
        for e in &superadmins {
            if !email_in_domain(e, &allowed_domain) {
                return Err(format!("SUPERADMINS : « {e} » n'est pas une adresse @{allowed_domain}"));
            }
        }
        if superadmins.is_empty() {
            tracing::warn!("SUPERADMINS est vide : personne ne pourra gérer les admins");
        }

        let secret = var("SESSION_SECRET")?;
        if secret.len() < 32 {
            return Err("SESSION_SECRET doit contenir au moins 32 caractères".into());
        }
        let key = Key::derive_from(secret.as_bytes());

        let qfq_api_key = var("QFQ_API_KEY")?;
        if qfq_api_key.len() < 24 {
            return Err("QFQ_API_KEY doit contenir au moins 24 caractères".into());
        }

        let school_networks = parse_networks(&var_or("RESEAUX_ECOLE", ""))
            .map_err(|e| format!("RESEAUX_ECOLE : {e}"))?;
        if school_networks.is_empty() {
            tracing::warn!("RESEAUX_ECOLE est vide : aucune déclaration ne sera acceptée (voir /admin/reseau)");
        }

        let qr_secret = var("QR_SECRET")?;
        if qr_secret.len() < 32 {
            return Err("QR_SECRET doit contenir au moins 32 caractères".into());
        }
        let screen_api_key = var("ECRAN_API_KEY")?;
        if screen_api_key.len() < 24 {
            return Err("ECRAN_API_KEY doit contenir au moins 24 caractères".into());
        }

        let config = Config {
            database_url: var("DATABASE_URL")?,
            bind_addr: var_or("BIND_ADDR", "0.0.0.0:8080"),
            secure_cookies: public_base_url.starts_with("https://"),
            public_base_url,
            google_client_id,
            google_client_secret,
            allowed_domain,
            superadmins,
            qfq_url: var_or("QFQ_URL", "http://qfq:8080"),
            qfq_api_key,
            school_networks,
            opening_minutes: number("OUVERTURE_MIN", 30, 0, 240)?,
            tolerance_seconds: number("TOLERANCE_SEC", 60, 0, 3600)?,
            qr_secret: qr_secret.into_bytes(),
            qr_period_seconds: number("QR_PERIODE_SEC", 30, 10, 300)?,
            scan_validity_minutes: number("SCAN_VALIDITE_MIN", 5, 1, 30)?,
            screen_api_key,
            closing_interval_seconds: number("CLOTURE_INTERVALLE_SEC", 60, 1, 3600)? as u64,
            dev_login,
        };
        Ok((config, key))
    }

    pub fn redirect_uri(&self) -> String {
        format!("{}/auth/callback", self.public_base_url)
    }
}
