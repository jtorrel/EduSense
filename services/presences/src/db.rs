//! Accès à la base. Les décisions passent par `domain` ; les modifications se font en
//! transaction, avec verrou sur l'activité (SELECT … FOR UPDATE).

use chrono::{DateTime, Duration, Utc};
use sqlx::{AssertSqlSafe, MySql, MySqlPool, QueryBuilder, Transaction};

use crate::domain::{self, State};
use crate::qfq::{Activity, Student};

/// Acteur des actions automatiques (clôture, purge).
pub const SYSTEM: &str = "système";

// Les requêtes construites avec format! n'assemblent que des constantes de ce fichier
// (listes de colonnes, filtres fixes) : les valeurs passent toujours par des paramètres.

// ---------------------------------------------------------------- lignes

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ActivityRow {
    pub id: u32,
    pub source: String,
    pub source_id: i32,
    pub label: String,
    pub module: Option<String>,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
    pub end_estimated: bool,
    pub closed_at: Option<DateTime<Utc>>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub deleted_by: Option<String>,
}

impl ActivityRow {
    pub fn key(&self) -> String {
        format!("{}:{}", self.source, self.source_id)
    }
}

const ACTIVITY_COLS: &str = "id, source, source_id, label, module, start_at, end_at, end_estimated, \
     closed_at, deleted_at, deleted_by";

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AttendanceRow {
    pub id: u32,
    pub student_email: String,
    pub student_name: String,
    pub state: String,
    pub origin: String,
    pub declared_at: Option<DateTime<Utc>>,
    pub comment: Option<String>,
    pub updated_by: Option<String>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub deleted_by: Option<String>,
}

impl AttendanceRow {
    pub fn state(&self) -> Option<State> {
        State::parse(&self.state)
    }
}

const ATTENDANCE_COLS: &str = "id, student_email, student_name, state, origin, declared_at, \
     comment, updated_by, deleted_at, deleted_by";

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct Counts {
    pub present: i64,
    pub retard: i64,
    pub absence_injustifiee: i64,
    pub absence_justifiee: i64,
    pub total: i64,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AttachmentInfo {
    pub id: u32,
    pub attendance_id: u32,
    pub filename: String,
    pub size_bytes: u32,
    pub added_by: String,
    pub added_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AttachmentFile {
    pub filename: String,
    pub mime: String,
    pub content: Vec<u8>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct EventRow {
    pub attendance_id: Option<u32>,
    pub actor_email: String,
    pub kind: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub comment: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AdminRow {
    pub email: String,
    pub display_name: Option<String>,
    pub added_at: DateTime<Utc>,
}

/// Une ligne de présence avec son activité (historique d'un étudiant, export).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct HistoryRow {
    pub attendance_id: u32,
    pub student_email: String,
    pub student_name: String,
    pub state: String,
    pub origin: String,
    pub declared_at: Option<DateTime<Utc>>,
    pub comment: Option<String>,
    pub line_deleted: bool,
    pub source: String,
    pub source_id: i32,
    pub label: String,
    pub module: Option<String>,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
    pub end_estimated: bool,
    pub sheet_deleted: bool,
}

pub async fn in_service_since(pool: &MySqlPool) -> sqlx::Result<DateTime<Utc>> {
    sqlx::query_scalar("SELECT started_at FROM service_info WHERE id = 1").fetch_one(pool).await
}

// ---------------------------------------------------------------- utilisateurs & admins

pub async fn upsert_user(pool: &MySqlPool, email: &str, name: &str) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO users (email, display_name, last_login) VALUES (?, ?, CURRENT_TIMESTAMP) \
         ON DUPLICATE KEY UPDATE display_name = VALUES(display_name), last_login = CURRENT_TIMESTAMP",
    )
    .bind(email)
    .bind(name)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn is_admin(pool: &MySqlPool, email: &str) -> sqlx::Result<bool> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM admins WHERE email = ?")
        .bind(email)
        .fetch_one(pool)
        .await?;
    Ok(n > 0)
}

pub async fn list_admins(pool: &MySqlPool) -> sqlx::Result<Vec<AdminRow>> {
    sqlx::query_as(
        "SELECT a.email, u.display_name, a.added_at FROM admins a \
         LEFT JOIN users u ON u.email = a.email ORDER BY a.email",
    )
    .fetch_all(pool)
    .await
}

/// Renvoie `false` si l'adresse était déjà admin.
pub async fn add_admin(pool: &MySqlPool, email: &str, by: &str) -> sqlx::Result<bool> {
    let r = sqlx::query("INSERT IGNORE INTO admins (email, added_by) VALUES (?, ?)")
        .bind(email)
        .bind(by)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

pub async fn remove_admin(pool: &MySqlPool, email: &str) -> sqlx::Result<bool> {
    let r = sqlx::query("DELETE FROM admins WHERE email = ?").bind(email).execute(pool).await?;
    Ok(r.rows_affected() > 0)
}

// ---------------------------------------------------------------- historique (événements)

#[allow(clippy::too_many_arguments)]
async fn log_event(
    tx: &mut Transaction<'_, MySql>,
    activity_id: Option<u32>,
    attendance_id: Option<u32>,
    actor: &str,
    kind: &str,
    old: Option<&str>,
    new: Option<&str>,
    comment: Option<&str>,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO attendance_events (activity_id, attendance_id, actor_email, kind, old_value, new_value, comment) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(activity_id)
    .bind(attendance_id)
    .bind(actor)
    .bind(kind)
    .bind(old)
    .bind(new)
    .bind(comment)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn events_for_activity(pool: &MySqlPool, activity_id: u32) -> sqlx::Result<Vec<EventRow>> {
    sqlx::query_as(
        "SELECT attendance_id, actor_email, kind, old_value, new_value, comment, created_at \
         FROM attendance_events WHERE activity_id = ? ORDER BY created_at, id",
    )
    .bind(activity_id)
    .fetch_all(pool)
    .await
}

// ---------------------------------------------------------------- activités

/// Crée la copie de l'activité si besoin, puis la verrouille. Tant qu'elle n'est pas clôturée,
/// la copie suit le planning (libellé, horaires).
async fn upsert_activity_locked(
    tx: &mut Transaction<'_, MySql>,
    a: &Activity,
) -> sqlx::Result<ActivityRow> {
    sqlx::query(
        "INSERT INTO activities (source, source_id, label, module, start_at, end_at, end_estimated) \
         VALUES (?, ?, ?, ?, ?, ?, ?) ON DUPLICATE KEY UPDATE \
         label = IF(closed_at IS NULL, VALUES(label), label), \
         module = IF(closed_at IS NULL, VALUES(module), module), \
         start_at = IF(closed_at IS NULL, VALUES(start_at), start_at), \
         end_at = IF(closed_at IS NULL, VALUES(end_at), end_at), \
         end_estimated = IF(closed_at IS NULL, VALUES(end_estimated), end_estimated)",
    )
    .bind(&a.source)
    .bind(a.id)
    .bind(&a.label)
    .bind(&a.module)
    .bind(a.start)
    .bind(a.end)
    .bind(a.end_estimated)
    .execute(&mut **tx)
    .await?;
    sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {ACTIVITY_COLS} FROM activities WHERE source = ? AND source_id = ? FOR UPDATE"
    )))
    .bind(&a.source)
    .bind(a.id)
    .fetch_one(&mut **tx)
    .await
}

