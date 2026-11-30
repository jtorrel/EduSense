-- Rattachement d'un ticket à une activité du planning (via le service qui-fait-quoi).
-- Les colonnes sont facultatives : les tickets créés avant cette version n'ont pas d'activité.
-- Libellé, module et horaires sont une copie au moment de la création : le ticket reste lisible
-- même si l'activité change ou disparaît ensuite du planning.

ALTER TABLE tickets
  ADD COLUMN activity_source VARCHAR(16) NULL DEFAULT NULL AFTER ticket_date,   -- seance | prestation
  ADD COLUMN activity_id     INT NULL DEFAULT NULL AFTER activity_source,
  ADD COLUMN activity_label  VARCHAR(255) NULL DEFAULT NULL AFTER activity_id,
  ADD COLUMN activity_module VARCHAR(255) NULL DEFAULT NULL AFTER activity_label,
  ADD COLUMN activity_start  TIMESTAMP NULL DEFAULT NULL AFTER activity_module,
  ADD COLUMN activity_end    TIMESTAMP NULL DEFAULT NULL AFTER activity_start,
  ADD KEY idx_tickets_activity (author_email, activity_source, activity_id);
