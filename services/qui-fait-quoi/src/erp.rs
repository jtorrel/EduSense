//! Lecture de la base ERP `auto`. Uniquement des SELECT, sur les colonnes autorisées à
//! l'utilisateur MySQL `qfq` (spec § 7) : toute nouvelle colonne doit y être ajoutée.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::mysql::MySqlRow;
use sqlx::{AssertSqlSafe, MySql, MySqlPool, QueryBuilder, Row};

use crate::regles::{Contrat, Formation, GroupeBrut, Inscription, Periode, entiers};

pub type Resultat<T> = Result<T, sqlx::Error>;

/// Identité minimale d'un étudiant (spec § 5).
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Etudiant {
    pub email: Option<String>,
    pub nom: String,
    pub prenom: String,
    pub id_profil: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Seance,
    Prestation,
}

#[derive(Clone, Debug)]
pub struct Activite {
    pub source: Source,
    pub id: i32,
    pub debut: DateTime<Utc>,
    pub fin: Option<DateTime<Utc>>,
    pub libelle: String,
    pub id_type: i32,
    pub type_: Option<String>,
    pub module: Option<String>,
    pub ue: Option<String>,
    pub groupes: Vec<i32>,
    pub intervenants: Vec<i32>,
    pub salles: Option<Vec<i32>>,
    pub site: Option<i32>,
}

fn non_vide(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

// ------------------------------------------------------------------ santé

pub async fn ping(pool: &MySqlPool) -> Resultat<()> {
    sqlx::query("SELECT 1").execute(pool).await.map(|_| ())
}

// ------------------------------------------------------------------ groupes

pub async fn groupes_actifs(pool: &MySqlPool) -> Resultat<Vec<GroupeBrut>> {
    let rows = sqlx::query(
        "SELECT id, nom, queryEtudiant
         FROM planning_NWS_groupes
         WHERE supprime IS NULL AND notion_archived = 0
         ORDER BY id",
    )
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(GroupeBrut {
                id: r.try_get("id")?,
                nom: r.try_get("nom")?,
                requete: r.try_get("queryEtudiant")?,
            })
        })
        .collect()
}

// ------------------------------------------------------------------ étudiants

/// Résultat de la recherche par email (§ 4.1) : une ligne par couple personne / profil.
#[derive(Debug)]
pub struct Correspondance {
    pub id_personne: i32,
    pub etudiant: Etudiant,
}

pub async fn chercher_par_email(
    pool: &MySqlPool,
    email: &str,
    type_ecole: i32,
) -> Resultat<Vec<Correspondance>> {
    let rows = sqlx::query(
        "SELECT DISTINCT pp.id AS id_personne, p.id AS id_profil, pp.nom, pp.prenom
         FROM mail m
         JOIN personnePhysique pp ON pp.id = m.idUser AND pp.supprime IS NULL
         JOIN profilEtudiant p ON p.idPhysique = pp.id AND p.supprime IS NULL
         WHERE m.data = ? AND m.idType = ? AND m.supprime IS NULL
         ORDER BY pp.id, p.id",
    )
    .bind(email)
    .bind(type_ecole)
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(Correspondance {
                id_personne: r.try_get("id_personne")?,
                etudiant: Etudiant {
                    email: Some(email.to_string()),
                    nom: r.try_get("nom")?,
                    prenom: r.try_get("prenom")?,
                    id_profil: r.try_get("id_profil")?,
                },
            })
        })
        .collect()
}

/// Le domaine des emails est-il connu de l'ERP, même sans profil étudiant ? (pour les messages d'erreur)
pub async fn email_connu(pool: &MySqlPool, email: &str, type_ecole: i32) -> Resultat<bool> {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM mail WHERE data = ? AND idType = ? AND supprime IS NULL",
    )
    .bind(email)
    .bind(type_ecole)
    .fetch_one(pool)
    .await?;
    Ok(n > 0)
}