pub async fn get_activity(pool: &MySqlPool, source: &str, id: i32) -> sqlx::Result<Option<ActivityRow>> {
    sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {ACTIVITY_COLS} FROM activities WHERE source = ? AND source_id = ?"
    )))
    .bind(source)
    .bind(id)
    .fetch_optional(pool)
    .await
}

// SUM renvoie un DECIMAL : converti en entier.
const COUNTS_SQL: &str = "CAST(COALESCE(SUM(state = 'present'), 0) AS SIGNED) AS present, \
     CAST(COALESCE(SUM(state = 'retard'), 0) AS SIGNED) AS retard, \
     CAST(COALESCE(SUM(state = 'absence_injustifiee'), 0) AS SIGNED) AS absence_injustifiee, \
     CAST(COALESCE(SUM(state = 'absence_justifiee'), 0) AS SIGNED) AS absence_justifiee, \
     COUNT(*) AS total";

/// Activités qui commencent dans [from, to[, avec le décompte des lignes non supprimées.
pub async fn activities_between(
    pool: &MySqlPool,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> sqlx::Result<Vec<(ActivityRow, Counts)>> {
    let rows: Vec<ActivityRow> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {ACTIVITY_COLS} FROM activities WHERE start_at >= ? AND start_at < ? ORDER BY start_at, id"
    )))
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for a in rows {
        let c = counts(pool, a.id).await?;
        out.push((a, c));
    }
    Ok(out)
}

pub async fn counts(pool: &MySqlPool, activity_id: u32) -> sqlx::Result<Counts> {
    sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COUNTS_SQL} FROM attendances WHERE activity_id = ? AND deleted_at IS NULL"
    )))
    .bind(activity_id)
    .fetch_one(pool)
    .await
}

// ---------------------------------------------------------------- déclaration

#[derive(Debug, PartialEq, Eq)]
pub enum Declared {
    Ok,
    /// L'étudiant a déjà une ligne pour cette activité (déclaration, admin ou clôture).
    Already,
    /// Cet appareil a déjà servi à déclarer un autre étudiant pour cette activité.
    DeviceUsed,
    /// Feuille supprimée par un superadmin.
    SheetDeleted,
}

fn is_duplicate(e: &sqlx::Error) -> bool {
    e.as_database_error().and_then(|d| d.code()).as_deref() == Some("23000")
}

