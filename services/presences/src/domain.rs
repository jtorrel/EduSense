//! Règles métier pures (sans base de données ni réseau) : états, fenêtre de déclaration,
//! réseau de l'école, QR code tournant, conservation des données, validation.

use std::net::IpAddr;

use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc};
use chrono_tz::Europe::Paris;
use hmac::{Hmac, KeyInit, Mac};
use ipnet::IpNet;
use sha2::Sha256;

pub const MAX_COMMENT_LEN: usize = 2000;
pub const MAX_ATTACHMENT_BYTES: usize = 10 * 1024 * 1024;
/// Traces techniques (IP, navigateur, appareil, refus) : conservées 6 mois.
pub const TRACE_RETENTION_DAYS: i64 = 183;

// ---------------------------------------------------------------- emails

pub fn normalize_email(raw: &str) -> String {
    raw.trim().to_lowercase()
}

/// Vrai si l'adresse (déjà normalisée) appartient exactement au domaine donné.
pub fn email_in_domain(email: &str, domain: &str) -> bool {
    match email.rsplit_once('@') {
        Some((local, d)) => !local.is_empty() && !local.contains('@') && d == domain,
        None => false,
    }
}

// ---------------------------------------------------------------- rôles

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Student,
    Admin,
    Superadmin,
}

impl Role {
    pub fn is_admin(self) -> bool {
        matches!(self, Role::Admin | Role::Superadmin)
    }
    pub fn is_superadmin(self) -> bool {
        self == Role::Superadmin
    }
}

// ---------------------------------------------------------------- états

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Present,
    Retard,
    AbsenceInjustifiee,
    AbsenceJustifiee,
}

impl State {
    pub const ALL: [State; 4] =
        [State::Present, State::Retard, State::AbsenceInjustifiee, State::AbsenceJustifiee];

    pub fn as_str(self) -> &'static str {
        match self {
            State::Present => "present",
            State::Retard => "retard",
            State::AbsenceInjustifiee => "absence_injustifiee",
            State::AbsenceJustifiee => "absence_justifiee",
        }
    }
    pub fn parse(s: &str) -> Option<State> {
        State::ALL.into_iter().find(|st| st.as_str() == s)
    }
    pub fn label(self) -> &'static str {
        match self {
            State::Present => "Présent",
            State::Retard => "En retard",
            State::AbsenceInjustifiee => "Absence injustifiée",
            State::AbsenceJustifiee => "Absence justifiée",
        }
    }
    /// Libellé court (boutons d'état).
    pub fn short_label(self) -> &'static str {
        match self {
            State::Present => "Présent",
            State::Retard => "Retard",
            State::AbsenceInjustifiee => "Abs. injustifiée",
            State::AbsenceJustifiee => "Abs. justifiée",
        }
    }
}

/// Année universitaire « 2026-2027 » à partir de son année de rentrée.
pub fn academic_year_label(n: i32) -> String {
    format!("{n}-{}", n + 1)
}

/// Bornes UTC d'une année universitaire : [1er septembre N 00:00, 1er septembre N+1 00:00[ (Paris).
pub fn academic_year_bounds(n: i32) -> (DateTime<Utc>, DateTime<Utc>) {
    let at = |y: i32| {
        let day = NaiveDate::from_ymd_opt(y, 9, 1).expect("date valide");
        Paris
            .from_local_datetime(&day.and_hms_opt(0, 0, 0).expect("heure valide"))
            .earliest()
            .expect("minuit existe le 1er septembre")
            .with_timezone(&Utc)
    };
    (at(n), at(n + 1))
}

/// Moment de la déclaration par rapport à l'activité.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    /// Avant « début − ouverture ».
    TooEarly,
    Open,
    /// À partir de la fin.
    Closed,
}

pub fn window(at: DateTime<Utc>, start: DateTime<Utc>, end: DateTime<Utc>, opening_minutes: i64) -> Window {
    if at < start - Duration::minutes(opening_minutes) {
        Window::TooEarly
    } else if at < end {
        Window::Open
    } else {
        Window::Closed
    }
}

