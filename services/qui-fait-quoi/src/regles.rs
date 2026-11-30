//! Règles métier de la spec (§ 4), sans aucun accès à la base : tout est testable unitairement.

use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use chrono_tz::Europe::Paris;
use serde::Serialize;

// ------------------------------------------------------------------ dates (§ 4.0)

/// Début du jour `d` à l'heure de Paris, en UTC.
pub fn debut_du_jour(d: NaiveDate) -> DateTime<Utc> {
    // Minuit existe toujours à Paris (les changements d'heure ont lieu à 2 h / 3 h).
    Paris
        .from_local_datetime(&d.and_hms_opt(0, 0, 0).expect("minuit"))
        .earliest()
        .expect("minuit existe à Paris")
        .with_timezone(&Utc)
}

/// Jour civil (heure de Paris) d'un instant.
pub fn jour_paris(t: DateTime<Utc>) -> NaiveDate {
    t.with_timezone(&Paris).date_naive()
}

/// Instant au format ISO 8601 avec le décalage de Paris (`2026-11-23T09:00:00+01:00`).
pub fn iso_paris(t: DateTime<Utc>) -> String {
    t.with_timezone(&Paris)
        .fixed_offset()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// Un jour civil à Paris, avec ses bornes en UTC : [debut, fin).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Jour {
    pub date: NaiveDate,
    pub debut: DateTime<Utc>,
    pub fin: DateTime<Utc>,
}

impl Jour {
    pub fn new(date: NaiveDate) -> Jour {
        let lendemain = date.succ_opt().expect("date dans les limites");
        Jour {
            date,
            debut: debut_du_jour(date),
            fin: debut_du_jour(lendemain),
        }
    }
}

/// § 4.0 : une période [depart, fin] recouvre-t-elle le jour ?
pub fn recouvre(depart: DateTime<Utc>, fin: Option<DateTime<Utc>>, jour: &Jour) -> bool {
    depart < jour.fin && fin.is_none_or(|f| f >= jour.debut)
}

/// Période de jours entiers, bornes incluses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Periode {
    pub du: NaiveDate,
    pub au: NaiveDate,
}

impl Periode {
    pub fn new(du: NaiveDate, au: NaiveDate, max_jours: i64) -> Result<Periode, String> {
        if au < du {
            return Err(format!("« au » ({au}) est avant « du » ({du})"));
        }
        let jours = (au - du).num_days() + 1;
        if jours > max_jours {
            return Err(format!(
                "période de {jours} jours, le maximum est {max_jours}"
            ));
        }
        Ok(Periode { du, au })
    }

    pub fn un_jour(d: NaiveDate) -> Periode {
        Periode { du: d, au: d }
    }

    /// Début de la période (UTC).
    pub fn debut(&self) -> DateTime<Utc> {
        debut_du_jour(self.du)
    }

    /// Fin de la période, exclue (UTC).
    pub fn fin(&self) -> DateTime<Utc> {
        debut_du_jour(self.au.succ_opt().expect("date dans les limites"))
    }

    pub fn jours(&self) -> impl Iterator<Item = Jour> + '_ {
        self.du
            .iter_days()
            .take_while(|d| *d <= self.au)
            .map(Jour::new)
    }

    pub fn contient(&self, d: NaiveDate) -> bool {
        self.du <= d && d <= self.au
    }
}

// ------------------------------------------------------------------ listes de l'ERP

/// Éléments d'une liste « 12, 34,,56 » : séparés par des virgules, espaces et vides ignorés.
pub fn elements(s: &str) -> impl Iterator<Item = &str> {
    s.split(',').map(str::trim).filter(|t| !t.is_empty())
}

/// Liste d'entiers stricte : une valeur non numérique est une erreur.
pub fn entiers_stricts(s: &str) -> Result<BTreeSet<i32>, String> {
    elements(s)
        .map(|t| {
            t.parse::<i32>()
                .map_err(|_| format!("valeur non numérique « {t} »"))
        })
        .collect()
}

/// Liste d'entiers tolérante (listes d'une activité) : les valeurs non numériques sont ignorées.
pub fn entiers(s: &str) -> Vec<i32> {
    let set: BTreeSet<i32> = elements(s).filter_map(|t| t.parse().ok()).collect();
    set.into_iter().collect()
}

// ------------------------------------------------------------------ étudiants (§ 4.2, § 4.3)

