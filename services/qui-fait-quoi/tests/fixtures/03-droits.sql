-- Utilisateur de test : mêmes droits par colonne qu'en production (spec § 7), hôte '%' en local.
CREATE USER IF NOT EXISTS 'qfq'@'%' IDENTIFIED BY 'qfq';
GRANT SELECT (id, idUser, idType, data, supprime) ON auto.mail TO 'qfq'@'%';
GRANT SELECT (id, supprime, nom, prenom) ON auto.personnePhysique TO 'qfq'@'%';
GRANT SELECT (id, supprime, idPhysique) ON auto.profilEtudiant TO 'qfq'@'%';
GRANT SELECT (id, supprime, idEtudiant, dateDepart, dateFin, annee, idSpecialite, idMaison, idSite) ON auto.profilEtudiantFormationNWS TO 'qfq'@'%';
GRANT SELECT (id, supprime, idEtudiant, dateDepart, dateFin) ON auto.profilEtudiantInitiaux TO 'qfq'@'%';
GRANT SELECT (id, supprime, idEtudiant, dateDepart, dateFin, dateRuptureContrat) ON auto.profilEtudiantAlternants TO 'qfq'@'%';
GRANT SELECT (id, supprime, notion_archived, nom, queryEtudiant) ON auto.planning_NWS_groupes TO 'qfq'@'%';
GRANT SELECT (id, supprime, notion_archived, dateStart, dateEnd, libelleAgenda, idType, idSite, listIdGroupes, listIdIntervenants, listIdSalles, module, UE) ON auto.planning_NWS_sceances TO 'qfq'@'%';
GRANT SELECT (id, supprime, dateStart, libelle, idType, type, listIdGroupes, listIdIntervenants) ON auto.planning_NWS_prestations TO 'qfq'@'%';
FLUSH PRIVILEGES;
