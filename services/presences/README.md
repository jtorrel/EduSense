# Présence — EduSense

Feuille de présence numérique de la Normandie Web School.
Spécification : `presences/spec-v1.md` dans le projet EduSense.

- **Étudiant** : scanne le QR code affiché sur les écrans de l'école, **depuis le Wi-Fi de l'école**, se connecte avec Google et confirme sa présence à une activité de son planning. Il consulte son historique.
- **Admin (scolarité)** : consulte les feuilles du jour, change l'état d'une présence depuis la feuille **ou depuis la fiche de l'étudiant** (boutons d'état ; commentaire facultatif), justifie une absence (commentaire et/ou pièce jointe, obligatoire pour justifier), suit les étudiants par année universitaire et par groupe, exporte en CSV, surveille les anomalies.
- **Superadmin** : en plus, supprime et restaure des lignes ou des feuilles, supprime définitivement une pièce jointe, gère les admins.

Stack : axum · askama (pages générées côté serveur) · sqlx (MySQL) · connexion Google OAuth.
Le planning et la liste des étudiants attendus viennent de **qui-fait-quoi v1.2 ou plus récent** (fin d'activité toujours renseignée). Le filtre par groupe de la page « Étudiants » demande **qui-fait-quoi v1.3** (`GET /groupes`) ; avec une version antérieure, il est simplement désactivé.

## Les quatre états

| État | Comment |
|---|---|
| Présent | déclaration avant `début + TOLERANCE_SEC` (60 s : 9:00:59 présent, 9:01:00 retard) |
| En retard | déclaration entre `début + TOLERANCE_SEC` et la fin |
| Absence injustifiée | aucune déclaration à la fin de l'activité (clôture automatique) |
| Absence justifiée | posé par un admin |

La déclaration ouvre `OUVERTURE_MIN` minutes (30) avant le début. **L'heure retenue est celle du scan du QR code**, à l'heure du serveur : l'étudiant qui scanne à 8:59 et finit de se connecter à 9:02 est noté présent. Le scan reste valable `SCAN_VALIDITE_MIN` minutes (5) et ne sert qu'à **une** déclaration.

## Sécurité anti-fraude

Tout est vérifié côté serveur, au scan **et** à la confirmation :

1. **Compte Google de l'école** (double authentification imposée par l'école).
2. **Wi-Fi de l'école** : seules les IP de `RESEAUX_ECOLE` sont acceptées. L'adresse est la **dernière** valeur de `X-Forwarded-For`, celle que Caddy ajoute : un client qui écrit lui-même l'en-tête n'y gagne rien.
3. **QR code tournant** : un code par période de `QR_PERIODE_SEC` (30 s), calculé par HMAC-SHA256 avec `QR_SECRET` ; le code courant et le précédent sont acceptés (60 s au plus). Le serveur pose alors une **preuve de scan** dans un cookie chiffré.
4. **Un appareil, un étudiant par activité** : cookie d'appareil chiffré (un an) et index unique en base.
5. **Traces et anomalies** (`/admin/anomalies`) : appareil utilisé par plusieurs comptes, déclarations depuis un appareil « neuf », refus répétés.

## 1. Préparer Google (une seule fois)

Comme pour l'outil d'avis : un client OAuth **Application Web** (écran de consentement **Interne**), avec l'URI de redirection `https://presences.normandieweb.school/auth/callback`. Le même projet Google peut servir.

## 2. Configurer

Voir `.env.example`. Sur le VPS, `edusense new` remplit déjà `DATABASE_URL`, `PUBLIC_BASE_URL`, `SESSION_SECRET` et `BIND_ADDR`.