/// État obtenu par une déclaration faite à `at` (dans la fenêtre d'ouverture).
/// Avec une tolérance de 60 s : 9:00:59 → présent, 9:01:00 → retard.
pub fn state_for_declaration(at: DateTime<Utc>, start: DateTime<Utc>, tolerance_seconds: i64) -> State {
    if at < start + Duration::seconds(tolerance_seconds) {
        State::Present
    } else {
        State::Retard
    }
}

// ---------------------------------------------------------------- réseau de l'école

/// Lit « 203.0.113.7; 2001:db8::/48, 198.51.100.0/24 » (séparateurs « ; », « , » ou espaces).
/// Une adresse seule vaut /32 (IPv4) ou /128 (IPv6).
pub fn parse_networks(raw: &str) -> Result<Vec<IpNet>, String> {
    raw.split([';', ',', ' ', '\n', '\t'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.parse::<IpNet>()
                .or_else(|_| s.parse::<IpAddr>().map(IpNet::from))
                .map(|n| n.trunc())
                .map_err(|_| format!("« {s} » n'est ni une adresse IP ni un réseau CIDR"))
        })
        .collect()
}

/// Une adresse IPv4 vue en IPv6 (::ffff:a.b.c.d) est ramenée à l'IPv4.
pub fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    }
}

pub fn ip_allowed(ip: IpAddr, networks: &[IpNet]) -> bool {
    let ip = canonical_ip(ip);
    networks.iter().any(|n| n.contains(&ip))
}

/// Adresse du client. Derrière Caddy, c'est la **dernière** valeur de `X-Forwarded-For`
/// (celle que Caddy a lui-même ajoutée ; ce que le client a pu écrire avant est ignoré).
/// Sans en-tête (développement local), c'est l'adresse de la connexion.
/// En-tête présent mais illisible : `None` (la requête est alors traitée comme hors réseau).
pub fn client_ip(forwarded_for: Option<&str>, peer: IpAddr) -> Option<IpAddr> {
    match forwarded_for {
        None => Some(canonical_ip(peer)),
        Some(h) => {
            let last = h.rsplit(',').next().unwrap_or("").trim();
            last.parse::<IpAddr>().ok().map(canonical_ip)
        }
    }
}

// ---------------------------------------------------------------- QR code tournant

type HmacSha256 = Hmac<Sha256>;

fn qr_counter(t: i64, period: i64) -> i64 {
    t.div_euclid(period)
}

fn qr_code_for_counter(secret: &[u8], counter: i64) -> String {
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC accepte toutes les tailles de clé");
    mac.update(b"edusense-presence-qr:");
    mac.update(&counter.to_be_bytes());
    let out = mac.finalize().into_bytes();
    out[..6].iter().map(|b| format!("{b:02x}")).collect()
}

/// Code affiché à l'instant `t` (timestamp Unix) : 12 caractères hexadécimaux.
pub fn qr_code(secret: &[u8], period: i64, t: i64) -> String {
    qr_code_for_counter(secret, qr_counter(t, period))
}

/// Accepte le code de la période courante et celui de la précédente (au plus 2 périodes).
pub fn qr_code_valid(secret: &[u8], period: i64, now: i64, code: &str) -> bool {
    let c = qr_counter(now, period);
    [c, c - 1]
        .iter()
        .any(|&k| constant_time_eq(qr_code_for_counter(secret, k).as_bytes(), code.as_bytes()))
}

