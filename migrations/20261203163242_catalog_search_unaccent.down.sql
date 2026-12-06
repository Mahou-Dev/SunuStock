-- Rollback Migration 12 : suppression de l'index GIN, de immutable_unaccent et de l'extension unaccent

DROP INDEX IF EXISTS idx_products_search_trgm;
DROP FUNCTION IF EXISTS immutable_unaccent(TEXT);
DROP EXTENSION IF EXISTS unaccent;
