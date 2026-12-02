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

1. **Verrouillage pessimiste ligne par ligne (`SELECT ... FOR UPDATE`) sur `stock_batches`** :
   - Toute transaction modifiant le stock (vente, réception, casse/vol, inventaire, transfert, retour) acquiert un verrou exclusif sur les lignes `stock_batches` concernées avant de calculer l'allocation FEFO et le nouveau solde.
   - Pour les ventes FEFO (`is_perishable = true`), la requête verrouille directement les lots éligibles dans l'ordre exact :
     ```sql
     SELECT id, available_qty, expiry_date
     FROM stock_batches
     WHERE product_id = $1
       AND warehouse_id = $2
       AND available_qty > 0
       AND (expiry_date IS NULL OR expiry_date >= CURRENT_DATE)
     ORDER BY expiry_date ASC NULLS LAST, id ASC
     FOR UPDATE;
     ```
2. **Ordre canonique déterministe anti-deadlock** :
   - Avant d'acquérir les verrous dans une vente multi-lignes ou un transfert multi-produits/inter-dépôts, l'application trie systématiquement les cibles par `(warehouse_id ASC, product_id ASC, batch_id ASC)`.
   - Deux transactions concurrentes demandent toujours leurs verrous dans le même ordre global, éliminant structurellement les interblocages circulaires.
3. **Filet de sécurité physique en base de données** :
   - Contrainte `CHECK (available_qty >= 0)` sur `stock_batches` : même en cas de bug applicatif, PostgreSQL refuse physiquement tout solde négatif.
   - Triggers `BEFORE UPDATE OR DELETE` sur `stock_movements` et `audit_logs` garantissant l'immutabilité absolue (`RG-07`).
4. **Transactions courtes et Outbox pour les effets de bord** :
   - Aucun appel réseau externe (Email, SMS, Wave HTTP) n'est jamais exécuté à l'intérieur d'une transaction tenant des verrous `stock_batches`.
   - Les alertes de seuil (`LowStock`) sont insérées dans `alert_notifications` (modèle **Transactional Outbox**) dans la même transaction que la vente, puis consommées en parallèle par `sunustock-worker` via `SELECT ... FOR UPDATE SKIP LOCKED`.
5. **Clé d'idempotence obligatoire (`idempotency_key`)** :
   - Contrainte `UNIQUE(idempotency_key)` sur `sales` et `supplier_payments` (`RG-21`) empêchant tout double décrément lors d'un retry HTTP ou d'une resynchronisation PWA.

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