| Variable | Rôle |
|---|---|
| `GOOGLE_CLIENT_ID` / `GOOGLE_CLIENT_SECRET` | client OAuth |
| `SUPERADMINS` | emails séparés par des `;` |
| `QFQ_URL` / `QFQ_API_KEY` | qui-fait-quoi (`http://qfq:8080`), clé déclarée côté qui-fait-quoi : `API_KEYS=…;presences:<clé>` |
| `RESEAUX_ECOLE` | IP publiques du Wi-Fi de l'école (CIDR, IPv4/IPv6, séparées par `;`). **Vide = aucune déclaration possible** |
| `QR_SECRET` | ≥ 32 caractères (`openssl rand -hex 32`) |
| `ECRAN_API_KEY` | ≥ 24 caractères (`openssl rand -hex 24`), donnée à l'équipe des écrans |
| `OUVERTURE_MIN`, `TOLERANCE_SEC`, `QR_PERIODE_SEC`, `SCAN_VALIDITE_MIN`, `CLOTURE_INTERVALLE_SEC` | 30, 60, 30, 5, 60 par défaut |

## 3. Mise en service sur le VPS

```bash
# 1. qui-fait-quoi : ajouter la clé du service de présence, puis redémarrer
nano /srv/qfq/app.env          # API_KEYS=avis:…;presences:<nouvelle clé>
edusense restart qfq

# 2. Créer le service (DNS « presences » déjà pointé vers le VPS)
edusense new presences presences.normandieweb.school ghcr.io/<compte>/presences
nano /srv/presences/app.env      # compléter (voir ci-dessous)
edusense deploy presences v1.0.0
```

À ajouter dans `/srv/presences/app.env` :

```
GOOGLE_CLIENT_ID=…
GOOGLE_CLIENT_SECRET=…
SUPERADMINS=jc.torrell@normandiewebschool.fr
QFQ_API_KEY=<la clé ajoutée à qui-fait-quoi>
QR_SECRET=<openssl rand -hex 32>
ECRAN_API_KEY=<openssl rand -hex 24>
RESEAUX_ECOLE=
```

**3. Relever l'IP du Wi-Fi** : un superadmin, connecté au **Wi-Fi étudiants** à Rouen, ouvre `https://presences.normandieweb.school/admin/reseau` et reporte l'adresse affichée dans `RESEAUX_ECOLE` (refaire en IPv6 si le réseau en a, par exemple depuis un autre appareil). Puis `edusense restart presences` et vérifier que la page indique « Reconnue comme école : oui ».

**4. Écrans de planning** : transmettre à l'équipe des écrans le morceau suivant, avec la clé :

```html
<img id="qr-presence" src="https://presences.normandieweb.school/ecran/qr.svg?cle=ECRAN_API_KEY" alt="QR présence">
<script>
  setInterval(() => {
    document.getElementById('qr-presence').src =
      'https://presences.normandieweb.school/ecran/qr.svg?cle=ECRAN_API_KEY&t=' + Date.now();
  }, 10000);
</script>
```

L'image n'est servie qu'aux IP de l'école. Si un écran est en panne, un admin affiche le même QR code sur n'importe quel écran avec **QR code** (`/admin/qr`, qui se recharge tout seul).

**Date de mise en service** : la première migration enregistre la date de démarrage. Les activités commencées **avant** n'ont pas de feuille (personne ne pouvait se déclarer) : la clôture n'y crée pas d'absences.

## 4. Clôture et conservation

