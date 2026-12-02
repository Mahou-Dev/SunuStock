# ADR-0003 : Authentification JWT (Access/Refresh) et autorisation RBAC multi-dépôts

- **Statut** : Accepté
- **Date** : 2026-12-02
- **Décideurs** : Architecte, Product Owner (SunuStock)

---

## Contexte

SunuStock manipule des données financières sensibles (CUMP, chiffre d'affaires, règlements Wave, déclarations de vol/casse) et doit lutter contre la fraude interne dans des commerces à plusieurs vendeurs et plusieurs dépôts. Les exigences clés sont :
- Trois rôles distincts : **Administrateur**, **Gestionnaire de stock**, **Vendeur**.
- **Cloisonnement par dépôt** pour les vendeurs (`RG-23`).
- **Traçabilité irréfutable** (qui, quoi, quand — `RG-24`).
- Compatibilité avec une **PWA Leptos/WASM** soumise à des coupures réseau intermittentes.

## Décision

1. **Hachage des mots de passe** : `Argon2id` (paramètres recommandés OWASP, sel aléatoire par utilisateur). Aucun mot de passe en clair ni hash faible (MD5/SHA/bcrypt legacy).
2. **Couple Access Token + Refresh Token** :
   - **Access Token (JWT signé HS256 ou EdDSA/RS256 via `jsonwebtoken`)** : durée de vie courte (**15 minutes** en production), contenant uniquement des claims minimaux : `sub` (`user_id`), `role`, `warehouses` (`Vec<WarehouseId>`), `jti`, `iat`, `exp`.
   - **Refresh Token (opaque aléatoire 256 bits, hashé SHA-256 en base `refresh_tokens`)** : durée de vie **7 jours**, transmis en cookie `HttpOnly; Secure; SameSite=Strict` (avec rotation systématique à chaque rafraîchissement et détection de réutilisation entraînant la révocation de toute la famille de tokens).
   - *Adaptation hors-ligne PWA* : tant que l'appareil est hors-ligne, l'utilisateur déjà authentifié peut poursuivre la saisie en file locale ; à la reconnexion, la PWA rafraîchit d'abord l'access token via le refresh token avant de synchroniser les ventes en attente.
3. **RBAC centralisé côté serveur (Défense en profondeur)** :
   - Un extracteur Axum `AuthenticatedUser` valide la signature et l'expiration du JWT à chaque requête protégée.
   - Les autorisations fines (rôle + dépôt affecté + plafond de remise `10 %` pour Vendeur) sont évaluées dans une politique dédiée en couche **Application** (`AuthorizationService`), indépendamment du masquage UI côté Leptos.
   - Pour les actions ultra-sensibles (désactivation utilisateur, changement de rôle, initiation Wave), l'état actif de l'utilisateur (`is_active`) est revérifié en base (évite la fenêtre de grâce de 15 min après révocation d'un employé).
4. **Sécurité complémentaire** :
   - Rate-limiting sur `POST /api/v1/auth/login` (protection anti brute-force).
   - Vérification de signature **HMAC-SHA256** sur l'endpoint public `POST /api/v1/webhooks/wave`.

## Alternatives écartées

1. **JWT unique longue durée (30 jours) stocké dans `localStorage`** :
   - *Écartée* : vulnérable aux attaques XSS (vol de token durable) et impossible à révoquer proprement lors du départ ou de la révocation d'un vendeur.
2. **Sessions serveur stateful uniquement (Redis obligatoire)** :
   - *Écartée* : ajoute une dépendance opérationnelle Redis non indispensable pour un déploiement local/VPS léger et ne répond pas au critère P0 imposant JWT.
3. **OAuth2 / OIDC externe (Keycloak, Auth0)** :
   - *Écartée* : surdimensionné et problématique en cas d'instabilité internet locale à Ziguinchor (dépendance à un fournisseur d'identité cloud).

## Conséquences

### Positives
- **Authentification stateless rapide** pour la majorité des requêtes de lecture/vente.
- **Révocation fiable** grâce aux refresh tokens persistés en PostgreSQL et à la rotation stricte.
- **Zéro dépendance infrastructure supplémentaire** (pas besoin de Redis en MVP).
- **Traçabilité directe** : chaque requête porte l'identité cryptographiquement vérifiée `actor_id` propagée jusqu'à `stock_movements` et `audit_logs`.

### Négatives et mitigations
- **Fenêtre de validité résiduelle** de l'access token (max 15 min) si un compte est désactivé → *Mitigation* : durée courte (15 min) + révocation immédiate des refresh tokens + revérification `is_active` en base sur les actions sensibles (ou cache court d'invalidation en mémoire).
- **Complexité de la rotation des refresh tokens lors de requêtes concurrentes** depuis plusieurs onglets → *Mitigation* : sérialisation du rafraîchissement côté client Leptos (verrou/promesse partagée) et grâce technique de quelques secondes côté serveur.
