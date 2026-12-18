//! Client du service qui-fait-quoi (≥ v1.2) : activités, étudiants attendus.

use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;

/// Une activité du planning. `end` est toujours renseignée depuis qui-fait-quoi v1.2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity {
    pub source: String,
    pub id: i32,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub end_estimated: bool,
    pub label: String,
    pub module: Option<String>,
}

impl Activity {
    pub fn key(&self) -> String {
        format!("{}:{}", self.source, self.id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Student {
    pub email: String,
    pub nom: String,
    pub prenom: String,
    pub id_profil: i32,
}

impl Student {
    pub fn display_name(&self) -> String {
        format!("{} {}", self.prenom.trim(), self.nom.trim()).trim().to_string()
    }
}

#[derive(Debug)]
pub enum QfqError {
    /// L'adresse n'est pas reconnue comme celle d'un étudiant (404, 409, 400) ou activité inconnue.
    NotFound,
    /// Service injoignable, clé refusée, réponse illisible…
    Unavailable(String),
}

#[derive(Clone)]
pub struct QfqClient {
    http: reqwest::Client,
    base_url: url::Url,
    api_key: String,
}

#[derive(Deserialize)]
struct ActivityJson {
    source: String,
    id: i32,
    debut: String,
    fin: Option<String>,
    #[serde(default)]
    fin_estimee: bool,
    #[serde(default)]
    libelle: Option<String>,
    #[serde(default)]
    module: Option<String>,
    #[serde(default)]
    etudiants: Option<Vec<Student>>,
}

#[derive(Deserialize)]
struct StudentActivitiesJson {
    etudiant: Student,
    activites: Vec<ActivityJson>,
}

#[derive(Deserialize)]
struct PeriodJson {
    activites: Vec<ActivityJson>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Group {
    pub id: i32,
    pub nom: String,
}

#[derive(Deserialize)]
struct GroupsJson {
    groupes: Vec<Group>,
}

#[derive(Deserialize)]
struct GroupStudentsJson {
    etudiants: Vec<Student>,
}

#[derive(Deserialize)]
struct ActivityStudentsJson {
    activite: ActivityJson,
    etudiants: Vec<Student>,
}

fn parse_time(s: &str) -> Result<DateTime<Utc>, QfqError> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|_| QfqError::Unavailable(format!("date illisible : {s}")))
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl ActivityJson {
    fn into_parts(self) -> Result<(Activity, Option<Vec<Student>>), QfqError> {
        let module = non_empty(self.module);
        let label = non_empty(self.libelle)
            .or_else(|| module.clone())
            .unwrap_or_else(|| "Activité sans titre".to_string());
        let start = parse_time(&self.debut)?;
        let end = match self.fin.as_deref() {
            Some(f) => parse_time(f)?,
            None => {
                return Err(QfqError::Unavailable(
                    "activité sans heure de fin : qui-fait-quoi v1.2 ou plus récent est nécessaire".into(),
                ));
            }
        };
        let activity = Activity {
            source: self.source,
            id: self.id,
            start,
            end,
            end_estimated: self.fin_estimee,
            label: label.chars().take(255).collect(),
            module: module.map(|m| m.chars().take(255).collect()),
        };
        Ok((activity, self.etudiants))
    }
}

impl QfqClient {
    pub fn new(http: reqwest::Client, base_url: &str, api_key: String) -> Result<Self, String> {
        let base_url = url::Url::parse(base_url).map_err(|e| format!("QFQ_URL invalide : {e}"))?;
        Ok(QfqClient { http, base_url, api_key })
    }

    async fn get<T: serde::de::DeserializeOwned>(
        &self,
        segments: &[&str],
        query: &[(&str, String)],
    ) -> Result<T, QfqError> {
        self.get_with_timeout(segments, query, None).await
    }

    async fn get_with_timeout<T: serde::de::DeserializeOwned>(
        &self,
        segments: &[&str],
        query: &[(&str, String)],
        timeout: Option<std::time::Duration>,
    ) -> Result<T, QfqError> {
        let mut url = self.base_url.clone();
        url.path_segments_mut()
            .map_err(|_| QfqError::Unavailable("QFQ_URL invalide".into()))?
            .pop_if_empty()
            .extend(segments);
        for (k, v) in query {
            url.query_pairs_mut().append_pair(k, v);
        }
        let mut req = self.http.get(url).bearer_auth(&self.api_key);
        if let Some(t) = timeout {
            req = req.timeout(t);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| QfqError::Unavailable(format!("qui-fait-quoi injoignable : {e}")))?;
        match resp.status().as_u16() {
            200 => {}
            400 | 404 | 409 => return Err(QfqError::NotFound),
            401 => {
                return Err(QfqError::Unavailable(
                    "clé d'API refusée par qui-fait-quoi (QFQ_API_KEY)".into(),
                ));
            }
            s => return Err(QfqError::Unavailable(format!("qui-fait-quoi a répondu {s}"))),
        }
        resp.json()
            .await
            .map_err(|e| QfqError::Unavailable(format!("réponse de qui-fait-quoi illisible : {e}")))
    }

    /// L'étudiant (identité ERP) et ses activités sur la période [du, au].
    pub async fn student_activities(
        &self,
        email: &str,
        du: NaiveDate,
        au: NaiveDate,
    ) -> Result<(Student, Vec<Activity>), QfqError> {
        let body: StudentActivitiesJson = self
            .get(
                &["etudiants", email, "activites"],
                &[("du", du.to_string()), ("au", au.to_string())],
            )
            .await?;
        let activities = body
            .activites
            .into_iter()
            .map(|a| a.into_parts().map(|(a, _)| a))
            .collect::<Result<_, _>>()?;
        Ok((body.etudiant, activities))
    }

    /// Toutes les activités de la période, chacune avec ses étudiants attendus (7 jours au plus).
    pub async fn activities(
        &self,
        du: NaiveDate,
        au: NaiveDate,
    ) -> Result<Vec<(Activity, Vec<Student>)>, QfqError> {
        self.activities_with_timeout(du, au, None).await
    }

    /// Variante avec un délai plus long (import : semaines entières du planning).
    pub async fn activities_with_timeout(
        &self,
        du: NaiveDate,
        au: NaiveDate,
        timeout: Option<std::time::Duration>,
    ) -> Result<Vec<(Activity, Vec<Student>)>, QfqError> {
        let body: PeriodJson = self
            .get_with_timeout(&["activites"], &[("du", du.to_string()), ("au", au.to_string())], timeout)
            .await?;
        body.activites
            .into_iter()
            .map(|a| a.into_parts().map(|(a, s)| (a, s.unwrap_or_default())))
            .collect()
    }

    /// Les groupes actifs de l'ERP, triés par nom (qui-fait-quoi ≥ v1.3).
    pub async fn groups(&self) -> Result<Vec<Group>, QfqError> {
        let body: GroupsJson = self.get(&["groupes"], &[]).await?;
        Ok(body.groupes)
    }

    /// Les étudiants d'un groupe à une date.
    pub async fn group_students(&self, id: i32, date: NaiveDate) -> Result<Vec<Student>, QfqError> {
        let body: GroupStudentsJson = self
            .get(&["groupes", &id.to_string(), "etudiants"], &[("date", date.to_string())])
            .await?;
        Ok(body.etudiants)
    }

    /// Une activité et ses étudiants attendus. `NotFound` si elle est inconnue ou supprimée.
    pub async fn activity_students(
        &self,
        source: &str,
        id: i32,
    ) -> Result<(Activity, Vec<Student>), QfqError> {
        let body: ActivityStudentsJson = self
            .get(&["activites", source, &id.to_string(), "etudiants"], &[])
            .await?;
        let (activity, _) = body.activite.into_parts()?;
        Ok((activity, body.etudiants))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lecture_activite() {
        let json = r#"{"source":"prestation","id":2001,"debut":"2026-11-27T10:00:00+01:00",
            "fin":"2026-11-27T12:30:00+01:00","fin_estimee":true,"libelle":" ","module":" Prog ",
            "etudiants":[{"email":"a@x.fr","nom":"MARTIN","prenom":"Alice","id_profil":1}]}"#;
        let a: ActivityJson = serde_json::from_str(json).unwrap();
        let (a, s) = a.into_parts().unwrap();
        assert_eq!(a.key(), "prestation:2001");
        assert_eq!(a.label, "Prog");
        assert!(a.end_estimated);
        assert_eq!(a.end.to_rfc3339(), "2026-11-27T11:30:00+00:00");
        assert_eq!(s.unwrap()[0].display_name(), "Alice MARTIN");
    }

    #[test]
    fn fin_absente_refusee() {
        let json = r#"{"source":"prestation","id":1,"debut":"2026-11-27T10:00:00+01:00","fin":null}"#;
        let a: ActivityJson = serde_json::from_str(json).unwrap();
        assert!(matches!(a.into_parts(), Err(QfqError::Unavailable(_))));
    }
}
