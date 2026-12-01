-- Schéma initial — compatible MySQL 5.7+ / 8.
-- Les dates sont stockées en UTC (sqlx force time_zone = '+00:00' à la connexion).
-- DATETIME plutôt que TIMESTAMP pour les dates métier : pas de valeur par défaut implicite en MySQL 5.7.

CREATE TABLE users (
  email        VARCHAR(255) NOT NULL,
  display_name VARCHAR(255) NOT NULL,
  first_login  TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
  last_login   TIMESTAMP NULL DEFAULT NULL,
  PRIMARY KEY (email)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE admins (
  email     VARCHAR(255) NOT NULL,
  added_by  VARCHAR(255) NOT NULL,
  added_at  TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (email)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Copie d'une activité du planning (qui-fait-quoi), créée à la première déclaration ou à la clôture.
CREATE TABLE activities (
  id             INT UNSIGNED NOT NULL AUTO_INCREMENT,
  source         VARCHAR(16) NOT NULL,              -- seance | prestation
  source_id      INT NOT NULL,                      -- identifiant dans l'ERP
  label          VARCHAR(255) NOT NULL,
  module         VARCHAR(255) NULL DEFAULT NULL,
  start_at       DATETIME NOT NULL,
  end_at         DATETIME NOT NULL,
  end_estimated  TINYINT(1) NOT NULL DEFAULT 0,     -- fin estimée par qui-fait-quoi (prestations)
  closed_at      DATETIME NULL DEFAULT NULL,        -- clôture : absences créées, liste figée
  deleted_at     DATETIME NULL DEFAULT NULL,        -- suppression logique (superadmin)
  deleted_by     VARCHAR(255) NULL DEFAULT NULL,
  created_at     TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (id),
  UNIQUE KEY uq_activities_source (source, source_id),
  KEY idx_activities_start (start_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Une ligne de la feuille de présence.
CREATE TABLE attendances (
  id                  INT UNSIGNED NOT NULL AUTO_INCREMENT,
  activity_id         INT UNSIGNED NOT NULL,
  student_email       VARCHAR(255) NOT NULL,
  student_name        VARCHAR(255) NOT NULL,
  student_profile_id  INT NULL DEFAULT NULL,
  state               VARCHAR(24) NOT NULL,         -- present | retard | absence_injustifiee | absence_justifiee
  origin              VARCHAR(16) NOT NULL,         -- declaration | cloture | admin
  declared_at         DATETIME NULL DEFAULT NULL,   -- heure retenue (scan du QR code)
  confirmed_at        DATETIME NULL DEFAULT NULL,   -- heure de la confirmation
  device_id           CHAR(64) NULL DEFAULT NULL,
  comment             TEXT NULL,
  updated_by          VARCHAR(255) NULL DEFAULT NULL,
  created_at          TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updated_at          TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  deleted_at          DATETIME NULL DEFAULT NULL,
  deleted_by          VARCHAR(255) NULL DEFAULT NULL,
  PRIMARY KEY (id),
  UNIQUE KEY uq_attendance_student (activity_id, student_email),
  -- Un appareil ne déclare qu'un seul étudiant par activité.
  UNIQUE KEY uq_attendance_device (activity_id, device_id),
  KEY idx_attendance_email (student_email),
  KEY idx_attendance_device (device_id),
  CONSTRAINT fk_attendance_activity FOREIGN KEY (activity_id) REFERENCES activities (id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Justificatifs, stockés en base (sauvegarde nocturne comprise). Supprimer = effacer la ligne.
CREATE TABLE attachments (
  id             INT UNSIGNED NOT NULL AUTO_INCREMENT,
  attendance_id  INT UNSIGNED NOT NULL,
  filename       VARCHAR(255) NOT NULL,
  mime           VARCHAR(64) NOT NULL,
  size_bytes     INT UNSIGNED NOT NULL,
  sha256         CHAR(64) NOT NULL,
  content        MEDIUMBLOB NOT NULL,
  added_by       VARCHAR(255) NOT NULL,
  added_at       TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (id),
  KEY idx_attachments_attendance (attendance_id),
  CONSTRAINT fk_attachments_attendance FOREIGN KEY (attendance_id) REFERENCES attendances (id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Traces techniques de chaque scan, déclaration et refus. Effacées après 6 mois.
CREATE TABLE declaration_traces (
  id                  BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
  created_at          TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
  student_email       VARCHAR(255) NULL DEFAULT NULL,
  activity_source     VARCHAR(16) NULL DEFAULT NULL,
  activity_source_id  INT NULL DEFAULT NULL,
  outcome             VARCHAR(32) NOT NULL,          -- scan | ok | hors_reseau | code_expire | …
  ip                  VARCHAR(45) NULL DEFAULT NULL,
  user_agent          VARCHAR(255) NULL DEFAULT NULL,
  device_id           CHAR(64) NULL DEFAULT NULL,
  device_new          TINYINT(1) NOT NULL DEFAULT 0, -- appareil inconnu au moment du scan
  code                VARCHAR(16) NULL DEFAULT NULL,
  PRIMARY KEY (id),
  KEY idx_traces_created (created_at),
  KEY idx_traces_email (student_email),
  KEY idx_traces_device (device_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Historique : qui, quand, ancien → nouveau, commentaire.
CREATE TABLE attendance_events (
  id             INT UNSIGNED NOT NULL AUTO_INCREMENT,
  activity_id    INT UNSIGNED NULL DEFAULT NULL,
  attendance_id  INT UNSIGNED NULL DEFAULT NULL,
  actor_email    VARCHAR(255) NOT NULL,
  kind           VARCHAR(32) NOT NULL,
  old_value      TEXT NULL,
  new_value      TEXT NULL,
  comment        TEXT NULL,
  created_at     TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (id),
  KEY idx_events_activity (activity_id),
  KEY idx_events_attendance (attendance_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Date de mise en service : les activités commencées avant n'ont pas de feuille
-- (personne ne pouvait encore se déclarer, la clôture n'y crée donc pas d'absences).
CREATE TABLE service_info (
  id          TINYINT UNSIGNED NOT NULL,
  started_at  DATETIME NOT NULL,
  PRIMARY KEY (id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

INSERT INTO service_info (id, started_at) VALUES (1, UTC_TIMESTAMP());