#[allow(clippy::too_many_arguments)]
pub async fn declare(
    pool: &MySqlPool,
    a: &Activity,
    student: &Student,
    email: &str,
    state: State,
    declared_at: DateTime<Utc>,
    confirmed_at: DateTime<Utc>,
    device_id: &str,
) -> sqlx::Result<Declared> {
    let mut tx = pool.begin().await?;
    let act = upsert_activity_locked(&mut tx, a).await?;
    if act.deleted_at.is_some() {
        return Ok(Declared::SheetDeleted);
    }
    let existing: Option<u32> =
        sqlx::query_scalar("SELECT id FROM attendances WHERE activity_id = ? AND student_email = ?")
            .bind(act.id)
            .bind(email)
            .fetch_optional(&mut *tx)
            .await?;
    if existing.is_some() || act.closed_at.is_some() {
        return Ok(Declared::Already);
    }
    let device_used: Option<u32> =
        sqlx::query_scalar("SELECT id FROM attendances WHERE activity_id = ? AND device_id = ?")
            .bind(act.id)
            .bind(device_id)
            .fetch_optional(&mut *tx)
            .await?;
    if device_used.is_some() {
        return Ok(Declared::DeviceUsed);
    }
    let r = sqlx::query(
        "INSERT INTO attendances (activity_id, student_email, student_name, student_profile_id, state, \
         origin, declared_at, confirmed_at, device_id) VALUES (?, ?, ?, ?, ?, 'declaration', ?, ?, ?)",
    )
    .bind(act.id)
    .bind(email)
    .bind(student.display_name())
    .bind(student.id_profil)
    .bind(state.as_str())
    .bind(declared_at)
    .bind(confirmed_at)
    .bind(device_id)
    .execute(&mut *tx)
    .await;
    let r = match r {
        Ok(r) => r,
        // Course entre deux envois : les index uniques tranchent.
        Err(e) if is_duplicate(&e) => return Ok(Declared::Already),
        Err(e) => return Err(e),
    };
    let id = r.last_insert_id() as u32;
    log_event(&mut tx, Some(act.id), Some(id), email, "declaration", None, Some(state.as_str()), None).await?;
    tx.commit().await?;
    Ok(Declared::Ok)
}

/// Lignes (non supprimées) d'un étudiant pour ces activités : « source:id » → état.
pub async fn states_for_student(
    pool: &MySqlPool,
    email: &str,
    keys: &[(String, i32)],
) -> sqlx::Result<std::collections::HashMap<String, (State, Option<DateTime<Utc>>)>> {
    let mut map = std::collections::HashMap::new();
    if keys.is_empty() {
        return Ok(map);
    }
    let mut q = QueryBuilder::<MySql>::new(
        "SELECT a.source, a.source_id, t.state, t.declared_at FROM attendances t \
         JOIN activities a ON a.id = t.activity_id WHERE t.deleted_at IS NULL AND t.student_email = ",
    );
    q.push_bind(email).push(" AND (");
    for (i, (s, id)) in keys.iter().enumerate() {
        if i > 0 {
            q.push(" OR ");
        }
        q.push("(a.source = ").push_bind(s.clone()).push(" AND a.source_id = ").push_bind(*id).push(")");
    }
    q.push(")");
    let rows: Vec<(String, i32, String, Option<DateTime<Utc>>)> = q.build_query_as().fetch_all(pool).await?;
    for (s, id, st, at) in rows {
        if let Some(st) = State::parse(&st) {
            map.insert(format!("{s}:{id}"), (st, at));
        }
    }
    Ok(map)
}

// ---------------------------------------------------------------- clôture

/// Clôture une activité terminée : fige la liste et crée une absence injustifiée pour chaque
/// étudiant attendu sans ligne. Renvoie le nombre d'absences créées, ou `None` si l'activité
/// était déjà clôturée ou supprimée.
pub async fn close_activity(
    pool: &MySqlPool,
    a: &Activity,
    students: &[Student],
    now: DateTime<Utc>,
) -> sqlx::Result<Option<u64>> {
    let mut tx = pool.begin().await?;
    let act = upsert_activity_locked(&mut tx, a).await?;
    if act.closed_at.is_some() || act.deleted_at.is_some() {
        return Ok(None);
    }
    let mut created = 0;
    for s in students {
        let email = domain::normalize_email(&s.email);
        if email.is_empty() {
            continue;
        }
        // INSERT IGNORE : l'étudiant a déjà une ligne (déclaration, admin) ou l'adresse est en double.
        let r = sqlx::query(
            "INSERT IGNORE INTO attendances (activity_id, student_email, student_name, student_profile_id, \
             state, origin) VALUES (?, ?, ?, ?, 'absence_injustifiee', 'cloture')",
        )
        .bind(act.id)
        .bind(&email)
        .bind(s.display_name())
        .bind(s.id_profil)
        .execute(&mut *tx)
        .await?;
        created += r.rows_affected();
    }
    sqlx::query("UPDATE activities SET closed_at = ? WHERE id = ?")
        .bind(now)
        .bind(act.id)
        .execute(&mut *tx)
        .await?;
    let detail = format!("{} attendus, {created} absences", students.len());
    log_event(&mut tx, Some(act.id), None, SYSTEM, "cloture", None, Some(&detail), None).await?;
    tx.commit().await?;
    Ok(Some(created))
}

