//! Routes HTTP (spec § 5), authentification par clé d'API (§ 2) et journaux (§ 6).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::MySqlPool;

use crate::config::Config;
use crate::erp::{self, Activite, Etudiant, Source};
use crate::regles::{
    Groupe, Jour, Periode, Population, fin_estimee, iso_paris, jour_paris, masquer_emails, membres,
};

/// Durée maximale des périodes demandées (spec § 5).
pub const MAX_JOURS_ETUDIANT: i64 = 62;
pub const MAX_JOURS_ACTIVITES: i64 = 7;

#[derive(Clone)]
pub struct AppState {
    pub pool: MySqlPool,
    pub config: Arc<Config>,
}

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/etudiants/{email}/activites", get(activites_etudiant))
        .route("/etudiants/{email}/groupes", get(groupes_etudiant))
        .route("/groupes", get(liste_groupes))
        .route("/groupes/{id}/etudiants", get(etudiants_groupe))
        .route("/activites", get(activites_periode))
        .route(
            "/activites/{source}/{id}/etudiants",
            get(etudiants_activite),
        )
        .route_layer(middleware::from_fn_with_state(state.clone(), authentifier));
    Router::new()
        .merge(api)
        .route("/healthz", get(|| async { "ok" }))
        .route("/health", get(sante))
        .fallback(|| async { Erreur::Introuvable("route inconnue".into()) })
        .layer(middleware::from_fn(journaliser))
        .with_state(state)
}

// ------------------------------------------------------------------ erreurs

#[derive(Debug)]
pub enum Erreur {
    Requete(String),
    NonAutorise,
    Introuvable(String),
    Conflit(String),
    Erp(sqlx::Error),
}

impl From<sqlx::Error> for Erreur {
    fn from(e: sqlx::Error) -> Self {
        Erreur::Erp(e)
    }
}

impl IntoResponse for Erreur {
    fn into_response(self) -> Response {
        let (statut, code, message) = match self {
            Erreur::Requete(m) => (StatusCode::BAD_REQUEST, "requete_invalide", m),
            Erreur::NonAutorise => (
                StatusCode::UNAUTHORIZED,
                "non_autorise",
                "clé d'API absente ou invalide (en-tête Authorization: Bearer <clé>)".into(),
            ),
            Erreur::Introuvable(m) => (StatusCode::NOT_FOUND, "introuvable", m),
            Erreur::Conflit(m) => (StatusCode::CONFLICT, "conflit", m),
            Erreur::Erp(e) => match e {
                sqlx::Error::Io(_)
                | sqlx::Error::Tls(_)
                | sqlx::Error::PoolTimedOut
                | sqlx::Error::PoolClosed
                | sqlx::Error::WorkerCrashed => {
                    tracing::error!("ERP injoignable : {e}");
                    (
                        StatusCode::SERVICE_UNAVAILABLE,
                        "erp_injoignable",
                        "la base de l'ERP ne répond pas".into(),
                    )
                }
                _ => {
                    tracing::error!("erreur ERP : {e}");
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "erreur_interne",
                        "erreur lors de la lecture de l'ERP".into(),
                    )
                }
            },
        };
        let mut resp =
            (statut, Json(json!({ "erreur": code, "message": message }))).into_response();
        if statut == StatusCode::UNAUTHORIZED {
            resp.headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        resp
    }
}

type Reponse = Result<Json<Value>, Erreur>;

// ------------------------------------------------------------------ authentification et journaux

/// Nom du consommateur authentifié, transmis au journal par les extensions de la réponse.
#[derive(Clone)]
struct Consommateur(String);