/// Identités des profils demandés (les profils ou personnes supprimés sont absents du résultat).
/// Si une personne a plusieurs adresses école actives, la plus récente est retenue.
pub async fn identites(
    pool: &MySqlPool,
    ids: &[i32],
    type_ecole: i32,
) -> Resultat<HashMap<i32, Etudiant>> {
    let mut out = HashMap::new();
    for lot in ids.chunks(1000) {
        let mut q: QueryBuilder<MySql> = QueryBuilder::new(
            "SELECT p.id AS id_profil, pp.nom, pp.prenom,
                (SELECT m.data FROM mail m
                 WHERE m.idUser = pp.id AND m.idType = ",
        );
        q.push_bind(type_ecole);
        q.push(
            " AND m.supprime IS NULL AND m.data <> '' ORDER BY m.id DESC LIMIT 1) AS email
             FROM profilEtudiant p
             JOIN personnePhysique pp ON pp.id = p.idPhysique AND pp.supprime IS NULL
             WHERE p.supprime IS NULL AND p.id IN (",
        );
        let mut sep = q.separated(", ");
        for id in lot {
            sep.push_bind(*id);
        }
        q.push(")");
        for r in q.build().fetch_all(pool).await? {
            let e = Etudiant {
                email: r
                    .try_get::<Option<String>, _>("email")?
                    .map(|s| s.to_lowercase()),
                nom: r.try_get("nom")?,
                prenom: r.try_get("prenom")?,
                id_profil: r.try_get("id_profil")?,
            };
            out.insert(e.id_profil, e);
        }
    }
    Ok(out)
}

/// Ajoute « AND <colonne> IN (…) » si une liste de profils est donnée.
fn filtre_profils(q: &mut QueryBuilder<MySql>, colonne: &str, ids: Option<&[i32]>) {
    if let Some(ids) = ids {
        q.push(format!(" AND {colonne} IN ("));
        let mut sep = q.separated(", ");
        for id in ids {
            sep.push_bind(*id);
        }
        q.push(")");
    }
}

/// Formations qui recoupent la période, pour les profils donnés (ou tous les profils non supprimés).
pub async fn formations(
    pool: &MySqlPool,
    ids: Option<&[i32]>,
    periode: &Periode,
) -> Resultat<Vec<Formation>> {
    if ids.is_some_and(<[i32]>::is_empty) {
        return Ok(Vec::new());
    }
    let mut q: QueryBuilder<MySql> = QueryBuilder::new(
        "SELECT f.idEtudiant, f.dateDepart, f.dateFin, f.annee, f.idSpecialite, f.idMaison, f.idSite
         FROM profilEtudiantFormationNWS f
         JOIN profilEtudiant p ON p.id = f.idEtudiant AND p.supprime IS NULL
         WHERE f.supprime IS NULL AND f.dateDepart < ",
    );
    q.push_bind(periode.fin());
    q.push(" AND (f.dateFin IS NULL OR f.dateFin >= ");
    q.push_bind(periode.debut());
    q.push(")");
    filtre_profils(&mut q, "f.idEtudiant", ids);
    q.build()
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| {
            Ok(Formation {
                id_profil: r.try_get("idEtudiant")?,
                depart: r.try_get("dateDepart")?,
                fin: r.try_get("dateFin")?,
                annee: r.try_get("annee")?,
                id_specialite: r.try_get("idSpecialite")?,
                id_maison: r.try_get("idMaison")?,
                id_site: r.try_get("idSite")?,
            })
        })
        .collect()
}

/// Contrats d'alternance qui recoupent la période (la rupture est vérifiée jour par jour).
pub async fn contrats(
    pool: &MySqlPool,
    ids: Option<&[i32]>,
    periode: &Periode,
) -> Resultat<Vec<Contrat>> {
    if ids.is_some_and(<[i32]>::is_empty) {
        return Ok(Vec::new());
    }
    let mut q: QueryBuilder<MySql> = QueryBuilder::new(
        "SELECT idEtudiant, dateDepart, dateFin, dateRuptureContrat
         FROM profilEtudiantAlternants
         WHERE supprime IS NULL AND dateDepart < ",
    );
    q.push_bind(periode.fin());
    q.push(" AND (dateFin IS NULL OR dateFin >= ");
    q.push_bind(periode.debut());
    q.push(")");
    filtre_profils(&mut q, "idEtudiant", ids);
    q.build()
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| {
            Ok(Contrat {
                id_profil: r.try_get("idEtudiant")?,
                depart: r.try_get("dateDepart")?,
                fin: r.try_get("dateFin")?,
                rupture: r.try_get("dateRuptureContrat")?,
            })
        })
        .collect()
}

