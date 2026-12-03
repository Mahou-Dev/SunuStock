# Contribuer à SunuStock

Merci de contribuer à **SunuStock** (`https://github.com/Mahou-Dev/SunuStock`). Ce guide définit les règles de branches, de commits, de qualité et de revue obligatoires sur le projet.

---

## 1. Stratégie de branches (Gitflow simplifié)

| Branche | Rôle | Règle de protection |
| :--- | :--- | :--- |
| `main` | Versions stables prêtes pour la production | **PR obligatoire** depuis `develop` (ou `hotfix/*`), CI verte, aucun push direct |
| `develop` | Branche d'intégration continue des fonctionnalités | **PR obligatoire** depuis `feature/*`, `fix/*`, `chore/*`, `docs/*`, CI verte, aucun push direct |
| `feature/<nom>` | Nouvelle fonctionnalité métier ou technique (ex. `feature/docker-ci`, `feature/catalog-crud`) | Créée depuis `develop`, supprimée après merge |
| `fix/<nom>` | Correction de bug (ex. `fix/fefo-expired-batch`) | Créée depuis `develop` |
| `chore/<nom>` | Maintenance, outillage, dépendances | Créée depuis `develop` |
| `docs/<nom>` | Documentation, UML, ADR | Créée depuis `develop` |

### Flux de travail standard
```bash
git checkout develop
git pull origin develop
git checkout -b feature/ma-fonctionnalite
# ... développements + tests ...
just lint test cov
git push -u origin feature/ma-fonctionnalite
# Ouvrir une Pull Request vers `develop`
```

---

## 2. Commits conventionnels (Conventional Commits)

Chaque commit doit suivre le format :

```text
<type>(<portée optionnelle>): <description impérative courte en minuscules>
```

Types autorisés :
- `feat` : nouvelle fonctionnalité métier (`feat(stock): implement atomic inter-warehouse transfer`)
- `fix` : correction d'anomalie (`fix(api): return 503 when postgres pool is unreachable`)
- `docs` : documentation, UML, ADR (`docs: cadrage, modèle de domaine et UML`)
- `chore` : maintenance, build, Docker, CI (`chore: docker compose, dockerfile et CI`)
- `refactor` : restructuration sans changement fonctionnel
- `test` : ajout ou amélioration de tests
- `ci` : modification spécifique aux workflows CI/CD
- `perf` : optimisation mesurée de performances (ex. index PostgreSQL)

Règles :
- Pas de point final dans le titre, maximum ~72 caractères.
- Un commit = un changement logique atomique qui compile.

---

## 3. Qualité locale obligatoire avant toute Pull Request

Avant d'ouvrir ou de mettre à jour une PR, exécuter :

```bash
just lint test cov
```

Cette commande vérifie :
1. Formatage strict (`cargo fmt --all -- --check`)
2. Lints Clippy en mode strict (`cargo clippy --workspace --all-targets -- -D warnings`, `unsafe_code = "forbid"`, interdiction `unwrap`/`expect`/`panic` hors tests)
3. Licences et doublons (`cargo deny check`)
4. Vulnérabilités connues (`cargo audit`)
5. Tests unitaires et d'intégration (`cargo test --workspace`)
6. Couverture de lignes ≥ **60 %** (`cargo llvm-cov --workspace --fail-under-lines 60`)

Si une requête SQLx compile-time a été modifiée :
```bash
just migrate
just sqlx-prepare
```

---

## 4. Pull Request obligatoire & Checklist de PR

Toute intégration vers `develop` ou `main` passe obligatoirement par une **Pull Request** relue et validée avec la CI GitHub Actions au vert.

### Checklist à vérifier dans chaque PR
- [ ] **Branche cible correcte** (`feature/*` → `develop`, ou `develop` → `main`).
- [ ] **Architecture hexagonale respectée** : aucune dépendance HTTP/SQL dans `sunustock-domain`.
- [ ] **Qualité & sécurité vertes** : `just lint test cov` passe localement (couverture ≥ 60 %, 0 warning Clippy, 0 vulnérabilité `cargo-audit` / `cargo-deny`).
- [ ] **Base de données** : migrations SQLx présentes dans `migrations/`, testées sur base vierge (`just db-reset`), et cache `.sqlx/` mis à jour si nécessaire.
- [ ] **API & contrat** : nouveaux endpoints documentés via `utoipa` et couverts par des tests d'intégration (y compris cas d'erreur `401`/`403`/`409`/`422`).
- [ ] **Aucun secret commité** : `.env` absent du diff, nouvelles variables documentées dans `.env.example`.
- [ ] **Documentation & ADR** : mise à jour de `docs/` si un invariant, un rôle ou un choix d'architecture évolue.
