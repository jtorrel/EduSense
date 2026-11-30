/// Configuration lue dans les variables d'environnement (voir `.env.example`).
#[derive(Clone, Debug)]
pub struct Config {
    pub erp_database_url: String,
    pub bind_addr: String,
    /// Clés d'API : (nom du consommateur, clé).
    pub api_keys: Vec<(String, String)>,
    /// `mail.idType` des adresses école (1 = « Normandie web school »).
    pub mail_type_ecole: i32,
    /// Domaine des adresses école, en minuscules.
    pub mail_domaine: String,
    /// Heures de fin des activités sans fin connue (voir `regles::fin_estimee`).
    pub fins_estimees: Vec<chrono::NaiveTime>,
}

/// Heures de fin par défaut des prestations : fin de matinée, fin d'après-midi.
pub const FINS_ESTIMEES_DEFAUT: &str = "12:30,17:00";

/// Longueur minimale d'une clé d'API.
const LONGUEUR_MIN_CLE: usize = 24;

fn var(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn requise(name: &str) -> Result<String, String> {
    var(name).ok_or_else(|| format!("variable d'environnement manquante : {name}"))
}

/// Lit `API_KEYS` : `nom:clé;nom2:clé2`.
pub fn lire_api_keys(s: &str) -> Result<Vec<(String, String)>, String> {
    let mut cles: Vec<(String, String)> = Vec::new();
    for entree in s.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let (nom, cle) = entree
            .split_once(':')
            .map(|(n, c)| (n.trim().to_string(), c.trim().to_string()))
            .ok_or_else(|| {
                format!(
                    "API_KEYS : « {nom} » doit être de la forme nom:clé",
                    nom = entree.split(':').next().unwrap_or("")
                )
            })?;
        if nom.is_empty()
            || !nom
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(format!("API_KEYS : nom de consommateur invalide « {nom} »"));
        }
        if cle.len() < LONGUEUR_MIN_CLE {
            return Err(format!(
                "API_KEYS : la clé de « {nom} » est trop courte (au moins {LONGUEUR_MIN_CLE} caractères, ex. openssl rand -hex 24)"
            ));
        }
        if cles.iter().any(|(n, c)| *n == nom || *c == cle) {
            return Err(format!("API_KEYS : nom ou clé en double (« {nom} »)"));
        }
        cles.push((nom, cle));
    }
    if cles.is_empty() {
        return Err("API_KEYS ne contient aucune clé".into());
    }
    Ok(cles)
}

impl Config {
    pub fn from_env() -> Result<Config, String> {
        let mail_type_ecole = var("MAIL_TYPE_ECOLE")
            .unwrap_or_else(|| "1".into())
            .parse()
            .map_err(|_| "MAIL_TYPE_ECOLE doit être un nombre".to_string())?;
        Ok(Config {
            erp_database_url: requise("ERP_DATABASE_URL")?,
            bind_addr: var("BIND_ADDR").unwrap_or_else(|| "0.0.0.0:8080".into()),
            api_keys: lire_api_keys(&requise("API_KEYS")?)?,
            mail_type_ecole,
            fins_estimees: crate::regles::lire_heures(
                &var("FINS_ESTIMEES").unwrap_or_else(|| FINS_ESTIMEES_DEFAUT.into()),
            )
            .map_err(|e| format!("FINS_ESTIMEES : {e}"))?,
            mail_domaine: var("MAIL_DOMAINE")
                .unwrap_or_else(|| "normandiewebschool.fr".into())
                .to_lowercase(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cles_d_api() {
        let k = "a".repeat(24);
        let k2 = "b".repeat(30);
        let cles = lire_api_keys(&format!(" avis:{k} ; front : {k2};")).unwrap();
        assert_eq!(cles, vec![("avis".into(), k.clone()), ("front".into(), k2)]);
        assert!(lire_api_keys("").is_err());
        assert!(lire_api_keys("avis").is_err());
        assert!(lire_api_keys("avis:courte").is_err());
        assert!(
            lire_api_keys(&format!("avis:{k};autre:{k}")).is_err(),
            "clé en double"
        );
        assert!(lire_api_keys(&format!("mauvais nom:{k}")).is_err());
    }
}
