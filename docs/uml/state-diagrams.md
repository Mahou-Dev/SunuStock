# SunuStock — Diagrammes d'états (Bon de commande & Paiement fournisseur)

Ces deux machines à états matérialisent les invariants de transitions légales définis dans `RG-14`, `RG-15` et `RG-20` ([domain-model.md](../domain-model.md)). Toute transition absente de ces diagrammes est rejetée par `sunustock-domain` (`409 Conflict` / `422 Unprocessable Entity`).

---

## 1. Cycle de vie du Bon de commande (`PurchaseOrder`)

```mermaid
stateDiagram-v2
    [*] --> Brouillon : Création BC (Gestionnaire / Admin)

    state "Brouillon (Draft)" as Brouillon
    state "Validé (Validated)" as Valide
    state "Partiellement reçu (PartiallyReceived)" as Partiel
    state "Reçu (Received)" as Recu
    state "Soldé (Settled)" as Solde
    state "Annulé (Cancelled)" as Annule

    Brouillon --> Brouillon : Modifier / Ajouter / Supprimer lignes
    Brouillon --> Valide : Valider [lignes >= 1, qté > 0]
    Brouillon --> Annule : Annuler [motif obligatoire]

    Valide --> Partiel : Réception partielle [reliquat > 0] (stock + CUMP)
    Partiel --> Partiel : Réception partielle suivante [reliquat > 0]
    Valide --> Recu : Réception complète en 1 fois [reliquat == 0]
    Partiel --> Recu : Réception finale [reliquat == 0] ou clôture reliquat
    Valide --> Annule : Annuler [0 réception + motif obligatoire]

    Recu --> Solde : Paiement fournisseur passé à payé (atomique RG-20)

    Solde --> [*]
    Annule --> [*]
```

### Garanties métier associées
- **Immutabilité après validation** : dès l'état `Validé`, les quantités commandées et prix d'achat contractuels ne sont plus modifiables.
- **Protection contre l'annulation tardive** : dès qu'au moins une réception partielle a crédité le stock, le BC ne peut plus passer à `Annulé` ; il doit être complété ou clôturé en reliquat vers `Reçu`.

---

## 2. Cycle de vie du Paiement fournisseur Wave Sandbox (`SupplierPayment`)

```mermaid
stateDiagram-v2
    [*] --> EnAttente : Initier règlement Wave [BC == Reçu, idempotency_key]

    state "En attente (en_attente)" as EnAttente
    state "Payé (payé)" as Paye
    state "Litige (litige)" as Litige

    EnAttente --> Paye : Webhook Wave signé OK [BC Reçu -> Soldé]
    EnAttente --> Litige : Échec / timeout Wave ou Litige Admin [motif]

    Litige --> Paye : Résolution litige confirmée [BC Reçu -> Soldé]

    Paye --> [*]
```

### Couplage atomique Paiement ↔ Bon de commande
- Un `SupplierPayment` ne peut être créé que pour un `PurchaseOrder` au statut **`Reçu`**.
- Tant que le paiement est `en_attente` ou `litige`, le bon de commande demeure **`Reçu`**.
- La transition vers **`payé`** (depuis `en_attente` ou `litige`) fait transiter **dans la même transaction PostgreSQL** le bon de commande vers **`Soldé`** et inscrit une trace dans `audit_logs`.
