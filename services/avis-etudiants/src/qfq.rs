//! Client du service qui-fait-quoi : les activités (séances, prestations) d'un étudiant.

use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Europe::Paris;
use serde::Deserialize;

/// Une activité du planning, telle que la renvoie qui-fait-quoi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity {
    pub source: String,
    pub id: i32,
    pub start: DateTime<Utc>,
    /// `None` pour une prestation (durée non renseignée dans l'ERP).
    pub end: Option<DateTime<Utc>>,
    pub label: String,
    pub module: Option<String>,
}

impl Activity {
    pub fn key(&self) -> String {
        format!("{}:{}", self.source, self.id)
    }

    /// Terminée : sa fin est passée (ou son début, pour une prestation sans fin).
    pub fn is_finished(&self, now: DateTime<Utc>) -> bool {
        self.end.unwrap_or(self.start) <= now
    }

    pub fn date_paris(&self) -> NaiveDate {
        self.start.with_timezone(&Paris).date_naive()
    }
}

/// Activités que l'étudiant peut noter : terminées, de la plus récente à la plus ancienne.
pub fn ratable(mut activities: Vec<Activity>, now: DateTime<Utc>) -> Vec<Activity> {
    activities.retain(|a| a.is_finished(now));
    activities.sort_by(|a, b| b.start.cmp(&a.start).then(b.id.cmp(&a.id)));
    activities
}

#[derive(Debug)]
pub enum QfqError {
    /// L'adresse n'est pas reconnue comme celle d'un étudiant (404, 409, 400).
    NotStudent,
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
struct ActivitiesResponse {
    activites: Vec<ActivityJson>,
}

#[derive(Deserialize)]
struct ActivityJson {
    source: String,
    id: i32,
    debut: String,
    fin: Option<String>,
    #[serde(default)]
    libelle: Option<String>,
    #[serde(default)]
    module: Option<String>,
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
    fn into_activity(self) -> Result<Activity, QfqError> {
        let module = non_empty(self.module);
        let label = non_empty(self.libelle)
            .or_else(|| module.clone())
            .unwrap_or_else(|| "Activité sans titre".to_string());
        Ok(Activity {
            start: parse_time(&self.debut)?,
            end: self.fin.as_deref().map(parse_time).transpose()?,
            source: self.source,
            id: self.id,
            label,
            module,
        })
    }
}

impl QfqClient {
    pub fn new(http: reqwest::Client, base_url: &str, api_key: String) -> Result<Self, String> {
        let base_url = url::Url::parse(base_url).map_err(|e| format!("QFQ_URL invalide : {e}"))?;
        Ok(QfqClient { http, base_url, api_key })
    }

    /// Activités de l'étudiant qui recoupent la période [du, au].
    pub async fn activities(
        &self,
        email: &str,
        du: NaiveDate,
        au: NaiveDate,
    ) -> Result<Vec<Activity>, QfqError> {
        let mut url = self.base_url.clone();
        url.path_segments_mut()
            .map_err(|_| QfqError::Unavailable("QFQ_URL invalide".into()))?
            .pop_if_empty()
            .extend(["etudiants", email, "activites"]);
        url.query_pairs_mut()
            .append_pair("du", &du.to_string())
            .append_pair("au", &au.to_string());

        let resp = self
            .http
            .get(url)
            .bearer_auth(&self.api_key)
            .send()
            .await
            .map_err(|e| QfqError::Unavailable(format!("qui-fait-quoi injoignable : {e}")))?;

        let status = resp.status().as_u16();
        match status {
            200 => {}
            400 | 404 | 409 => return Err(QfqError::NotStudent),
            401 => return Err(QfqError::Unavailable("clé d'API refusée par qui-fait-quoi (QFQ_API_KEY)".into())),
            _ => return Err(QfqError::Unavailable(format!("qui-fait-quoi a répondu {status}"))),
        }
        let body: ActivitiesResponse = resp
            .json()
            .await
            .map_err(|e| QfqError::Unavailable(format!("réponse de qui-fait-quoi illisible : {e}")))?;
        body.activites.into_iter().map(ActivityJson::into_activity).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn act(id: i32, start: &str, end: Option<&str>) -> Activity {
        ActivityJson {
            source: "seance".into(),
            id,
            debut: start.into(),
            fin: end.map(String::from),
            libelle: Some(format!("A{id}")),
            module: None,
        }
        .into_activity()
        .unwrap()
    }

    #[test]
    fn parsing() {
        let a = ActivityJson {
            source: "prestation".into(),
            id: 2001,
            debut: "2026-11-27T10:00:00+01:00".into(),
            fin: None,
            libelle: Some("  ".into()),
            module: Some(" Programmation ".into()),
        }
        .into_activity()
        .unwrap();
        assert_eq!(a.key(), "prestation:2001");
        assert_eq!(a.label, "Programmation", "libellé vide → module");
        assert_eq!(a.start.to_rfc3339(), "2026-11-27T09:00:00+00:00");
        assert_eq!(a.date_paris().to_string(), "2026-11-27");

        let b = ActivityJson {
            source: "seance".into(),
            id: 1,
            debut: "2026-11-24T00:30:00+01:00".into(),
            fin: None,
            libelle: None,
            module: None,
        }
        .into_activity()
        .unwrap();
        assert_eq!(b.label, "Activité sans titre");
        // 00:30 à Paris le 24 = 23:30 UTC le 23 : la date retenue est celle de Paris.
        assert_eq!(b.date_paris().to_string(), "2026-11-24");
    }

    #[test]
    fn only_finished_most_recent_first() {
        let now = parse_time("2026-11-30T10:00:00+01:00").unwrap();
        let list = vec![
            act(1, "2026-11-23T09:00:00+01:00", Some("2026-11-23T12:00:00+01:00")),
            act(2, "2026-11-30T09:00:00+01:00", Some("2026-11-30T12:00:00+01:00")), // en cours
            act(3, "2026-11-27T10:00:00+01:00", None),                               // prestation passée
            act(4, "2026-11-30T11:00:00+01:00", None),                               // prestation à venir
            act(5, "2026-11-30T08:00:00+01:00", Some("2026-11-30T10:00:00+01:00")), // finit pile maintenant
        ];
        let ids: Vec<i32> = ratable(list, now).iter().map(|a| a.id).collect();
        assert_eq!(ids, vec![5, 3, 1]);
    }
}
