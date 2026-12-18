//! Tests de bout en bout sur une base MySQL de test (données fictives de tests/fixtures).
//!
//! Ils ne s'exécutent que si TEST_ERP_DATABASE_URL est définie, par exemple :
//!   cat tests/fixtures/*.sql | mysql -uroot
//!   TEST_ERP_DATABASE_URL=mysql://qfq:qfq@127.0.0.1:3306/auto cargo test -p qui-fait-quoi
//! L'utilisateur « qfq » a les mêmes droits par colonne qu'en production : toute requête qui
//! lirait une colonne non autorisée fait échouer ces tests.

use std::str::FromStr;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use qui_fait_quoi::api::{AppState, router};
use qui_fait_quoi::config::Config;
use serde_json::Value;
use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions};
use tower::ServiceExt;

const CLE: &str = "cle-de-test-suffisamment-longue";

fn app() -> Option<Router> {
    let Ok(url) = std::env::var("TEST_ERP_DATABASE_URL") else {
        eprintln!("TEST_ERP_DATABASE_URL non définie : tests d'intégration ignorés");
        return None;
    };
    let options = MySqlConnectOptions::from_str(&url)
        .unwrap()
        .timezone(Some("+00:00".to_string()));
    let pool = MySqlPoolOptions::new()
        .max_connections(2)
        .connect_lazy_with(options);
    let config = Config {
        erp_database_url: url,
        bind_addr: String::new(),
        api_keys: vec![("tests".into(), CLE.into())],
        mail_type_ecole: 1,
        mail_domaine: "normandiewebschool.fr".into(),
        fins_estimees: qui_fait_quoi::regles::lire_heures("12:30,17:00").unwrap(),
    };
    Some(router(AppState {
        pool,
        config: Arc::new(config),
    }))
}

async fn appel_avec(app: &Router, uri: &str, cle: Option<&str>) -> (StatusCode, Value) {
    let mut req = Request::get(uri);
    if let Some(c) = cle {
        req = req.header("Authorization", format!("Bearer {c}"));
    }
    let resp = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let statut = resp.status();
    let corps = resp.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&corps)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&corps).into()));
    (statut, json)
}

async fn appel(app: &Router, uri: &str) -> (StatusCode, Value) {
    appel_avec(app, uri, Some(CLE)).await
}

/// Identifiants des activités d'une réponse.
fn ids(v: &Value) -> Vec<i64> {
    v["activites"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_i64().unwrap())
        .collect()
}

/// Identifiants de profil d'une liste d'étudiants.
fn profils(v: &Value) -> Vec<i64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|e| e["id_profil"].as_i64().unwrap())
        .collect()
}

/// Statut renvoyé par /groupes : (alternant, initial).
fn statut(v: &Value) -> (bool, bool) {
    (
        v["statut"]["alternant"].as_bool().unwrap(),
        v["statut"]["initial"].as_bool().unwrap(),
    )
}

