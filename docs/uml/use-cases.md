# SunuStock — Diagramme des cas d'utilisation par rôle

Ce diagramme synthétise les interactions de chaque acteur avec le système **SunuStock**, regroupées par épopée. L'Administrateur hérite des droits opérationnels du Gestionnaire de stock et du Vendeur (détail exhaustif dans [permissions-matrix.md](../permissions-matrix.md)).

```mermaid
flowchart LR
    %% Acteurs
    V["Vendeur"]
    G["Gestionnaire de stock"]
    A["Administrateur"]
    W["Worker Planifié (Système)"]
    WAVE["Wave Sandbox (Externe)"]

    %% Héritage fonctionnel des rôles
    A -.->|"étend"| G
    G -.->|"étend"| V

    subgraph SunuStock["Système SunuStock"]
        subgraph EP1["Catalogue"]
            UC_SEARCH["Rechercher / Scanner EAN-13"]
            UC_PROD["CRUD Produits, Catégories & Photos"]
        end

        subgraph EP2["Approvisionnement"]
            UC_SUPP["Gérer Fournisseurs"]
            UC_PO["Créer / Valider / Annuler Bon de commande"]
            UC_REC["Réceptionner BC (totale / partielle)"]
        end

        subgraph EP3["Stock & Multi-dépôts"]
            UC_STOCK_VIEW["Consulter stock du dépôt affecté"]
            UC_SALE["Enregistrer vente comptoir (FEFO / Offline)"]
            UC_LOSS["Déclarer casse, vol & inventaire"]
            UC_TRANS["Transférer stock inter-dépôts"]
            UC_RET["Enregistrer retour client & arbitrer conflit offline"]
        end

        subgraph EP4["Alertes"]
            UC_ALR_CFG["Configurer seuils & acquitter alertes"]
            UC_ALR_RUN["Détecter seuils min & péremption J-30 / J-7"]
        end

        subgraph EP5["Analytique & Exports"]
            UC_DASH["Consulter Dashboard (CUMP, CA, Top 10)"]
            UC_EXP["Exporter rapports PDF / Excel"]
        end

        subgraph EP6["Paiements Fournisseurs"]
            UC_PAY_INIT["Initier règlement Wave & gérer litiges"]
            UC_PAY_CB["Traiter webhook Wave (solde BC)"]
        end

        subgraph EP7["Administration & Audit"]
            UC_AUTH["S'authentifier (JWT)"]
            UC_USERS["Gérer Utilisateurs, Rôles & Dépôts"]
            UC_AUDIT["Consulter Journal d'Audit immuable"]
        end
    end

    %% Liaisons Vendeur
    V --> UC_AUTH
    V --> UC_SEARCH
    V --> UC_STOCK_VIEW
    V --> UC_SALE

    %% Liaisons Gestionnaire de stock
    G --> UC_PROD
    G --> UC_SUPP
    G --> UC_PO
    G --> UC_REC
    G --> UC_LOSS
    G --> UC_TRANS
    G --> UC_RET
    G --> UC_ALR_CFG
    G --> UC_DASH
    G --> UC_EXP

    %% Liaisons Administrateur
    A --> UC_PAY_INIT
    A --> UC_USERS
    A --> UC_AUDIT

    %% Liaisons Acteurs Système / Externes
    W --> UC_ALR_RUN
    UC_PAY_INIT --> WAVE
    WAVE --> UC_PAY_CB
```

## Notes d'architecture
- **Cloisonnement dépôt (`RG-23`)** : le `Vendeur` n'opère `UC_STOCK_VIEW` et `UC_SALE` que sur son ou ses dépôts explicitement affectés.
- **Séparation des responsabilités** : l'initiation et l'arbitrage des règlements financiers Wave (`UC_PAY_INIT`), la gestion des comptes/dépôts (`UC_USERS`) et la consultation complète de l'audit anti-fraude (`UC_AUDIT`) sont réservés à l'`Administrateur`.