/// Secondes restantes avant le changement de code.
pub fn qr_seconds_left(period: i64, now: i64) -> i64 {
    period - now.rem_euclid(period)
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Un scan valide (timestamp `scanned_at`) autorise la déclaration pendant `validity_minutes`.
pub fn scan_fresh(scanned_at: i64, now: i64, validity_minutes: i64) -> bool {
    scanned_at <= now + 5 && now - scanned_at <= validity_minutes * 60
}

// ---------------------------------------------------------------- conservation (RGPD)

/// Année universitaire (1er septembre – 31 août, heure de Paris) d'un instant : l'année de son 1er septembre.
pub fn academic_year(t: DateTime<Utc>) -> i32 {
    let d = t.with_timezone(&Paris).date_naive();
    if d.month() >= 9 { d.year() } else { d.year() - 1 }
}

/// Date à partir de laquelle un justificatif est effacé : le 1er septembre de N+2
/// (fin de l'année universitaire N/N+1, plus un an), à 00:00 heure de Paris.
pub fn attachment_purge_at(activity_start: DateTime<Utc>) -> DateTime<Utc> {
    let n = academic_year(activity_start);
    let day = NaiveDate::from_ymd_opt(n + 2, 9, 1).expect("date valide");
    Paris
        .from_local_datetime(&day.and_hms_opt(0, 0, 0).expect("heure valide"))
        .earliest()
        .expect("minuit existe toujours le 1er septembre")
        .with_timezone(&Utc)
}

// ---------------------------------------------------------------- actions admin

/// Vérifie une modification faite par un admin sur une ligne de présence.
/// - changer d'état ne demande rien de plus (le commentaire est facultatif), sauf pour
///   **justifier** une absence : il faut alors un commentaire ou une pièce jointe ;
/// - sans changement d'état, il faut au moins un commentaire ou une pièce jointe.
pub fn validate_change(
    current: Option<State>,
    target: State,
    comment: &str,
    has_file: bool,
) -> Result<(), String> {
    let comment = comment.trim();
    if comment.chars().count() > MAX_COMMENT_LEN {
        return Err(format!("Le commentaire est limité à {MAX_COMMENT_LEN} caractères."));
    }
    let something_added = !comment.is_empty() || has_file;
    if current == Some(target) {
        if !something_added {
            return Err("Rien à enregistrer : choisissez un autre état, ou ajoutez un commentaire ou une pièce jointe.".into());
        }
        return Ok(());
    }
    if target == State::AbsenceJustifiee && !something_added {
        return Err("Pour justifier une absence, ajoutez un commentaire ou une pièce jointe.".into());
    }
    Ok(())
}

/// Type d'un justificatif, reconnu sur son contenu (pas sur son extension).
pub fn detect_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"%PDF-") {
        Some("application/pdf")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else {
        None
    }
}

/// Nom de fichier affichable : sans chemin ni caractères de contrôle, 120 caractères au plus.
pub fn clean_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && *c != '"')
        .take(120)
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() { "justificatif".into() } else { cleaned }
}

// ---------------------------------------------------------------- export

