-- Base de test : sous-ensemble du schéma de l'ERP « auto » (structure réelle, colonnes utiles
-- au service + quelques colonnes sensibles NON autorisées, pour vérifier les droits par colonne).
-- Aucune donnée réelle : les données sont dans 02-donnees.sql (fictives).

CREATE DATABASE IF NOT EXISTS auto CHARACTER SET utf8;
USE auto;
SET time_zone = '+00:00';

CREATE TABLE mail (
  id int(11) NOT NULL AUTO_INCREMENT,
  modification timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  creation timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP,
  supprime timestamp NULL DEFAULT NULL,
  idUser int(11) NOT NULL DEFAULT '-1',
  idAlias int(11) NOT NULL DEFAULT '-1',
  idType int(11) NOT NULL DEFAULT '-1',
  data char(255) CHARACTER SET latin1 NOT NULL DEFAULT '',
  PRIMARY KEY (id), KEY idUser (idUser), KEY data (data)
) ENGINE=InnoDB DEFAULT CHARSET=utf8;

CREATE TABLE personnePhysique (
  id int(11) NOT NULL AUTO_INCREMENT,
  supprime timestamp NULL DEFAULT NULL,
  nom char(32) CHARACTER SET latin1 NOT NULL DEFAULT '',
  prenom char(32) NOT NULL DEFAULT '',
  noSecu char(32) CHARACTER SET latin1 NOT NULL DEFAULT '',
  dateDeNaissance date DEFAULT NULL,
  adresse char(255) CHARACTER SET latin1 NOT NULL DEFAULT '',
  PRIMARY KEY (id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8;

CREATE TABLE profilEtudiant (
  id int(11) NOT NULL AUTO_INCREMENT,
  supprime timestamp NULL DEFAULT NULL,
  idPhysique int(11) NOT NULL DEFAULT '-1',
  promo int(11) NOT NULL DEFAULT '0',
  dateDepart timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP,
  dateFin timestamp NULL DEFAULT NULL,
  INE char(32) CHARACTER SET latin1 NOT NULL DEFAULT '',
  file_RIB char(128) DEFAULT NULL,
  PRIMARY KEY (id), KEY idPhysique (idPhysique)
) ENGINE=InnoDB DEFAULT CHARSET=utf8;

CREATE TABLE profilEtudiantFormationNWS (
  id int(11) NOT NULL AUTO_INCREMENT,
  supprime timestamp NULL DEFAULT NULL,
  idEtudiant int(11) NOT NULL DEFAULT '0',
  dateDepart timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP,
  dateFin timestamp NULL DEFAULT NULL,
  annee int(11) NOT NULL DEFAULT '0',
  idSpecialite int(11) NOT NULL DEFAULT '0',
  idSite int(11) NOT NULL DEFAULT '1',
  idMaison int(11) NOT NULL DEFAULT '0',
  file_Convention char(128) DEFAULT NULL,
  PRIMARY KEY (id), KEY idEtudiant (idEtudiant)
) ENGINE=InnoDB DEFAULT CHARSET=utf8;

CREATE TABLE profilEtudiantAlternants (
  id int(11) NOT NULL AUTO_INCREMENT,
  supprime timestamp NULL DEFAULT NULL,
  idEtudiant int(11) NOT NULL DEFAULT '0',
  dateDepart timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP,
  dateFin timestamp NULL DEFAULT NULL,
  ERTG int(11) NOT NULL DEFAULT '0',
  SFP int(11) NOT NULL DEFAULT '0',
  noDossier char(64) NOT NULL DEFAULT '',
  montantTotalConvention int(11) NOT NULL DEFAULT '0',
  dateRuptureContrat timestamp NULL DEFAULT NULL,
  PRIMARY KEY (id), KEY idPhysique (idEtudiant)
) ENGINE=InnoDB DEFAULT CHARSET=utf8;

CREATE TABLE profilEtudiantInitiaux (
  id int(11) NOT NULL AUTO_INCREMENT,
  supprime timestamp NULL DEFAULT NULL,
  idEtudiant int(11) NOT NULL DEFAULT '0',
  dateDepart timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP,
  dateFin timestamp NULL DEFAULT NULL,
  CoutFormation int(11) NOT NULL DEFAULT '0' COMMENT 'TTC',
  PRIMARY KEY (id), KEY idEtudiant (idEtudiant)
) ENGINE=InnoDB DEFAULT CHARSET=utf8;

CREATE TABLE planning_NWS_groupes (
  id int(11) NOT NULL AUTO_INCREMENT,
  supprime timestamp NULL DEFAULT NULL,
  notion_id char(64) CHARACTER SET latin1 NOT NULL,
  notion_archived int(11) NOT NULL DEFAULT '0',
  nom char(255) NOT NULL DEFAULT '',
  mailGroup char(255) NOT NULL DEFAULT '',
  queryEtudiant text,
  listAnnee char(32) NOT NULL DEFAULT '',
  idSite int(11) NOT NULL DEFAULT '1',
  listStatus char(128) NOT NULL DEFAULT '',
  listIdSpecialite char(32) NOT NULL DEFAULT '',
  listIdMaison char(32) NOT NULL DEFAULT '',
  PRIMARY KEY (id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8;

CREATE TABLE planning_NWS_sceances (
  id int(11) NOT NULL AUTO_INCREMENT,
  supprime timestamp NULL DEFAULT NULL,
  origine int(11) NOT NULL DEFAULT '0',
  notion_id char(64) CHARACTER SET latin1 NOT NULL,
  notion_archived int(11) NOT NULL DEFAULT '0',
  listIdIntervenants char(255) NOT NULL DEFAULT '',
  idSite int(11) NOT NULL DEFAULT '1',
  idType int(11) NOT NULL DEFAULT '0',
  listIdGroupes char(255) NOT NULL DEFAULT '',
  dateStart timestamp NULL DEFAULT NULL,
  dateEnd timestamp NULL DEFAULT NULL,
  libelleAgenda char(255) NOT NULL DEFAULT '',
  infoAgenda char(255) NOT NULL DEFAULT '',
  listIdSalles varchar(370) NOT NULL DEFAULT '',
  aPayer int(11) NOT NULL DEFAULT '0',
  UE text,
  module text,
  infoEcole text,
  PRIMARY KEY (id), KEY dateStart (dateStart)
) ENGINE=InnoDB DEFAULT CHARSET=utf8;

CREATE TABLE planning_NWS_prestations (
  id int(11) NOT NULL AUTO_INCREMENT,
  supprime timestamp NULL DEFAULT NULL,
  listIdIntervenants char(255) NOT NULL DEFAULT '',
  idType int(11) NOT NULL DEFAULT '0',
  listIdGroupes char(255) NOT NULL DEFAULT '',
  dateStart timestamp NULL DEFAULT NULL,
  duree float NOT NULL DEFAULT '0',
  libelle char(255) NOT NULL DEFAULT '',
  tarifUnite int(11) NOT NULL DEFAULT '0',
  type char(16) NOT NULL DEFAULT 'Formation',
  PRIMARY KEY (id), KEY dateStart (dateStart)
) ENGINE=InnoDB DEFAULT CHARSET=utf8;
