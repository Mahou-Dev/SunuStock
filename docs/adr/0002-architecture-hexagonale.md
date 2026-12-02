# ADR-0002 : Architecture hexagonale (Ports & Adapters) et workspace Cargo

- **Statut** : Accepté
- **Date** : 2026-12-02
- **Décideurs** : Architecte, DBA, Product Owner (SunuStock)

---

## Contexte

SunuStock porte des règles métier critiques (CUMP, FEFO, stock jamais négatif, transitions de bons de commande, plafonds de remise, idempotence Wave) qui doivent être :
- **Testables unitairement sans base de données ni serveur HTTP** afin d'atteindre aisément et durablement une couverture ≥ 60 %.
- **Indépendantes des fournisseurs externes** : Wave Sandbox doit pouvoir être remplacé ultérieurement par Wave Production, et les adaptateurs Email/SMS (SMTP, Orange SMS, Twilio, mock local) doivent être interchangeables sans toucher au cœur métier.
- **Partagées entre plusieurs points d'entrée** : API HTTP (`sunustock-api`), tâches planifiées (`sunustock-worker`), et contrats consommés par le frontend (`sunustock-shared`).

## Décision

Structurer le dépôt en **workspace Cargo multi-crates** matérialisant physiquement les frontières de l'architecture hexagonale (le compilateur Rust interdit ainsi toute violation de dépendance) :

```text
  [sunustock-api]    [sunustock-worker]       (Adaptateurs entrants)
         \                  /
          v                v
      [sunustock-application]                 (Cas d'usage / Orchestration)
                 |
                 v
        [sunustock-domain]                    (Cœur métier pur : 0 dépendance infra)
                 ^
                 | (implémente les traits/ports)
     [sunustock-infrastructure]               (Adaptateurs sortants : SQLx, Wave, SMTP/SMS, JWT)

  [sunustock-shared]                          (DTOs sérialisables natif + WASM)
```

1. **`sunustock-domain`** : entités, agrégats, objets-valeurs (`Money`, `Barcode`, `Quantity`), erreurs métier typées et **ports sortants** (traits `ProductRepository`, `StockRepository`, `PurchaseOrderRepository`, `WavePaymentGateway`, `NotificationSender`, `Clock`, `UnitOfWork`). Aucune dépendance à `axum`, `sqlx`, `reqwest` ou `tokio`.
2. **`sunustock-application`** : cas d'usage (`CreateSaleUseCase`, `ReceivePurchaseOrderUseCase`, `TransferStockUseCase`, `InitiateWavePaymentUseCase`, etc.), contrôle des politiques RBAC métier et orchestration transactionnelle via les ports.
3. **`sunustock-infrastructure`** : implémentations concrètes PostgreSQL/SQLx, client HTTP Wave Sandbox, adaptateurs Email/SMS, hachage Argon2id, génération/vérification JWT, chargement typé de la configuration et logging JSON.
4. **`sunustock-api`** : serveur Axum, routage HTTP, extraction/validation DTOs, OpenAPI (`utoipa`), composition root (injection de dépendances). Expose un `lib.rs` permettant des tests d'intégration rapides via `tower::ServiceExt::oneshot`.
5. **`sunustock-worker`** : binaire dédié exécutant les crons (péremption J-30/J-7) et le dépilement de la file d'alertes (`alert_notifications`).
6. **`sunustock-shared`** : contrats de requêtes/réponses JSON compilables en `wasm32-unknown-unknown` (feature `openapi` optionnelle pour ne pas embarquer `utoipa` dans le bundle WASM).

## Alternatives écartées

1. **Architecture en couches classique dans un seul crate (`handlers → services → sqlx`)** :
   - *Écartée* : favorise le couplage fort entre types SQLx, réponses Axum et règles métier ; rend les tests métier lents (dépendants de PostgreSQL) et complique le remplacement des adaptateurs Wave/SMS.
2. **Microservices séparés (Catalogue, Stock, Paiements, Alertes)** :
   - *Écartée* : sur-ingénierie inadaptée à un commerce mono-tenant et à une équipe P0 ; détruit les transactions ACID locales indispensables entre vente, décrément FEFO, mouvement et outbox d'alertes, tout en multipliant le coût DevOps.

## Conséquences

### Positives
- **Frontières imposées par Cargo** : impossible d'importer `sqlx` ou `axum` dans `sunustock-domain`.
- **Testabilité exemplaire** : 100 % des invariants (`RG-01` à `RG-22`) se testent en millisecondes avec des doublures (*fakes/mocks*) en mémoire, complétés par des tests d'intégration SQLx/Axum sur les flux critiques.
- **Évolutivité fluide** : le passage de Wave Sandbox à Wave Production ou l'ajout d'un fournisseur SMS local se résume à un nouvel adaptateur dans `sunustock-infrastructure`.

### Négatives et mitigations
- **Conversion de types (mapping)** entre DTOs (`shared`), entités (`domain`) et enregistrements SQL (`infrastructure`) → *Mitigation* : implémentations `From`/`TryFrom` concises et centralisées par module.
- **Gestion des transactions à travers les ports** → *Mitigation* : abstraction explicite `TransactionManager` / `UnitOfWork` (ou méthodes repository atomiques dédiées aux opérations critiques comme `record_sale_tx` et `transfer_stock_tx`) afin d'éviter la fuite de `sqlx::Transaction` dans le domaine.