/// Champ CSV (séparateur « ; »), protégé contre les formules des tableurs.
pub fn csv_field(s: &str) -> String {
    let mut v = s.replace(['\r', '\n'], " ");
    if v.starts_with(['=', '+', '-', '@', '\t']) {
        v.insert(0, '\'');
    }
    if v.contains([';', '"']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn emails() {
        assert_eq!(normalize_email("  A.B@NormandieWebSchool.fr "), "a.b@normandiewebschool.fr");
        assert!(email_in_domain("a@normandiewebschool.fr", "normandiewebschool.fr"));
        assert!(!email_in_domain("a@x.normandiewebschool.fr", "normandiewebschool.fr"));
        assert!(!email_in_domain("@normandiewebschool.fr", "normandiewebschool.fr"));
    }

    #[test]
    fn etats_aux_bornes() {
        let start = t("2026-12-01T09:00:00+01:00");
        let end = t("2026-12-01T12:30:00+01:00");
        // Fenêtre : 30 min avant le début jusqu'à la fin (exclue).
        assert_eq!(window(t("2026-12-01T08:29:59+01:00"), start, end, 30), Window::TooEarly);
        assert_eq!(window(t("2026-12-01T08:30:00+01:00"), start, end, 30), Window::Open);
        assert_eq!(window(t("2026-12-01T12:29:59+01:00"), start, end, 30), Window::Open);
        assert_eq!(window(t("2026-12-01T12:30:00+01:00"), start, end, 30), Window::Closed);
        // 59 secondes de marge.
        assert_eq!(state_for_declaration(t("2026-12-01T08:30:00+01:00"), start, 60), State::Present);
        assert_eq!(state_for_declaration(t("2026-12-01T09:00:59+01:00"), start, 60), State::Present);
        assert_eq!(state_for_declaration(t("2026-12-01T09:01:00+01:00"), start, 60), State::Retard);
        assert_eq!(state_for_declaration(t("2026-12-01T12:29:59+01:00"), start, 60), State::Retard);
        // Sans tolérance, 9:00:00 pile est déjà un retard.
        assert_eq!(state_for_declaration(start, start, 0), State::Retard);
    }

    #[test]
    fn etats_texte() {
        for s in State::ALL {
            assert_eq!(State::parse(s.as_str()), Some(s));
        }
        assert_eq!(State::parse("absent"), None);
    }

    #[test]
    fn reseaux() {
        let nets = parse_networks("203.0.113.7; 198.51.100.0/24 , 2001:db8:42::/48").unwrap();
        assert_eq!(nets.len(), 3);
        assert!(ip_allowed("203.0.113.7".parse().unwrap(), &nets));
        assert!(!ip_allowed("203.0.113.8".parse().unwrap(), &nets));
        assert!(ip_allowed("198.51.100.250".parse().unwrap(), &nets));
        assert!(ip_allowed("2001:db8:42:1::5".parse().unwrap(), &nets));
        assert!(!ip_allowed("2001:db8:43::5".parse().unwrap(), &nets));
        // IPv4 vue en IPv6
        assert!(ip_allowed("::ffff:203.0.113.7".parse().unwrap(), &nets));
        // Liste vide : personne.
        assert!(!ip_allowed("203.0.113.7".parse().unwrap(), &[]));
        assert!(parse_networks("").unwrap().is_empty());
        assert!(parse_networks("pas-une-ip").is_err());
        assert!(parse_networks("10.0.0.0/33").is_err());
        // Réseau écrit avec des bits d'hôte : normalisé.
        assert_eq!(parse_networks("10.1.2.3/8").unwrap()[0].to_string(), "10.0.0.0/8");
    }

    #[test]
    fn adresse_du_client() {
        let peer: IpAddr = "172.18.0.2".parse().unwrap();
        assert_eq!(client_ip(None, peer), Some(peer));
        assert_eq!(client_ip(Some("203.0.113.7"), peer), Some("203.0.113.7".parse().unwrap()));
        // Le client écrit un faux en-tête : Caddy ajoute la vraie adresse à la fin.
        assert_eq!(
            client_ip(Some("198.51.100.1, 203.0.113.9"), peer),
            Some("203.0.113.9".parse().unwrap())
        );
        assert_eq!(client_ip(Some("n'importe quoi"), peer), None);
        assert_eq!(client_ip(Some("1.2.3.4, "), peer), None);
        assert_eq!(client_ip(Some("::ffff:203.0.113.7"), peer), Some("203.0.113.7".parse().unwrap()));
    }

    #[test]
    fn qr_tournant() {
        let secret = b"un-secret-de-test-assez-long-pour-hmac";
        let period = 30;
        let t0 = 1_764_590_400; // multiple de 30
        let c0 = qr_code(secret, period, t0);
        assert_eq!(c0.len(), 12);
        assert!(c0.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(qr_code(secret, period, t0 + 29), c0, "même période");
        let c1 = qr_code(secret, period, t0 + 30);
        assert_ne!(c1, c0);
        // Courant et précédent acceptés : au plus 60 s de validité.
        assert!(qr_code_valid(secret, period, t0 + 5, &c0));
        assert!(qr_code_valid(secret, period, t0 + 59, &c0));
        assert!(!qr_code_valid(secret, period, t0 + 60, &c0));
        // Un code futur n'est pas accepté.
        assert!(!qr_code_valid(secret, period, t0 + 10, &c1));
        assert!(!qr_code_valid(b"autre-secret-de-test-assez-long-hmac", period, t0, &c0));
        assert!(!qr_code_valid(secret, period, t0, ""));
        assert!(!qr_code_valid(secret, period, t0, &c0.to_uppercase()));
        assert_eq!(qr_seconds_left(30, t0), 30);
        assert_eq!(qr_seconds_left(30, t0 + 29), 1);
    }

    #[test]
    fn preuve_de_scan() {
        assert!(scan_fresh(1000, 1000, 5));
        assert!(scan_fresh(1000, 1300, 5));
        assert!(!scan_fresh(1000, 1301, 5));
        assert!(!scan_fresh(2000, 1000, 5), "scan dans le futur");
    }

    #[test]
    fn annees_universitaires() {
        assert_eq!(academic_year_label(2026), "2026-2027");
        let (a, b) = academic_year_bounds(2026);
        assert_eq!(a, t("2026-09-01T00:00:00+02:00"));
        assert_eq!(b, t("2027-09-01T00:00:00+02:00"));
        assert_eq!(academic_year(a), 2026);
        assert_eq!(academic_year(b - chrono::Duration::seconds(1)), 2026);
        assert_eq!(academic_year(b), 2027);
    }

    #[test]
    fn purge_des_justificatifs() {
        // Année 2026/2027 → purge le 1er septembre 2028 à minuit (Paris, UTC+2 l'été).
        assert_eq!(academic_year(t("2026-12-01T09:00:00+01:00")), 2026);
        assert_eq!(academic_year(t("2027-06-15T09:00:00+02:00")), 2026);
        assert_eq!(academic_year(t("2026-09-01T00:30:00+02:00")), 2026);
        assert_eq!(academic_year(t("2026-08-31T23:30:00+02:00")), 2025);
        assert_eq!(
            attachment_purge_at(t("2026-12-01T09:00:00+01:00")),
            t("2028-09-01T00:00:00+02:00")
        );
        assert_eq!(
            attachment_purge_at(t("2027-08-31T10:00:00+02:00")),
            t("2028-09-01T00:00:00+02:00")
        );
    }

    #[test]
    fn modifications_admin() {
        use State::*;
        // Requalifier : le commentaire est facultatif.
        assert!(validate_change(Some(Present), Retard, "", false).is_ok());
        assert!(validate_change(Some(AbsenceInjustifiee), Present, "", false).is_ok());
        assert!(validate_change(Some(Present), Retard, "Train en retard", false).is_ok());
        // Justifier : commentaire et/ou pièce jointe, toujours.
        assert!(validate_change(Some(AbsenceInjustifiee), AbsenceJustifiee, "", false).is_err());
        assert!(validate_change(Some(AbsenceInjustifiee), AbsenceJustifiee, "  ", false).is_err());
        assert!(validate_change(Some(AbsenceInjustifiee), AbsenceJustifiee, "", true).is_ok());
        assert!(validate_change(Some(AbsenceInjustifiee), AbsenceJustifiee, "Certificat", false).is_ok());
        assert!(validate_change(None, AbsenceJustifiee, "", false).is_err());
        // Avant clôture, pas encore de ligne.
        assert!(validate_change(None, Present, "", false).is_ok());
        // Même état : au moins un ajout.
        assert!(validate_change(Some(AbsenceJustifiee), AbsenceJustifiee, "", false).is_err());
        assert!(validate_change(Some(AbsenceJustifiee), AbsenceJustifiee, "", true).is_ok());
        assert!(validate_change(Some(Present), Present, "Vu en cours", false).is_ok());
        assert!(validate_change(Some(Present), Retard, &"x".repeat(MAX_COMMENT_LEN + 1), false).is_err());
    }

    #[test]
    fn fichiers() {
        assert_eq!(detect_mime(b"%PDF-1.7 ..."), Some("application/pdf"));
        assert_eq!(detect_mime(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(detect_mime(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(detect_mime(b"<html>"), None);
        assert_eq!(detect_mime(b"MZ\x90\x00"), None);
        assert_eq!(clean_filename("C:\\Users\\x\\certificat médical.pdf"), "certificat médical.pdf");
        assert_eq!(clean_filename("../../etc/passwd"), "passwd");
        assert_eq!(clean_filename("a\"b\n.pdf"), "ab.pdf");
        assert_eq!(clean_filename(""), "justificatif");
    }

    #[test]
    fn csv() {
        assert_eq!(csv_field("simple"), "simple");
        assert_eq!(csv_field("a;b"), "\"a;b\"");
        assert_eq!(csv_field("dit \"x\""), "\"dit \"\"x\"\"\"");
        assert_eq!(csv_field("=SOMME(A1)"), "'=SOMME(A1)");
        assert_eq!(csv_field("ligne\nsuivante"), "ligne suivante");
    }
}