/// Ligne de `profilEtudiantFormationNWS`.
#[derive(Clone, Debug)]
pub struct Formation {
    pub id_profil: i32,
    pub depart: DateTime<Utc>,
    pub fin: Option<DateTime<Utc>>,
    pub annee: i32,
    pub id_specialite: i32,
    pub id_maison: i32,
}

/// Ligne de `profilEtudiantAlternants`.
#[derive(Clone, Debug)]
pub struct Contrat {
    pub id_profil: i32,
    pub depart: DateTime<Utc>,
    pub fin: Option<DateTime<Utc>>,
    pub rupture: Option<DateTime<Utc>>,
}

impl Contrat {
    /// § 4.3 : actif sur la période et pas rompu avant le jour.
    pub fn actif(&self, jour: &Jour) -> bool {
        recouvre(self.depart, self.fin, jour) && self.rupture.is_none_or(|r| r >= jour.debut)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Statut {
    Alternants,
    Initiaux,
}

// ------------------------------------------------------------------ groupes (§ 4.4)

/// Ligne brute de `planning_NWS_groupes`.
#[derive(Clone, Debug)]
pub struct GroupeBrut {
    pub id: i32,
    pub nom: String,
    pub list_annee: String,
    pub list_status: String,
    pub list_id_specialite: String,
    pub list_id_maison: String,
}

/// Un critère : pas de filtre, ou une liste de valeurs acceptées (vide = personne).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Filtre<T: Ord> {
    Tous,
    Parmi(BTreeSet<T>),
}

impl<T: Ord> Filtre<T> {
    pub fn accepte(&self, v: &T) -> bool {
        match self {
            Filtre::Tous => true,
            Filtre::Parmi(set) => set.contains(v),
        }
    }
}

/// Statuts connus mais volontairement ignorés : obsolète (Ertg) et hors périmètre (Externe).
const STATUTS_IGNORES: [&str; 2] = ["ertg", "externe"];

#[derive(Clone, Debug)]
pub struct Groupe {
    pub id: i32,
    pub nom: String,
    pub annees: Filtre<i32>,
    pub maisons: Filtre<i32>,
    pub specialites: Filtre<i32>,
    pub statuts: Filtre<Statut>,
    /// Raison pour laquelle le groupe est invalide (il ne contient alors personne).
    pub invalide: Option<String>,
}

fn filtre_numerique(s: &str) -> Result<Filtre<i32>, String> {
    let set = entiers_stricts(s)?;
    Ok(if set.is_empty() {
        Filtre::Tous
    } else {
        Filtre::Parmi(set)
    })
}

/// Lit `listStatus`. Renvoie aussi les valeurs inconnues (à signaler dans les journaux).
fn filtre_statuts(s: &str) -> (Filtre<Statut>, Vec<String>) {
    let mut vus = 0;
    let mut set = BTreeSet::new();
    let mut inconnus = Vec::new();
    for t in elements(s) {
        vus += 1;
        match t.to_lowercase().as_str() {
            "alternants" => {
                set.insert(Statut::Alternants);
            }
            "initiaux" => {
                set.insert(Statut::Initiaux);
            }
            x if STATUTS_IGNORES.contains(&x) => {}
            _ => inconnus.push(t.to_string()),
        }
    }
    // Liste vide = pas de filtre. Liste non vide sans statut reconnu = personne (Parmi(∅)).
    let filtre = if vus == 0 {
        Filtre::Tous
    } else {
        Filtre::Parmi(set)
    };
    (filtre, inconnus)
}

impl Groupe {
    /// Lit un groupe de l'ERP. Les valeurs de statut inconnues sont renvoyées pour être signalées.
    pub fn depuis(brut: GroupeBrut) -> (Groupe, Vec<String>) {
        let (statuts, inconnus) = filtre_statuts(&brut.list_status);
        let numeriques = (|| {
            Ok::<_, String>((
                filtre_numerique(&brut.list_annee).map_err(|e| format!("listAnnee : {e}"))?,
                filtre_numerique(&brut.list_id_maison)
                    .map_err(|e| format!("listIdMaison : {e}"))?,
                filtre_numerique(&brut.list_id_specialite)
                    .map_err(|e| format!("listIdSpecialite : {e}"))?,
            ))
        })();
        let groupe = match numeriques {
            Ok((annees, maisons, specialites)) => Groupe {
                id: brut.id,
                nom: brut.nom,
                annees,
                maisons,
                specialites,
                statuts,
                invalide: None,
            },
            Err(e) => Groupe {
                id: brut.id,
                nom: brut.nom,
                annees: Filtre::Parmi(BTreeSet::new()),
                maisons: Filtre::Parmi(BTreeSet::new()),
                specialites: Filtre::Parmi(BTreeSet::new()),
                statuts: Filtre::Parmi(BTreeSet::new()),
                invalide: Some(e),
            },
        };
        (groupe, inconnus)
    }