// ---------------------------------------------------------------- import de l'ancien pointage

/// Crée une feuille clôturée à partir du plan d'import. Renvoie `false` si une feuille existe
/// déjà pour cette activité (elle est laissée telle quelle).
pub async fn import_sheet(
    pool: &MySqlPool,
    sheet: &crate::import::PlannedSheet,
    actor: &str,
    now: DateTime<Utc>,
) -> sqlx::Result<bool> {
    let a = &sheet.activity;
    let mut tx = pool.begin().await?;
    let r = sqlx::query(
        "INSERT IGNORE INTO activities (source, source_id, label, module, start_at, end_at, end_estimated, closed_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&a.source)
    .bind(a.id)
    .bind(&a.label)
    .bind(&a.module)
    .bind(a.start)
    .bind(a.end)
    .bind(a.end_estimated)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    if r.rows_affected() == 0 {
        return Ok(false);
    }
    let activity_id = r.last_insert_id() as u32;
    for l in &sheet.lines {
        sqlx::query(
            "INSERT IGNORE INTO attendances (activity_id, student_email, student_name, student_profile_id, state, \
             origin, declared_at, comment, updated_by) VALUES (?, ?, ?, ?, ?, 'import', ?, ?, ?)",
        )
        .bind(activity_id)
        .bind(&l.email)
        .bind(&l.name)
        .bind(l.profile_id)
        .bind(l.state.as_str())
        .bind(l.declared_at)
        .bind(&l.comment)
        .bind(actor)
        .execute(&mut *tx)
        .await?;
    }
    let from_pointage = sheet.lines.iter().filter(|l| l.from_pointage).count();
    let detail = format!(
        "{} lignes : {} depuis l'ancien pointage, {} absences faute de pointage",
        sheet.lines.len(),
        from_pointage,
        sheet.lines.len() - from_pointage
    );
    log_event(&mut tx, Some(activity_id), None, actor, "import", None, Some(&detail), None).await?;
    tx.commit().await?;
    Ok(true)
}

/// Clés « source:id » des feuilles existantes dont l'activité commence dans [from, to[.
pub async fn existing_sheet_keys(
    pool: &MySqlPool,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> sqlx::Result<std::collections::HashSet<String>> {
    let rows: Vec<(String, i32)> =
        sqlx::query_as("SELECT source, source_id FROM activities WHERE start_at >= ? AND start_at < ?")
            .bind(from)
            .bind(to)
            .fetch_all(pool)
            .await?;
    Ok(rows.into_iter().map(|(s, i)| format!("{s}:{i}")).collect())
}

// ---------------------------------------------------------------- feuille de présence

pub async fn attendances_for_activity(
    pool: &MySqlPool,
    activity_id: u32,
    include_deleted: bool,
) -> sqlx::Result<Vec<AttendanceRow>> {
    let filter = if include_deleted { "" } else { " AND deleted_at IS NULL" };
    sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {ATTENDANCE_COLS} FROM attendances WHERE activity_id = ?{filter} ORDER BY student_name, student_email"
    )))
    .bind(activity_id)
    .fetch_all(pool)
    .await
}

pub async fn attachments_for_activity(pool: &MySqlPool, activity_id: u32) -> sqlx::Result<Vec<AttachmentInfo>> {
    sqlx::query_as(
        "SELECT p.id, p.attendance_id, p.filename, p.size_bytes, p.added_by, p.added_at \
         FROM attachments p JOIN attendances t ON t.id = p.attendance_id \
         WHERE t.activity_id = ? ORDER BY p.added_at, p.id",
    )
    .bind(activity_id)
    .fetch_all(pool)
    .await
}

/// Pièce jointe, si sa ligne et sa feuille ne sont pas supprimées (ou si `superadmin`).
pub async fn attachment_file(pool: &MySqlPool, id: u32, superadmin: bool) -> sqlx::Result<Option<AttachmentFile>> {
    let filter = if superadmin { "" } else { " AND t.deleted_at IS NULL AND a.deleted_at IS NULL" };
    sqlx::query_as(AssertSqlSafe(format!(
        "SELECT p.filename, p.mime, p.content FROM attachments p \
         JOIN attendances t ON t.id = p.attendance_id JOIN activities a ON a.id = t.activity_id \
         WHERE p.id = ?{filter}"
    )))
    .bind(id)
    .fetch_optional(pool)
    .await
}