/// Comparaison en temps constant (pour une longueur donnée).
fn egal(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn authentifier(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let fournie = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or("");
    let mut nom = None;
    for (n, cle) in &st.config.api_keys {
        if egal(cle.as_bytes(), fournie.as_bytes()) {
            nom = Some(n.clone());
        }
    }
    match nom {
        Some(n) => {
            let mut resp = next.run(req).await;
            resp.extensions_mut().insert(Consommateur(n));
            resp
        }
        None => Erreur::NonAutorise.into_response(),
    }
}

async fn journaliser(req: Request, next: Next) -> Response {
    let debut = Instant::now();
    let methode = req.method().clone();
    let chemin = masquer_emails(req.uri().path());
    let resp = next.run(req).await;
    if chemin != "/healthz" {
        let conso = resp
            .extensions()
            .get::<Consommateur>()
            .map_or("-", |c| c.0.as_str());
        tracing::info!(
            consommateur = conso,
            "{methode} {chemin} → {} ({} ms)",
            resp.status().as_u16(),
            debut.elapsed().as_millis()
        );
    }
    resp
}

/// Signale une anomalie de l'ERP une seule fois par exécution (évite de répéter à chaque appel).
fn signaler_une_fois(message: String) {
    static DEJA: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let mut deja = DEJA
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if deja.insert(message.clone()) {
        tracing::warn!("{message}");
    }
}

// ------------------------------------------------------------------ paramètres

#[derive(Deserialize)]
struct Params {
    du: Option<String>,
    au: Option<String>,
    date: Option<String>,
}

fn lire_date(nom: &str, v: &str) -> Result<NaiveDate, Erreur> {
    NaiveDate::parse_from_str(v.trim(), "%Y-%m-%d").map_err(|_| {
        Erreur::Requete(format!(
            "« {nom} » doit être une date AAAA-MM-JJ (reçu « {v} »)"
        ))
    })
}

impl Params {
    fn periode(&self, max_jours: i64) -> Result<Periode, Erreur> {
        let du = self
            .du
            .as_deref()
            .ok_or_else(|| Erreur::Requete("paramètre « du » manquant".into()))?;
        let au = self
            .au
            .as_deref()
            .ok_or_else(|| Erreur::Requete("paramètre « au » manquant".into()))?;
        Periode::new(lire_date("du", du)?, lire_date("au", au)?, max_jours).map_err(Erreur::Requete)
    }

    /// `date`, ou aujourd'hui (heure de Paris).
    fn date(&self) -> Result<NaiveDate, Erreur> {
        match self.date.as_deref() {
            Some(d) => lire_date("date", d),
            None => Ok(jour_paris(Utc::now())),
        }
    }
}

fn email_valide(cfg: &Config, brut: &str) -> Result<String, Erreur> {
    let email = brut.trim().to_lowercase();
    let suffixe = format!("@{}", cfg.mail_domaine);
    let local = email.strip_suffix(&suffixe).unwrap_or("");
    if local.is_empty() || local.contains('@') || local.contains(char::is_whitespace) {
        return Err(Erreur::Requete(format!(
            "l'email doit être une adresse {suffixe}"
        )));
    }
    Ok(email)
}

fn entier(nom: &str, v: &str) -> Result<i32, Erreur> {
    v.parse()
        .map_err(|_| Erreur::Requete(format!("« {nom} » doit être un nombre (reçu « {v} »)")))
}

// ------------------------------------------------------------------ chargements communs

/// Étudiant correspondant à un email (§ 4.1) : 404 si aucun, 409 si ambigu.
async fn identifier(st: &AppState, email: &str) -> Result<Etudiant, Erreur> {
    let trouves = erp::chercher_par_email(&st.pool, email, st.config.mail_type_ecole).await?;
    let personnes: BTreeSet<i32> = trouves.iter().map(|c| c.id_personne).collect();
    match (personnes.len(), trouves.len()) {
        (0, _) => {
            let message = if erp::email_connu(&st.pool, email, st.config.mail_type_ecole).await? {
                "cette adresse n'est rattachée à aucun profil étudiant actif"
            } else {
                "adresse inconnue de l'ERP"
            };
            Err(Erreur::Introuvable(message.into()))
        }
        (1, 1) => Ok(trouves
            .into_iter()
            .next()
            .map(|c| c.etudiant)
            .expect("une ligne")),
        (1, n) => Err(Erreur::Conflit(format!(
            "cette personne a {n} profils étudiants actifs dans l'ERP"
        ))),
        (n, _) => Err(Erreur::Conflit(format!(
            "cette adresse est attribuée à {n} personnes dans l'ERP ({})",
            personnes
                .iter()
                .map(|p| format!("personne {p}"))
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

async fn charger_groupes(pool: &MySqlPool) -> Result<Vec<Groupe>, Erreur> {
    let bruts = erp::groupes_actifs(pool).await?;
    Ok(bruts
        .into_iter()
        .map(|b| {
            let g = Groupe::depuis(b);
            if let Some(e) = &g.invalide {
                signaler_une_fois(format!(
                    "groupe {} « {} » : queryEtudiant non reconnue, le groupe ne contiendra personne : {e}",
                    g.id, g.nom
                ));
            }
            g
        })
        .collect())
}

/// Population de l'ERP (formations et contrats) sur une période.
async fn population(
    pool: &MySqlPool,
    ids: Option<&[i32]>,
    periode: &Periode,
) -> Result<Population, Erreur> {
    Ok(Population::new(
        erp::formations(pool, ids, periode).await?,
        erp::contrats(pool, ids, periode).await?,
        erp::inscriptions(pool, ids, periode).await?,
    ))
}

/// Étend la période au jour de début de la plus ancienne activité : l'appartenance aux groupes
/// se calcule à la date de début de chaque activité (§ 4.5), même si elle commence avant la période.
fn periode_couverte(periode: &Periode, activites: &[Activite]) -> Periode {
    let du = activites
        .iter()
        .map(|a| jour_paris(a.debut))
        .min()
        .map_or(periode.du, |d| d.min(periode.du));
    Periode { du, au: periode.au }
}

async fn etudiants_tries(st: &AppState, ids: &BTreeSet<i32>) -> Result<Vec<Etudiant>, Erreur> {
    let ids: Vec<i32> = ids.iter().copied().collect();
    let mut v: Vec<Etudiant> = erp::identites(&st.pool, &ids, st.config.mail_type_ecole)
        .await?
        .into_values()
        .collect();
    v.sort_by(|a, b| (&a.nom, &a.prenom, a.id_profil).cmp(&(&b.nom, &b.prenom, b.id_profil)));
    Ok(v)
}

// ------------------------------------------------------------------ JSON

#[derive(Serialize)]
struct ActiviteJson {
    source: Source,
    id: i32,
    debut: String,
    /// Toujours renseignée : réelle, ou estimée si l'ERP n'en donne pas (`fin_estimee`).
    fin: String,
    fin_estimee: bool,
    libelle: String,
    id_type: i32,
    #[serde(rename = "type")]
    type_: Option<String>,
    module: Option<String>,
    ue: Option<String>,
    groupes: Vec<i32>,
    intervenants: Vec<i32>,
    salles: Option<Vec<i32>>,
    site: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    etudiants: Option<Vec<Etudiant>>,
}

fn activite_json(a: Activite, etudiants: Option<Vec<Etudiant>>, cfg: &Config) -> ActiviteJson {
    let (fin, fin_estimee) = match a.fin {
        Some(f) => (f, false),
        None => (fin_estimee(a.debut, &cfg.fins_estimees), true),
    };
    ActiviteJson {
        source: a.source,
        id: a.id,
        debut: iso_paris(a.debut),
        fin: iso_paris(fin),
        fin_estimee,
        libelle: a.libelle,
        id_type: a.id_type,
        type_: a.type_,
        module: a.module,
        ue: a.ue,
        groupes: a.groupes,
        intervenants: a.intervenants,
        salles: a.salles,
        site: a.site,
        etudiants,
    }
}

fn periode_json(p: &Periode) -> Value {
    json!({ "du": p.du.to_string(), "au": p.au.to_string() })
}

fn groupe_json(g: &Groupe) -> Value {
    let mut v = json!({ "id": g.id, "nom": g.nom });
    if let Some(e) = &g.invalide {
        v["avertissement"] = json!(format!(
            "groupe invalide dans l'ERP, il ne contient personne : {e}"
        ));
    }
    v
}

// ------------------------------------------------------------------ routes

async fn sante(State(st): State<AppState>) -> Response {
    match erp::ping(&st.pool).await {
        Ok(()) => Json(json!({ "service": "ok", "erp": "ok" })).into_response(),
        Err(e) => {
            tracing::warn!("santé : ERP injoignable : {e}");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "service": "ok", "erp": "injoignable" })),
            )
                .into_response()
        }
    }
}

/// GET /etudiants/{email}/activites?du=&au=
async fn activites_etudiant(
    State(st): State<AppState>,
    Path(email): Path<String>,
    Query(q): Query<Params>,
) -> Reponse {
    let email = email_valide(&st.config, &email)?;
    let periode = q.periode(MAX_JOURS_ETUDIANT)?;
    let etudiant = identifier(&st, &email).await?;
    let activites = erp::activites(&st.pool, &periode).await?;
    let couverte = periode_couverte(&periode, &activites);
    let groupes = charger_groupes(&st.pool).await?;
    let ids = [etudiant.id_profil];
    let pop = population(&st.pool, Some(&ids), &couverte).await?;

    let par_jour: HashMap<NaiveDate, BTreeSet<i32>> = couverte
        .jours()
        .map(|j| {
            (
                j.date,
                pop.groupes_du_profil(etudiant.id_profil, &groupes, &j),
            )
        })
        .collect();
    let siennes: Vec<ActiviteJson> = activites
        .into_iter()
        .filter(|a| {
            par_jour
                .get(&jour_paris(a.debut))
                .is_some_and(|g| a.groupes.iter().any(|x| g.contains(x)))
        })
        .map(|a| activite_json(a, None, &st.config))
        .collect();

    Ok(Json(
        json!({ "etudiant": etudiant, "periode": periode_json(&periode), "activites": siennes }),
    ))
}

/// GET /etudiants/{email}/groupes?date=
async fn groupes_etudiant(
    State(st): State<AppState>,
    Path(email): Path<String>,
    Query(q): Query<Params>,
) -> Reponse {
    let email = email_valide(&st.config, &email)?;
    let date = q.date()?;
    let etudiant = identifier(&st, &email).await?;
    let groupes = charger_groupes(&st.pool).await?;
    let jour = Jour::new(date);
    let ids = [etudiant.id_profil];
    let pop = population(&st.pool, Some(&ids), &Periode::un_jour(date)).await?;

    let situation = pop.situation(etudiant.id_profil, &jour);
    let formations: Vec<Value> = situation
        .formations
        .iter()
        .map(|f| {
            json!({
                "annee": f.annee,
                "id_specialite": f.id_specialite,
                "id_maison": f.id_maison,
                "id_site": f.id_site,
                "debut": iso_paris(f.depart),
                "fin": f.fin.map(iso_paris),
            })
        })
        .collect();
    let ids_groupes = pop.groupes_du_profil(etudiant.id_profil, &groupes, &jour);
    let siens: Vec<Value> = groupes
        .iter()
        .filter(|g| ids_groupes.contains(&g.id))
        .map(groupe_json)
        .collect();

    Ok(Json(json!({
        "etudiant": etudiant,
        "date": date.to_string(),
        "statut": situation.statut,
        "formations": formations,
        "groupes": siens,
    })))
}

/// GET /groupes : les groupes actifs de l'ERP, triés par nom (v1.3).
async fn liste_groupes(State(st): State<AppState>) -> Reponse {
    let mut groupes = charger_groupes(&st.pool).await?;
    groupes.sort_by(|a, b| a.nom.to_lowercase().cmp(&b.nom.to_lowercase()).then(a.id.cmp(&b.id)));
    let liste: Vec<Value> = groupes.iter().map(groupe_json).collect();
    Ok(Json(json!({ "groupes": liste })))
}

/// GET /groupes/{id}/etudiants?date=
async fn etudiants_groupe(
    State(st): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<Params>,
) -> Reponse {
    let id = entier("id", &id)?;
    let date = q.date()?;
    let groupes = charger_groupes(&st.pool).await?;
    let groupe = groupes
        .iter()
        .find(|g| g.id == id)
        .ok_or_else(|| Erreur::Introuvable(format!("groupe {id} inconnu, supprimé ou archivé")))?;
    let jour = Jour::new(date);
    let pop = population(&st.pool, None, &Periode::un_jour(date)).await?;
    let ids: BTreeSet<i32> = pop
        .profils()
        .filter(|p| {
            pop.groupes_du_profil(*p, std::slice::from_ref(groupe), &jour)
                .contains(&id)
        })
        .collect();

    Ok(Json(json!({
        "groupe": groupe_json(groupe),
        "date": date.to_string(),
        "etudiants": etudiants_tries(&st, &ids).await?,
    })))
}

/// GET /activites?du=&au=
async fn activites_periode(State(st): State<AppState>, Query(q): Query<Params>) -> Reponse {
    let periode = q.periode(MAX_JOURS_ACTIVITES)?;
    let activites = erp::activites(&st.pool, &periode).await?;
    let couverte = periode_couverte(&periode, &activites);
    let groupes = charger_groupes(&st.pool).await?;
    let pop = population(&st.pool, None, &couverte).await?;

    // Index « groupe → étudiants », calculé une fois par jour de début d'activité.
    let mut index_par_jour = HashMap::new();
    let mut par_activite = Vec::with_capacity(activites.len());
    for a in &activites {
        let date = jour_paris(a.debut);
        let index = index_par_jour
            .entry(date)
            .or_insert_with(|| pop.index_du_jour(&groupes, &Jour::new(date)));
        par_activite.push(membres(index, &a.groupes));
    }
    let tous: BTreeSet<i32> = par_activite.iter().flatten().copied().collect();
    let identites: HashMap<i32, Etudiant> = etudiants_tries(&st, &tous)
        .await?
        .into_iter()
        .map(|e| (e.id_profil, e))
        .collect();

    let liste: Vec<ActiviteJson> = activites
        .into_iter()
        .zip(par_activite)
        .map(|(a, ids)| {
            let mut etudiants: Vec<Etudiant> = ids
                .iter()
                .filter_map(|i| identites.get(i).cloned())
                .collect();
            etudiants.sort_by(|x, y| {
                (&x.nom, &x.prenom, x.id_profil).cmp(&(&y.nom, &y.prenom, y.id_profil))
            });
            activite_json(a, Some(etudiants), &st.config)
        })
        .collect();

    Ok(Json(
        json!({ "periode": periode_json(&periode), "activites": liste }),
    ))
}

/// GET /activites/{source}/{id}/etudiants
async fn etudiants_activite(
    State(st): State<AppState>,
    Path((source, id)): Path<(String, String)>,
) -> Reponse {
    let source = match source.as_str() {
        "seance" => Source::Seance,
        "prestation" => Source::Prestation,
        _ => {
            return Err(Erreur::Requete(
                "« source » doit valoir « seance » ou « prestation »".into(),
            ));
        }
    };
    let id = entier("id", &id)?;
    let activite = erp::activite(&st.pool, source, id)
        .await?
        .ok_or_else(|| Erreur::Introuvable("activité inconnue ou supprimée".into()))?;
    let date = jour_paris(activite.debut);
    let groupes = charger_groupes(&st.pool).await?;
    let pop = population(&st.pool, None, &Periode::un_jour(date)).await?;
    let index = pop.index_du_jour(&groupes, &Jour::new(date));
    let ids = membres(&index, &activite.groupes);

    Ok(Json(json!({
        "activite": activite_json(activite, None, &st.config),
        "etudiants": etudiants_tries(&st, &ids).await?,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        Config {
            erp_database_url: String::new(),
            bind_addr: String::new(),
            api_keys: vec![],
            mail_type_ecole: 1,
            mail_domaine: "normandiewebschool.fr".into(),
            fins_estimees: vec![],
        }
    }

    #[test]
    fn validation_des_emails() {
        assert_eq!(
            email_valide(&cfg(), " Paul.Martin@NormandieWebSchool.fr ").unwrap(),
            "paul.martin@normandiewebschool.fr"
        );
        for mauvais in [
            "paul@gmail.com",
            "@normandiewebschool.fr",
            "a@b@normandiewebschool.fr",
            "pa ul@normandiewebschool.fr",
            "",
        ] {
            assert!(email_valide(&cfg(), mauvais).is_err(), "{mauvais}");
        }
    }

    #[test]
    fn comparaison_des_cles() {
        assert!(egal(b"abc", b"abc"));
        assert!(!egal(b"abc", b"abd"));
        assert!(!egal(b"abc", b"ab"));
        assert!(!egal(b"", b"x"));
    }
}
