# ADR-0004 : Gestion de la concurrence stock, intégrité FEFO et atomicité PostgreSQL

- **Statut** : Accepté
- **Date** : 2026-12-02
- **Décideurs** : DBA, Architecte (SunuStock)

---

## Contexte

Plusieurs caisses (vendeurs) et le gestionnaire de stock peuvent agir **simultanément** sur le même produit dans un même dépôt (ex. deux ventes comptoir au même instant sur les 3 derniers sacs de ciment, ou une vente concurrente à un transfert inter-dépôts / une réception fournisseur).  
Sans stratégie stricte de contrôle de concurrence, le système s'expose à :
- des **races conditions** (*lost updates*) violant l'invariant fondamental **« stock jamais négatif » (`RG-06`)** ;
- des **double-allocations FEFO** sur le même lot proche de péremption (`RG-09`) ;
- des **deadlocks** PostgreSQL lors de paniers multi-produits ou transferts croisés ;
- des **doubles décréments** causés par des rejeux réseau en contexte de connexion instable (`RG-21`).

## Décision

Combiner **5 mécanismes complémentaires** au niveau applicatif et PostgreSQL (niveau d'isolation `READ COMMITTED` avec verrouillage pessimiste explicite) :

1. **Verrouillage pessimiste ligne par ligne sur `stock_levels` (`SELECT ... FOR UPDATE`)** :
   - Toute transaction modifiant le stock (vente, réception, casse/vol, inventaire, transfert, retour) acquiert un verrou exclusif sur les lignes `stock_levels` concernées avant de calculer l'allocation FEFO et le nouveau solde.
   - Pour les ventes FEFO (`is_perishable = true`), la requête verrouille directement les lots éligibles dans l'ordre exact :
     ```sql
     SELECT sl.id, sl.quantity, pb.expiry_date
     FROM stock_levels sl
     LEFT JOIN product_batches pb ON pb.id = sl.batch_id
     WHERE sl.product_id = $1
       AND sl.warehouse_id = $2
       AND sl.quantity > 0
       AND (pb.expiry_date IS NULL OR pb.expiry_date >= CURRENT_DATE)
     ORDER BY pb.expiry_date ASC NULLS LAST, sl.id ASC
     FOR UPDATE OF sl;
     ```
2. **Ordre global canonique de verrouillage anti-deadlock (toutes transactions stock, transferts, inventaires & approvisionnement)** :
   - Chaque transaction stock démarre avec `SET LOCAL lock_timeout = '5s'` afin d'éviter tout blocage silencieux.
   - Toute transaction multi-tables ou multi-lignes doit impérativement acquérir ses verrous dans cet ordre global unique (jamais inversé) :
     1. `idempotency_keys` (`pg_advisory_xact_lock(hashtext('idem:' || scope || ':' || key))`) — si un en-tête `Idempotency-Key` est présent (`POST /stock/sales`, `POST /stock/outputs`), sérialise deux requêtes concurrentes identiques avant toute lecture de stock ;
     2. Document parent (`purchase_orders`, `transfers` ou `inventory_sessions` `WHERE id = $1 FOR NO KEY UPDATE`) — si la transaction porte sur un BC, un transfert ou une session d'inventaire ;
     3. Lignes de document (`purchase_order_lines` / `inventory_count_lines` `ORDER BY product_id ASC, batch_id ASC NULLS FIRST FOR NO KEY UPDATE / FOR UPDATE`) ;
     4. `products` (`WHERE id = ANY($product_ids) ORDER BY id ASC FOR NO KEY UPDATE` lors d'un recalcul CUMP en réception, ou `FOR KEY SHARE` en vente/sortie/ajustement/transfert/inventaire) — `FOR NO KEY UPDATE` sérialise les mises à jour de CUMP tout en restant compatible avec les verrous FK `FOR KEY SHARE` ;
     5. `stock_levels` (`WHERE product_id = ANY($product_ids) AND warehouse_id = ANY($warehouse_ids) ORDER BY product_id ASC, warehouse_id ASC, batch_id ASC NULLS FIRST FOR UPDATE OF sl`) — ordre canonique identique pour les réceptions, ventes, casses/vols, ajustements, inventaires et **transferts croisés `A→B` et `B→A`** (les deux dépôts `[source, destination]` sont triés par UUID avant verrouillage) ;
     6. `domain_events_outbox` (`INSERT` append-only dans la même transaction pour `StockChanged`, `StockBelowThreshold`, `LotNearExpiry`) ;
     7. `audit_log` (verrou consultatif `pg_advisory_xact_lock` déclenché par `trg_audit_log_chain`) — toujours exécuté **en dernier juste avant `COMMIT`**.
   - Les entrées utilisateur (lignes de réception, panier de vente, lignes de transfert, comptages d'inventaire) sont systématiquement triées par `(product_id ASC, batch_id ASC)` avant toute acquisition de verrou. Deux transactions concurrentes (ex. réception et vente sur `[P2, P1]`, ou transferts croisés `A→B` et `B→A` simultanés) acquièrent ainsi chaque verrou dans le même ordre global, éliminant structurellement les deadlocks `40P01`.
   - **Justification pessimiste `SELECT ... FOR UPDATE` vs `UPDATE` conditionnel atomique seul** : un `UPDATE stock_levels SET quantity = quantity - $q WHERE quantity >= $q` suffit sur un produit non périssable mono-ligne, mais ne permet pas de lire, ventiler et décrémenter atomiquement plusieurs lots périssables en **FEFO** (`expiry_date ASC`), ni de calculer un écart d'inventaire cohérent sous contention. Le verrouillage pessimiste ordonné couplé à `CHECK (quantity >= 0)` offre une garantie déterministe sans boucle de retry sur 50–200 ventes concurrentes.
3. **Verrouillage optimiste obligatoire sur les bons de commande (`purchase_orders.version`)** :
   - Les endpoints de mutation d'un BC (`PATCH`, `/validate`, `/cancel`, `/receive`, `/settle`) exigent un champ `expected_version` (`BIGINT >= 1`) vérifié sous verrou `FOR NO KEY UPDATE` avant d'incrémenter `version = version + 1`. Toute double soumission ou édition concurrente reçoit `409 Conflict` sans double crédit de stock.
4. **Filet de sécurité physique en base de données** :
   - Contrainte `CHECK (quantity >= 0)` sur `stock_levels` (`RG-06`) et `UNIQUE NULLS NOT DISTINCT (product_id, warehouse_id, batch_id)` (PostgreSQL 16).
   - Contrainte `CHECK (received_quantity >= 0 AND received_quantity <= ordered_quantity)` sur `purchase_order_lines` (`RG-15`).
   - Triggers `BEFORE UPDATE OR DELETE` sur `stock_movements` et `audit_log` garantissant l'immutabilité absolue (`RG-07`, `RG-24`).
5. **Transactions courtes, Transactional Outbox et Idempotence (`Idempotency-Key`)** :
   - Aucun appel réseau externe (Email, SMS, Wave HTTP) n'est jamais exécuté à l'intérieur d'une transaction tenant des verrous `stock_levels`.
   - Chaque mutation de stock écrit ses événements de domaine (`StockChanged`, `StockBelowThreshold`, `LotNearExpiry`) dans **`domain_events_outbox`** dans la **même transaction ACID** (si la transaction échoue, aucun événement n'est visible) ; ils sont ensuite consommés via `SELECT ... FOR UPDATE SKIP LOCKED` par `sunustock-worker` (P10) pour alimenter `alerts` et `notification_outbox`.
   - Table dédiée `idempotency_keys(scope, idempotency_key, request_hash, status_code, response_body, expires_at)` (TTL 7 jours) couvrant `POST /stock/sales` et `POST /stock/outputs` (en complément de `UNIQUE(idempotency_key)` sur `sales` et `supplier_payments`, `RG-21`) : un rejeu identique retourne la réponse mémorisée sans double mouvement ; un rejeu avec payload différent renvoie `409 Conflict`.

## Alternatives écartées

1. **Verrouillage optimiste pur (`WHERE version = $expected` + boucle de retry)** :
   - *Écartée comme mécanisme principal* : sur les produits à très forte rotation (ex. sacs de ciment ou paracétamol vendus en continu sur 3 caisses), les collisions fréquentes provoquent des taux d'échec/retry élevés et une latence imprévisible. Une colonne `version` est toutefois conservée à des fins d'observabilité et de contrôle d'édition concurrente sur les fiches produits/BC.
2. **Niveau d'isolation `SERIALIZABLE` global sur PostgreSQL** :
   - *Écartée* : impose une gestion généralisée des erreurs `40001 serialization_failure` sur toute l'API et pénalise les lectures analytiques concurrentes. `READ COMMITTED` + `SELECT FOR UPDATE` ciblé offre une garantie équivalente sur le stock avec une contention minimale et prédictible.
3. **Calcul du stock à la volée par `SUM(stock_movements)` sans table de solde** :
   - *Écartée* : impossible de poser un verrou granulaire et une contrainte `CHECK >= 0` sur une vue agrégée, et dégradation linéaire des performances au fil des années d'historique.

## Conséquences

### Positives
- **Garantie mathématique et physique** de `stock >= 0`, de l'ordre FEFO exact et de l'atomicité des transferts inter-dépôts.
- **Zéro deadlock** sur les paniers multi-lignes grâce au tri canonique des verrous.
- **Temps de verrouillage de l'ordre de quelques millisecondes** grâce au pattern Transactional Outbox (pas d'I/O externe sous verrou).

### Négatives et mitigations
- **Sérialisation temporaire** si deux caisses vendent le *même* produit au *même* milliseconde dans le *même* dépôt → *Mitigation* : transactions ultra-courtes (< 15 ms), `lock_timeout` configuré (ex. `3s`) pour éviter tout blocage silencieux et retourner un code `503` réessayable proprement.
- **Discipline stricte requise pour les développeurs** sur le tri avant verrou → *Mitigation* : encapsulation de la logique de tri et verrouillage dans une unique fonction repository testée par des tests de concurrence (`tokio::join!` sur PostgreSQL).