fn groupes(v: &Value) -> Vec<i64> {
    v["groupes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["id"].as_i64().unwrap())
        .collect()
}

const E: &str = "%40normandiewebschool.fr";

#[tokio::test]
async fn authentification_et_sante() {
    let Some(app) = app() else { return };
    let uri = format!("/etudiants/alice.martin{E}/groupes");
    assert_eq!(
        appel_avec(&app, &uri, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (s, v) = appel_avec(&app, &uri, Some("mauvaise-cle-mauvaise-cle-mauvaise")).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert_eq!(v["erreur"], "non_autorise");
    assert_eq!(appel(&app, &uri).await.0, StatusCode::OK);

    let (s, v) = appel_avec(&app, "/healthz", None).await;
    assert_eq!((s, v), (StatusCode::OK, Value::String("ok".into())));
    let (s, v) = appel_avec(&app, "/health", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["erp"], "ok");
    assert_eq!(appel(&app, "/nexiste/pas").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn activites_d_une_etudiante() {
    let Some(app) = app() else { return };
    let (s, v) = appel(
        &app,
        &format!("/etudiants/Alice.Martin{E}/activites?du=2026-11-23&au=2026-11-27"),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["etudiant"]["email"], "alice.martin@normandiewebschool.fr");
    assert_eq!(v["etudiant"]["id_profil"], 1);
    assert_eq!(v["periode"]["du"], "2026-11-23");
    // Séminaire commencé le 20/11, cours du 23, hackathon du 24 à 0 h 30 (Paris), jury du 27.
    // Pas les séances archivée (1004) ni supprimée (1005), ni la prestation supprimée (2002).
    assert_eq!(ids(&v), vec![1011, 1001, 1010, 2001]);

    let cours = &v["activites"][1];
    assert_eq!(cours["source"], "seance");
    assert_eq!(cours["debut"], "2026-11-23T09:00:00+01:00");
    assert_eq!(cours["fin"], "2026-11-23T12:30:00+01:00");
    assert_eq!(cours["fin_estimee"], false);
    assert_eq!(cours["libelle"], "Rust avancé");
    assert_eq!(cours["module"], "Programmation");
    assert_eq!(cours["ue"], "UE1");
    assert_eq!(cours["salles"], serde_json::json!([3, 4]));
    assert_eq!(cours["intervenants"], serde_json::json!([7]));
    assert_eq!(cours["site"], 1);
    assert!(cours.get("etudiants").is_none());

    let jury = &v["activites"][3];
    assert_eq!(jury["source"], "prestation");
    // Prestation sans durée : fin estimée à 12 h 30 (début à 10 h, heure de Paris).
    assert_eq!(jury["debut"], "2026-11-27T10:00:00+01:00");
    assert_eq!(jury["fin"], "2026-11-27T12:30:00+01:00");
    assert_eq!(jury["fin_estimee"], true);
    assert_eq!(jury["type"], "Formation");
    assert_eq!(jury["salles"], Value::Null);
}

#[tokio::test]
async fn groupes_recalcules_a_la_date_de_chaque_activite() {
    let Some(app) = app() else { return };
    // Bruno : A2 initial jusqu'au 14/09, alternant ensuite.
    let (_, v) = appel(
        &app,
        &format!("/etudiants/bruno.petit{E}/activites?du=2026-09-07&au=2026-09-27"),
    )
    .await;
    assert_eq!(ids(&v), vec![1007, 1009]);
    let (_, v) = appel(
        &app,
        &format!("/etudiants/bruno.petit{E}/groupes?date=2026-09-10"),
    )
    .await;
    // Inscrit en initial jusqu'au 14/09.
    assert_eq!((statut(&v), groupes(&v)), ((false, true), vec![3]));
    let (_, v) = appel(
        &app,
        &format!("/etudiants/bruno.petit{E}/groupes?date=2026-09-20"),
    )
    .await;
    // Alternant à partir du 15/09.
    assert_eq!((statut(&v), groupes(&v)), ((true, false), vec![2]));
    assert_eq!(v["formations"][0]["annee"], 2);
    assert_eq!(v["formations"][0]["id_site"], 1);
    // En juin, il était en A1.
    let (_, v) = appel(
        &app,
        &format!("/etudiants/bruno.petit{E}/groupes?date=2026-06-15"),
    )
    .await;
    assert_eq!(groupes(&v), vec![1]);

    // Chloé : alternante jusqu'à la rupture du 31/10, inscrite en initial à partir du 01/11.
    let (_, v) = appel(
        &app,
        &format!("/etudiants/chloe.durand{E}/activites?du=2026-10-26&au=2026-11-06"),
    )
    .await;
    assert_eq!(ids(&v), vec![1012, 1014]);

    // David : contrat SFP = alternant ; son inscription en initial est supprimée.
    let (_, v) = appel(
        &app,
        &format!("/etudiants/david.leroy{E}/groupes?date=2026-11-23"),
    )
    .await;
    assert_eq!((statut(&v), groupes(&v)), ((true, false), vec![2]));

    // Gaëlle : contrat supprimé, inscrite en initial ; maison 3 acceptée par le groupe 1.
    let (_, v) = appel(
        &app,
        &format!("/etudiants/gaelle.laurent{E}/groupes?date=2026-11-23"),
    )
    .await;
    assert_eq!((statut(&v), groupes(&v)), ((false, true), vec![1]));

    // Emma : A3 entrée le 1er septembre 2026 à 0 h (Paris) : promotion 2026 (groupe 7) et pas 2025
    // (groupe 11, borne « < 2026-09-01 00:00:00 » à l'heure de Paris). Ni initiale ni alternante.
    let (_, v) = appel(
        &app,
        &format!("/etudiants/emma.menard{E}/groupes?date=2026-11-23"),
    )
    .await;
    assert_eq!((statut(&v), groupes(&v)), ((false, false), vec![7]));
    // Nom accentué lu dans une colonne latin1 ; pas la séance 1016 (promotion 2025).
    let (_, v) = appel(
        &app,
        &format!("/etudiants/emma.menard{E}/activites?du=2026-11-23&au=2026-11-27"),
    )
    .await;
    assert_eq!(ids(&v), vec![1003, 2001]);
    assert_eq!(v["etudiant"]["nom"], "MÉNARD");

    // Hugo : formation terminée en juin, plus aucun groupe.
    let (_, v) = appel(
        &app,
        &format!("/etudiants/hugo.michel{E}/activites?du=2026-11-23&au=2026-11-27"),
    )
    .await;
    assert_eq!(ids(&v), Vec::<i64>::new());
}

#[tokio::test]
async fn identification_par_email() {
    let Some(app) = app() else { return };
    let cas = [
        ("gaelle.perso", StatusCode::NOT_FOUND, "adresse inconnue"), // adresse de type « Personnel »
        ("gaelle.ancienne", StatusCode::NOT_FOUND, "adresse inconnue"), // adresse supprimée
        ("inconnu", StatusCode::NOT_FOUND, "adresse inconnue"),
        ("farid.simon", StatusCode::NOT_FOUND, "aucun profil"), // profil supprimé
        ("julien.bernard", StatusCode::NOT_FOUND, "aucun profil"), // intervenant
        ("karim.roux", StatusCode::NOT_FOUND, "aucun profil"),  // personne supprimée
        ("garcia", StatusCode::CONFLICT, "2 personnes"),
        ("lea.fournier", StatusCode::CONFLICT, "2 profils"),
    ];
    for (local, statut, message) in cas {
        let (s, v) = appel(&app, &format!("/etudiants/{local}{E}/groupes")).await;
        assert_eq!(s, statut, "{local} : {v}");
        assert!(
            v["message"].as_str().unwrap().contains(message),
            "{local} : {v}"
        );
    }
    let (s, v) = appel(&app, "/etudiants/alice%40gmail.com/groupes").await;
    assert_eq!(
        (s, v["erreur"].clone()),
        (StatusCode::BAD_REQUEST, Value::from("requete_invalide"))
    );
}

#[tokio::test]
async fn parametres_invalides() {
    let Some(app) = app() else { return };
    let base = format!("/etudiants/alice.martin{E}/activites");
    for q in [
        "",
        "?du=2026-11-23",
        "?du=2026-11-23&au=2026-11-22",
        "?du=2026-01-01&au=2026-03-31",
        "?du=23/11/2026&au=2026-11-27",
    ] {
        let (s, v) = appel(&app, &format!("{base}{q}")).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{q} : {v}");
    }
    assert_eq!(
        appel(&app, "/activites?du=2026-11-01&au=2026-11-30")
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        appel(&app, "/groupes/abc/etudiants").await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        appel(&app, "/activites/cours/1/etudiants").await.0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn liste_des_groupes() {
    let Some(app) = app() else { return };
    let (s, v) = appel(&app, "/groupes").await;
    assert_eq!(s, StatusCode::OK);
    let groupes = v["groupes"].as_array().unwrap();
    assert!(!groupes.is_empty());
    assert!(groupes.iter().all(|g| g["id"].is_i64() && g["nom"].is_string()));
    // Triés par nom, sans tenir compte des majuscules.
    let noms: Vec<String> = groupes.iter().map(|g| g["nom"].as_str().unwrap().to_lowercase()).collect();
    let mut tries = noms.clone();
    tries.sort();
    assert_eq!(noms, tries);
    assert_eq!(appel_avec(&app, "/groupes", None).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn etudiants_d_un_groupe() {
    let Some(app) = app() else { return };
    let (s, v) = appel(&app, "/groupes/1/etudiants?date=2026-11-23").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["groupe"]["nom"], "A1 - Groupe 1");
    // Triés par nom : FOURNIER ×2, GARCIA Ines, GARCIA Inès, LAURENT, MARTIN.
    // Absents : Hugo (formation terminée), Farid (profil supprimé), Karim (personne supprimée).
    assert_eq!(profils(&v["etudiants"]), vec![12, 13, 10, 9, 7, 1]);
    assert_eq!(
        v["etudiants"][5]["email"],
        "alice.martin@normandiewebschool.fr"
    );

    // ERTG (obsolète), requête vide (Externe), listes « IN() », promotion 2025 : personne.
    for id in [4, 5, 10, 11] {
        let (_, v) = appel(&app, &format!("/groupes/{id}/etudiants?date=2026-11-23")).await;
        assert_eq!(profils(&v["etudiants"]), Vec::<i64>::new(), "groupe {id}");
    }
    // Requête non reconnue : personne, avec un avertissement.
    let (_, v) = appel(&app, "/groupes/6/etudiants?date=2026-11-23").await;
    assert!(
        v["groupe"]["avertissement"]
            .as_str()
            .unwrap()
            .contains("couleur")
    );
    assert_eq!(profils(&v["etudiants"]), Vec::<i64>::new());
    // Promotion 2026 des A3 : Emma.
    let (_, v) = appel(&app, "/groupes/7/etudiants?date=2026-11-23").await;
    assert_eq!(profils(&v["etudiants"]), vec![5]);
    // Groupes archivé et supprimé : introuvables.
    for id in [8, 9, 999] {
        assert_eq!(
            appel(&app, &format!("/groupes/{id}/etudiants")).await.0,
            StatusCode::NOT_FOUND
        );
    }
}

#[tokio::test]
async fn activites_d_une_semaine() {
    let Some(app) = app() else { return };
    let (s, v) = appel(&app, "/activites?du=2026-11-23&au=2026-11-27").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        ids(&v),
        vec![
            1011, 1001, 1010, 1002, 1015, 1003, 1016, 1006, 1017, 2001, 2003
        ]
    );
    let par_id = |id: i64| {
        v["activites"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == id)
            .unwrap()
            .clone()
    };

    // Séance sans dateEnd (début 15 h à Paris) : fin estimée à 17 h.
    assert_eq!(par_id(1017)["fin"], "2026-11-26T17:00:00+01:00");
    assert_eq!(par_id(1017)["fin_estimee"], true);
    // Prestation commencée à 11 h : 12 h 30.
    assert_eq!(par_id(2003)["fin"], "2026-11-27T12:30:00+01:00");

    // A2 le 24/11 : Chloé (initiale depuis la rupture, groupe 3), David (SFP, groupe 2), Bruno (groupe 2).
    assert_eq!(profils(&par_id(1002)["etudiants"]), vec![3, 4, 2]);
    // Sans groupe, ou seulement des groupes vides : aucun étudiant.
    for id in [1006, 1015, 1016, 1017, 2003] {
        assert_eq!(
            profils(&par_id(id)["etudiants"]),
            Vec::<i64>::new(),
            "activité {id}"
        );
    }
    // Jury : groupe 1 + A3 (Emma).
    assert_eq!(
        profils(&par_id(2001)["etudiants"]),
        vec![12, 13, 10, 9, 7, 1, 5]
    );
}

#[tokio::test]
async fn etudiants_d_une_activite() {
    let Some(app) = app() else { return };
    // Hackathon : 23/11 23 h 30 UTC = 24/11 0 h 30 à Paris.
    let (s, v) = appel(&app, "/activites/seance/1010/etudiants").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["activite"]["debut"], "2026-11-24T00:30:00+01:00");
    assert_eq!(profils(&v["etudiants"]), vec![12, 13, 10, 9, 7, 1]);

    let (_, v) = appel(&app, "/activites/prestation/2001/etudiants").await;
    assert_eq!(v["activite"]["type"], "Formation");
    assert_eq!(profils(&v["etudiants"]).len(), 7);

    for uri in [
        "/activites/seance/1004/etudiants",
        "/activites/seance/1005/etudiants",
        "/activites/prestation/2002/etudiants",
    ] {
        assert_eq!(appel(&app, uri).await.0, StatusCode::NOT_FOUND, "{uri}");
    }
}