/// Inscriptions en formation initiale qui recoupent la période.
pub async fn inscriptions(
    pool: &MySqlPool,
    ids: Option<&[i32]>,
    periode: &Periode,
) -> Resultat<Vec<Inscription>> {
    if ids.is_some_and(<[i32]>::is_empty) {
        return Ok(Vec::new());
    }
    let mut q: QueryBuilder<MySql> = QueryBuilder::new(
        "SELECT idEtudiant, dateDepart, dateFin
         FROM profilEtudiantInitiaux
         WHERE supprime IS NULL AND dateDepart < ",
    );
    q.push_bind(periode.fin());
    q.push(" AND (dateFin IS NULL OR dateFin >= ");
    q.push_bind(periode.debut());
    q.push(")");
    filtre_profils(&mut q, "idEtudiant", ids);
    q.build()
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| {
            Ok(Inscription {
                id_profil: r.try_get("idEtudiant")?,
                depart: r.try_get("dateDepart")?,
                fin: r.try_get("dateFin")?,
            })
        })
        .collect()
}

// ------------------------------------------------------------------ activités

const COLONNES_SEANCE: &str = "SELECT id, dateStart, dateEnd, libelleAgenda, idType, idSite,
        listIdGroupes, listIdIntervenants, listIdSalles, module, UE
    FROM planning_NWS_sceances
    WHERE supprime IS NULL AND notion_archived = 0 AND dateStart IS NOT NULL";

const COLONNES_PRESTATION: &str =
    "SELECT id, dateStart, libelle, idType, `type`, listIdGroupes, listIdIntervenants
    FROM planning_NWS_prestations
    WHERE supprime IS NULL AND dateStart IS NOT NULL";

fn seance(r: &MySqlRow) -> Resultat<Activite> {
    Ok(Activite {
        source: Source::Seance,
        id: r.try_get("id")?,
        debut: r.try_get("dateStart")?,
        fin: r.try_get("dateEnd")?,
        libelle: r.try_get("libelleAgenda")?,
        id_type: r.try_get("idType")?,
        type_: None,
        module: non_vide(r.try_get("module")?),
        ue: non_vide(r.try_get("UE")?),
        groupes: entiers(&r.try_get::<String, _>("listIdGroupes")?),
        intervenants: entiers(&r.try_get::<String, _>("listIdIntervenants")?),
        salles: Some(entiers(&r.try_get::<String, _>("listIdSalles")?)),
        site: Some(r.try_get("idSite")?),
    })
}

fn prestation(r: &MySqlRow) -> Resultat<Activite> {
    Ok(Activite {
        source: Source::Prestation,
        id: r.try_get("id")?,
        debut: r.try_get("dateStart")?,
        fin: None,
        libelle: r.try_get("libelle")?,
        id_type: r.try_get("idType")?,
        type_: non_vide(r.try_get("type")?),
        module: None,
        ue: None,
        groupes: entiers(&r.try_get::<String, _>("listIdGroupes")?),
        intervenants: entiers(&r.try_get::<String, _>("listIdIntervenants")?),
        salles: None,
        site: None,
    })
}

/// Séances et prestations qui recoupent la période (§ 4.5), triées par début.
pub async fn activites(pool: &MySqlPool, periode: &Periode) -> Resultat<Vec<Activite>> {
    let (debut, fin) = (periode.debut(), periode.fin());
    // Requêtes construites uniquement à partir de constantes : pas d'injection possible.
    let seances = sqlx::query(AssertSqlSafe(format!(
        "{COLONNES_SEANCE} AND dateStart < ? AND (dateEnd > ? OR (dateEnd IS NULL AND dateStart >= ?))"
    )))
    .bind(fin)
    .bind(debut)
    .bind(debut)
    .fetch_all(pool)
    .await?;
    let prestations = sqlx::query(AssertSqlSafe(format!(
        "{COLONNES_PRESTATION} AND dateStart >= ? AND dateStart < ?"
    )))
    .bind(debut)
    .bind(fin)
    .fetch_all(pool)
    .await?;

    let mut out = seances.iter().map(seance).collect::<Resultat<Vec<_>>>()?;
    out.extend(
        prestations
            .iter()
            .map(prestation)
            .collect::<Resultat<Vec<_>>>()?,
    );
    out.sort_by_key(|a| (a.debut, a.source == Source::Prestation, a.id));
    Ok(out)
}

pub async fn activite(pool: &MySqlPool, source: Source, id: i32) -> Resultat<Option<Activite>> {
    let (sql, lire): (&str, fn(&MySqlRow) -> Resultat<Activite>) = match source {
        Source::Seance => (COLONNES_SEANCE, seance),
        Source::Prestation => (COLONNES_PRESTATION, prestation),
    };
    let row = sqlx::query(AssertSqlSafe(format!("{sql} AND id = ?")))
        .bind(id)
        .fetch_optional(pool)
        .await?;
    row.as_ref().map(lire).transpose()
}
