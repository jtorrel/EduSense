//! Import unique des présences de l'ancien outil de pointage (`auto-pointage`.`Pointages`).
//!
//! Règles décidées le 18/12/2026 (spec § 11) :
//! - l'ancien outil pointe **à la demi-journée** : un pointage du matin vaut pour toutes les
//!   activités du matin de l'étudiant, de même l'après-midi (coupure à 13 h, heure de Paris) ;
//! - les feuilles sont **reconstruites** à partir du planning : un étudiant attendu sans pointage
//!   est en absence injustifiée ;
//! - codes `State` de l'ancien outil : 0 Absent, 1 AbsenceJustifiee, 2 Retard, 3 Present,
//!   4 Visio, 5 VisioRetard. La visio compte comme une présence (« Visio (acceptée) »).
//!
//! Ce module est pur (pas de base, pas de réseau) : lecture du CSV, regroupement, plan d'import.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate, NaiveDateTime, Timelike, Utc};
use chrono_tz::Europe::Paris;

use crate::domain::{normalize_email, State};
use crate::qfq::{Activity, Student};

/// Heure de coupure entre matin et après-midi (heure de Paris).
const AFTERNOON_FROM_HOUR: u32 = 13;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldPointage {
    pub id: String,
    pub email: Option<String>,
    pub created: DateTime<Utc>,
    pub modified: DateTime<Utc>,
    pub code: i32,
    pub early_leave: bool,
    pub remark: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HalfDay {
    Morning,
    Afternoon,
}

impl HalfDay {
    pub fn label(self) -> &'static str {
        match self {
            HalfDay::Morning => "matin",
            HalfDay::Afternoon => "après-midi",
        }
    }
}

/// Jour (Paris) et demi-journée d'un instant.
pub fn half_day(t: DateTime<Utc>) -> (NaiveDate, HalfDay) {
    let local = t.with_timezone(&Paris);
    let half = if local.hour() < AFTERNOON_FROM_HOUR { HalfDay::Morning } else { HalfDay::Afternoon };
    (local.date_naive(), half)
}

/// Code `State` de l'ancien outil → état, et mention à ajouter au commentaire.
pub fn map_state(code: i32) -> Option<(State, Option<&'static str>)> {
    Some(match code {
        0 => (State::AbsenceInjustifiee, None),
        1 => (State::AbsenceJustifiee, None),
        2 => (State::Retard, None),
        3 => (State::Present, None),
        4 => (State::Present, Some("Visio (acceptée)")),
        5 => (State::Retard, Some("Visio (acceptée)")),
        _ => return None,
    })
}

/// Commentaire repris de l'ancien outil : mention visio, départ anticipé, remarque.
pub fn comment_for(p: &OldPointage) -> Option<String> {
    let mut parts: Vec<String> = vec![];
    if let Some((_, Some(note))) = map_state(p.code) {
        parts.push(note.to_string());
    }
    if p.early_leave {
        parts.push("Départ anticipé".into());
    }
    let remark = p.remark.trim();
    if !remark.is_empty() {
        parts.push(remark.to_string());
    }
    (!parts.is_empty()).then(|| parts.join(" — "))
}

// ---------------------------------------------------------------- lecture du CSV

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowError {
    /// Numéro de ligne dans le fichier (1 = en-tête).
    pub line: u64,
    pub message: String,
}

fn parse_utc(s: &str) -> Option<DateTime<Utc>> {
    let s = s.trim();
    let s = s.split('.').next().unwrap_or(s); // « 2026-12-09 10:40:00.000000 »
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S"))
        .ok()
        .map(|n| n.and_utc())
}

/// Valeur d'une cellule : phpMyAdmin écrit « NULL » pour une valeur absente.
fn cell(v: Option<&str>) -> &str {
    match v.map(str::trim) {
        Some("NULL") | None => "",
        Some(s) => s,
    }
}

