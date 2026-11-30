//! Règles métier de la spec (§ 4), sans aucun accès à la base : tout est testable unitairement.

use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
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

/// Heure de fin estimée d'une activité sans fin connue (prestations, séances sans `dateEnd`) :
/// la première des `heures` (heure de Paris, triées) postérieure au début, le même jour ;
/// à défaut, 23:59 ce jour-là.
pub fn fin_estimee(debut: DateTime<Utc>, heures: &[NaiveTime]) -> DateTime<Utc> {
    let local = debut.with_timezone(&Paris);
    let heure = heures
        .iter()
        .copied()
        .find(|h| *h > local.time())
        .unwrap_or_else(|| NaiveTime::from_hms_opt(23, 59, 0).expect("23:59"));
    Paris
        .from_local_datetime(&local.date_naive().and_time(heure))
        .earliest()
        // Heure inexistante (changement d'heure) : on garde le début, faute de mieux.
        .map_or(debut, |t| t.with_timezone(&Utc))
}

/// Lit une liste d'heures « 12:30,17:00 » (triée, sans doublon).
pub fn lire_heures(s: &str) -> Result<Vec<NaiveTime>, String> {
    let set: BTreeSet<NaiveTime> = elements(s)
        .map(|h| {
            NaiveTime::parse_from_str(h, "%H:%M")
                .map_err(|_| format!("heure non reconnue « {h} » (format HH:MM)"))
        })
        .collect::<Result<_, _>>()?;
    Ok(set.into_iter().collect())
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
    pub id_site: i32,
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

/// Ligne de `profilEtudiantInitiaux` (inscription en formation initiale).
#[derive(Clone, Debug)]
pub struct Inscription {
    pub id_profil: i32,
    pub depart: DateTime<Utc>,
    pub fin: Option<DateTime<Utc>>,
}

/// Statut d'un étudiant un jour donné. Les deux peuvent être vrais (ou faux) en même temps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Statut {
    /// Un contrat d'alternance actif (SFP compris).
    pub alternant: bool,
    /// Une inscription en formation initiale active.
    pub initial: bool,
}

// ------------------------------------------------------------------ groupes (§ 4.4)