pub struct NewFile {
    pub filename: String,
    pub mime: &'static str,
    pub content: Vec<u8>,
    pub sha256: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Changed {
    Ok,
    /// Refus de `domain::validate_change` (message pour l'admin).
    Invalid(String),
    /// Feuille ou ligne supprimée.
    Deleted,
}

/// Modification d'une ligne par un admin : changement d'état, commentaire, pièce jointe.
/// Crée l'activité et la ligne si besoin (avant la clôture).
#[allow(clippy::too_many_arguments)]
pub async fn admin_change(
    pool: &MySqlPool,
    a: &Activity,
    email: &str,
    student_name: &str,
    profile_id: Option<i32>,
    target: State,
    comment: &str,
    file: Option<NewFile>,
    actor: &str,
) -> sqlx::Result<Changed> {
    let mut tx = pool.begin().await?;
    let act = upsert_activity_locked(&mut tx, a).await?;
    if act.deleted_at.is_some() {
        return Ok(Changed::Deleted);
    }
    let current: Option<(u32, String, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT id, state, deleted_at FROM attendances WHERE activity_id = ? AND student_email = ? FOR UPDATE",
    )
    .bind(act.id)
    .bind(email)
    .fetch_optional(&mut *tx)
    .await?;
    if current.as_ref().is_some_and(|c| c.2.is_some()) {
        return Ok(Changed::Deleted);
    }
    let current_state = current.as_ref().and_then(|c| State::parse(&c.1));
    if let Err(msg) = domain::validate_change(current_state, target, comment, file.is_some()) {
        return Ok(Changed::Invalid(msg));
    }
    let comment = comment.trim();
    let comment_opt = (!comment.is_empty()).then_some(comment);

    let attendance_id = match &current {
        Some((id, _, _)) => {
            sqlx::query(
                "UPDATE attendances SET state = ?, comment = COALESCE(?, comment), updated_by = ? WHERE id = ?",
            )
            .bind(target.as_str())
            .bind(comment_opt)
            .bind(actor)
            .bind(id)
            .execute(&mut *tx)
            .await?;
            *id
        }
        None => {
            let r = sqlx::query(
                "INSERT INTO attendances (activity_id, student_email, student_name, student_profile_id, state, \
                 origin, comment, updated_by) VALUES (?, ?, ?, ?, ?, 'admin', ?, ?)",
            )
            .bind(act.id)
            .bind(email)
            .bind(student_name)
            .bind(profile_id)
            .bind(target.as_str())
            .bind(comment_opt)
            .bind(actor)
            .execute(&mut *tx)
            .await?;
            r.last_insert_id() as u32
        }
    };
    let old = current_state.map(State::as_str);
    if old != Some(target.as_str()) {
        log_event(&mut tx, Some(act.id), Some(attendance_id), actor, "requalification", old, Some(target.as_str()), comment_opt).await?;
    } else if let Some(c) = comment_opt {
        log_event(&mut tx, Some(act.id), Some(attendance_id), actor, "commentaire", None, None, Some(c)).await?;
    }
    if let Some(f) = file {
        sqlx::query(
            "INSERT INTO attachments (attendance_id, filename, mime, size_bytes, sha256, content, added_by) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(attendance_id)
        .bind(&f.filename)
        .bind(f.mime)
        .bind(f.content.len() as u32)
        .bind(&f.sha256)
        .bind(&f.content)
        .bind(actor)
        .execute(&mut *tx)
        .await?;
        log_event(&mut tx, Some(act.id), Some(attendance_id), actor, "piece_ajoutee", None, Some(&f.filename), None).await?;
    }
    tx.commit().await?;
    Ok(Changed::Ok)
}

// ---------------------------------------------------------------- suppressions (superadmin)

/// Suppression (`delete = true`) ou restauration d'une ligne. Renvoie l'activité concernée.
pub async fn set_line_deleted(
    pool: &MySqlPool,
    attendance_id: u32,
    delete: bool,
    actor: &str,
    now: DateTime<Utc>,
) -> sqlx::Result<Option<(String, i32)>> {
    let mut tx = pool.begin().await?;
    let row: Option<(u32, Option<DateTime<Utc>>, String, i32)> = sqlx::query_as(
        "SELECT t.activity_id, t.deleted_at, a.source, a.source_id FROM attendances t \
         JOIN activities a ON a.id = t.activity_id WHERE t.id = ? FOR UPDATE",
    )
    .bind(attendance_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((activity_id, deleted_at, source, source_id)) = row else { return Ok(None) };
    if deleted_at.is_some() != delete {
        if delete {
            sqlx::query("UPDATE attendances SET deleted_at = ?, deleted_by = ? WHERE id = ?")
                .bind(now)
                .bind(actor)
                .bind(attendance_id)
                .execute(&mut *tx)
                .await?;
        } else {
            sqlx::query("UPDATE attendances SET deleted_at = NULL, deleted_by = NULL WHERE id = ?")
                .bind(attendance_id)
                .execute(&mut *tx)
                .await?;
        }
        let kind = if delete { "ligne_supprimee" } else { "ligne_restauree" };
        log_event(&mut tx, Some(activity_id), Some(attendance_id), actor, kind, None, None, None).await?;
    }
    tx.commit().await?;
    Ok(Some((source, source_id)))
}

/// Suppression ou restauration d'une feuille entière. Une feuille qui n'existe pas encore en base
/// (aucune déclaration) est créée pour pouvoir être supprimée (cours annulé).
pub async fn set_sheet_deleted(
    pool: &MySqlPool,
    a: &Activity,
    delete: bool,
    actor: &str,
    now: DateTime<Utc>,
) -> sqlx::Result<()> {
    let mut tx = pool.begin().await?;
    let act = upsert_activity_locked(&mut tx, a).await?;
    if act.deleted_at.is_some() != delete {
        if delete {
            sqlx::query("UPDATE activities SET deleted_at = ?, deleted_by = ? WHERE id = ?")
                .bind(now)
                .bind(actor)
                .bind(act.id)
                .execute(&mut *tx)
                .await?;
        } else {
            sqlx::query("UPDATE activities SET deleted_at = NULL, deleted_by = NULL WHERE id = ?")
                .bind(act.id)
                .execute(&mut *tx)
                .await?;
        }
        let kind = if delete { "feuille_supprimee" } else { "feuille_restauree" };
        log_event(&mut tx, Some(act.id), None, actor, kind, None, None, None).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Variante sans passer par le planning (activité disparue de l'ERP).
pub async fn set_sheet_deleted_by_id(
    pool: &MySqlPool,
    activity_id: u32,
    delete: bool,
    actor: &str,
    now: DateTime<Utc>,
) -> sqlx::Result<()> {
    let mut tx = pool.begin().await?;
    let deleted: Option<Option<DateTime<Utc>>> =
        sqlx::query_scalar("SELECT deleted_at FROM activities WHERE id = ? FOR UPDATE")
            .bind(activity_id)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(d) = deleted
        && d.is_some() != delete
    {
        let kind = if delete {
            sqlx::query("UPDATE activities SET deleted_at = ?, deleted_by = ? WHERE id = ?")
                .bind(now)
                .bind(actor)
                .bind(activity_id)
                .execute(&mut *tx)
                .await?;
            "feuille_supprimee"
        } else {
            sqlx::query("UPDATE activities SET deleted_at = NULL, deleted_by = NULL WHERE id = ?")
                .bind(activity_id)
                .execute(&mut *tx)
                .await?;
            "feuille_restauree"
        };
        log_event(&mut tx, Some(activity_id), None, actor, kind, None, None, None).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Suppression **définitive** d'une pièce jointe (donnée de santé possible). La trace reste.
pub async fn delete_attachment(pool: &MySqlPool, id: u32, actor: &str) -> sqlx::Result<Option<(String, i32)>> {
    let mut tx = pool.begin().await?;
    let row: Option<(u32, u32, String, String, i32)> = sqlx::query_as(
        "SELECT p.attendance_id, t.activity_id, p.filename, a.source, a.source_id FROM attachments p \
         JOIN attendances t ON t.id = p.attendance_id JOIN activities a ON a.id = t.activity_id \
         WHERE p.id = ? FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((attendance_id, activity_id, filename, source, source_id)) = row else { return Ok(None) };
    sqlx::query("DELETE FROM attachments WHERE id = ?").bind(id).execute(&mut *tx).await?;
    log_event(&mut tx, Some(activity_id), Some(attendance_id), actor, "piece_supprimee", Some(&filename), None, None).await?;
    tx.commit().await?;
    Ok(Some((source, source_id)))
}

// ---------------------------------------------------------------- étudiants

const HISTORY_SELECT: &str = "SELECT t.id AS attendance_id, t.student_email, t.student_name, t.state, t.origin, \
     t.declared_at, t.comment, (t.deleted_at IS NOT NULL) AS line_deleted, a.source, a.source_id, a.label, \
     a.module, a.start_at, a.end_at, a.end_estimated, (a.deleted_at IS NOT NULL) AS sheet_deleted \
     FROM attendances t JOIN activities a ON a.id = t.activity_id";

/// Lignes d'un étudiant, de la plus récente à la plus ancienne, éventuellement limitées aux
/// activités qui commencent dans [from, to[ (année universitaire).
pub async fn history_for_student(
    pool: &MySqlPool,
    email: &str,
    include_deleted: bool,
    period: Option<(DateTime<Utc>, DateTime<Utc>)>,
) -> sqlx::Result<Vec<HistoryRow>> {
    let mut q = QueryBuilder::<MySql>::new(HISTORY_SELECT);
    q.push(" WHERE t.student_email = ").push_bind(email.to_string());
    if !include_deleted {
        q.push(" AND t.deleted_at IS NULL AND a.deleted_at IS NULL");
    }
    if let Some((from, to)) = period {
        q.push(" AND a.start_at >= ").push_bind(from).push(" AND a.start_at < ").push_bind(to);
    }
    q.push(" ORDER BY a.start_at DESC, a.id DESC");
    q.build_query_as().fetch_all(pool).await
}

pub async fn attachments_for_attendances(pool: &MySqlPool, ids: &[u32]) -> sqlx::Result<Vec<AttachmentInfo>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut q = QueryBuilder::<MySql>::new(
        "SELECT id, attendance_id, filename, size_bytes, added_by, added_at FROM attachments WHERE attendance_id IN (",
    );
    let mut sep = q.separated(", ");
    for id in ids {
        sep.push_bind(*id);
    }
    q.push(") ORDER BY added_at, id");
    q.build_query_as().fetch_all(pool).await
}

/// Totaux d'un étudiant sur une période (lignes et feuilles non supprimées).
#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct StudentTotals {
    pub student_email: String,
    pub student_name: String,
    pub present: i64,
    pub retard: i64,
    pub absence_injustifiee: i64,
    pub absence_justifiee: i64,
    pub total: i64,
}

/// Quels étudiants : tous ceux qui ont des lignes, une liste d'adresses, ou une recherche.
pub enum Who<'a> {
    All,
    Emails(&'a [String]),
    Search(&'a str),
}

pub async fn student_totals(
    pool: &MySqlPool,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    who: Who<'_>,
) -> sqlx::Result<Vec<StudentTotals>> {
    let mut q = QueryBuilder::<MySql>::new(
        "SELECT t.student_email, MAX(t.student_name) AS student_name, \
         CAST(COALESCE(SUM(t.state = 'present'), 0) AS SIGNED) AS present, \
         CAST(COALESCE(SUM(t.state = 'retard'), 0) AS SIGNED) AS retard, \
         CAST(COALESCE(SUM(t.state = 'absence_injustifiee'), 0) AS SIGNED) AS absence_injustifiee, \
         CAST(COALESCE(SUM(t.state = 'absence_justifiee'), 0) AS SIGNED) AS absence_justifiee, \
         COUNT(*) AS total FROM attendances t JOIN activities a ON a.id = t.activity_id \
         WHERE t.deleted_at IS NULL AND a.deleted_at IS NULL AND a.start_at >= ",
    );
    q.push_bind(from).push(" AND a.start_at < ").push_bind(to);
    match who {
        Who::All => {}
        Who::Emails(list) => {
            if list.is_empty() {
                return Ok(vec![]);
            }
            q.push(" AND t.student_email IN (");
            let mut sep = q.separated(", ");
            for e in list {
                sep.push_bind(e.clone());
            }
            q.push(")");
        }
        Who::Search(term) => {
            let like = format!("%{}%", escape_like(term));
            q.push(" AND (t.student_email LIKE ").push_bind(like.clone());
            q.push(" OR t.student_name LIKE ").push_bind(like).push(")");
        }
    }
    q.push(" GROUP BY t.student_email ORDER BY MAX(t.student_name), t.student_email LIMIT 2000");
    q.build_query_as().fetch_all(pool).await
}

/// Première et dernière activité enregistrées (pour la liste des années universitaires).
pub async fn activity_range(pool: &MySqlPool) -> sqlx::Result<Option<(DateTime<Utc>, DateTime<Utc>)>> {
    let r: (Option<DateTime<Utc>>, Option<DateTime<Utc>>) =
        sqlx::query_as("SELECT MIN(start_at), MAX(start_at) FROM activities").fetch_one(pool).await?;
    Ok(r.0.zip(r.1))
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

/// Lignes non supprimées des activités qui commencent dans [from, to[ (export CSV).
pub async fn export_rows(
    pool: &MySqlPool,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    email: Option<&str>,
) -> sqlx::Result<Vec<HistoryRow>> {
    let mut q = QueryBuilder::<MySql>::new(HISTORY_SELECT);
    q.push(" WHERE t.deleted_at IS NULL AND a.deleted_at IS NULL AND a.start_at >= ")
        .push_bind(from)
        .push(" AND a.start_at < ")
        .push_bind(to);
    if let Some(e) = email {
        q.push(" AND t.student_email = ").push_bind(e.to_string());
    }
    q.push(" ORDER BY a.start_at, a.id, t.student_name LIMIT 100000");
    q.build_query_as().fetch_all(pool).await
}

// ---------------------------------------------------------------- traces & anomalies

pub struct Trace<'a> {
    pub email: Option<&'a str>,
    pub activity: Option<(&'a str, i32)>,
    pub outcome: &'a str,
    pub ip: Option<String>,
    pub user_agent: Option<&'a str>,
    pub device_id: Option<&'a str>,
    pub device_new: bool,
    pub code: Option<&'a str>,
}

pub async fn insert_trace(pool: &MySqlPool, t: &Trace<'_>) {
    let r = sqlx::query(
        "INSERT INTO declaration_traces (student_email, activity_source, activity_source_id, outcome, ip, \
         user_agent, device_id, device_new, code) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(t.email)
    .bind(t.activity.map(|a| a.0))
    .bind(t.activity.map(|a| a.1))
    .bind(t.outcome)
    .bind(&t.ip)
    .bind(t.user_agent.map(|u| u.chars().take(255).collect::<String>()))
    .bind(t.device_id)
    .bind(t.device_new)
    .bind(t.code.map(|c| c.chars().take(16).collect::<String>()))
    .execute(pool)
    .await;
    if let Err(e) = r {
        tracing::error!("trace non enregistrée : {e}");
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SharedDevice {
    pub accounts: i64,
    pub emails: String,
    pub last_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct NewDeviceDeclaration {
    pub created_at: DateTime<Utc>,
    pub student_email: Option<String>,
    pub activity_source: Option<String>,
    pub activity_source_id: Option<i32>,
    pub ip: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RepeatedRefusals {
    pub student_email: String,
    pub refusals: i64,
    pub outcomes: String,
    pub last_at: DateTime<Utc>,
}

/// Appareils utilisés (scan ou déclaration réussie) par plusieurs comptes connectés.
pub async fn shared_devices(pool: &MySqlPool, since: DateTime<Utc>) -> sqlx::Result<Vec<SharedDevice>> {
    sqlx::query_as(
        "SELECT COUNT(DISTINCT student_email) AS accounts, \
         GROUP_CONCAT(DISTINCT student_email ORDER BY student_email SEPARATOR ', ') AS emails, \
         MAX(created_at) AS last_at FROM declaration_traces \
         WHERE created_at >= ? AND device_id IS NOT NULL AND student_email IS NOT NULL AND outcome IN ('ok', 'scan') \
         GROUP BY device_id HAVING COUNT(DISTINCT student_email) > 1 ORDER BY last_at DESC LIMIT 200",
    )
    .bind(since)
    .fetch_all(pool)
    .await
}

pub async fn new_device_declarations(
    pool: &MySqlPool,
    since: DateTime<Utc>,
) -> sqlx::Result<Vec<NewDeviceDeclaration>> {
    sqlx::query_as(
        "SELECT created_at, student_email, activity_source, activity_source_id, ip FROM declaration_traces \
         WHERE created_at >= ? AND outcome = 'ok' AND device_new = 1 ORDER BY created_at DESC LIMIT 300",
    )
    .bind(since)
    .fetch_all(pool)
    .await
}

pub async fn repeated_refusals(pool: &MySqlPool, since: DateTime<Utc>) -> sqlx::Result<Vec<RepeatedRefusals>> {
    sqlx::query_as(
        "SELECT student_email, COUNT(*) AS refusals, \
         GROUP_CONCAT(DISTINCT outcome ORDER BY outcome SEPARATOR ', ') AS outcomes, MAX(created_at) AS last_at \
         FROM declaration_traces WHERE created_at >= ? AND student_email IS NOT NULL \
         AND outcome NOT IN ('ok', 'scan') GROUP BY student_email HAVING COUNT(*) >= 3 \
         ORDER BY refusals DESC LIMIT 200",
    )
    .bind(since)
    .fetch_all(pool)
    .await
}

// ---------------------------------------------------------------- purge (RGPD)

pub async fn purge_traces(pool: &MySqlPool, now: DateTime<Utc>) -> sqlx::Result<u64> {
    let r = sqlx::query("DELETE FROM declaration_traces WHERE created_at < ?")
        .bind(now - Duration::days(domain::TRACE_RETENTION_DAYS))
        .execute(pool)
        .await?;
    Ok(r.rows_affected())
}

/// Efface les justificatifs arrivés au terme de leur conservation. Renvoie leur nombre.
pub async fn purge_attachments(pool: &MySqlPool, now: DateTime<Utc>) -> sqlx::Result<u64> {
    let candidates: Vec<(u32, u32, u32, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT p.id, p.attendance_id, a.id, p.filename, a.start_at FROM attachments p \
         JOIN attendances t ON t.id = p.attendance_id JOIN activities a ON a.id = t.activity_id",
    )
    .fetch_all(pool)
    .await?;
    let mut n = 0;
    for (id, attendance_id, activity_id, filename, start) in candidates {
        if now < domain::attachment_purge_at(start) {
            continue;
        }
        let mut tx = pool.begin().await?;
        let r = sqlx::query("DELETE FROM attachments WHERE id = ?").bind(id).execute(&mut *tx).await?;
        if r.rows_affected() > 0 {
            log_event(&mut tx, Some(activity_id), Some(attendance_id), SYSTEM, "piece_purgee", Some(&filename), None, None).await?;
            n += 1;
        }
        tx.commit().await?;
    }
    Ok(n)
}