- **Clôture** (toutes les `CLOTURE_INTERVALLE_SEC` secondes) : pour chaque activité terminée qui a des étudiants attendus, le service fige la liste et crée une absence injustifiée pour chaque étudiant sans ligne. Au démarrage, il rattrape les 6 derniers jours ; ensuite la veille et le jour même. Une activité clôturée n'est plus recalculée.
- **Suppressions** : les lignes et les feuilles ne sont jamais effacées (masquées sauf pour les superadmins, restaurables). Les pièces jointes supprimées par un superadmin sont **effacées de la base** (la trace reste dans l'historique).
- **Purge automatique (RGPD)**, toutes les heures : justificatifs effacés le 1er septembre de N+2 (fin de l'année universitaire + 1 an), traces techniques (IP, navigateur, appareil, refus) après 6 mois.
- Les justificatifs sont stockés **dans la base MySQL** (10 Mo au plus) : ils sont inclus dans la sauvegarde nocturne, sans volume Docker à prévoir. Une copie peut donc subsister 14 jours dans `/srv/backups` après une suppression.

## 4 bis. Bascule et import de l'ancien pointage (une seule fois)

Page superadmin **Import** (`/admin/import`). Elle reprend l'export de la table `Pointages` de la base `auto-pointage` (ancien outil) et **reconstruit les feuilles** à partir du planning :

- l'ancien outil pointe **à la demi-journée** (coupure à 13 h, heure de Paris) : un pointage vaut pour toutes les activités de l'étudiant sur cette demi-journée ;
- un étudiant attendu sans pointage sur la demi-journée est en **absence injustifiée** ;
- par défaut, seuls les cours **où l'ancien outil a servi** (au moins un étudiant attendu a pointé) sont reconstruits : les formations qui ne l'utilisaient pas ne reçoivent pas d'absences. Une case permet de reconstruire tous les cours, et la simulation donne les chiffres des deux options ;
- codes de l'ancien outil : 0 Absent, 1 Absence justifiée, 2 Retard, 3 Présent, 4 Visio → **présent** « Visio (acceptée) », 5 Visio retard → retard « Visio (acceptée) ». Le départ anticipé et la remarque vont dans le commentaire ;
- pointages en double sur une même demi-journée : le plus récemment modifié est gardé ;
- seuls les cours qui commencent **avant la mise en service** de presences sont importés, et un cours qui a déjà une feuille n'est jamais modifié (relancer l'import ne crée pas de doublons). Les lignes importées ont l'origine « ancien pointage ».

**Export** (phpMyAdmin, base `auto-pointage`, onglet SQL), puis *Exporter* → CSV avec les noms de colonnes en première ligne :

```sql
SELECT pt.Id AS id, pt.IdPhysique AS id_physique,
  (SELECT m.data FROM auto.mail m
    WHERE m.idUser = pt.IdPhysique AND m.idType = 1 AND m.supprime IS NULL
    ORDER BY m.id DESC LIMIT 1) AS email,
  DATE_FORMAT(pt.CreatedAt, '%Y-%m-%d %H:%i:%s') AS cree_utc,
  DATE_FORMAT(pt.ModifiedAt, '%Y-%m-%d %H:%i:%s') AS modifie_utc,
  pt.State AS etat, pt.Origin AS origine, pt.DepartAnticipe AS depart_anticipe,
  pt.Remarque AS remarque
FROM `auto-pointage`.Pointages pt
WHERE pt.IsEnabled = 1 AND pt.CreatedAt >= '2026-08-31 22:00:00'
ORDER BY pt.CreatedAt;
```

(`CreatedAt` est en UTC ; `2026-08-31 22:00` UTC = 1er septembre 0 h à Paris.)

**Déroulé de la bascule** (après le dernier cours de l'année, avant la rentrée de janvier) :

1. **Export** du CSV ci-dessus.
2. **Remise à zéro** de presences : supprime les feuilles de la phase de test et fixe la date de mise en service à maintenant. Les admins sont à rajouter (les superadmins viennent de `app.env`). Remplacer `presences` par le nom de base indiqué dans `DATABASE_URL` :
   ```bash
   cd /srv/socle && docker compose exec mysql sh -c 'mysql -uroot -p"$MYSQL_ROOT_PASSWORD" -e "DROP DATABASE presences; CREATE DATABASE presences;"'
   edusense restart presences
   ```
3. **Import** : `/admin/import`, déposer le CSV, lancer la **simulation**, vérifier les chiffres et la liste des pointages non rattachés, puis relancer en décochant « Simulation ».
4. Contrôler quelques feuilles et fiches étudiants, puis arrêter l'ancien outil.

## 5. Développer et tester

```bash
cargo test -p presences                     # règles métier (états, réseau, QR, purge…)
DEV_LOGIN=1 cargo run -p presences --features dev-login
```

**Bout en bout** (`scripts/smoke-test.sh`, 122 vérifications) : le service lancé en `dev-login`, relié à qui-fait-quoi branché sur l'ERP fictif. Le script crée dans l'ERP fictif des séances « maintenant » (identifiants 9001 à 9008) et remet leurs feuilles à zéro ; il peut être relancé. Il couvre le QR code (calculé indépendamment avec `openssl`), le filtrage réseau (y compris un faux `X-Forwarded-For`), les états à l'heure et en retard, le refus hors planning, l'appareil prêté, la clôture, les actions admin (justificatif, requalification sans commentaire, modification depuis la fiche étudiant avec retour sur la fiche), les feuilles du jour et leurs filtres, les filtres par année et par groupe, l'import de l'ancien pointage (simulation, import, relance sans doublon), les suppressions et restaurations superadmin, et la suppression définitive d'une pièce jointe.

```bash
# ERP fictif + base du service
docker run -d --name presences-erp -e MYSQL_ROOT_PASSWORD=root -p 3308:3306 \
  -v "$PWD/../qui-fait-quoi/tests/fixtures:/docker-entrypoint-initdb.d:ro" mysql:5.7 --character-set-server=utf8mb4
docker run -d --name presences-db -e MYSQL_ROOT_PASSWORD=root -e MYSQL_DATABASE=edusense_presences \
  -e MYSQL_USER=presences -e MYSQL_PASSWORD=presences -p 3310:3306 mysql:8.0

# qui-fait-quoi
ERP_DATABASE_URL='mysql://qfq:qfq@127.0.0.1:3308/auto?ssl-mode=disabled' \
API_KEYS='presences:cle-presence-cle-presence-cle' BIND_ADDR=127.0.0.1:8081 cargo run -p qui-fait-quoi &

# présence
DATABASE_URL='mysql://presences:presences@127.0.0.1:3310/edusense_presences?ssl-mode=disabled' \
PUBLIC_BASE_URL=http://localhost:8082 SESSION_SECRET=$(openssl rand -hex 32) \
QFQ_URL=http://127.0.0.1:8081 QFQ_API_KEY=cle-presence-cle-presence-cle RESEAUX_ECOLE='127.0.0.1/32;::1/128' \
QR_SECRET=secret-qr-de-test-secret-qr-de-test ECRAN_API_KEY=cle-ecran-cle-ecran-cle-ecran \
SUPERADMINS=chef@normandiewebschool.fr DEV_LOGIN=1 CLOTURE_INTERVALLE_SEC=3 BIND_ADDR=127.0.0.1:8082 \
cargo run -p presences --features dev-login &

BASE=http://localhost:8082 QR_SECRET=secret-qr-de-test-secret-qr-de-test ECRAN_API_KEY=cle-ecran-cle-ecran-cle-ecran \
ERP_SQL="docker exec -i presences-erp mysql -uroot -proot auto" \
PRESENCE_SQL="docker exec -i presences-db mysql -uroot -proot edusense_presences" \
./scripts/smoke-test.sh
```

## Organisation du code

```
src/
  main.rs          démarrage, migrations, tâches de fond, serveur
  config.rs        variables d'environnement
  domain.rs        règles pures + tests : états, fenêtre, réseau, QR code, purge, validation
  qfq.rs           client de qui-fait-quoi
  import.rs        import de l'ancien pointage : lecture du CSV, demi-journées, plan d'import (règles pures + tests)
  db.rs            requêtes SQL (écritures en transaction, verrou sur l'activité)
  jobs.rs          clôture automatique, purge RGPD
  auth.rs          OAuth Google, session (repris de l'outil d'avis)
  web.rs           état partagé, erreurs, IP du client, cookies d'appareil et de scan
  routes/          student.rs (scan, déclaration, historique), screen.rs (QR des écrans), admin.rs
templates/         HTML (askama) ; macros.html : formulaire « modifier / justifier » commun
migrations/        schéma SQL
scripts/           test de bout en bout
```
