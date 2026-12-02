# ADR-0005 : Stratégie PWA hors-ligne (IndexedDB, synchronisation idempotente et arbitrage de conflits)

- **Statut** : Accepté
- **Date** : 2026-12-02
- **Décideurs** : Architecte, Product Owner, DBA (SunuStock)

---

## Contexte

À Ziguinchor, les commerces font face à des coupures internet ponctuelles (quelques minutes à plusieurs heures) et à une bande passante parfois instable. Un arrêt de la caisse dès la perte de réseau provoquerait le retour immédiat au cahier papier.  
En parallèle, le domaine SunuStock impose un invariant non négociable : **le stock serveur ne doit jamais devenir négatif (`RG-06`)**, et les mouvements doivent rester immuables (`RG-07`).

## Décision

Transformer le frontend **Leptos (WASM)** en **Progressive Web App (PWA)** avec une stratégie hors-ligne pragmatique, ciblée et sûre :

1. **Périmètre hors-ligne strictement borné (MVP)** :
   - **Autorisé hors-ligne** :
     - Consultation du catalogue produits (noms, codes-barres EAN-13, prix TTC, TVA, unités) et dernier état connu du stock du dépôt affecté.
     - Saisie et encaissement de **ventes comptoir au comptant** (avec contrôle local des remises ≤ 10 % pour Vendeur et avertissement visuel si le stock local estimé est insuffisant).
   - **Requiert la connexion (online-only)** :
     - Réceptions de bons de commande, transferts inter-dépôts, règlements Wave, administration utilisateurs/dépôts, exports PDF/Excel serveur et gestion des alertes.
2. **Stockage local & Service Worker** :
   - **Service Worker** : stratégie *Cache-First* pour les assets statiques (HTML, WASM, CSS, icônes) et *Network-First avec fallback cache* pour le catalogue.
   - **IndexedDB** :
     - Store `catalog_cache` : snapshot du catalogue et stock estimé du dépôt, rafraîchi incrémentalement (`updated_since`) dès que la connexion est présente.
     - Store `offline_sales_outbox` : file FIFO des ventes saisies hors-ligne, chacune portant un **`id` UUIDv7**, une **`idempotency_key` UUID**, `sold_at` (horodatage local) et `sync_status` (`Queued`, `Syncing`, `Synced`, `Conflict`).
3. **Synchronisation automatique & idempotente (`POST /api/v1/sales/sync`)** :
   - Au retour de la connectivité (`online` event + ping `/health`), la PWA rafraîchit le JWT si nécessaire, puis dépile `offline_sales_outbox` dans l'ordre chronologique (`sold_at ASC`).
   - Chaque vente est soumise avec sa `idempotency_key` (`RG-21`) : une coupure en plein milieu de la synchronisation ne provoque jamais de double vente.
4. **Arbitrage explicite des conflits de stock (`RG-22`)** :
   - Si le stock serveur (sous verrou `FOR UPDATE` + FEFO) est **suffisant**, la vente est validée normalement (`origin = OfflineSynced`) et retirée de la file locale.
   - Si le stock serveur est **insuffisant** (ex. un autre vendeur a vendu le dernier article ou un lot a expiré entre-temps) :
     - Le serveur **ne force jamais** le stock en négatif (`RG-06`).
     - Le serveur crée un enregistrement **`OfflineSyncConflict`** (`status = PendingArbitration`) contenant le payload complet et la raison exacte, et renvoie un statut `202 / 409 ConflictQueued` à la PWA (pour éviter des retries infinis).
     - Une notification est affichée au **Gestionnaire de stock / Administrateur**, qui arbitre dans l'interface dédiée (`US-STK-08`) : soit corriger le stock physique via un ajustement d'inventaire puis revalider la vente, soit annuler la vente erronée avec motif audité.

## Alternatives écartées

1. **Autoriser le stock négatif temporaire lors de la synchro offline** :
   - *Écartée* : viole frontalement l'invariant métier P0 (« stock jamais négatif »), fausse le calcul du CUMP et masque les vols/écarts d'inventaire au lieu de les révéler.
2. **Réplication bidirectionnelle complète par CRDT / Sync Engine lourd (ElectricSQL, CouchDB/PouchDB)** :
   - *Écartée* : complexité architecturale majeure, incompatibilité avec les règles comptables strictes (FEFO, CUMP, transitions de bons de commande, paiements Wave) et dépassement du budget de 6 sprints.
3. **Application 100 % en ligne sans aucun cache** :
   - *Écartée* : inacceptable opérationnellement pour les commerces de Ziguinchor en cas de coupure réseau ; ne répond pas au besoin de continuité de caisse.

## Conséquences

### Positives
- **Continuité d'activité garantie au comptoir** même pendant une coupure internet.
- **Zéro compromis sur les invariants serveur** : l'autorité financière et matière reste exclusivement dans PostgreSQL.
- **Zéro perte de données** : même en cas de conflit de stock, la vente saisie par le vendeur est conservée et traçable dans `offline_sales_conflicts`.

### Négatives et mitigations
- **Risque de désynchronisation des prix ou lots pendant une longue coupure** → *Mitigation* : affichage visible de l'âge du cache (« Dernière synchro : il y a 25 min ») et conservation du prix capturé au moment de la vente avec contrôle/alerte lors de l'arbitrage si écart de prix constaté.
- **Espace et durée de session hors-ligne** → *Mitigation* : ne mettre en cache que les métadonnées catalogue du dépôt affecté (pas de photos haute résolution lourdes ; miniatures compressées ou lazy-load) et refresh token valide 7 jours (ADR-0003).
- **Horloge locale potentiellement décalée sur un poste client** → *Mitigation* : le serveur enregistre distinctement `sold_at` (client) et `synced_at` (UTC serveur faisant foi pour les clôtures et audits).
