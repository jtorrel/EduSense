# QuiFaitQuoi — EduSense

Micro-service Rust qui répond en JSON à « **qui fait quoi, quand** » à la Normandie Web School : le lien entre étudiant, date et activité (séances et prestations du planning).
Spécification : `qui-fait-quoi/spec-v1.md` dans le projet EduSense.

- Il **lit l'ERP** (base `auto`) à chaque appel, en lecture seule, avec un utilisateur MySQL limité aux colonnes utiles. Il n'a pas de base à lui.
- Il s'adresse aux **autres services** (clé d'API), pas aux humains.

Stack : axum · sqlx (MySQL) · chrono-tz (dates à l'heure de Paris).

## Routes

Toutes les routes (sauf `/healthz` et `/health`) exigent l'en-tête `Authorization: Bearer <clé>`.
Les dates des paramètres sont au format `AAAA-MM-JJ` ; celles des réponses en ISO 8601 avec le décalage de Paris.

| Route | Réponse | Limite |
|---|---|---|
| `GET /etudiants/{email}/activites?du=&au=` | Les activités d'un étudiant | 62 jours |
| `GET /etudiants/{email}/groupes?date=` | Ses groupes à une date, avec le détail du calcul : formations, `statut: {alternant, initial}` | — |
| `GET /groupes` | Les groupes actifs de l'ERP, triés par nom (v1.3) | — |
| `GET /groupes/{id}/etudiants?date=` | Les étudiants d'un groupe à une date | — |
| `GET /activites?du=&au=` | Toutes les activités, chacune avec ses étudiants | 7 jours |
| `GET /activites/{seance\|prestation}/{id}/etudiants` | Les étudiants d'une activité | — |
| `GET /health` | `{"service":"ok","erp":"ok"}`, ou `503` si l'ERP est injoignable | sans clé |
| `GET /healthz` | `ok` (contrôle de démarrage du conteneur) | sans clé |

`date` vaut aujourd'hui par défaut. Les erreurs ont la forme `{"erreur": "code", "message": "…"}` :

| Code HTTP | Cas |
|---|---|
| `400` | paramètre invalide, période trop longue, email hors domaine |
| `401` | clé d'API absente ou invalide |
| `404` | email, groupe ou activité introuvable |
| `409` | email partagé par plusieurs personnes, ou plusieurs profils étudiants |
| `503` | ERP injoignable |

Exemple :

```bash
curl -H "Authorization: Bearer $CLE" \
  "https://qfq.normandieweb.school/etudiants/prenom.nom@normandiewebschool.fr/activites?du=2026-11-23&au=2026-11-27"
```

```json
{
  "etudiant": { "email": "prenom.nom@normandiewebschool.fr", "nom": "NOM", "prenom": "Prénom", "id_profil": 123 },
  "periode": { "du": "2026-11-23", "au": "2026-11-27" },
  "activites": [
    { "source": "seance", "id": 4512, "debut": "2026-11-23T09:00:00+01:00", "fin": "2026-11-23T12:30:00+01:00", "fin_estimee": false,
      "libelle": "Rust avancé", "id_type": 3, "type": null, "module": "…", "ue": "…",
      "groupes": [12], "intervenants": [7], "salles": [3], "site": 1 }
  ]
}
```

## Règles de calcul (résumé de la spec § 4)

1. **Email → étudiant** : adresse école (`mail.idType = 1`) → `personnePhysique` → `profilEtudiant`. Tout ce qui est supprimé est ignoré.
2. **Formation à la date D** : la ligne de `profilEtudiantFormationNWS` active ce jour-là (heure de Paris). Elle donne l'année, la spécialité, la maison, le site et la date d'entrée.
3. **Statut à la date D**, deux indicateurs indépendants :
   - `alternant` : un contrat actif et non rompu dans `profilEtudiantAlternants` (SFP compris) ;
   - `initial` : une inscription active dans `profilEtudiantInitiaux`.
4. **Groupes** : la définition est `queryEtudiant`, que le service **lit** sans jamais l'exécuter. L'analyseur ne reconnaît que les formes générées par l'ERP :
   - année, maison, spécialité, site ;
   - bornes sur la date d'entrée (la promotion), à l'heure de Paris comme dans l'ERP ;
   - `dateFin IS NULL` ;
   - conditions « initial », « alternant », et ERTG (obsolète, personne).

   `IN()` (liste vide) et une requête vide ne laissent passer personne, comme dans l'ERP. Une forme inconnue rend le groupe vide, et elle est signalée une fois dans les journaux. Les colonnes `listAnnee`, `listStatus`… ne sont pas utilisées : elles ne reflètent pas toujours la requête.
5. **Heure de fin** : toujours renseignée. Une prestation n'a plus de durée dans l'ERP depuis 2022, et une séance peut ne pas avoir de `dateEnd`. Dans ces cas, la fin est **estimée** à la première heure de `FINS_ESTIMEES` (12:30, 17:00) postérieure au début, sinon à 23:59 le même jour (heure de Paris). Elle est alors signalée par `"fin_estimee": true`.
6. **Activités** : un étudiant est concerné si l'un de ses groupes figure dans `listIdGroupes` **à la date de début de l'activité**. Un changement de groupe en cours de période est donc bien pris en compte.

## Configuration

Voir `.env.example`.

| Variable | Rôle |
|---|---|
| `ERP_DATABASE_URL` | `mysql://qfq:…@tunnel-erp:3306/auto?ssl-mode=disabled` |
| `API_KEYS` | `nom:clé;nom2:clé2`, une clé par service consommateur (≥ 24 caractères, `openssl rand -hex 24`) |
| `MAIL_TYPE_ECOLE` | `1` par défaut |
| `MAIL_DOMAINE` | `normandiewebschool.fr` par défaut |
| `FINS_ESTIMEES` | `12:30,17:00` par défaut : heures de fin des activités qui n'en ont pas (au-delà de la dernière : 23:59) |
| `BIND_ADDR` | `0.0.0.0:8080` par défaut |

Les journaux indiquent, pour chaque appel, le consommateur, la route (emails masqués), le code et la durée.

## Développer et tester

```bash
cargo test -p qui-fait-quoi          # règles métier (sans base)
```

**Tests de bout en bout.** Ils utilisent une base `auto` **fictive** (`tests/fixtures/`) et l'utilisateur `qfq`, avec les mêmes droits par colonne qu'en production. Une requête qui lirait une colonne non autorisée fait donc échouer les tests.

```bash
cat tests/fixtures/*.sql | mysql -uroot            # MySQL 5.7 ou MariaDB local
TEST_ERP_DATABASE_URL=mysql://qfq:qfq@127.0.0.1:3306/auto cargo test -p qui-fait-quoi
```

Sans `TEST_ERP_DATABASE_URL`, ces tests sont ignorés. La CI GitHub les lance sur un vrai MySQL 5.7.

**Avec Docker**, `docker compose up --build` lance le service et un MySQL 5.7 chargé avec les données fictives (voir l'exemple `curl` en tête de `docker-compose.yml`).

## Déployer

Sur le VPS EduSense, une fois le tunnel vers l'ERP installé (`infra/README.md`, section E) :

1. Publier : *Releases* → tag **`qui-fait-quoi/v1.0.0`** (attendre le vert dans *Actions*).
2. DNS : dans la zone `normandieweb.school`, enregistrement **A** `qfq` vers l'IP du VPS.
3. Sur le VPS :
   ```bash
   edusense new qfq qfq.normandieweb.school ghcr.io/jtorrel/qui-fait-quoi
   nano /srv/qfq/app.env
   ```
   `edusense new` prépare aussi une base MySQL et une clé de session, dont ce service ne se sert pas (sans effet). Ajoutez à la fin la connexion à l'ERP (mot de passe de l'utilisateur MySQL `qfq`) :
   ```
   ERP_DATABASE_URL=mysql://qfq:MOT_DE_PASSE_QFQ@tunnel-erp:3306/auto?ssl-mode=disabled
   ```
   puis générez et ajoutez la clé d'API du premier consommateur (la commande écrit la clé elle-même dans le fichier) :
   ```bash
   CLE=$(openssl rand -hex 24); echo "Clé pour avis : $CLE"
   echo "API_KEYS=avis:$CLE" | sudo tee -a /srv/qfq/app.env >/dev/null
   ```
4. `edusense deploy qfq v1.0.0`, puis vérifier avec `curl https://qfq.normandieweb.school/health`.

Les autres services du VPS peuvent appeler QuiFaitQuoi directement par le réseau Docker (`http://qfq:8080`), sans passer par Internet.

## Ajouter une colonne de l'ERP

L'utilisateur `qfq` ne voit que les colonnes listées dans la spec (§ 7). Pour en lire une nouvelle :
1. sur le serveur ERP : `GRANT SELECT (colonne) ON auto.table TO 'qfq'@'127.0.0.1';` (via `sudo mysql --defaults-file=/etc/mysql/debian.cnf`) ;
2. ajouter le même droit dans `tests/fixtures/03-droits.sql`, et la colonne dans `01-schema.sql` si besoin ;
3. mettre à jour la spec (§ 7).