/// Lit l'export CSV de phpMyAdmin (séparateur « , » ou « ; », première ligne = noms de colonnes).
/// Colonnes attendues : id, email, cree_utc, modifie_utc, etat, depart_anticipe, remarque
/// (les autres sont ignorées).
pub fn parse_csv(bytes: &[u8]) -> Result<(Vec<OldPointage>, Vec<RowError>), String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    let first_line = text.lines().next().unwrap_or("");
    let delimiter = if first_line.matches(';').count() > first_line.matches(',').count() { b';' } else { b',' };

    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .flexible(true)
        .from_reader(text.as_bytes());
    let headers: Vec<String> = reader
        .headers()
        .map_err(|e| format!("en-tête illisible : {e}"))?
        .iter()
        .map(|h| h.trim().trim_matches('"').to_lowercase())
        .collect();
    let col = |name: &str| headers.iter().position(|h| h == name);
    let required = ["id", "email", "cree_utc", "modifie_utc", "etat"];
    let missing: Vec<&str> = required.iter().copied().filter(|c| col(c).is_none()).collect();
    if !missing.is_empty() {
        return Err(format!(
            "colonnes manquantes : {} (colonnes trouvées : {})",
            missing.join(", "),
            headers.join(", ")
        ));
    }
    let (i_id, i_email, i_created, i_modified, i_state) = (
        col("id").unwrap_or(0),
        col("email").unwrap_or(0),
        col("cree_utc").unwrap_or(0),
        col("modifie_utc").unwrap_or(0),
        col("etat").unwrap_or(0),
    );
    let i_early = col("depart_anticipe");
    let i_remark = col("remarque");

    let mut out = vec![];
    let mut errors = vec![];
    for (n, record) in reader.records().enumerate() {
        let record = match record {
            Ok(r) => r,
            Err(e) => {
                let line = e.position().map(|p| p.line()).unwrap_or(n as u64 + 2);
                errors.push(RowError { line, message: format!("ligne illisible : {e}") });
                continue;
            }
        };
        // Numéro de ligne réel dans le fichier (une remarque peut tenir sur plusieurs lignes).
        let line = record.position().map(|p| p.line()).unwrap_or(n as u64 + 2);
        if record.iter().all(|v| v.trim().is_empty()) {
            continue;
        }
        let get = |i: usize| cell(record.get(i));
        let Some(created) = parse_utc(get(i_created)) else {
            errors.push(RowError { line, message: format!("date de pointage illisible : « {} »", get(i_created)) });
            continue;
        };
        let modified = parse_utc(get(i_modified)).unwrap_or(created);
        let Ok(code) = get(i_state).parse::<i32>() else {
            errors.push(RowError { line, message: format!("état illisible : « {} »", get(i_state)) });
            continue;
        };
        let email = normalize_email(get(i_email));
        out.push(OldPointage {
            id: get(i_id).to_string(),
            email: (!email.is_empty()).then_some(email),
            created,
            modified,
            code,
            early_leave: i_early.map(|i| matches!(get(i), "1" | "true")).unwrap_or(false),
            remark: i_remark.map(|i| get(i).to_string()).unwrap_or_default(),
        });
    }
    Ok((out, errors))
}

// ---------------------------------------------------------------- plan d'import

pub type HalfDayKey = (String, NaiveDate, HalfDay);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedLine {
    pub email: String,
    pub name: String,
    pub profile_id: i32,
    pub state: State,
    /// Heure du pointage (présents, retards).
    pub declared_at: Option<DateTime<Utc>>,
    pub comment: Option<String>,
    /// Ligne issue d'un pointage (sinon : absence faute de pointage).
    pub from_pointage: bool,
}