/// Ligne brute de `planning_NWS_groupes`.
#[derive(Clone, Debug)]
pub struct GroupeBrut {
    pub id: i32,
    pub nom: String,
    /// `queryEtudiant` : la définition du groupe, écrite par l'ERP.
    pub requete: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparaison {
    Egal,
    Inf,
    InfEgal,
    Sup,
    SupEgal,
}

impl Comparaison {
    fn teste<T: PartialOrd>(self, a: T, b: T) -> bool {
        match self {
            Comparaison::Egal => a == b,
            Comparaison::Inf => a < b,
            Comparaison::InfEgal => a <= b,
            Comparaison::Sup => a > b,
            Comparaison::SupEgal => a >= b,
        }
    }
}

/// Une condition de `queryEtudiant`, lue par l'analyseur strict.
#[derive(Clone, Debug, PartialEq)]
pub enum Condition {
    /// `annee IN(…)` : une liste vide (`IN()`) ne laisse passer personne, comme dans l'ERP.
    Annee(BTreeSet<i32>),
    Maison(BTreeSet<i32>),
    Specialite(BTreeSet<i32>),
    Site(BTreeSet<i32>),
    /// `dateDepart >= "…"` : date d'entrée en formation (la promotion).
    Depart(Comparaison, DateTime<Utc>),
    /// `dateFin IS NULL` : formation non terminée à la date demandée.
    FormationEnCours,
    /// `(profilEtudiantInitiaux.id IS NOT NULL)`
    Initial,
    /// `(profilEtudiantAlternants.id IS NOT NULL AND profilEtudiantAlternants.ERTG=0)`
    Alternant,
    /// Condition jamais remplie : requête vide (groupes « Externe »), statut ERTG obsolète.
    Jamais(&'static str),
}

const FORMATION: &str = "profilEtudiantFormationNWS.";

fn normaliser(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Vrai si la première parenthèse ouvrante est fermée par le dernier caractère.
fn entre_parentheses(s: &str) -> bool {
    if !(s.starts_with('(') && s.ends_with(')')) {
        return false;
    }
    let mut prof = 0i32;
    let mut guillemet: Option<char> = None;
    for (i, c) in s.char_indices() {
        match (guillemet, c) {
            (Some(g), c) if c == g => guillemet = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => guillemet = Some(c),
            (None, '(') => prof += 1,
            (None, ')') => {
                prof -= 1;
                if prof == 0 && i != s.len() - 1 {
                    return false;
                }
            }
            _ => {}
        }
    }
    prof == 0
}

fn sans_parentheses(s: &str) -> &str {
    let s = s.trim();
    if entre_parentheses(s) {
        sans_parentheses(&s[1..s.len() - 1])
    } else {
        s
    }
}

/// Découpe sur les AND de premier niveau (hors parenthèses et guillemets). Refuse les OR.
fn decouper_and(s: &str) -> Result<Vec<&str>, String> {
    let octets = s.as_bytes();
    let mut morceaux = Vec::new();
    let (mut prof, mut guillemet, mut debut) = (0i32, None::<u8>, 0usize);
    let mot_a = |i: usize, mot: &str| {
        octets.len() >= i + mot.len()
            && octets[i..i + mot.len()].eq_ignore_ascii_case(mot.as_bytes())
    };
    let mut i = 0;
    while i < octets.len() {
        let c = octets[i];
        match guillemet {
            Some(g) if c == g => guillemet = None,
            Some(_) => {}
            None => match c {
                b'"' | b'\'' => guillemet = Some(c),
                b'(' => prof += 1,
                b')' => prof -= 1,
                b' ' if prof == 0 && mot_a(i, " AND ") => {
                    morceaux.push(&s[debut..i]);
                    i += 5;
                    debut = i;
                    continue;
                }
                b' ' if prof == 0 && mot_a(i, " OR ") => {
                    return Err("« OR » n'est pas pris en charge".into());
                }
                _ => {}
            },
        }
        i += 1;
    }
    if prof != 0 || guillemet.is_some() {
        return Err("parenthèses ou guillemets non équilibrés".into());
    }
    morceaux.push(&s[debut..]);
    Ok(morceaux.into_iter().map(str::trim).collect())
}

/// Date littérale de l'ERP (`"2026-09-01 00:00:00"`), interprétée à l'heure de Paris :
/// MySQL y suit le fuseau du système (CET).
fn lire_date_erp(v: &str) -> Result<DateTime<Utc>, String> {
    let brut = v.trim().trim_matches(|c| c == '"' || c == '\'');
    let locale = NaiveDateTime::parse_from_str(brut, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| {
            NaiveDate::parse_from_str(brut, "%Y-%m-%d")
                .map(|d| d.and_hms_opt(0, 0, 0).expect("minuit"))
        })
        .map_err(|_| format!("date non reconnue « {v} »"))?;
    Paris
        .from_local_datetime(&locale)
        .earliest()
        .map(|t| t.with_timezone(&Utc))
        .ok_or_else(|| format!("heure inexistante à Paris « {v} »"))
}

/// Sépare un opérateur de comparaison en tête de chaîne.
fn lire_comparaison(s: &str) -> Option<(Comparaison, &str)> {
    for (op, c) in [
        (">=", Comparaison::SupEgal),
        ("<=", Comparaison::InfEgal),
        (">", Comparaison::Sup),
        ("<", Comparaison::Inf),
        ("=", Comparaison::Egal),
    ] {
        if let Some(reste) = s.strip_prefix(op) {
            return Some((c, reste.trim()));
        }
    }
    None
}

/// `IN(1,2)` ou `=3` : ensemble d'entiers.
fn lire_ensemble(s: &str) -> Result<BTreeSet<i32>, String> {
    let s = s.trim();
    if s.len() >= 2 && s[..2].eq_ignore_ascii_case("IN") {
        let liste = s[2..].trim();
        if entre_parentheses(liste) {
            return entiers_stricts(&liste[1..liste.len() - 1]);
        }
    } else if let Some((Comparaison::Egal, v)) = lire_comparaison(s) {
        return entiers_stricts(v);
    }
    Err(format!("liste non reconnue « {s} »"))
}

/// Une condition entre parenthèses portant sur le statut.
fn lire_statut(terme: &str) -> Result<Condition, String> {
    let parties: Vec<String> = decouper_and(sans_parentheses(terme))?
        .into_iter()
        .map(|p| {
            normaliser(p)
                .replace(" = ", "=")
                .replace(" =", "=")
                .replace("= ", "=")
        })
        .collect();
    let parties: Vec<&str> = parties.iter().map(String::as_str).collect();
    match parties.as_slice() {
        ["profilEtudiantInitiaux.id IS NOT NULL"] => Ok(Condition::Initial),
        ["profilEtudiantAlternants.id IS NOT NULL"]
        | [
            "profilEtudiantAlternants.id IS NOT NULL",
            "profilEtudiantAlternants.ERTG=0",
        ] => Ok(Condition::Alternant),
        [
            "profilEtudiantAlternants.id IS NOT NULL",
            "profilEtudiantAlternants.ERTG=1",
        ] => Ok(Condition::Jamais("statut ERTG obsolète")),
        _ => Err(format!(
            "condition de statut non reconnue « {} »",
            normaliser(terme)
        )),
    }
}

fn lire_terme(terme: &str) -> Result<Condition, String> {
    if terme.starts_with('(') {
        return lire_statut(terme);
    }
    let reste = terme
        .strip_prefix(FORMATION)
        .ok_or_else(|| format!("condition non reconnue « {} »", normaliser(terme)))?;
    let fin_champ = reste
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(reste.len());
    let (champ, op) = (&reste[..fin_champ], reste[fin_champ..].trim());
    let inconnue = || format!("condition non reconnue « {} »", normaliser(terme));
    match champ {
        "annee" => lire_ensemble(op).map(Condition::Annee),
        "idMaison" => lire_ensemble(op).map(Condition::Maison),
        "idSpecialite" => lire_ensemble(op).map(Condition::Specialite),
        "idSite" => lire_ensemble(op).map(Condition::Site),
        "dateDepart" => {
            let (c, v) = lire_comparaison(op).ok_or_else(inconnue)?;
            Ok(Condition::Depart(c, lire_date_erp(v)?))
        }
        "dateFin" if normaliser(op).eq_ignore_ascii_case("IS NULL") => {
            Ok(Condition::FormationEnCours)
        }
        _ => Err(inconnue()),
    }
}

/// Lit `queryEtudiant`. Seules les formes générées par l'ERP sont acceptées : toute autre forme
/// est une erreur (le groupe sera alors considéré comme vide et signalé), jamais devinée.
pub fn lire_requete(requete: &str) -> Result<Vec<Condition>, String> {
    let r = requete.trim();
    if r.is_empty() {
        return Ok(vec![Condition::Jamais("requête vide")]);
    }
    decouper_and(sans_parentheses(r))?
        .into_iter()
        .map(lire_terme)
        .collect()
}

#[derive(Clone, Debug)]
pub struct Groupe {
    pub id: i32,
    pub nom: String,
    pub conditions: Vec<Condition>,
    /// Raison pour laquelle la requête n'a pas pu être lue (le groupe ne contient alors personne).
    pub invalide: Option<String>,
}

impl Groupe {
    pub fn depuis(brut: GroupeBrut) -> Groupe {
        let (conditions, invalide) = match lire_requete(brut.requete.as_deref().unwrap_or("")) {
            Ok(c) => (c, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        Groupe {
            id: brut.id,
            nom: brut.nom,
            conditions,
            invalide,
        }
    }

    /// § 4.4 : la formation et le statut vérifient-ils toutes les conditions ce jour-là ?
    pub fn accepte(&self, f: &Formation, statut: Statut, jour: &Jour) -> bool {
        self.invalide.is_none()
            && self.conditions.iter().all(|c| match c {
                Condition::Annee(s) => s.contains(&f.annee),
                Condition::Maison(s) => s.contains(&f.id_maison),
                Condition::Specialite(s) => s.contains(&f.id_specialite),
                Condition::Site(s) => s.contains(&f.id_site),
                Condition::Depart(cmp, t) => cmp.teste(f.depart, *t),
                Condition::FormationEnCours => f.fin.is_none_or(|x| x >= jour.debut),
                Condition::Initial => statut.initial,
                Condition::Alternant => statut.alternant,
                Condition::Jamais(_) => false,
            })
    }
}

// ------------------------------------------------------------------ population

/// Formations, contrats et inscriptions d'un ensemble d'étudiants, pour calculer leurs groupes
/// jour par jour.
#[derive(Default, Debug)]
pub struct Population {
    formations: HashMap<i32, Vec<Formation>>,
    contrats: HashMap<i32, Vec<Contrat>>,
    inscriptions: HashMap<i32, Vec<Inscription>>,
}

/// Situation d'un étudiant un jour donné.
#[derive(Debug)]
pub struct Situation<'a> {
    pub formations: Vec<&'a Formation>,
    pub statut: Statut,
}

impl Population {
    pub fn new(
        formations: Vec<Formation>,
        contrats: Vec<Contrat>,
        inscriptions: Vec<Inscription>,
    ) -> Population {
        let mut p = Population::default();
        for f in formations {
            p.formations.entry(f.id_profil).or_default().push(f);
        }
        for c in contrats {
            p.contrats.entry(c.id_profil).or_default().push(c);
        }
        for i in inscriptions {
            p.inscriptions.entry(i.id_profil).or_default().push(i);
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
        let statut = Statut {
            alternant: self
                .contrats
                .get(&id_profil)
                .is_some_and(|v| v.iter().any(|c| c.actif(jour))),
            initial: self
                .inscriptions
                .get(&id_profil)
                .is_some_and(|v| v.iter().any(|i| recouvre(i.depart, i.fin, jour))),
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
            .filter(|g| s.formations.iter().any(|f| g.accepte(f, s.statut, jour)))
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
    fn groupe(id: i32, requete: &str) -> Groupe {
        Groupe::depuis(GroupeBrut {
            id,
            nom: format!("G{id}"),
            requete: Some(requete.into()),
        })
    }
    fn formation(
        id_profil: i32,
        depart: &str,
        fin: Option<&str>,
        annee: i32,
        spe: i32,
    ) -> Formation {
        Formation {
            id_profil,
            depart: t(depart),
            fin: fin.map(t),
            annee,
            id_specialite: spe,
            id_maison: 0,
            id_site: 1,
        }
    }
    const INITIAL: Statut = Statut {
        alternant: false,
        initial: true,
    };
    const ALTERNANT: Statut = Statut {
        alternant: true,
        initial: false,
    };
    const AUCUN: Statut = Statut {
        alternant: false,
        initial: false,
    };

    // Formes réelles de queryEtudiant (copiées de l'ERP, novembre 2026).
    const ANCIENNE: &str = "(profilEtudiantFormationNWS.annee IN(1) AND profilEtudiantFormationNWS.idMaison IN(1,3,2,4,0) AND profilEtudiantFormationNWS.idSpecialite IN(3))";
    const ALTERNANTS: &str = "(profilEtudiantFormationNWS.annee IN(2) AND profilEtudiantFormationNWS.idMaison IN(1,3,2,4,0) AND profilEtudiantFormationNWS.idSpecialite IN(2,1,5,4) AND (profilEtudiantAlternants.id IS NOT NULL AND profilEtudiantAlternants.ERTG=0))";
    const ERTG: &str = "(profilEtudiantFormationNWS.annee IN(2) AND profilEtudiantFormationNWS.idMaison IN(1,3,2,4,0) AND profilEtudiantFormationNWS.idSpecialite IN(2,1,5,4) AND (profilEtudiantAlternants.id IS NOT NULL AND profilEtudiantAlternants.ERTG=1))";
    const VIDE: &str = "(profilEtudiantFormationNWS.annee IN() AND profilEtudiantFormationNWS.idMaison IN() AND profilEtudiantFormationNWS.idSpecialite IN())";
    const PROMO_2025: &str = r#"(profilEtudiantFormationNWS.dateDepart>="2025-06-01 00:00:00" AND profilEtudiantFormationNWS.dateDepart<"2026-09-01 00:00:00" AND profilEtudiantFormationNWS.dateFin IS NULL AND profilEtudiantFormationNWS.annee IN(4) AND profilEtudiantFormationNWS.idSpecialite IN(16) AND profilEtudiantFormationNWS.idSite=1)"#;
    const PROMO_2026: &str = r#"(profilEtudiantFormationNWS.dateDepart>="2026-06-01 00:00:00" AND profilEtudiantFormationNWS.dateDepart<"2027-09-01 00:00:00" AND profilEtudiantFormationNWS.dateFin IS NULL AND profilEtudiantFormationNWS.annee IN(4) AND profilEtudiantFormationNWS.idSpecialite IN(15,16) AND profilEtudiantFormationNWS.idSite=1)"#;
    const INITIAUX_2026: &str = r#"(profilEtudiantFormationNWS.dateDepart>="2026-06-01 00:00:00" AND profilEtudiantFormationNWS.dateDepart<"2027-09-01 00:00:00" AND profilEtudiantFormationNWS.dateFin IS NULL AND profilEtudiantFormationNWS.annee IN(1) AND profilEtudiantFormationNWS.idSpecialite IN(3,2,16,15,12) AND (profilEtudiantInitiaux.id IS NOT NULL) AND profilEtudiantFormationNWS.idSite=1)"#;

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
    fn fins_estimees_des_prestations() {
        let heures = lire_heures("17:00, 12:30").unwrap();
        let fin = |debut: &str| iso_paris(fin_estimee(t(debut), &heures));
        // Heures de Paris en hiver (UTC+1).
        assert_eq!(fin("2026-11-27T09:00:00Z"), "2026-11-27T12:30:00+01:00"); // 10:00
        assert_eq!(fin("2026-11-27T11:29:00Z"), "2026-11-27T12:30:00+01:00"); // 12:29
        assert_eq!(fin("2026-11-27T11:30:00Z"), "2026-11-27T17:00:00+01:00"); // 12:30 pile
        assert_eq!(fin("2026-11-27T13:00:00Z"), "2026-11-27T17:00:00+01:00"); // 14:00
        assert_eq!(fin("2026-11-27T16:00:00Z"), "2026-11-27T23:59:00+01:00"); // 17:00 pile
        assert_eq!(fin("2026-11-27T18:00:00Z"), "2026-11-27T23:59:00+01:00"); // 19:00
        // En été (UTC+2), et pour un début tard le soir (le jour reste celui de Paris).
        assert_eq!(fin("2026-06-15T07:00:00Z"), "2026-06-15T12:30:00+02:00"); // 09:00
        assert_eq!(fin("2026-11-27T22:30:00Z"), "2026-11-27T23:59:00+01:00"); // 23:30
        assert!(lire_heures("12h30").is_err());
        assert_eq!(lire_heures("").unwrap(), vec![]);
        assert_eq!(
            iso_paris(fin_estimee(t("2026-11-27T09:00:00Z"), &[])),
            "2026-11-27T23:59:00+01:00"
        );
    }

    #[test]
    fn recouvrement_aux_bornes() {
        let j = Jour::new(d("2026-11-23"));
        assert!(recouvre(t("2026-11-23T10:00:00Z"), None, &j));
        assert!(!recouvre(j.fin, None, &j));
        assert!(recouvre(t("2026-01-01T00:00:00Z"), Some(j.debut), &j));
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
    fn lecture_des_formes_reelles_de_queryetudiant() {
        assert_eq!(
            lire_requete(ANCIENNE).unwrap(),
            vec![
                Condition::Annee(BTreeSet::from([1])),
                Condition::Maison(BTreeSet::from([0, 1, 2, 3, 4])),
                Condition::Specialite(BTreeSet::from([3])),
            ]
        );
        assert_eq!(
            lire_requete(ALTERNANTS).unwrap().last(),
            Some(&Condition::Alternant)
        );
        assert!(matches!(
            lire_requete(ERTG).unwrap().last(),
            Some(Condition::Jamais(_))
        ));
        assert_eq!(
            lire_requete(VIDE).unwrap()[0],
            Condition::Annee(BTreeSet::new())
        );
        assert_eq!(
            lire_requete("").unwrap(),
            vec![Condition::Jamais("requête vide")]
        );
        // Bornes de promotion à l'heure de Paris : 1er juin 0 h = 31 mai 22 h UTC.
        assert_eq!(
            lire_requete(PROMO_2025).unwrap(),
            vec![
                Condition::Depart(Comparaison::SupEgal, t("2025-05-31T22:00:00Z")),
                Condition::Depart(Comparaison::Inf, t("2026-08-31T22:00:00Z")),
                Condition::FormationEnCours,
                Condition::Annee(BTreeSet::from([4])),
                Condition::Specialite(BTreeSet::from([16])),
                Condition::Site(BTreeSet::from([1])),
            ]
        );
        assert!(
            lire_requete(INITIAUX_2026)
                .unwrap()
                .contains(&Condition::Initial)
        );
    }

    #[test]
    fn formes_inconnues_refusees() {
        for r in [
            "(profilEtudiantFormationNWS.annee IN(1) OR profilEtudiantFormationNWS.annee IN(2))",
            "(profilEtudiantFormationNWS.annee IN(1) AND personnePhysique.nom='X')",
            "(profilEtudiantFormationNWS.idMaison IN(1,x))",
            "(profilEtudiantFormationNWS.dateDepart>=\"hier\")",
            "(profilEtudiantFormationNWS.annee IN(1) AND (profilEtudiantAlternants.SFP=1))",
            "(profilEtudiantFormationNWS.annee IN(1)",
            "(1=1); DROP TABLE mail",
        ] {
            assert!(lire_requete(r).is_err(), "{r}");
            let g = groupe(9, r);
            assert!(g.invalide.is_some());
            assert!(!g.accepte(
                &formation(1, "2026-08-31T22:00:00Z", None, 1, 3),
                INITIAL,
                &Jour::new(d("2026-11-23"))
            ));
        }
    }

    #[test]
    fn criteres_d_un_groupe() {
        let jour = Jour::new(d("2026-11-23"));
        // Lola : A4, spécialité 16, entrée le 1er septembre 2026 à 0 h (heure de Paris).
        let lola = formation(1, "2026-08-31T22:00:00Z", None, 4, 16);
        assert!(groupe(145, PROMO_2026).accepte(&lola, ALTERNANT, &jour));
        assert!(
            !groupe(125, PROMO_2025).accepte(&lola, ALTERNANT, &jour),
            "promotion 2025 : non"
        );
        assert!(
            !groupe(7, VIDE).accepte(&lola, ALTERNANT, &jour),
            "IN() : personne"
        );
        assert!(
            !groupe(5, "").accepte(&lola, ALTERNANT, &jour),
            "requête vide : personne"
        );

        let a1 = formation(2, "2026-08-31T22:00:00Z", None, 1, 3);
        let initiaux = groupe(130, INITIAUX_2026);
        assert!(initiaux.accepte(&a1, INITIAL, &jour));
        assert!(!initiaux.accepte(&a1, ALTERNANT, &jour));
        assert!(!initiaux.accepte(&a1, AUCUN, &jour));
        assert!(
            groupe(3, ANCIENNE).accepte(&a1, AUCUN, &jour),
            "sans condition de statut"
        );

        let a2 = formation(3, "2026-08-31T22:00:00Z", None, 2, 5);
        assert!(groupe(19, ALTERNANTS).accepte(&a2, ALTERNANT, &jour));
        assert!(!groupe(19, ALTERNANTS).accepte(&a2, INITIAL, &jour));
        assert!(
            !groupe(1, ERTG).accepte(&a2, ALTERNANT, &jour),
            "ERTG : personne"
        );

        // Site : le groupe 2025 exige idSite = 1.
        let mut site2 = formation(4, "2025-08-31T22:00:00Z", None, 4, 16);
        assert!(groupe(125, PROMO_2025).accepte(&site2, AUCUN, &jour));
        site2.id_site = 2;
        assert!(!groupe(125, PROMO_2025).accepte(&site2, AUCUN, &jour));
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
        // Bruno : A1 jusqu'au 31/08, A2 ensuite ; initial jusqu'au 14/09, alternant ensuite.
        let pop = Population::new(
            vec![
                formation(
                    2,
                    "2025-08-31T22:00:00Z",
                    Some("2026-08-31T21:59:59Z"),
                    1,
                    3,
                ),
                formation(2, "2026-08-31T22:00:00Z", None, 2, 5),
            ],
            vec![Contrat {
                id_profil: 2,
                depart: t("2026-09-14T22:00:00Z"),
                fin: None,
                rupture: None,
            }],
            vec![Inscription {
                id_profil: 2,
                depart: t("2025-08-31T22:00:00Z"),
                fin: Some(t("2026-09-14T21:59:59Z")),
            }],
        );
        let groupes =
            vec![
            groupe(10, ANCIENNE),
            groupe(20, ALTERNANTS),
            groupe(30, &ALTERNANTS.replace(
                "(profilEtudiantAlternants.id IS NOT NULL AND profilEtudiantAlternants.ERTG=0)",
                "(profilEtudiantInitiaux.id IS NOT NULL)",
            )),
        ];
        let g = |jour: &str| pop.groupes_du_profil(2, &groupes, &Jour::new(d(jour)));
        assert_eq!(g("2026-06-15"), BTreeSet::from([10]));
        assert_eq!(g("2026-09-10"), BTreeSet::from([30]));
        assert_eq!(g("2026-09-20"), BTreeSet::from([20]));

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