    /// § 4.4 : la formation et le statut vérifient-ils tous les critères ?
    pub fn accepte(&self, f: &Formation, statut: Statut) -> bool {
        self.invalide.is_none()
            && self.annees.accepte(&f.annee)
            && self.maisons.accepte(&f.id_maison)
            && self.specialites.accepte(&f.id_specialite)
            && self.statuts.accepte(&statut)
    }
}

// ------------------------------------------------------------------ population

/// Formations et contrats d'un ensemble d'étudiants, pour calculer leurs groupes jour par jour.
#[derive(Default, Debug)]
pub struct Population {
    formations: HashMap<i32, Vec<Formation>>,
    contrats: HashMap<i32, Vec<Contrat>>,
}

/// Situation d'un étudiant un jour donné.
#[derive(Debug)]
pub struct Situation<'a> {
    pub formations: Vec<&'a Formation>,
    pub statut: Statut,
}

impl Population {
    pub fn new(formations: Vec<Formation>, contrats: Vec<Contrat>) -> Population {
        let mut p = Population::default();
        for f in formations {
            p.formations.entry(f.id_profil).or_default().push(f);
        }
        for c in contrats {
            p.contrats.entry(c.id_profil).or_default().push(c);
        }
        p
    }

    /// Profils ayant au moins une formation (candidats à un groupe).
    pub fn profils(&self) -> impl Iterator<Item = i32> + '_ {
        self.formations.keys().copied()
    }

    pub fn situation(&self, id_profil: i32, jour: &Jour) -> Situation<'_> {
        let formations = self
            .formations
            .get(&id_profil)
            .map(|v| {
                v.iter()
                    .filter(|f| recouvre(f.depart, f.fin, jour))
                    .collect()
            })
            .unwrap_or_default();
        let alternant = self
            .contrats
            .get(&id_profil)
            .is_some_and(|v| v.iter().any(|c| c.actif(jour)));
        let statut = if alternant {
            Statut::Alternants
        } else {
            Statut::Initiaux
        };
        Situation { formations, statut }
    }

    /// Groupes d'un étudiant un jour donné (§ 4.2 à 4.4).
    pub fn groupes_du_profil(
        &self,
        id_profil: i32,
        groupes: &[Groupe],
        jour: &Jour,
    ) -> BTreeSet<i32> {
        let s = self.situation(id_profil, jour);
        groupes
            .iter()
            .filter(|g| s.formations.iter().any(|f| g.accepte(f, s.statut)))
            .map(|g| g.id)
            .collect()
    }

    /// Index « groupe → étudiants » pour un jour.
    pub fn index_du_jour(&self, groupes: &[Groupe], jour: &Jour) -> HashMap<i32, BTreeSet<i32>> {
        let mut index: HashMap<i32, BTreeSet<i32>> = HashMap::new();
        for p in self.profils() {
            for g in self.groupes_du_profil(p, groupes, jour) {
                index.entry(g).or_default().insert(p);
            }
        }
        index
    }
}

/// Étudiants concernés par une liste de groupes, d'après l'index du jour.
pub fn membres(index: &HashMap<i32, BTreeSet<i32>>, groupes: &[i32]) -> BTreeSet<i32> {
    groupes
        .iter()
        .filter_map(|g| index.get(g))
        .flat_map(|s| s.iter().copied())
        .collect()
}

// ------------------------------------------------------------------ journaux

