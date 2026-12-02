# SunuStock — Diagrammes UML (Mermaid)

Ce dossier regroupe l'ensemble des diagrammes UML du projet **SunuStock**, rédigés en syntaxe Mermaid standard et alignés avec [domain-model.md](../domain-model.md), [user-stories.md](../user-stories.md) et [permissions-matrix.md](../permissions-matrix.md).

## Index des diagrammes

| Fichier | Type UML | Contenu |
| :--- | :--- | :--- |
| [use-cases.md](use-cases.md) | Cas d'utilisation | Vue par rôle (`Administrateur`, `Gestionnaire de stock`, `Vendeur`, `Worker`, `Wave Sandbox`) |
| [class-diagram.md](class-diagram.md) | Diagramme de classes | Agrégats, entités, objets-valeurs (`Money`, `Barcode`, `Quantity`) et relations du domaine |
| [state-diagrams.md](state-diagrams.md) | Diagrammes d'états | Cycles de vie du **Bon de commande** et du **Paiement fournisseur (Wave)** |
| [seq-purchase-order-reception.md](seq-purchase-order-reception.md) | Séquence 1 | Réception totale ou partielle d'un bon de commande (lot, conditionnement, CUMP) |
| [seq-counter-sale-threshold-alert.md](seq-counter-sale-threshold-alert.md) | Séquence 2 | Vente comptoir (FEFO, verrouillage, remise) et déclenchement d'alerte seuil minimum |
| [seq-wave-supplier-payment.md](seq-wave-supplier-payment.md) | Séquence 3 | Règlement fournisseur via Wave Sandbox (initiation, webhook signé, litige, solde BC) |
