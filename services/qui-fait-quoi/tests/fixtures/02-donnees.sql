-- Données FICTIVES couvrant les cas de la spec (personnes, emails et numéros inventés).
-- Les dates sont en UTC (comme les TIMESTAMP de l'ERP). Paris = UTC+1 en hiver, UTC+2 en été.
SET NAMES utf8mb4;
USE auto;
SET time_zone = '+00:00';

INSERT INTO personnePhysique (id, supprime, nom, prenom, noSecu) VALUES
 (101, NULL, 'MARTIN',   'Alice',  '2990000000001'),  -- A1, initiale
 (102, NULL, 'PETIT',    'Bruno',  '1990000000002'),  -- A1 puis A2, alternant à partir du 15/09
 (103, NULL, 'DURAND',   'Chloé',  '2990000000003'),  -- A2, contrat rompu le 31/10
 (104, NULL, 'LEROY',    'David',  '1990000000004'),  -- A2, contrat SFP
 (105, NULL, 'MÉNARD',   'Emma',   '2990000000005'),  -- A3 promotion 2026, ni initiale ni alternante (nom accentué en latin1)
 (106, NULL, 'SIMON',    'Farid',  '1990000000006'),  -- profil étudiant supprimé
 (107, NULL, 'LAURENT',  'Gaëlle', '2990000000007'),  -- plusieurs emails, contrat supprimé
 (108, NULL, 'MICHEL',   'Hugo',   '1990000000008'),  -- formation terminée en juin
 (109, NULL, 'GARCIA',   'Inès',   '2990000000009'),  -- même email que 110
 (110, NULL, 'GARCIA',   'Ines',   '2990000000010'),
 (111, '2026-01-01 00:00:00', 'ROUX', 'Karim', '1990000000011'),  -- personne supprimée
 (112, NULL, 'FOURNIER', 'Léa',    '2990000000012'),  -- deux profils étudiants actifs
 (120, NULL, 'BERNARD',  'Julien', '1990000000020');  -- intervenant, pas de profil étudiant

INSERT INTO mail (id, idUser, idType, data, supprime) VALUES
 (1, 101, 1, 'alice.martin@normandiewebschool.fr', NULL),
 (2, 102, 1, 'bruno.petit@normandiewebschool.fr', NULL),
 (3, 103, 1, 'chloe.durand@normandiewebschool.fr', NULL),
 (4, 104, 1, 'david.leroy@normandiewebschool.fr', NULL),
 (5, 105, 1, 'emma.menard@normandiewebschool.fr', NULL),
 (6, 106, 1, 'farid.simon@normandiewebschool.fr', NULL),
 (7, 107, 1, 'gaelle.ancienne@normandiewebschool.fr', '2025-01-01 00:00:00'),
 (8, 107, 1, 'gaelle.laurent@normandiewebschool.fr', NULL),
 (9, 107, 3, 'gaelle.perso@normandiewebschool.fr', NULL),  -- type « Personnel » : ignoré
 (10, 108, 1, 'hugo.michel@normandiewebschool.fr', NULL),
 (11, 109, 1, 'garcia@normandiewebschool.fr', NULL),
 (12, 110, 1, 'garcia@normandiewebschool.fr', NULL),
 (13, 120, 1, 'julien.bernard@normandiewebschool.fr', NULL),
 (14, 111, 1, 'karim.roux@normandiewebschool.fr', NULL),
 (15, 112, 1, 'lea.fournier@normandiewebschool.fr', NULL),
 (16, 105, 1, '', NULL);

INSERT INTO profilEtudiant (id, supprime, idPhysique, promo, INE) VALUES
 (1, NULL, 101, 2026, 'INE0001'), (2, NULL, 102, 2025, 'INE0002'), (3, NULL, 103, 2025, 'INE0003'),
 (4, NULL, 104, 2025, 'INE0004'), (5, NULL, 105, 2024, 'INE0005'),
 (6, '2026-01-01 00:00:00', 106, 2026, 'INE0006'),
 (7, NULL, 107, 2026, 'INE0007'), (8, NULL, 108, 2025, 'INE0008'),
 (9, NULL, 109, 2026, 'INE0009'), (10, NULL, 110, 2026, 'INE0010'), (11, NULL, 111, 2026, 'INE0011'),
 (12, NULL, 112, 2026, 'INE0012'), (13, NULL, 112, 2026, 'INE0013');

-- Rentrée 2026 : 1er septembre 00:00 à Paris = 31 août 22:00 UTC.
INSERT INTO profilEtudiantFormationNWS (id, supprime, idEtudiant, dateDepart, dateFin, annee, idSpecialite, idMaison) VALUES
 (1, NULL, 1, '2026-08-31 22:00:00', NULL, 1, 3, 1),
 (2, NULL, 2, '2025-08-31 22:00:00', '2026-08-31 21:59:59', 1, 3, 1),
 (3, NULL, 2, '2026-08-31 22:00:00', NULL, 2, 5, 1),
 (4, NULL, 3, '2026-08-31 22:00:00', NULL, 2, 5, 2),
 (5, NULL, 4, '2026-08-31 22:00:00', NULL, 2, 5, 0),
 (6, NULL, 5, '2026-08-31 22:00:00', NULL, 3, 9, 4),
 (7, NULL, 6, '2026-08-31 22:00:00', NULL, 1, 3, 1),
 (8, NULL, 7, '2026-08-31 22:00:00', NULL, 1, 3, 3),
 (9, NULL, 8, '2025-08-31 22:00:00', '2026-06-30 21:59:59', 1, 3, 1),
 (10, NULL, 9, '2026-08-31 22:00:00', NULL, 1, 3, 1),
 (11, NULL, 10, '2026-08-31 22:00:00', NULL, 1, 3, 1),
 (12, NULL, 11, '2026-08-31 22:00:00', NULL, 1, 3, 1),
 (13, NULL, 12, '2026-08-31 22:00:00', NULL, 1, 3, 1),
 (14, NULL, 13, '2026-08-31 22:00:00', NULL, 1, 3, 1),
 (15, '2026-09-02 00:00:00', 1, '2026-08-31 22:00:00', NULL, 3, 9, 4);  -- formation supprimée

INSERT INTO profilEtudiantAlternants (id, supprime, idEtudiant, dateDepart, dateFin, dateRuptureContrat, SFP, noDossier) VALUES
 (1, NULL, 2, '2026-09-14 22:00:00', NULL, NULL, 0, 'DOSSIER-SECRET-1'),
 (2, NULL, 3, '2026-08-31 22:00:00', NULL, '2026-10-31 12:00:00', 0, 'DOSSIER-SECRET-2'),
 (3, NULL, 4, '2026-08-31 22:00:00', NULL, NULL, 1, 'DOSSIER-SECRET-3'),
 (4, '2026-09-05 00:00:00', 7, '2026-08-31 22:00:00', NULL, NULL, 0, 'DOSSIER-SECRET-4');

-- queryEtudiant reprend les formes générées par l'ERP ; les colonnes de listes ne servent pas.
INSERT INTO planning_NWS_groupes (id, supprime, notion_id, notion_archived, nom, queryEtudiant) VALUES
 (1, NULL, 'n1', 0, 'A1 - Groupe 1', '(profilEtudiantFormationNWS.annee IN(1) AND profilEtudiantFormationNWS.idMaison IN(1,3,2,4,0) AND profilEtudiantFormationNWS.idSpecialite IN(3))'),
 (2, NULL, 'n2', 0, 'A2 - Alternants', '(profilEtudiantFormationNWS.annee IN(2) AND profilEtudiantFormationNWS.idMaison IN(1,3,2,4,0) AND profilEtudiantFormationNWS.idSpecialite IN(5) AND (profilEtudiantAlternants.id IS NOT NULL AND profilEtudiantAlternants.ERTG=0))'),
 (3, NULL, 'n3', 0, 'A2 - Initiaux', '(profilEtudiantFormationNWS.annee IN(2) AND profilEtudiantFormationNWS.idMaison IN(1,3,2,4,0) AND profilEtudiantFormationNWS.idSpecialite IN(5) AND (profilEtudiantInitiaux.id IS NOT NULL))'),
 (4, NULL, 'n4', 0, 'A2 - ERTG', '(profilEtudiantFormationNWS.annee IN(2) AND profilEtudiantFormationNWS.idMaison IN(1,3,2,4,0) AND profilEtudiantFormationNWS.idSpecialite IN(5) AND (profilEtudiantAlternants.id IS NOT NULL AND profilEtudiantAlternants.ERTG=1))'),
 (5, NULL, 'n5', 0, 'Externes', NULL),
 (6, NULL, 'n6', 0, 'Groupe cassé', '(profilEtudiantFormationNWS.annee IN(1) AND profilEtudiantFormationNWS.couleur=''bleu'')'),
 (7, NULL, 'n7', 0, 'A3 - 2026', '(profilEtudiantFormationNWS.dateDepart>="2026-06-01 00:00:00" AND profilEtudiantFormationNWS.dateDepart<"2027-09-01 00:00:00" AND profilEtudiantFormationNWS.dateFin IS NULL AND profilEtudiantFormationNWS.annee IN(3) AND profilEtudiantFormationNWS.idSpecialite IN(9) AND profilEtudiantFormationNWS.idSite=1)'),
 (8, NULL, 'n8', 1, 'A1 archivé', '(profilEtudiantFormationNWS.annee IN(1) AND profilEtudiantFormationNWS.idMaison IN(1,3,2,4,0) AND profilEtudiantFormationNWS.idSpecialite IN(3))'),
 (9, '2026-01-01 00:00:00', 'n9', 0, 'A1 supprimé', '(profilEtudiantFormationNWS.annee IN(1) AND profilEtudiantFormationNWS.idMaison IN(1,3,2,4,0) AND profilEtudiantFormationNWS.idSpecialite IN(3))'),
 (10, NULL, 'n10', 0, 'Intervenant·e.s', '(profilEtudiantFormationNWS.annee IN() AND profilEtudiantFormationNWS.idMaison IN() AND profilEtudiantFormationNWS.idSpecialite IN())'),
 (11, NULL, 'n11', 0, 'A3 - 2025', '(profilEtudiantFormationNWS.dateDepart>="2025-06-01 00:00:00" AND profilEtudiantFormationNWS.dateDepart<"2026-09-01 00:00:00" AND profilEtudiantFormationNWS.dateFin IS NULL AND profilEtudiantFormationNWS.annee IN(3) AND profilEtudiantFormationNWS.idSpecialite IN(9) AND profilEtudiantFormationNWS.idSite=1)');

INSERT INTO profilEtudiantInitiaux (id, supprime, idEtudiant, dateDepart, dateFin, CoutFormation) VALUES
 (1, NULL, 1, '2026-08-31 22:00:00', NULL, 7000),
 (2, NULL, 2, '2025-08-31 22:00:00', '2026-09-14 21:59:59', 7000),  -- Bruno, avant son contrat
 (3, NULL, 3, '2026-10-31 23:00:00', NULL, 7000),                   -- Chloé, après la rupture
 (4, '2026-09-02 00:00:00', 4, '2026-08-31 22:00:00', NULL, 7000),  -- David : inscription supprimée
 (5, NULL, 7, '2026-08-31 22:00:00', NULL, 7000),
 (6, NULL, 9, '2026-08-31 22:00:00', NULL, 7000),
 (7, NULL, 10, '2026-08-31 22:00:00', NULL, 7000),
 (8, NULL, 12, '2026-08-31 22:00:00', NULL, 7000),
 (9, NULL, 13, '2026-08-31 22:00:00', NULL, 7000);

INSERT INTO planning_NWS_sceances (id, supprime, notion_id, notion_archived, listIdIntervenants, idSite, idType, listIdGroupes, dateStart, dateEnd, libelleAgenda, listIdSalles, UE, module) VALUES
 (1001, NULL, 's1', 0, '7', 1, 3, '1', '2026-11-23 08:00:00', '2026-11-23 11:30:00', 'Rust avancé', '3,4', 'UE1', 'Programmation'),
 (1002, NULL, 's2', 0, '8', 1, 3, '2,3', '2026-11-24 13:00:00', '2026-11-24 16:00:00', 'Gestion de projet', '5', NULL, ''),
 (1003, NULL, 's3', 0, '', 1, 4, '7', '2026-11-25 08:00:00', '2026-11-25 11:00:00', 'Soutenance A3', '', NULL, NULL),
 (1004, NULL, 's4', 1, '', 1, 3, '1', '2026-11-23 13:00:00', '2026-11-23 15:00:00', 'Séance archivée', '', NULL, NULL),
 (1005, '2026-11-01 00:00:00', 's5', 0, '', 1, 3, '1', '2026-11-23 14:00:00', '2026-11-23 16:00:00', 'Séance supprimée', '', NULL, NULL),
 (1006, NULL, 's6', 0, '', 1, 5, '', '2026-11-26 08:00:00', '2026-11-26 10:00:00', 'Conférence sans groupe', '', NULL, NULL),
 (1007, NULL, 's7', 0, '', 1, 3, '3', '2026-09-10 08:00:00', '2026-09-10 10:00:00', 'Rentrée A2 initiaux', '', NULL, NULL),
 (1008, NULL, 's8', 0, '', 1, 3, '3', '2026-09-21 08:00:00', '2026-09-21 10:00:00', 'A2 initiaux (21/09)', '', NULL, NULL),
 (1009, NULL, 's9', 0, '', 1, 3, '2', '2026-09-21 13:00:00', '2026-09-21 15:00:00', 'A2 alternants (21/09)', '', NULL, NULL),
 (1010, NULL, 's10', 0, '', 1, 3, '1', '2026-11-23 23:30:00', '2026-11-24 01:00:00', 'Hackathon de nuit', '', NULL, NULL),
 (1011, NULL, 's11', 0, '', 1, 3, '1', '2026-11-20 08:00:00', '2026-11-23 12:00:00', 'Séminaire (3 jours)', '', NULL, NULL),
 (1012, NULL, 's12', 0, '', 1, 3, '2', '2026-10-30 08:00:00', '2026-10-30 10:00:00', 'A2 alternants (30/10)', '', NULL, NULL),
 (1013, NULL, 's13', 0, '', 1, 3, '2', '2026-11-02 08:00:00', '2026-11-02 10:00:00', 'A2 alternants (02/11)', '', NULL, NULL),
 (1014, NULL, 's14', 0, '', 1, 3, '3', '2026-11-02 13:00:00', '2026-11-02 15:00:00', 'A2 initiaux (02/11)', '', NULL, NULL),
 (1015, NULL, 's15', 0, '', 1, 3, '4,5,6,10', '2026-11-24 15:00:00', '2026-11-24 16:00:00', 'Groupes vides', '', NULL, NULL),
 (1016, NULL, 's16', 0, '', 1, 3, '11', '2026-11-25 13:00:00', '2026-11-25 15:00:00', 'A3 promotion 2025', '', NULL, NULL),
 (1017, NULL, 's17', 0, '', 1, 3, '', '2026-11-26 14:00:00', NULL, 'Séance sans heure de fin', '', NULL, NULL);

INSERT INTO planning_NWS_prestations (id, supprime, listIdIntervenants, idType, listIdGroupes, dateStart, duree, libelle, type) VALUES
 (2001, NULL, '9', 2, '1,7', '2026-11-27 09:00:00', 0, 'Jury de fin de module', 'Formation'),
 (2002, '2026-11-01 00:00:00', '', 2, '1', '2026-11-27 09:00:00', 0, 'Prestation supprimée', 'Formation'),
 (2003, NULL, '', 2, '', '2026-11-27 10:00:00', 0, 'Prestation sans groupe', '');