/// Masque les emails d'un chemin : `/etudiants/paul.martin@x.fr/…` → `/etudiants/p***@x.fr/…`.
pub fn masquer_emails(chemin: &str) -> String {
    chemin
        .split('/')
        .map(|seg| {
            let decode = seg.replace("%40", "@").replace("%2540", "@");
            match decode.split_once('@') {
                Some((local, domaine)) => {
                    let initiale: String = local.chars().take(1).collect();
                    format!("{initiale}***@{domaine}")
                }
                None => seg.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }
    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }
    fn brut(list_annee: &str, list_status: &str, spe: &str, maison: &str) -> GroupeBrut {
        GroupeBrut {
            id: 1,
            nom: "G".into(),
            list_annee: list_annee.into(),
            list_status: list_status.into(),
            list_id_specialite: spe.into(),
            list_id_maison: maison.into(),
        }
    }
    fn formation(
        id_profil: i32,
        depart: &str,
        fin: Option<&str>,
        annee: i32,
        spe: i32,
        maison: i32,
    ) -> Formation {
        Formation {
            id_profil,
            depart: t(depart),
            fin: fin.map(t),
            annee,
            id_specialite: spe,
            id_maison: maison,
        }
    }

    #[test]
    fn jours_a_paris_hiver_ete_et_changement_d_heure() {
        let hiver = Jour::new(d("2026-11-23"));
        assert_eq!(hiver.debut, t("2026-11-22T23:00:00Z"));
        assert_eq!(hiver.fin, t("2026-11-23T23:00:00Z"));
        let ete = Jour::new(d("2026-07-01"));
        assert_eq!(ete.debut, t("2026-06-30T22:00:00Z"));
        // Passage à l'heure d'hiver le 25/10/2026 : journée de 25 heures.
        let bascule = Jour::new(d("2026-10-25"));
        assert_eq!((bascule.fin - bascule.debut).num_hours(), 25);
    }

    #[test]
    fn jour_paris_et_format_iso() {
        // 23 h 30 UTC le 23/11 = 0 h 30 à Paris le 24/11.
        assert_eq!(jour_paris(t("2026-11-23T23:30:00Z")), d("2026-11-24"));
        assert_eq!(
            iso_paris(t("2026-11-23T08:00:00Z")),
            "2026-11-23T09:00:00+01:00"
        );
        assert_eq!(
            iso_paris(t("2026-07-01T08:00:00Z")),
            "2026-07-01T10:00:00+02:00"
        );
    }

    #[test]
    fn recouvrement_aux_bornes() {
        let j = Jour::new(d("2026-11-23"));
        // Commence dans la journée, sans fin.
        assert!(recouvre(t("2026-11-23T10:00:00Z"), None, &j));
        // Commence à la fin du jour (exclue) : non.
        assert!(!recouvre(j.fin, None, &j));
        // Se termine pile au début du jour : oui (fin ≥ début).
        assert!(recouvre(t("2026-01-01T00:00:00Z"), Some(j.debut), &j));
        // Se termine juste avant : non.
        assert!(!recouvre(
            t("2026-01-01T00:00:00Z"),
            Some(j.debut - chrono::Duration::seconds(1)),
            &j
        ));
    }

    #[test]
    fn periode_limites_et_jours() {
        assert!(Periode::new(d("2026-11-23"), d("2026-11-22"), 7).is_err());
        assert!(Periode::new(d("2026-11-01"), d("2026-11-08"), 7).is_err());
        let p = Periode::new(d("2026-11-23"), d("2026-11-29"), 7).unwrap();
        assert_eq!(p.jours().count(), 7);
        assert_eq!(p.debut(), t("2026-11-22T23:00:00Z"));
        assert_eq!(p.fin(), t("2026-11-29T23:00:00Z"));
    }

    #[test]
    fn lecture_des_listes() {
        assert_eq!(
            entiers_stricts(" 2,1, 5 ,,4 ").unwrap(),
            BTreeSet::from([1, 2, 4, 5])
        );
        assert!(entiers_stricts("").unwrap().is_empty());
        assert!(entiers_stricts("1,x").is_err());
        assert_eq!(entiers("12,abc,,3"), vec![3, 12]);
    }

    #[test]
    fn statuts_vides_reconnus_ignores() {
        assert_eq!(filtre_statuts("").0, Filtre::Tous);
        assert_eq!(
            filtre_statuts("Alternants,Initiaux,Ertg").0,
            Filtre::Parmi(BTreeSet::from([Statut::Alternants, Statut::Initiaux]))
        );
        // Ertg seul, Externe seul : le groupe ne contient personne.
        assert_eq!(filtre_statuts("Ertg").0, Filtre::Parmi(BTreeSet::new()));
        assert_eq!(filtre_statuts("Externe").0, Filtre::Parmi(BTreeSet::new()));
        // Valeur inconnue : signalée.
        let (f, inconnus) = filtre_statuts("Initiaux,Bizarre");
        assert_eq!(f, Filtre::Parmi(BTreeSet::from([Statut::Initiaux])));
        assert_eq!(inconnus, vec!["Bizarre".to_string()]);
    }

    #[test]
    fn criteres_d_un_groupe() {
        let f = formation(1, "2026-09-01T00:00:00Z", None, 1, 3, 0);
        let (g, _) = Groupe::depuis(brut("1", "Alternants,Initiaux,Ertg", "3", "1,3,2,4,0"));
        assert!(g.accepte(&f, Statut::Initiaux));
        assert!(g.accepte(&f, Statut::Alternants));
        // Liste vide = pas de filtre.
        let (tous, _) = Groupe::depuis(brut("", "", "", ""));
        assert!(tous.accepte(&f, Statut::Initiaux));
        // Mauvaise année, mauvais statut.
        assert!(
            !Groupe::depuis(brut("2", "", "", ""))
                .0
                .accepte(&f, Statut::Initiaux)
        );
        assert!(
            !Groupe::depuis(brut("", "Alternants", "", ""))
                .0
                .accepte(&f, Statut::Initiaux)
        );
        // Groupe obsolète : personne.
        assert!(
            !Groupe::depuis(brut("", "Ertg", "", ""))
                .0
                .accepte(&f, Statut::Alternants)
        );
        // Groupe invalide : personne, avec une raison.
        let (invalide, _) = Groupe::depuis(brut("1,x", "", "", ""));
        assert!(invalide.invalide.as_deref().unwrap().contains("listAnnee"));
        assert!(!invalide.accepte(&f, Statut::Initiaux));
    }

    #[test]
    fn statut_contrats_et_rupture() {
        let c = Contrat {
            id_profil: 1,
            depart: t("2026-09-14T22:00:00Z"),
            fin: None,
            rupture: Some(t("2026-10-31T12:00:00Z")),
        };
        assert!(!c.actif(&Jour::new(d("2026-09-14"))));
        assert!(c.actif(&Jour::new(d("2026-09-15"))));
        assert!(
            c.actif(&Jour::new(d("2026-10-31"))),
            "actif le jour de la rupture"
        );
        assert!(!c.actif(&Jour::new(d("2026-11-01"))));
    }

    #[test]
    fn groupes_recalcules_chaque_jour() {
        // Bruno : A1 jusqu'au 31/08, A2 ensuite ; alternant à partir du 15/09.
        let pop = Population::new(
            vec![
                formation(
                    2,
                    "2025-08-31T22:00:00Z",
                    Some("2026-08-31T21:59:59Z"),
                    1,
                    3,
                    1,
                ),
                formation(2, "2026-08-31T22:00:00Z", None, 2, 5, 1),
            ],
            vec![Contrat {
                id_profil: 2,
                depart: t("2026-09-14T22:00:00Z"),
                fin: None,
                rupture: None,
            }],
        );
        let groupes: Vec<Groupe> = [
            (10, brut("1", "", "", "")),
            (20, brut("2", "Alternants", "", "")),
            (30, brut("2", "Initiaux", "", "")),
        ]
        .into_iter()
        .map(|(id, mut b)| {
            b.id = id;
            Groupe::depuis(b).0
        })
        .collect();

        let g = |jour: &str| pop.groupes_du_profil(2, &groupes, &Jour::new(d(jour)));
        assert_eq!(g("2026-06-15"), BTreeSet::from([10]));
        assert_eq!(g("2026-09-10"), BTreeSet::from([30]));
        assert_eq!(g("2026-09-20"), BTreeSet::from([20]));
        assert!(
            Population::default()
                .groupes_du_profil(2, &groupes, &Jour::new(d("2026-09-20")))
                .is_empty()
        );

        let index = pop.index_du_jour(&groupes, &Jour::new(d("2026-09-20")));
        assert_eq!(membres(&index, &[20, 30, 99]), BTreeSet::from([2]));
        assert!(membres(&index, &[30]).is_empty());
    }

    #[test]
    fn emails_masques_dans_les_journaux() {
        assert_eq!(
            masquer_emails("/etudiants/paul.martin@normandiewebschool.fr/activites"),
            "/etudiants/p***@normandiewebschool.fr/activites"
        );
        assert_eq!(
            masquer_emails("/etudiants/paul%40x.fr/groupes"),
            "/etudiants/p***@x.fr/groupes"
        );
        assert_eq!(
            masquer_emails("/groupes/12/etudiants"),
            "/groupes/12/etudiants"
        );
    }
}