#[derive(Debug, Clone)]
pub struct PlannedSheet {
    pub activity: Activity,
    pub lines: Vec<PlannedLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unmatched {
    NoEmail,
    UnknownCode,
    /// L'étudiant n'est attendu à aucune activité importée sur cette demi-journée.
    NoActivity,
}

impl Unmatched {
    pub fn label(&self) -> &'static str {
        match self {
            Unmatched::NoEmail => "pas d'adresse email (personne introuvable dans l'ERP)",
            Unmatched::UnknownCode => "code d'état inconnu",
            Unmatched::NoActivity => "aucune activité de l'étudiant sur cette demi-journée",
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Stats {
    pub pointages: usize,
    /// Pointages écartés car un pointage plus récent existe pour la même demi-journée.
    pub duplicates: usize,
    pub sheets: usize,
    pub lines: usize,
    pub from_pointage: usize,
    pub absent_without_pointage: usize,
    pub present: usize,
    pub retard: usize,
    pub absence_injustifiee: usize,
    pub absence_justifiee: usize,
    /// Activités ignorées : une feuille existe déjà dans presences.
    pub existing_sheets: usize,
    /// Activités ignorées : aucun étudiant attendu n'a pointé (ancien outil non utilisé),
    /// avec le nombre d'absences qu'elles auraient créées.
    pub unused_sheets: usize,
    pub unused_lines: usize,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub sheets: Vec<PlannedSheet>,
    pub unmatched: Vec<(OldPointage, Unmatched)>,
    pub stats: Stats,
}

/// Construit le plan d'import.
/// - `activities` : activités du planning (avec leurs étudiants attendus) sur la période ;
/// - seules les activités qui commencent dans [`from`, `before`[ sont importées
///   (`before` = date de mise en service de presences) ;
/// - `existing` : clés « source:id » des feuilles déjà présentes, laissées telles quelles ;
/// - `only_used` : ne reconstruire que les activités où au moins un étudiant attendu a pointé
///   (l'ancien outil était utilisé pour ce cours).
pub fn build_plan(
    pointages: Vec<OldPointage>,
    activities: Vec<(Activity, Vec<Student>)>,
    from: DateTime<Utc>,
    before: DateTime<Utc>,
    existing: &HashSet<String>,
    only_used: bool,
) -> Plan {
    let mut stats = Stats { pointages: pointages.len(), ..Default::default() };
    let mut unmatched = vec![];

    // Un pointage par étudiant et par demi-journée : le plus récemment modifié.
    let mut by_key: HashMap<HalfDayKey, OldPointage> = HashMap::new();
    for p in pointages {
        let Some(email) = p.email.clone() else {
            unmatched.push((p, Unmatched::NoEmail));
            continue;
        };
        if map_state(p.code).is_none() {
            unmatched.push((p, Unmatched::UnknownCode));
            continue;
        }
        let (day, half) = half_day(p.created);
        let key = (email, day, half);
        match by_key.get(&key) {
            Some(prev) if (prev.modified, &prev.id) >= (p.modified, &p.id) => stats.duplicates += 1,
            Some(_) => {
                stats.duplicates += 1;
                by_key.insert(key, p);
            }
            None => {
                by_key.insert(key, p);
            }
        }
    }

    let mut used: HashSet<HalfDayKey> = HashSet::new();
    let mut seen_activities = HashSet::new();
    let mut sheets = vec![];
    let mut sorted = activities;
    sorted.sort_by(|a, b| a.0.start.cmp(&b.0.start).then(a.0.id.cmp(&b.0.id)));
    for (activity, students) in sorted {
        if activity.start < from || activity.start >= before || students.is_empty() {
            continue;
        }
        // Une activité peut apparaître dans deux périodes de lecture (activité de nuit).
        if !seen_activities.insert(activity.key()) {
            continue;
        }
        if existing.contains(&activity.key()) {
            stats.existing_sheets += 1;
            continue;
        }
        let (day, half) = half_day(activity.start);
        let has_pointage = students
            .iter()
            .any(|s| by_key.contains_key(&(normalize_email(&s.email), day, half)));
        if only_used && !has_pointage {
            stats.unused_sheets += 1;
            stats.unused_lines += students.iter().map(|s| normalize_email(&s.email)).collect::<HashSet<_>>().len();
            continue;
        }
        let mut lines = vec![];
        let mut emails = HashSet::new();
        for s in &students {
            let email = normalize_email(&s.email);
            if email.is_empty() || !emails.insert(email.clone()) {
                continue;
            }
            let key = (email.clone(), day, half);
            let line = match by_key.get(&key) {
                Some(p) => {
                    used.insert(key);
                    let (state, _) = map_state(p.code).unwrap_or((State::AbsenceInjustifiee, None));
                    PlannedLine {
                        email,
                        name: s.display_name(),
                        profile_id: s.id_profil,
                        state,
                        declared_at: matches!(state, State::Present | State::Retard).then_some(p.created),
                        comment: comment_for(p),
                        from_pointage: true,
                    }
                }
                None => PlannedLine {
                    email,
                    name: s.display_name(),
                    profile_id: s.id_profil,
                    state: State::AbsenceInjustifiee,
                    declared_at: None,
                    comment: None,
                    from_pointage: false,
                },
            };
            if line.from_pointage {
                stats.from_pointage += 1;
            } else {
                stats.absent_without_pointage += 1;
            }
            match line.state {
                State::Present => stats.present += 1,
                State::Retard => stats.retard += 1,
                State::AbsenceInjustifiee => stats.absence_injustifiee += 1,
                State::AbsenceJustifiee => stats.absence_justifiee += 1,
            }
            lines.push(line);
        }
        stats.lines += lines.len();
        stats.sheets += 1;
        sheets.push(PlannedSheet { activity, lines });
    }

    let mut rest: Vec<(OldPointage, Unmatched)> = by_key
        .into_iter()
        .filter(|(k, p)| !used.contains(k) && p.created >= from && p.created < before)
        .map(|(_, p)| (p, Unmatched::NoActivity))
        .collect();
    unmatched.append(&mut rest);
    unmatched.sort_by_key(|u| u.0.created);
    Plan { sheets, unmatched, stats }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn student(email: &str, id: i32) -> Student {
        Student { email: email.into(), nom: "NOM".into(), prenom: email[..1].to_uppercase(), id_profil: id }
    }

    fn act(id: i32, start: &str, end: &str) -> Activity {
        Activity {
            source: "seance".into(),
            id,
            start: t(start),
            end: t(end),
            end_estimated: false,
            label: format!("Cours {id}"),
            module: None,
        }
    }

    fn p(id: &str, email: &str, created: &str, code: i32) -> OldPointage {
        OldPointage {
            id: id.into(),
            email: Some(email.into()),
            created: t(created),
            modified: t(created),
            code,
            early_leave: false,
            remark: String::new(),
        }
    }

    #[test]
    fn demi_journees() {
        // 07:00 UTC en septembre = 9 h à Paris ; 11:59 UTC en décembre = 12 h 59.
        assert_eq!(half_day(t("2026-09-15T07:00:00Z")).1, HalfDay::Morning);
        assert_eq!(half_day(t("2026-12-09T11:59:00Z")).1, HalfDay::Morning);
        assert_eq!(half_day(t("2026-12-09T12:00:00Z")).1, HalfDay::Afternoon);
        assert_eq!(half_day(t("2026-09-15T11:30:00Z")).1, HalfDay::Afternoon); // 13 h 30 l'été
        assert_eq!(half_day(t("2026-12-09T23:30:00Z")).0, NaiveDate::from_ymd_opt(2026, 12, 10).unwrap());
    }

    #[test]
    fn codes_et_commentaires() {
        assert_eq!(map_state(0), Some((State::AbsenceInjustifiee, None)));
        assert_eq!(map_state(1), Some((State::AbsenceJustifiee, None)));
        assert_eq!(map_state(2), Some((State::Retard, None)));
        assert_eq!(map_state(3), Some((State::Present, None)));
        assert_eq!(map_state(4), Some((State::Present, Some("Visio (acceptée)"))));
        assert_eq!(map_state(5), Some((State::Retard, Some("Visio (acceptée)"))));
        assert_eq!(map_state(6), None);
        let mut x = p("1", "a@x.fr", "2026-12-09T08:00:00Z", 4);
        x.early_leave = true;
        x.remark = " certificat ".into();
        assert_eq!(comment_for(&x).as_deref(), Some("Visio (acceptée) — Départ anticipé — certificat"));
        assert_eq!(comment_for(&p("2", "a@x.fr", "2026-12-09T08:00:00Z", 3)), None);
    }

    #[test]
    fn lecture_csv_phpmyadmin() {
        let csv = "\u{feff}\"id\",\"id_physique\",\"email\",\"cree_utc\",\"modifie_utc\",\"etat\",\"origine\",\"depart_anticipe\",\"remarque\"\n\
            \"a1\",\"12\",\"Alice.Martin@normandiewebschool.fr\",\"2026-12-09 08:02:11\",\"2026-12-09 08:02:11\",\"3\",\"0\",\"0\",NULL\n\
            \"a2\",\"13\",NULL,\"2026-12-09 08:00:00\",\"2026-12-09 08:00:00\",\"0\",\"5\",\"0\",\"sur\nplusieurs, lignes\"\n\
            \"a3\",\"14\",\"b@x.fr\",\"pas une date\",\"\",\"3\",\"0\",\"0\",\"\"\n";
        let (rows, errors) = parse_csv(csv.as_bytes()).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].email.as_deref(), Some("alice.martin@normandiewebschool.fr"));
        assert_eq!(rows[0].created, t("2026-12-09T08:02:11Z"));
        assert_eq!(rows[0].remark, "");
        assert_eq!(rows[1].email, None);
        assert_eq!(rows[1].remark, "sur\nplusieurs, lignes");
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].line, 5);
        // Séparateur « ; » (CSV pour Excel) et microsecondes.
        let csv = "id;email;cree_utc;modifie_utc;etat\nb1;a@x.fr;2026-12-09 10:40:00.000000;2026-12-09 10:41:00.000000;2\n";
        let (rows, errors) = parse_csv(csv.as_bytes()).unwrap();
        assert!(errors.is_empty());
        assert_eq!(rows[0].code, 2);
        assert_eq!(rows[0].modified, t("2026-12-09T10:41:00Z"));
        assert!(parse_csv(b"id,email\n1,a@x.fr\n").is_err());
    }

    #[test]
    fn plan_demi_journee_et_absences() {
        let from = t("2026-09-01T00:00:00+02:00");
        let before = t("2027-01-01T00:00:00+01:00");
        let a = "a@x.fr";
        let b = "b@x.fr";
        let c = "c@x.fr";
        let students = vec![student(a, 1), student(b, 2), student(c, 3), student(a, 1)];
        // Deux cours le matin, un l'après-midi, le 9 décembre (Paris = UTC+1).
        let activities = vec![
            (act(10, "2026-12-09T08:00:00Z", "2026-12-09T09:30:00Z"), students.clone()),
            (act(11, "2026-12-09T09:45:00Z", "2026-12-09T11:30:00Z"), students.clone()),
            (act(12, "2026-12-09T12:30:00Z", "2026-12-09T16:00:00Z"), students.clone()),
            (act(13, "2026-12-10T08:00:00Z", "2026-12-10T11:30:00Z"), vec![]), // sans étudiant
            (act(14, "2025-12-09T08:00:00Z", "2025-12-09T11:30:00Z"), students.clone()), // hors période
            (act(15, "2027-01-04T08:00:00Z", "2027-01-04T11:30:00Z"), students.clone()), // après la bascule
            (act(16, "2026-12-11T08:00:00Z", "2026-12-11T11:30:00Z"), students.clone()), // déjà en base
        ];
        let mut older = p("o", a, "2026-12-09T08:01:00Z", 2);
        older.modified = t("2026-12-09T08:01:00Z");
        let mut newer = p("n", a, "2026-12-09T08:00:00Z", 3);
        newer.modified = t("2026-12-09T09:00:00Z");
        let pointages = vec![
            older,                                          // remplacé par le plus récent
            newer,                                          // a : présente le matin
            p("b1", b, "2026-12-09T08:20:00Z", 4),          // b : visio le matin
            p("b2", b, "2026-12-09T12:40:00Z", 1),          // b : absence justifiée l'après-midi
            p("x", "inconnu@x.fr", "2026-12-09T08:00:00Z", 3), // personne n'attend cet étudiant
            OldPointage { email: None, ..p("e", a, "2026-12-09T08:00:00Z", 3) },
            p("k", c, "2026-12-09T08:00:00Z", 9),           // code inconnu
        ];
        let existing: HashSet<String> = ["seance:16".to_string()].into();
        let plan = build_plan(pointages.clone(), activities.clone(), from, before, &existing, false);

        assert_eq!(plan.sheets.len(), 3);
        assert_eq!(plan.stats.existing_sheets, 1);
        assert_eq!(plan.stats.duplicates, 1);
        let line = |sheet: usize, email: &str| plan.sheets[sheet].lines.iter().find(|l| l.email == email).unwrap().clone();
        // Le pointage du matin vaut pour les deux cours du matin.
        for s in [0, 1] {
            assert_eq!(plan.sheets[s].lines.len(), 3, "étudiant en double compté une fois");
            assert_eq!(line(s, a).state, State::Present);
            assert_eq!(line(s, a).declared_at, Some(t("2026-12-09T08:00:00Z")));
            assert_eq!(line(s, b).state, State::Present);
            assert_eq!(line(s, b).comment.as_deref(), Some("Visio (acceptée)"));
            assert_eq!(line(s, c).state, State::AbsenceInjustifiee);
            assert!(!line(s, c).from_pointage);
        }
        assert_eq!(line(2, a).state, State::AbsenceInjustifiee);
        assert_eq!(line(2, b).state, State::AbsenceJustifiee);
        assert_eq!(line(2, b).declared_at, None);
        assert_eq!(plan.stats.lines, 9);
        assert_eq!(plan.stats.from_pointage, 5);
        assert_eq!(plan.stats.absent_without_pointage, 4);
        assert_eq!(plan.stats.present, 4);
        assert_eq!(plan.stats.absence_justifiee, 1);
        let reasons: Vec<_> = plan.unmatched.iter().map(|(p, r)| (p.id.as_str(), r.clone())).collect();
        assert!(reasons.contains(&("x", Unmatched::NoActivity)));
        assert!(reasons.contains(&("e", Unmatched::NoEmail)));
        assert!(reasons.contains(&("k", Unmatched::UnknownCode)));
        assert_eq!(plan.unmatched.len(), 3);

        // Option « seulement les cours où l'ancien outil a servi » : un cours sans aucun pointage
        // n'est pas reconstruit (et ne crée donc pas d'absences).
        let mut with_unused = activities;
        with_unused.push((act(17, "2026-12-12T08:00:00Z", "2026-12-12T11:30:00Z"), students.clone()));
        let all = build_plan(pointages.clone(), with_unused.clone(), from, before, &existing, false);
        let used = build_plan(pointages, with_unused, from, before, &existing, true);
        assert_eq!(all.sheets.len(), 4);
        assert_eq!(used.sheets.len(), 3);
        assert_eq!(used.stats.unused_sheets, 1);
        assert_eq!(used.stats.unused_lines, 3);
        assert_eq!(all.stats.absence_injustifiee, used.stats.absence_injustifiee + 3);
    }
}

/// Lecture d'un vrai export : `IMPORT_CSV=chemin cargo test -p presences vrai_export -- --ignored --nocapture`.
#[cfg(test)]
#[test]
#[ignore]
fn vrai_export() {
    let path = std::env::var("IMPORT_CSV").expect("IMPORT_CSV");
    let (rows, errors) = parse_csv(&std::fs::read(path).unwrap()).unwrap();
    println!("pointages lus : {}, erreurs : {}", rows.len(), errors.len());
    for e in errors.iter().take(10) {
        println!("  ligne {} : {}", e.line, e.message);
    }
    let multi = rows.iter().filter(|r| r.remark.contains('\n')).count();
    println!("remarques sur plusieurs lignes : {multi}");
}
