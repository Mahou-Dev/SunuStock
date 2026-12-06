-- Migration 12 : Recherche plein texte insensible aux accents & tolérante aux fautes (K2 / US-CAT-04)
-- Référence : docs/domain-model.md, amendement K2

CREATE EXTENSION IF NOT EXISTS unaccent;

-- Wrapper IMMUTABLE appelant explicitement le dictionnaire qualifié `public.unaccent`
CREATE OR REPLACE FUNCTION immutable_unaccent(p_text TEXT)
RETURNS TEXT
LANGUAGE sql
IMMUTABLE
PARALLEL SAFE
STRICT
AS $$
    SELECT public.unaccent('public.unaccent'::regdictionary, p_text);
$$;

-- Index GIN trigramme sur l'expression canonique strictement identique aux requêtes de recherche
CREATE INDEX idx_products_search_trgm
    ON products
    USING gin (immutable_unaccent(lower(name || ' ' || sku)) gin_trgm_ops);
