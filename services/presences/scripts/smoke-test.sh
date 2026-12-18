#!/usr/bin/env bash
# Test de bout en bout du service de présence, lancé avec la feature `dev-login` et DEV_LOGIN=1,
# relié à qui-fait-quoi branché sur l'ERP FICTIF (services/qui-fait-quoi/tests/fixtures).
#
# Le script crée dans l'ERP fictif des séances « maintenant » (identifiants 9001 à 9006, groupe 1 :
# alice.martin, gaelle.laurent…) et remet à zéro leurs feuilles : il peut être relancé.
#
# Prérequis côté service : RESEAUX_ECOLE=127.0.0.1/32;::1/128, CLOTURE_INTERVALLE_SEC court (3),
# et les mêmes QR_SECRET / ECRAN_API_KEY que ci-dessous.
#
# Usage :
#   BASE=http://localhost:8082 QR_SECRET=… ECRAN_API_KEY=… \
#   ERP_SQL="docker exec -i presences-erp mysql -uroot -proot auto" \
#   PRESENCE_SQL="docker exec -i presences-db mysql -uroot -proot edusense_presences" \
#   ./scripts/smoke-test.sh
set -u
BASE=${BASE:-http://localhost:8082}
SUPER=${SUPER:-chef@normandiewebschool.fr}
QR_SECRET=${QR_SECRET:?QR_SECRET manquant}
ECRAN_API_KEY=${ECRAN_API_KEY:?ECRAN_API_KEY manquant}
PERIOD=${QR_PERIODE_SEC:-30}
ERP_SQL=${ERP_SQL:?ERP_SQL manquant (commande lisant du SQL, base auto)}
PRESENCE_SQL=${PRESENCE_SQL:?PRESENCE_SQL manquant (commande qui lit du SQL, base du service)}
DOM=normandiewebschool.fr
TMP=$(mktemp -d)
FAIL=0
ETU="alice.martin@$DOM"; ETU2="gaelle.laurent@$DOM"; AUTRE="bruno.petit@$DOM"; ADM="admin$(date +%s)@$DOM"
EXT="203.0.113.5"   # une adresse « de chez soi »

check() { if [ "$2" = "$3" ]; then echo "  ok   $1"; else echo "  FAIL $1 (attendu $3, obtenu $2)"; FAIL=1; fi; }
code() { local jar=$1; shift; curl -s -o /dev/null -w '%{http_code}' -b "$TMP/$jar" -c "$TMP/$jar" "$@"; }
page() { local jar=$1; shift; curl -s -b "$TMP/$jar" -c "$TMP/$jar" "$@"; }
contains() { if page "$2" "$3" | grep -q -- "$4"; then r=yes; else r=no; fi; check "$1" "$r" "${5:-yes}"; }
login() { rm -f "$TMP/$1"; curl -s -o /dev/null -b "$TMP/$1" -c "$TMP/$1" "$BASE/dev/login?email=$2"; }
csrf() { page "$1" "$BASE/historique" | grep -o 'name="csrf" value="[0-9a-f]*"' | head -1 | sed 's/.*value="//;s/"//'; }
# Code du QR affiché en ce moment, recalculé ici indépendamment du service (HMAC-SHA256).
qr() {
  local c hex
  c=$(( $(date +%s) / PERIOD )); hex=$(printf '%016x' "$c")
  { printf 'edusense-presence-qr:'; printf "$(echo "$hex" | sed 's/../\\x&/g')"; } \
    | openssl dgst -sha256 -hmac "$QR_SECRET" | awk '{print $NF}' | cut -c1-12
}
scan() { code "$1" "$BASE/d/$(qr)"; }
declare_() { code "$1" -X POST -d "csrf=$2&activity=$3" "${@:4}" "$BASE/declarer"; }

echo "== Préparation (ERP fictif et base du service)"
$ERP_SQL <<'SQL' 2>/dev/null
SET NAMES utf8mb4;
SET time_zone = '+00:00';
DELETE FROM planning_NWS_sceances WHERE id BETWEEN 9001 AND 9009;
INSERT INTO planning_NWS_sceances (id, supprime, notion_id, notion_archived, listIdIntervenants, idSite, idType, listIdGroupes, dateStart, dateEnd, libelleAgenda, listIdSalles, UE, module) VALUES
 (9001, NULL, 't1', 0, '', 1, 3, '1', NOW() + INTERVAL 10 MINUTE, NOW() + INTERVAL 70 MINUTE, 'Test ponctuel', '', NULL, 'Module test'),
 (9002, NULL, 't2', 0, '', 1, 3, '1', NOW() - INTERVAL 10 MINUTE, NOW() + INTERVAL 50 MINUTE, 'Test en retard', '', NULL, NULL),
 (9003, NULL, 't3', 0, '', 1, 3, '1', NOW() - INTERVAL 60 MINUTE, NOW() - INTERVAL 1 MINUTE, 'Test terminé', '', NULL, NULL),
 (9004, NULL, 't4', 0, '', 1, 3, '1', NOW() + INTERVAL 120 MINUTE, NOW() + INTERVAL 180 MINUTE, 'Test plus tard', '', NULL, NULL),
 (9005, NULL, 't5', 0, '', 1, 3, '2', NOW() + INTERVAL 5 MINUTE, NOW() + INTERVAL 60 MINUTE, 'Test autre groupe', '', NULL, NULL),
 (9006, NULL, 't6', 0, '', 1, 3, '1', NOW() + INTERVAL 5 MINUTE, NOW() + INTERVAL 60 MINUTE, 'Test feuille supprimée', '', NULL, NULL),
 (9007, NULL, 't7', 0, '', 1, 3, '1', NOW() - INTERVAL 2 DAY, NOW() - INTERVAL 2 DAY + INTERVAL 60 MINUTE, 'Test import pointé', '', NULL, NULL),
 (9008, NULL, 't8', 0, '', 1, 3, '1', NOW() - INTERVAL 3 DAY, NOW() - INTERVAL 3 DAY + INTERVAL 60 MINUTE, 'Test import jamais pointé', '', NULL, NULL);
SQL
check "séances de test créées" "$?" 0
$PRESENCE_SQL <<'SQL' 2>/dev/null
DELETE p FROM attachments p JOIN attendances t ON t.id = p.attendance_id JOIN activities a ON a.id = t.activity_id WHERE a.source_id BETWEEN 9001 AND 9009;
DELETE FROM attendance_events WHERE activity_id IN (SELECT id FROM activities WHERE source_id BETWEEN 9001 AND 9009);
DELETE t FROM attendances t JOIN activities a ON a.id = t.activity_id WHERE a.source_id BETWEEN 9001 AND 9009;
DELETE FROM activities WHERE source_id BETWEEN 9001 AND 9009;
DELETE FROM declaration_traces;
-- Mise en service « avant » les séances de test, mais après celles de l'ERP fictif (novembre 2026).
UPDATE service_info SET started_at = UTC_TIMESTAMP() - INTERVAL 1 DAY WHERE id = 1;
SQL
check "feuilles de test remises à zéro" "$?" 0

echo "== Accès"
check "accueil anonyme" "$(curl -s -o /dev/null -w '%{http_code}' "$BASE/")" 200
check "/historique sans session → redirection" "$(curl -s -o /dev/null -w '%{http_code}' "$BASE/historique")" 303
check "adresse hors domaine refusée" "$(curl -s -o /dev/null -w '%{http_code}' "$BASE/dev/login?email=x@gmail.com")" 400
login etu "$ETU"; login autre "$AUTRE"; login super "$SUPER"
T_ETU=$(csrf etu); T_SUPER=$(csrf super)
check "jeton CSRF présent" "$([ ${#T_ETU} -eq 64 ] && echo yes)" yes
check "étudiant : pas d'accès admin" "$(code etu "$BASE/admin/activites")" 403

echo "== QR code et écrans"
check "écran : QR servi avec la clé" "$(curl -s -o /dev/null -w '%{http_code}' "$BASE/ecran/qr.svg?cle=$ECRAN_API_KEY")" 200
check "écran : type image/svg" "$(curl -s -o /dev/null -w '%{content_type}' "$BASE/ecran/qr.svg?cle=$ECRAN_API_KEY" | cut -d';' -f1)" image/svg+xml
check "écran : pas de cache" "$(curl -s -D - -o /dev/null "$BASE/ecran/qr.svg?cle=$ECRAN_API_KEY" | grep -ci '^cache-control: no-store')" 1
check "écran : sans clé → 403" "$(curl -s -o /dev/null -w '%{http_code}' "$BASE/ecran/qr.svg")" 403
check "écran : clé valide mais hors école → 403" "$(curl -s -o /dev/null -w '%{http_code}' -H "X-Forwarded-For: $EXT" "$BASE/ecran/qr.svg?cle=$ECRAN_API_KEY")" 403
contains "QR de secours (admin)" super "$BASE/admin/qr" "<svg"
contains "QR de secours : rechargement automatique" super "$BASE/admin/qr" 'http-equiv="refresh"'
check "code inventé → 400" "$(code etu "$BASE/d/000000000000")" 400
check "scan depuis chez soi → 403" "$(code etu -H "X-Forwarded-For: $EXT" "$BASE/d/$(qr)")" 403
check "faux en-tête « je suis à l'école » + vraie IP ajoutée par Caddy → 403" "$(code etu -H "X-Forwarded-For: 127.0.0.1, $EXT" "$BASE/d/$(qr)")" 403
contains "page réseau : IP vue" super "$BASE/admin/reseau" "127.0.0.1"

echo "== Déclaration"
check "sans scan → refus" "$(declare_ etu "$T_ETU" seance:9001)" 400
check "scan valide → redirection" "$(scan etu)" 303
contains "liste : séance à venir dans 10 min" etu "$BASE/" "Test ponctuel"
contains "liste : séance commencée" etu "$BASE/" "Test en retard"
contains "liste : pas la séance d'un autre groupe" etu "$BASE/" "Test autre groupe" no
contains "liste : séance de plus tard annoncée" etu "$BASE/" "Test plus tard"
contains "liste : séance terminée absente" etu "$BASE/" "Test terminé" no
check "sans CSRF → refus" "$(code etu -X POST -d "activity=seance:9001" "$BASE/declarer")" 400
check "activité d'un autre groupe → refus" "$(declare_ etu "$T_ETU" seance:9005)" 400
check "activité pas encore ouverte → refus" "$(declare_ etu "$T_ETU" seance:9004)" 400
check "déclaration depuis chez soi → 403" "$(declare_ etu "$T_ETU" seance:9001 -H "X-Forwarded-For: $EXT")" 403
check "déclaration à l'heure" "$(declare_ etu "$T_ETU" seance:9001)" 303
contains "historique : présent" etu "$BASE/historique" "Présent"
check "un scan = une déclaration" "$(declare_ etu "$T_ETU" seance:9002)" 400
scan etu >/dev/null
check "déclaration en retard" "$(declare_ etu "$T_ETU" seance:9002)" 303
contains "historique : en retard" etu "$BASE/historique" "En retard"
scan etu >/dev/null
check "deuxième déclaration → refus" "$(declare_ etu "$T_ETU" seance:9001)" 409
check "non-étudiant (superadmin) → refus" "$(scan super >/dev/null; declare_ super "$T_SUPER" seance:9001)" 403

echo "== Un appareil, un étudiant"
cp "$TMP/etu" "$TMP/pret"; curl -s -o /dev/null -b "$TMP/pret" -c "$TMP/pret" "$BASE/dev/login?email=$ETU2"
T_PRET=$(csrf pret)
scan pret >/dev/null
check "téléphone d'alice, compte de gaëlle → refus" "$(declare_ pret "$T_PRET" seance:9002)" 409
login etu2 "$ETU2"; T_ETU2=$(csrf etu2)
scan etu2 >/dev/null
check "gaëlle avec son propre appareil → accepté" "$(declare_ etu2 "$T_ETU2" seance:9002)" 303
contains "anomalie : appareil partagé signalé" super "$BASE/admin/anomalies" "$ETU, $ETU2"
contains "anomalie : déclarations depuis un appareil neuf" super "$BASE/admin/anomalies" "$ETU2"

echo "== Clôture automatique"
ok=no
for _ in $(seq 1 20); do
  if page super "$BASE/admin/activites/seance/9003" | grep -q "Clôturée"; then ok=yes; break; fi
  sleep 1
done
check "séance terminée clôturée" "$ok" yes
contains "absence injustifiée créée" etu "$BASE/historique" "Absence injustifiée"
contains "les séances en cours ne sont pas clôturées" super "$BASE/admin/activites/seance/9002" "Déclarations ouvertes"
contains "feuille du jour : séance listée" super "$BASE/admin/activites" "Test terminé"

echo "== Scolarité (admin)"
check "admin : ajout par le superadmin" "$(code super -X POST -d "csrf=$T_SUPER&email=$ADM" "$BASE/admin/admins")" 303
login adm "$ADM"; T_ADM=$(csrf adm)
check "admin : feuilles accessibles" "$(code adm "$BASE/admin/activites")" 200
check "admin : pas de gestion des admins" "$(code adm "$BASE/admin/admins")" 403
check "admin : pages admin accessibles hors de l'école" "$(code adm -H "X-Forwarded-For: $EXT" "$BASE/admin/activites")" 200
printf '%%PDF-1.4 certificat de test' > "$TMP/certif.pdf"
printf '<html>pas un pdf</html>' > "$TMP/faux.pdf"
modif() { code "$1" -X POST -F "csrf=$2" -F "email=$3" -F "state=$4" "${@:5}" "$BASE/admin/activites/seance/9003/modifier"; }
check "requalifier sans commentaire → accepté" "$(modif adm "$T_ADM" "$ETU" present)" 303
contains "feuille : requalifiée en présent" adm "$BASE/admin/activites/seance/9003" "Absence injustifiée → Présent"
check "justifier sans commentaire ni pièce jointe → refus" "$(modif adm "$T_ADM" "$ETU" absence_justifiee)" 422
check "sans état choisi → refus" "$(code adm -X POST -F "csrf=$T_ADM" -F "email=$ETU" -F "comment=x" "$BASE/admin/activites/seance/9003/modifier")" 422
check "justificatif qui n'est pas un PDF/image → refus" "$(modif adm "$T_ADM" "$ETU" absence_justifiee -F "file=@$TMP/faux.pdf")" 422
check "justifier avec une pièce jointe seule" "$(modif adm "$T_ADM" "$ETU" absence_justifiee -F "file=@$TMP/certif.pdf;filename=certificat médical.pdf")" 303
contains "feuille : absence justifiée" adm "$BASE/admin/activites/seance/9003" "Absence justifiée"
check "même état, rien d'ajouté → refus" "$(modif adm "$T_ADM" "$ETU" absence_justifiee)" 422
PIECE=$(page adm "$BASE/admin/activites/seance/9003" | grep -o 'href="/admin/pieces/[0-9]*"' | head -1 | grep -o '[0-9]*')
check "pièce jointe téléchargeable (admin)" "$(code adm "$BASE/admin/pieces/$PIECE")" 200
check "pièce jointe : type PDF" "$(curl -s -o /dev/null -w '%{content_type}' -b "$TMP/adm" "$BASE/admin/pieces/$PIECE")" application/pdf
check "pièce jointe interdite à l'étudiant" "$(code etu "$BASE/admin/pieces/$PIECE")" 403
check "requalifier gaëlle avec un commentaire" "$(modif adm "$T_ADM" "$ETU2" retard -F "comment=Arrivée à 10 h, vue en cours")" 303
contains "historique tracé" adm "$BASE/admin/activites/seance/9003" "Absence injustifiée → En retard"
contains "commentaire visible dans l'historique" adm "$BASE/admin/activites/seance/9003" "Arrivée à 10 h"
check "étudiant non attendu → refus" "$(modif adm "$T_ADM" "$AUTRE" present -F "comment=x")" 422
check "avant clôture, l'admin peut fixer un état" "$(code adm -X POST -F "csrf=$T_ADM" -F "email=$ETU" -F "state=present" -F "comment=Badge oublié" "$BASE/admin/activites/seance/9004/modifier")" 303
contains "export CSV" adm "$BASE/admin/export.csv?du=$(date +%Y-%m-%d)&au=$(date +%Y-%m-%d)" "Test terminé"
contains "recherche d'un étudiant" adm "$BASE/admin/etudiants?q=alice" "$ETU"

echo "== Feuilles du jour, fiche étudiant, filtres"
location() { local jar=$1; shift; curl -s -o /dev/null -D - -b "$TMP/$jar" -c "$TMP/$jar" "$@" | tr -d '\r' | sed -n 's/^[Ll]ocation: //p'; }
Y=$(date +%Y); [ "$(date +%m)" -lt 9 ] && Y=$((Y - 1))
contains "feuilles : cartes avec barre de répartition" adm "$BASE/admin/activites" 'class="bar"'
contains "feuilles : résumé de la journée" adm "$BASE/admin/activites" "abs. injustifiées"
contains "feuilles : filtre « ouvertes »" adm "$BASE/admin/activites?filtre=ouvertes" "Test en retard"
contains "feuilles : filtre « ouvertes » sans les clôturées" adm "$BASE/admin/activites?filtre=ouvertes" "Test terminé" no
contains "feuilles : filtre « absences à traiter »" adm "$BASE/admin/activites?filtre=a_traiter" "Test terminé"
contains "fiche : séance de l'année" adm "$BASE/admin/etudiants/$ETU?annee=$Y" "Test terminé"
contains "fiche : boutons d'état" adm "$BASE/admin/etudiants/$ETU?annee=$Y" 'class="seg absence_justifiee"'
contains "fiche : pièce jointe listée" adm "$BASE/admin/etudiants/$ETU?annee=$Y" "certificat"
contains "fiche : autre année vide" adm "$BASE/admin/etudiants/$ETU?annee=$((Y - 1))" "Test terminé" no
LIGNE_FICHE=$(page adm "$BASE/admin/etudiants/$ETU?annee=$Y" | grep -o '<li id="l[0-9]*"' | head -1 | sed 's/.*id="\(l[0-9]*\)"/\1/')
RETOUR=$(location adm -X POST -F "csrf=$T_ADM" -F "email=$ETU2" -F "state=present" -F "retour=/admin/etudiants/$ETU2?annee=$Y" -F "ancre=$LIGNE_FICHE" "$BASE/admin/activites/seance/9003/modifier")
check "modifier depuis la fiche : retour sur la fiche" "$RETOUR" "/admin/etudiants/$ETU2?annee=$Y&msg=changed#$LIGNE_FICHE"
contains "modification visible sur la fiche" adm "$BASE/admin/etudiants/$ETU2?annee=$Y" "En retard → Présent\|Présent"
RETOUR=$(location adm -X POST -F "csrf=$T_ADM" -F "email=$ETU2" -F "state=retard" -F "retour=https://exemple.invalid/" "$BASE/admin/activites/seance/9003/modifier")
check "adresse de retour extérieure ignorée" "$RETOUR" "/admin/activites/seance/9003?msg=changed"
contains "étudiants : filtre par groupe" adm "$BASE/admin/etudiants?annee=$Y&groupe=1" "$ETU2"
contains "étudiants : nom du groupe affiché" adm "$BASE/admin/etudiants?annee=$Y&groupe=1" "dans «"
contains "étudiants : autre groupe sans alice" adm "$BASE/admin/etudiants?annee=$Y&groupe=2" "$ETU" no
contains "étudiants : liste des groupes (qui-fait-quoi v1.3)" adm "$BASE/admin/etudiants" '<option value="1"'
check "étudiants : tri par absences" "$(code adm "$BASE/admin/etudiants?annee=$Y&tri=absences")" 200

echo "== Import de l'ancien pointage"
P7=$(date -u -d '-2 days +2 minutes' '+%Y-%m-%d %H:%M:%S')
P7B=$(date -u -d '-2 days +5 minutes' '+%Y-%m-%d %H:%M:%S')
{
  echo '"id","id_physique","email","cree_utc","modifie_utc","etat","origine","depart_anticipe","remarque"'
  echo "\"i1\",\"1\",\"$ETU\",\"$P7\",\"$P7\",\"3\",\"0\",\"0\",NULL"
  echo "\"i2\",\"7\",\"$ETU2\",\"$P7B\",\"$P7B\",\"4\",\"0\",\"1\",\"Connexion depuis l'entreprise\""
  echo "\"i3\",\"99\",\"inconnu@$DOM\",\"$P7\",\"$P7\",\"3\",\"0\",\"0\",NULL"
  echo "\"i4\",\"98\",NULL,\"$P7\",\"$P7\",\"1\",\"0\",\"0\",NULL"
} > "$TMP/pointages.csv"
sqlcount() { echo "SET NAMES utf8mb4; $1" | $PRESENCE_SQL -N 2>/dev/null; }
import_() { code "$1" -X POST -F "csrf=$2" -F "file=@$TMP/pointages.csv" -F "du=2026-09-01" "${@:3}" "$BASE/admin/import"; }
check "import : page réservée au superadmin" "$(code adm "$BASE/admin/import")" 403
check "import : page du superadmin" "$(code super "$BASE/admin/import")" 200
check "import : simulation" "$(import_ super "$T_SUPER" -F "simulation=1")" 200
contains "import : rapport de simulation" super "$BASE/admin/import" "Import de l"
SIMU=$(curl -s -b "$TMP/super" -X POST -F "csrf=$T_SUPER" -F "file=@$TMP/pointages.csv" -F "du=2026-09-01" -F "simulation=1" "$BASE/admin/import")
check "import : simulation annoncée" "$(echo "$SIMU" | grep -c 'class="warn"><strong>Simulation')" 1
check "import : pointages non rattachés listés" "$(echo "$SIMU" | grep -c "inconnu@$DOM")" 1
check "import : simulation n'écrit rien" "$(sqlcount "SELECT COUNT(*) FROM activities WHERE source_id = 9007;")" 0
check "import : fichier sans les bonnes colonnes → refus" "$(printf 'a,b\n1,2\n' > "$TMP/faux.csv"; code super -X POST -F "csrf=$T_SUPER" -F "file=@$TMP/faux.csv" -F "du=2026-09-01" "$BASE/admin/import")" 422
REEL=$(curl -s -b "$TMP/super" -X POST -F "csrf=$T_SUPER" -F "file=@$TMP/pointages.csv" -F "du=2026-09-01" "$BASE/admin/import")
check "import : effectué" "$(echo "$REEL" | grep -c 'Import effectué')" 1
check "import : feuille créée et clôturée" "$(sqlcount "SELECT COUNT(*) FROM activities WHERE source_id = 9007 AND closed_at IS NOT NULL;")" 1
check "import : présent depuis le pointage" "$(sqlcount "SELECT t.state FROM attendances t JOIN activities a ON a.id = t.activity_id WHERE a.source_id = 9007 AND t.student_email = '$ETU';")" present
check "import : visio = présent avec commentaire" "$(sqlcount "SELECT CONCAT(t.state, ' | ', t.comment) FROM attendances t JOIN activities a ON a.id = t.activity_id WHERE a.source_id = 9007 AND t.student_email = '$ETU2';")" "present | Visio (acceptée) — Départ anticipé — Connexion depuis l'entreprise"
check "import : attendu sans pointage = absent" "$(sqlcount "SELECT COUNT(*) FROM attendances t JOIN activities a ON a.id = t.activity_id WHERE a.source_id = 9007 AND t.state = 'absence_injustifiee' AND t.origin = 'import';")" 2
check "import : cours jamais pointé non reconstruit" "$(sqlcount "SELECT COUNT(*) FROM activities WHERE source_id = 9008;")" 0
contains "import : origine affichée sur la feuille" super "$BASE/admin/activites/seance/9007" "ancien pointage"
contains "import : historique de la feuille" super "$BASE/admin/activites/seance/9007" "Importée de l"
contains "import : visible dans l'historique de l'étudiante" etu "$BASE/historique" "Test import pointé"
REEL2=$(curl -s -b "$TMP/super" -X POST -F "csrf=$T_SUPER" -F "file=@$TMP/pointages.csv" -F "du=2026-09-01" "$BASE/admin/import")
check "import : relancé, rien en double" "$(sqlcount "SELECT COUNT(*) FROM attendances t JOIN activities a ON a.id = t.activity_id WHERE a.source_id = 9007;")" 4
check "import : relancé, feuille signalée comme déjà présente" "$(echo "$REEL2" | grep -c 'Import effectué : 0 feuille')" 1

echo "== Superadmin : suppressions"
LIGNE=$(page super "$BASE/admin/activites/seance/9001" | grep -o 'action="/admin/lignes/[0-9]*/supprimer"' | head -1 | grep -o '[0-9]*')
check "admin ne peut pas supprimer une ligne" "$(code adm -X POST -d "csrf=$T_ADM" "$BASE/admin/lignes/$LIGNE/supprimer")" 403
check "superadmin supprime la ligne" "$(code super -X POST -d "csrf=$T_SUPER" "$BASE/admin/lignes/$LIGNE/supprimer")" 303
contains "ligne invisible pour l'étudiant" etu "$BASE/historique" "Test ponctuel" no
contains "ligne invisible pour l'admin" adm "$BASE/admin/activites/seance/9001" "name=\"email\" value=\"$ETU\"" no
contains "ligne visible (barrée) pour le superadmin" super "$BASE/admin/activites/seance/9001?supprimes=1" "supprimée le"
check "restauration" "$(code super -X POST -d "csrf=$T_SUPER" "$BASE/admin/lignes/$LIGNE/restaurer")" 303
contains "ligne de nouveau visible" etu "$BASE/historique" "Test ponctuel"
check "superadmin supprime une feuille pas encore commencée" "$(code super -X POST -d "csrf=$T_SUPER" "$BASE/admin/activites/seance/9006/supprimer")" 303
scan etu >/dev/null
check "déclaration sur une feuille supprimée → refus" "$(declare_ etu "$T_ETU" seance:9006)" 410
check "feuille supprimée invisible pour l'admin" "$(code adm "$BASE/admin/activites/seance/9006")" 404
check "… visible pour le superadmin" "$(code super "$BASE/admin/activites/seance/9006")" 200
check "admin ne peut pas supprimer une pièce jointe" "$(code adm -X POST -d "csrf=$T_ADM" "$BASE/admin/pieces/$PIECE/supprimer")" 403
check "superadmin supprime définitivement la pièce jointe" "$(code super -X POST -d "csrf=$T_SUPER" "$BASE/admin/pieces/$PIECE/supprimer")" 303
check "pièce jointe introuvable, même pour le superadmin" "$(code super "$BASE/admin/pieces/$PIECE")" 404
check "fichier effacé de la base" "$(echo "SELECT COUNT(*) FROM attachments WHERE id = $PIECE;" | $PRESENCE_SQL -N 2>/dev/null)" 0
contains "trace de la suppression conservée" super "$BASE/admin/activites/seance/9003" "supprimée définitivement"

echo "== Retrait d'un admin, déconnexion"
check "retrait de l'admin" "$(code super -X POST -d "csrf=$T_SUPER&email=$ADM" "$BASE/admin/admins/remove")" 303
check "l'ancien admin perd l'accès" "$(code adm "$BASE/admin/activites")" 403
check "déconnexion" "$(code etu -X POST -d "csrf=$T_ETU" "$BASE/logout")" 303
check "session fermée" "$(code etu "$BASE/historique")" 303

rm -rf "$TMP"
[ $FAIL = 0 ] && echo "TOUT EST OK" || { echo "ÉCHECS"; exit 1; }
