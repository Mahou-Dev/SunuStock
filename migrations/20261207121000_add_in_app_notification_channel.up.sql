-- Migration 16 : Ajout de la valeur 'in_app' à l'enum PostgreSQL `notification_channel`
-- Note (Amendement 1 / SQLx) : SQLx exécute chaque migration dans une transaction ;
-- PostgreSQL interdit d'utiliser une valeur d'enum fraîchement ajoutée dans la même transaction.
-- Cette migration dédiée isole donc uniquement l'instruction `ALTER TYPE ... ADD VALUE`.

ALTER TYPE notification_channel ADD VALUE IF NOT EXISTS 'in_app';
