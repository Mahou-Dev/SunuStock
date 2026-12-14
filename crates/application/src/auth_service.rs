//! Cas d'usage d'authentification, rotation de jetons, RBAC et administration des utilisateurs.

use crate::error::AppError;
use crate::ports::{
    AuditLogRepository, Clock, DEFAULT_REFRESH_GRACE_SECONDS, NewUserRecord, PasswordHasher,
    RefreshRotationOutcome, RefreshTokenRepository, RotateOrGraceCommand, TokenService,
    UserRepository,
};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::str::FromStr;
use std::sync::Arc;
use sunustock_domain::{
    AuditAction, AuditEvent, AuditResourceType, Email, NewAuditEvent, PasswordPolicy, Permission,
    RefreshTokenRecord, Role, UserAccount, UserId,
};
use sunustock_shared::{
    AuthTokensResponse, CreateUserRequest, MeResponse, UserDto, UserListResponse,
};
use uuid::Uuid;

/// Contexte technique d'une requête HTTP propagé dans la piste d'audit (`RG-24`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestContext {
    pub actor_ip: Option<String>,
    pub user_agent: Option<String>,
    pub correlation_id: Option<String>,
}

impl RequestContext {
    /// Construit un [`AuditEvent`] typé et automatiquement rédigé avec les métadonnées HTTP courantes.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn build_audit_event(
        &self,
        actor_id: Option<UserId>,
        action: AuditAction,
        resource_type: AuditResourceType,
        resource_id: Option<Uuid>,
        before_state: Option<Value>,
        after_state: Option<Value>,
        occurred_at: DateTime<Utc>,
    ) -> AuditEvent {
        AuditEvent::new(NewAuditEvent {
            actor_id,
            actor_ip: self.actor_ip.clone(),
            user_agent: self.user_agent.clone(),
            correlation_id: self.correlation_id.clone(),
            action,
            resource_type,
            resource_id,
            outcome: None,
            before_state,
            after_state,
            occurred_at,
        })
    }
}

/// Identité vérifiée d'un utilisateur authentifié par Bearer JWT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedPrincipal {
    pub user_id: UserId,
    pub email: Email,
    pub role: Role,
}

impl AuthenticatedPrincipal {
    /// Vérifie si le principal dispose d'une permission RBAC donnée.
    #[must_use]
    pub const fn has_permission(&self, permission: Permission) -> bool {
        self.role.has_permission(permission)
    }
}

/// Convertit une entité `UserAccount` en DTO public (garantit l'absence de `password_hash`).
#[must_use]
pub fn to_user_dto(user: &UserAccount) -> UserDto {
    UserDto {
        id: user.id.as_uuid(),
        full_name: user.full_name.clone(),
        email: user.email.as_str().to_owned(),
        phone: user.phone.clone(),
        role: user.role.as_str().to_owned(),
        is_active: user.is_active,
        last_login_at: user.last_login_at,
        created_at: user.created_at,
    }
}

/// Service applicatif centralisant l'authentification, les sessions et la gestion des utilisateurs.
#[derive(Clone)]
pub struct AuthService {
    users: Arc<dyn UserRepository>,
    refresh_tokens: Arc<dyn RefreshTokenRepository>,
    audit_log: Arc<dyn AuditLogRepository>,
    hasher: Arc<dyn PasswordHasher>,
    tokens: Arc<dyn TokenService>,
    clock: Arc<dyn Clock>,
    refresh_grace_seconds: u64,
}

impl AuthService {
    /// Construit le service avec ses ports hexagonaux injectés.
    #[must_use]
    pub fn new(
        users: Arc<dyn UserRepository>,
        refresh_tokens: Arc<dyn RefreshTokenRepository>,
        audit_log: Arc<dyn AuditLogRepository>,
        hasher: Arc<dyn PasswordHasher>,
        tokens: Arc<dyn TokenService>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            users,
            refresh_tokens,
            audit_log,
            hasher,
            tokens,
            clock,
            refresh_grace_seconds: DEFAULT_REFRESH_GRACE_SECONDS,
        }
    }

    /// Configure la durée de la fenêtre de grâce concurrente lors de la rotation du refresh token.
    #[must_use]
    pub const fn with_refresh_grace_seconds(mut self, seconds: u64) -> Self {
        self.refresh_grace_seconds = seconds;
        self
    }

    /// Authentifie un utilisateur (`POST /api/v1/auth/login`).
    ///
    /// Garanties de sécurité :
    /// - Temps de réponse comparable pour email inconnu et mot de passe erroné (dummy Argon2id).
    /// - Même erreur `401` sans révéler la cause exacte.
    /// - Verrouillage de 15 minutes après 5 échecs consécutifs (`423 Locked`).
    /// - Audit atomique dans la même transaction que toute mutation de session/utilisateur.
    pub async fn login(
        &self,
        email_raw: &str,
        password: &str,
        ctx: &RequestContext,
    ) -> Result<AuthTokensResponse, AppError> {
        let now = self.clock.now();

        let Ok(email) = Email::parse(email_raw) else {
            self.hasher.verify_dummy(password);
            self.append_standalone_audit(
                None,
                ctx,
                AuditAction::AuthLoginFailed,
                AuditResourceType::User,
                None,
                None,
                Some(json!({ "reason": "invalid_email_format" })),
                now,
            )
            .await?;
            return Err(AppError::InvalidCredentials);
        };

        let Some(mut user) = self.users.find_by_email(&email).await? else {
            self.hasher.verify_dummy(password);
            self.append_standalone_audit(
                None,
                ctx,
                AuditAction::AuthLoginFailed,
                AuditResourceType::User,
                None,
                None,
                Some(json!({ "email": email.as_str(), "reason": "unknown_account" })),
                now,
            )
            .await?;
            return Err(AppError::InvalidCredentials);
        };

        if !user.is_active {
            self.hasher.verify_dummy(password);
            self.append_standalone_audit(
                Some(user.id),
                ctx,
                AuditAction::AuthLoginDisabled,
                AuditResourceType::User,
                Some(user.id.as_uuid()),
                None,
                Some(json!({ "email": user.email.as_str() })),
                now,
            )
            .await?;
            return Err(AppError::InvalidCredentials);
        }

        if let Some(locked_until) = user.locked_until
            && user.is_locked(now)
        {
            self.append_standalone_audit(
                Some(user.id),
                ctx,
                AuditAction::AuthLoginLocked,
                AuditResourceType::User,
                Some(user.id.as_uuid()),
                None,
                Some(json!({ "locked_until": locked_until })),
                now,
            )
            .await?;
            return Err(AppError::AccountLocked { locked_until });
        }

        let password_ok = self.hasher.verify(password, &user.password_hash)?;
        if !password_ok {
            self.handle_failed_login(&mut user, now, ctx).await?;
            return Err(AppError::InvalidCredentials);
        }

        // Migration transparente vers le profil de hachage actif (agilité cryptographique)
        if self.hasher.needs_rehash(&user.password_hash) {
            let from_alg = self
                .hasher
                .identify_algorithm(&user.password_hash)
                .to_owned();
            let upgraded_hash = self.hasher.hash(password)?;
            let rehash_audit = ctx.build_audit_event(
                Some(user.id),
                AuditAction::AuthPasswordRehashed,
                AuditResourceType::User,
                Some(user.id.as_uuid()),
                Some(json!({ "algorithm": from_alg })),
                Some(json!({ "algorithm": self.hasher.active_algorithm_id() })),
                now,
            );
            self.users
                .update_password(user.id, &upgraded_hash, false, None, &rehash_audit)
                .await?;
            user.password_hash = upgraded_hash;
        }

        user.record_successful_login(now);
        self.issue_new_session(&user, now, ctx).await
    }

    async fn handle_failed_login(
        &self,
        user: &mut UserAccount,
        now: DateTime<Utc>,
        ctx: &RequestContext,
    ) -> Result<(), AppError> {
        let just_locked = user.record_failed_login(now);
        let mut events = vec![ctx.build_audit_event(
            Some(user.id),
            AuditAction::AuthLoginFailed,
            AuditResourceType::User,
            Some(user.id.as_uuid()),
            None,
            Some(json!({
                "failed_attempts": user.failed_login_attempts,
                "locked": just_locked,
            })),
            now,
        )];

        if just_locked {
            events.push(ctx.build_audit_event(
                Some(user.id),
                AuditAction::AuthAccountLocked,
                AuditResourceType::User,
                Some(user.id.as_uuid()),
                None,
                Some(json!({ "locked_until": user.locked_until })),
                now,
            ));
        }

        self.users
            .update_login_state(
                user.id,
                user.failed_login_attempts,
                user.locked_until,
                user.last_login_at,
                &events,
            )
            .await
    }

    async fn issue_new_session(
        &self,
        user: &UserAccount,
        now: DateTime<Utc>,
        ctx: &RequestContext,
    ) -> Result<AuthTokensResponse, AppError> {
        let access = self.tokens.issue_access_token(user.id, user.role, now)?;
        let refresh = self.tokens.generate_refresh_token(now);
        let family_id = Uuid::now_v7();
        let refresh_record = RefreshTokenRecord {
            id: Uuid::now_v7(),
            user_id: user.id,
            token_hash: refresh.token_hash,
            family_id,
            replaced_by_token_id: None,
            expires_at: refresh.expires_at,
            revoked_at: None,
            created_at: now,
        };
        let login_audit = ctx.build_audit_event(
            Some(user.id),
            AuditAction::AuthLoginSuccess,
            AuditResourceType::User,
            Some(user.id.as_uuid()),
            None,
            Some(json!({ "role": user.role.as_str(), "jti": access.jti, "family_id": family_id })),
            now,
        );

        self.users
            .complete_login_success(user.id, now, refresh_record, &[login_audit])
            .await?;

        Ok(AuthTokensResponse {
            access_token: access.token,
            token_type: "Bearer".to_owned(),
            expires_in: access.expires_in_seconds,
            refresh_token: refresh.raw_token,
            user: to_user_dto(user),
        })
    }

    /// Effectue une rotation stricte du refresh token (`POST /api/v1/auth/refresh`)
    /// avec fenêtre de grâce concurrente configurable (`AUTH_REFRESH_GRACE_SECONDS`).
    ///
    /// Si un refresh token déjà remplacé est représenté dans la fenêtre de grâce alors que la
    /// famille est toujours active, une rotation parallèle est tolérée et journalisée sous
    /// `auth.refresh.grace_accepted` sans révoquer la session. Passée cette fenêtre (ou après
    /// révocation explicite), toute réutilisation déclenche la révocation globale et l'audit
    /// `auth.refresh.reuse_detected`.
    pub async fn refresh(
        &self,
        raw_refresh_token: &str,
        ctx: &RequestContext,
    ) -> Result<AuthTokensResponse, AppError> {
        let now = self.clock.now();
        let trimmed = raw_refresh_token.trim();
        if trimmed.is_empty() {
            return Err(AppError::InvalidToken);
        }

        let token_hash = self.tokens.hash_refresh_token(trimmed);
        let Some(existing) = self.refresh_tokens.find_by_hash(&token_hash).await? else {
            self.append_standalone_audit(
                None,
                ctx,
                AuditAction::AuthRefreshInvalid,
                AuditResourceType::RefreshToken,
                None,
                None,
                Some(json!({ "reason": "unknown_session" })),
                now,
            )
            .await?;
            return Err(AppError::InvalidToken);
        };

        let Some(user) = self.users.find_by_id(existing.user_id).await? else {
            let audit = ctx.build_audit_event(
                None,
                AuditAction::AuthRefreshInvalid,
                AuditResourceType::RefreshToken,
                Some(existing.id),
                None,
                Some(json!({ "reason": "orphaned_session", "family_id": existing.family_id })),
                now,
            );
            let _ = self
                .refresh_tokens
                .revoke_family(existing.family_id, now, &audit)
                .await?;
            return Err(AppError::InvalidToken);
        };

        if !user.is_active {
            let audit = ctx.build_audit_event(
                Some(user.id),
                AuditAction::AuthLoginDisabled,
                AuditResourceType::RefreshToken,
                Some(existing.id),
                None,
                Some(json!({ "reason": "account_disabled_on_refresh" })),
                now,
            );
            let _ = self
                .refresh_tokens
                .revoke_all_for_user(user.id, now, &audit)
                .await?;
            return Err(AppError::InvalidToken);
        }

        if let Some(locked_until) = user.locked_until
            && user.is_locked(now)
        {
            return Err(AppError::AccountLocked { locked_until });
        }

        let new_refresh = self.tokens.generate_refresh_token(now);
        let access = self.tokens.issue_access_token(user.id, user.role, now)?;
        let cmd = self.build_refresh_rotation_command(
            &existing,
            &user,
            &new_refresh.token_hash,
            new_refresh.expires_at,
            access.jti,
            now,
            ctx,
        );

        match self.refresh_tokens.rotate_with_grace(cmd).await? {
            RefreshRotationOutcome::Rotated | RefreshRotationOutcome::GraceAccepted { .. } => {
                Ok(AuthTokensResponse {
                    access_token: access.token,
                    token_type: "Bearer".to_owned(),
                    expires_in: access.expires_in_seconds,
                    refresh_token: new_refresh.raw_token,
                    user: to_user_dto(&user),
                })
            }
            RefreshRotationOutcome::Expired | RefreshRotationOutcome::ReuseDetected => {
                Err(AppError::InvalidToken)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_refresh_rotation_command(
        &self,
        existing: &RefreshTokenRecord,
        user: &UserAccount,
        new_token_hash: &str,
        new_expires_at: DateTime<Utc>,
        access_jti: Uuid,
        now: DateTime<Utc>,
        ctx: &RequestContext,
    ) -> RotateOrGraceCommand {
        let new_record = RefreshTokenRecord {
            id: Uuid::now_v7(),
            user_id: user.id,
            token_hash: new_token_hash.to_owned(),
            family_id: existing.family_id,
            replaced_by_token_id: None,
            expires_at: new_expires_at,
            revoked_at: None,
            created_at: now,
        };
        let new_id = new_record.id;
        let grace_seconds = i64::try_from(self.refresh_grace_seconds).unwrap_or(i64::MAX);

        RotateOrGraceCommand {
            token_id: existing.id,
            family_id: existing.family_id,
            user_id: existing.user_id,
            new_record,
            now,
            grace_seconds,
            rotate_audit: ctx.build_audit_event(
                Some(user.id),
                AuditAction::AuthRefreshRotated,
                AuditResourceType::RefreshToken,
                Some(new_id),
                None,
                Some(json!({ "family_id": existing.family_id, "jti": access_jti })),
                now,
            ),
            grace_audit: ctx.build_audit_event(
                Some(user.id),
                AuditAction::AuthRefreshGraceAccepted,
                AuditResourceType::RefreshToken,
                Some(new_id),
                None,
                Some(json!({
                    "family_id": existing.family_id,
                    "original_session_id": existing.id,
                    "replacement_session_id": new_id,
                    "grace_seconds": self.refresh_grace_seconds,
                    "jti": access_jti,
                })),
                now,
            ),
            expired_audit: ctx.build_audit_event(
                Some(existing.user_id),
                AuditAction::AuthRefreshExpired,
                AuditResourceType::RefreshToken,
                Some(existing.id),
                None,
                Some(json!({ "family_id": existing.family_id })),
                now,
            ),
            reuse_audit: ctx.build_audit_event(
                Some(existing.user_id),
                AuditAction::AuthRefreshReuseDetected,
                AuditResourceType::RefreshToken,
                Some(existing.id),
                None,
                Some(json!({ "family_id": existing.family_id })),
                now,
            ),
        }
    }

    /// Révoque la session courante (`POST /api/v1/auth/logout`).
    pub async fn logout(
        &self,
        actor_id: Option<UserId>,
        raw_refresh_token: Option<&str>,
        ctx: &RequestContext,
    ) -> Result<(), AppError> {
        let now = self.clock.now();

        if let Some(raw) = raw_refresh_token.map(str::trim).filter(|s| !s.is_empty()) {
            let hash = self.tokens.hash_refresh_token(raw);
            if let Some(record) = self.refresh_tokens.find_by_hash(&hash).await? {
                let audit = ctx.build_audit_event(
                    Some(record.user_id),
                    AuditAction::AuthLogout,
                    AuditResourceType::RefreshToken,
                    Some(record.id),
                    None,
                    Some(json!({ "family_id": record.family_id })),
                    now,
                );
                let _ = self
                    .refresh_tokens
                    .revoke_family(record.family_id, now, &audit)
                    .await?;
                return Ok(());
            }
        }

        if let Some(uid) = actor_id {
            let audit = ctx.build_audit_event(
                Some(uid),
                AuditAction::AuthLogout,
                AuditResourceType::User,
                Some(uid.as_uuid()),
                None,
                Some(json!({ "scope": "all_sessions" })),
                now,
            );
            let _ = self
                .refresh_tokens
                .revoke_all_for_user(uid, now, &audit)
                .await?;
            return Ok(());
        }

        Err(AppError::InvalidToken)
    }

    /// Valide un Bearer JWT et contrôle l'état actif et le rôle courant de l'utilisateur en base.
    pub async fn authenticate_bearer(
        &self,
        raw_token: &str,
    ) -> Result<AuthenticatedPrincipal, AppError> {
        let now = self.clock.now();
        let claims = self.tokens.verify_access_token(raw_token, now)?;

        let Some(user) = self.users.find_by_id(claims.sub).await? else {
            return Err(AppError::InvalidToken);
        };

        if !user.is_active {
            return Err(AppError::InvalidToken);
        }

        if let Some(locked_until) = user.locked_until
            && user.is_locked(now)
        {
            return Err(AppError::AccountLocked { locked_until });
        }

        Ok(AuthenticatedPrincipal {
            user_id: user.id,
            email: user.email,
            role: user.role,
        })
    }

    /// Retourne le profil courant et la liste des permissions effectives (`GET /api/v1/auth/me`).
    pub async fn me(&self, user_id: UserId) -> Result<MeResponse, AppError> {
        let Some(user) = self.users.find_by_id(user_id).await? else {
            return Err(AppError::InvalidToken);
        };

        let permissions = user
            .role
            .permissions()
            .into_iter()
            .map(|p| p.as_str().to_owned())
            .collect();

        Ok(MeResponse {
            user: to_user_dto(&user),
            permissions,
        })
    }

    /// Permet à l'utilisateur connecté de modifier son propre mot de passe (atomique avec révocation & audit).
    pub async fn change_password(
        &self,
        user_id: UserId,
        current_password: &str,
        new_password: &str,
        ctx: &RequestContext,
    ) -> Result<(), AppError> {
        let now = self.clock.now();
        let Some(user) = self.users.find_by_id(user_id).await? else {
            return Err(AppError::InvalidToken);
        };

        if !self.hasher.verify(current_password, &user.password_hash)? {
            self.append_standalone_audit(
                Some(user.id),
                ctx,
                AuditAction::AuthPasswordChangeFailed,
                AuditResourceType::User,
                Some(user.id.as_uuid()),
                None,
                None,
                now,
            )
            .await?;
            return Err(AppError::InvalidCredentials);
        }

        PasswordPolicy::validate(new_password, Some(&user.email)).map_err(|err| {
            AppError::Validation {
                field: "new_password",
                message: err.to_string(),
            }
        })?;

        let new_hash = self.hasher.hash(new_password)?;
        let audit = ctx.build_audit_event(
            Some(user.id),
            AuditAction::AuthPasswordChanged,
            AuditResourceType::User,
            Some(user.id.as_uuid()),
            None,
            Some(json!({ "sessions_revoked": true })),
            now,
        );
        self.users
            .update_password(user.id, &new_hash, true, Some(now), &audit)
            .await
    }

    // -------------------------------------------------------------------------
    // Administration des utilisateurs (strictement réservée au rôle Admin)
    // -------------------------------------------------------------------------

    /// Liste tous les utilisateurs (réservé `Admin`).
    pub async fn list_users(
        &self,
        actor: &AuthenticatedPrincipal,
    ) -> Result<UserListResponse, AppError> {
        ensure_permission(actor, Permission::UsersManage)?;
        let items: Vec<UserDto> = self
            .users
            .list_all()
            .await?
            .iter()
            .map(to_user_dto)
            .collect();
        let total = items.len();
        Ok(UserListResponse { items, total })
    }

    /// Récupère le détail d'un utilisateur par identifiant (réservé `Admin`).
    pub async fn get_user(
        &self,
        actor: &AuthenticatedPrincipal,
        target_id: UserId,
    ) -> Result<UserDto, AppError> {
        ensure_permission(actor, Permission::UsersManage)?;
        let Some(user) = self.users.find_by_id(target_id).await? else {
            return Err(AppError::NotFound {
                resource: "utilisateur",
            });
        };
        Ok(to_user_dto(&user))
    }

    /// Crée un compte utilisateur (réservé `Admin`, atomique avec `audit_log`).
    pub async fn create_user(
        &self,
        actor: &AuthenticatedPrincipal,
        req: &CreateUserRequest,
        ctx: &RequestContext,
    ) -> Result<UserDto, AppError> {
        ensure_permission(actor, Permission::UsersManage)?;
        let now = self.clock.now();

        let full_name = validate_full_name(&req.full_name)?;
        let email = Email::parse(&req.email).map_err(|err| AppError::Validation {
            field: "email",
            message: err.to_string(),
        })?;
        let role = Role::from_str(&req.role).map_err(|err| AppError::Validation {
            field: "role",
            message: err.to_string(),
        })?;
        PasswordPolicy::validate(&req.password, Some(&email)).map_err(|err| {
            AppError::Validation {
                field: "password",
                message: err.to_string(),
            }
        })?;

        if self.users.find_by_email(&email).await?.is_some() {
            return Err(AppError::Conflict(
                "un compte existe déjà avec cette adresse email".to_owned(),
            ));
        }

        let password_hash = self.hasher.hash(&req.password)?;
        let new_id = UserId::new();
        let audit = ctx.build_audit_event(
            Some(actor.user_id),
            AuditAction::UserCreated,
            AuditResourceType::User,
            Some(new_id.as_uuid()),
            None,
            Some(json!({
                "email": email.as_str(),
                "full_name": full_name,
                "role": role.as_str(),
            })),
            now,
        );
        let phone = req
            .phone
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| {
                sunustock_domain::PhoneNumberE164::parse(raw)
                    .map(|p| p.as_str().to_owned())
                    .map_err(|err| AppError::Validation {
                        field: "phone",
                        message: err.to_string(),
                    })
            })
            .transpose()?;

        let created = self
            .users
            .create(
                NewUserRecord {
                    id: new_id,
                    full_name,
                    email,
                    phone,
                    password_hash,
                    role,
                },
                &audit,
            )
            .await?;

        Ok(to_user_dto(&created))
    }

    /// Modifie le rôle d'un utilisateur (réservé `Admin`, protège le dernier Admin actif, atomique avec `audit_log`).
    pub async fn update_user_role(
        &self,
        actor: &AuthenticatedPrincipal,
        target_id: UserId,
        new_role_raw: &str,
        ctx: &RequestContext,
    ) -> Result<UserDto, AppError> {
        ensure_permission(actor, Permission::UsersManage)?;
        let now = self.clock.now();

        let new_role = Role::from_str(new_role_raw).map_err(|err| AppError::Validation {
            field: "role",
            message: err.to_string(),
        })?;

        let Some(existing) = self.users.find_by_id(target_id).await? else {
            return Err(AppError::NotFound {
                resource: "utilisateur",
            });
        };

        if existing.role == Role::Admin
            && existing.is_active
            && new_role != Role::Admin
            && self.users.count_active_admins().await? <= 1
        {
            return Err(AppError::Conflict(
                "impossible de rétrograder le dernier Administrateur actif".to_owned(),
            ));
        }

        let audit = ctx.build_audit_event(
            Some(actor.user_id),
            AuditAction::UserRoleChanged,
            AuditResourceType::User,
            Some(target_id.as_uuid()),
            Some(json!({ "role": existing.role.as_str(), "email": existing.email.as_str() })),
            Some(json!({ "role": new_role.as_str(), "email": existing.email.as_str() })),
            now,
        );
        let updated = self.users.update_role(target_id, new_role, &audit).await?;
        Ok(to_user_dto(&updated))
    }

    /// Active ou désactive un utilisateur (réservé `Admin`, atomique avec révocation des jetons et `audit_log`).
    pub async fn set_user_active(
        &self,
        actor: &AuthenticatedPrincipal,
        target_id: UserId,
        is_active: bool,
        ctx: &RequestContext,
    ) -> Result<UserDto, AppError> {
        ensure_permission(actor, Permission::UsersManage)?;
        let now = self.clock.now();

        let Some(existing) = self.users.find_by_id(target_id).await? else {
            return Err(AppError::NotFound {
                resource: "utilisateur",
            });
        };

        if existing.role == Role::Admin
            && existing.is_active
            && !is_active
            && self.users.count_active_admins().await? <= 1
        {
            return Err(AppError::Conflict(
                "impossible de désactiver le dernier Administrateur actif".to_owned(),
            ));
        }

        let action = if is_active {
            AuditAction::UserActivated
        } else {
            AuditAction::UserDeactivated
        };
        let audit = ctx.build_audit_event(
            Some(actor.user_id),
            action,
            AuditResourceType::User,
            Some(target_id.as_uuid()),
            Some(json!({ "is_active": existing.is_active })),
            Some(json!({ "is_active": is_active, "sessions_revoked": !is_active })),
            now,
        );
        let updated = self
            .users
            .update_active(target_id, is_active, (!is_active).then_some(now), &audit)
            .await?;

        Ok(to_user_dto(&updated))
    }

    /// Réinitialise le mot de passe d'un utilisateur, déverrouille son compte et révoque ses jetons (atomique).
    pub async fn reset_user_password(
        &self,
        actor: &AuthenticatedPrincipal,
        target_id: UserId,
        new_password: &str,
        ctx: &RequestContext,
    ) -> Result<(), AppError> {
        ensure_permission(actor, Permission::UsersManage)?;
        let now = self.clock.now();

        let Some(existing) = self.users.find_by_id(target_id).await? else {
            return Err(AppError::NotFound {
                resource: "utilisateur",
            });
        };

        PasswordPolicy::validate(new_password, Some(&existing.email)).map_err(|err| {
            AppError::Validation {
                field: "new_password",
                message: err.to_string(),
            }
        })?;

        let new_hash = self.hasher.hash(new_password)?;
        let audit = ctx.build_audit_event(
            Some(actor.user_id),
            AuditAction::UserPasswordReset,
            AuditResourceType::User,
            Some(target_id.as_uuid()),
            None,
            Some(json!({ "lockout_cleared": true, "sessions_revoked": true })),
            now,
        );
        self.users
            .update_password(target_id, &new_hash, true, Some(now), &audit)
            .await
    }

    /// Crée un administrateur initial depuis la commande CLI `create-admin` (hors route publique, atomique).
    pub async fn create_initial_admin(
        &self,
        full_name: &str,
        email_raw: &str,
        password: &str,
    ) -> Result<UserDto, AppError> {
        let now = self.clock.now();
        let valid_name = validate_full_name(full_name)?;
        let email = Email::parse(email_raw).map_err(|err| AppError::Validation {
            field: "email",
            message: err.to_string(),
        })?;
        PasswordPolicy::validate(password, Some(&email)).map_err(|err| AppError::Validation {
            field: "password",
            message: err.to_string(),
        })?;

        if self.users.find_by_email(&email).await?.is_some() {
            return Err(AppError::Conflict(
                "un compte existe déjà avec cette adresse email".to_owned(),
            ));
        }

        let password_hash = self.hasher.hash(password)?;
        let new_id = UserId::new();
        let audit = RequestContext::default().build_audit_event(
            Some(new_id),
            AuditAction::AdminCreatedCli,
            AuditResourceType::User,
            Some(new_id.as_uuid()),
            None,
            Some(json!({ "email": email.as_str(), "role": "admin" })),
            now,
        );
        let created = self
            .users
            .create(
                NewUserRecord {
                    id: new_id,
                    full_name: valid_name,
                    email,
                    phone: None,
                    password_hash,
                    role: Role::Admin,
                },
                &audit,
            )
            .await?;

        Ok(to_user_dto(&created))
    }

    #[allow(clippy::too_many_arguments)]
    async fn append_standalone_audit(
        &self,
        actor_id: Option<UserId>,
        ctx: &RequestContext,
        action: AuditAction,
        resource_type: AuditResourceType,
        resource_id: Option<Uuid>,
        before_state: Option<Value>,
        after_state: Option<Value>,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let event = ctx.build_audit_event(
            actor_id,
            action,
            resource_type,
            resource_id,
            before_state,
            after_state,
            now,
        );
        self.audit_log.append(event).await
    }
}

fn ensure_permission(actor: &AuthenticatedPrincipal, perm: Permission) -> Result<(), AppError> {
    if actor.has_permission(perm) {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

fn validate_full_name(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.chars().count() < 2 || trimmed.chars().count() > 150 {
        return Err(AppError::Validation {
            field: "full_name",
            message: "le nom complet doit contenir entre 2 et 150 caractères".to_owned(),
        });
    }
    Ok(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{AccessTokenClaims, IssuedAccessToken, IssuedRefreshToken};
    use chrono::{DateTime, Duration, TimeZone, Utc};
    use std::collections::HashMap;
    use std::sync::Mutex;
    use sunustock_domain::BoxFuture;

    struct FakeClock(Mutex<DateTime<Utc>>);
    impl FakeClock {
        fn new(dt: DateTime<Utc>) -> Self {
            Self(Mutex::new(dt))
        }
        fn advance(&self, delta: Duration) {
            if let Ok(mut guard) = self.0.lock() {
                *guard += delta;
            }
        }
    }
    impl Clock for FakeClock {
        fn now(&self) -> DateTime<Utc> {
            self.0.lock().map_or_else(|_| Utc::now(), |g| *g)
        }
    }

    struct FakeHasher;
    impl PasswordHasher for FakeHasher {
        fn hash(&self, password: &str) -> Result<String, AppError> {
            Ok(format!("fake-hash:{password}"))
        }
        fn verify(&self, password: &str, password_hash: &str) -> Result<bool, AppError> {
            Ok(password_hash == format!("fake-hash:{password}"))
        }
        fn verify_dummy(&self, _password: &str) {}
    }

    struct FakeTokens(Mutex<u64>);
    impl TokenService for FakeTokens {
        fn issue_access_token(
            &self,
            user_id: UserId,
            role: Role,
            now: DateTime<Utc>,
        ) -> Result<IssuedAccessToken, AppError> {
            Ok(IssuedAccessToken {
                token: format!("jwt:{}:{}:{}", user_id, role.as_str(), now.timestamp()),
                expires_in_seconds: 900,
                jti: Uuid::now_v7(),
            })
        }
        fn verify_access_token(
            &self,
            token: &str,
            now: DateTime<Utc>,
        ) -> Result<AccessTokenClaims, AppError> {
            let parts: Vec<&str> = token.split(':').collect();
            if parts.len() != 4 || parts[0] != "jwt" {
                return Err(AppError::InvalidToken);
            }
            let uid = Uuid::parse_str(parts[1]).map_err(|_| AppError::InvalidToken)?;
            let role = Role::from_str(parts[2]).map_err(|_| AppError::InvalidToken)?;
            let iat: i64 = parts[3].parse().map_err(|_| AppError::InvalidToken)?;
            let exp = iat + 900;
            if now.timestamp() >= exp {
                return Err(AppError::InvalidToken);
            }
            Ok(AccessTokenClaims {
                sub: UserId::from_uuid(uid),
                role,
                exp,
                iat,
                jti: Uuid::now_v7(),
            })
        }
        fn generate_refresh_token(&self, now: DateTime<Utc>) -> IssuedRefreshToken {
            let seq = self.0.lock().map_or(1, |mut g| {
                *g += 1;
                *g
            });
            let raw = format!("refresh-token-{seq}");
            IssuedRefreshToken {
                token_hash: self.hash_refresh_token(&raw),
                raw_token: raw,
                expires_at: now + Duration::days(7),
            }
        }
        fn hash_refresh_token(&self, raw_token: &str) -> String {
            format!("sha:{raw_token}")
        }
    }

    #[derive(Default)]
    struct InMemoryAudit(Mutex<Vec<AuditEvent>>);
    impl InMemoryAudit {
        fn push_all(&self, events: &[AuditEvent]) -> Result<(), AppError> {
            let mut guard = self
                .0
                .lock()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            guard.extend(events.iter().cloned());
            Ok(())
        }
    }
    impl AuditLogRepository for InMemoryAudit {
        fn append(&self, event: AuditEvent) -> BoxFuture<'_, Result<(), AppError>> {
            Box::pin(async move { self.push_all(&[event]) })
        }
    }

    #[derive(Default)]
    struct InMemoryTokens {
        tokens: Mutex<Vec<RefreshTokenRecord>>,
        audit: Arc<InMemoryAudit>,
    }

    impl InMemoryTokens {
        fn new(audit: Arc<InMemoryAudit>) -> Self {
            Self {
                tokens: Mutex::new(Vec::new()),
                audit,
            }
        }
        fn insert_raw(&self, rec: RefreshTokenRecord) -> Result<(), AppError> {
            self.tokens
                .lock()
                .map_err(|e| AppError::Internal(e.to_string()))?
                .push(rec);
            Ok(())
        }
        fn revoke_user_raw(
            &self,
            user_id: UserId,
            revoked_at: DateTime<Utc>,
        ) -> Result<u64, AppError> {
            let mut guard = self
                .tokens
                .lock()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let mut count = 0_u64;
            for rec in guard.iter_mut() {
                if rec.user_id == user_id && rec.revoked_at.is_none() {
                    rec.revoked_at = Some(revoked_at);
                    count += 1;
                }
            }
            Ok(count)
        }
    }

    impl RefreshTokenRepository for InMemoryTokens {
        fn find_by_hash(
            &self,
            token_hash: &str,
        ) -> BoxFuture<'_, Result<Option<RefreshTokenRecord>, AppError>> {
            let hash = token_hash.to_owned();
            Box::pin(async move {
                let guard = self
                    .tokens
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                Ok(guard.iter().find(|r| r.token_hash == hash).cloned())
            })
        }
        fn rotate(
            &self,
            old_token_id: Uuid,
            new_record: RefreshTokenRecord,
            revoked_at: DateTime<Utc>,
            audit: &AuditEvent,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            let audit = audit.clone();
            Box::pin(async move {
                let mut guard = self
                    .tokens
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                let new_id = new_record.id;
                if let Some(old) = guard.iter_mut().find(|r| r.id == old_token_id) {
                    old.revoked_at = Some(revoked_at);
                    old.replaced_by_token_id = Some(new_id);
                }
                guard.push(new_record);
                self.audit.push_all(&[audit])
            })
        }
        fn rotate_with_grace(
            &self,
            cmd: RotateOrGraceCommand,
        ) -> BoxFuture<'_, Result<RefreshRotationOutcome, AppError>> {
            Box::pin(async move {
                let mut guard = self
                    .tokens
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                let Some(idx) = guard.iter().position(|r| r.id == cmd.token_id) else {
                    return Err(AppError::InvalidToken);
                };
                let existing = guard[idx].clone();

                if existing.revoked_at.is_none() && existing.replaced_by_token_id.is_none() {
                    if existing.expires_at <= cmd.now {
                        for rec in guard.iter_mut() {
                            if rec.family_id == cmd.family_id && rec.revoked_at.is_none() {
                                rec.revoked_at = Some(cmd.now);
                            }
                        }
                        self.audit.push_all(&[cmd.expired_audit])?;
                        return Ok(RefreshRotationOutcome::Expired);
                    }
                    let new_id = cmd.new_record.id;
                    guard[idx].revoked_at = Some(cmd.now);
                    guard[idx].replaced_by_token_id = Some(new_id);
                    guard.push(cmd.new_record);
                    self.audit.push_all(&[cmd.rotate_audit])?;
                    return Ok(RefreshRotationOutcome::Rotated);
                }

                if let (Some(revoked_at), Some(_)) =
                    (existing.revoked_at, existing.replaced_by_token_id)
                {
                    let elapsed = cmd.now.signed_duration_since(revoked_at);
                    let within_grace = cmd.grace_seconds > 0
                        && existing.expires_at > cmd.now
                        && elapsed >= Duration::zero()
                        && elapsed <= Duration::seconds(cmd.grace_seconds);
                    let family_has_active = guard.iter().any(|r| {
                        r.family_id == cmd.family_id
                            && r.revoked_at.is_none()
                            && r.expires_at > cmd.now
                    });
                    if within_grace && family_has_active {
                        guard.push(cmd.new_record);
                        self.audit.push_all(&[cmd.grace_audit])?;
                        return Ok(RefreshRotationOutcome::GraceAccepted {
                            elapsed_seconds: elapsed.num_seconds(),
                        });
                    }
                }

                for rec in guard.iter_mut() {
                    if (rec.family_id == cmd.family_id || rec.user_id == cmd.user_id)
                        && rec.revoked_at.is_none()
                    {
                        rec.revoked_at = Some(cmd.now);
                    }
                }
                self.audit.push_all(&[cmd.reuse_audit])?;
                Ok(RefreshRotationOutcome::ReuseDetected)
            })
        }
        fn revoke_family(
            &self,
            family_id: Uuid,
            revoked_at: DateTime<Utc>,
            audit: &AuditEvent,
        ) -> BoxFuture<'_, Result<u64, AppError>> {
            let audit = audit.clone();
            Box::pin(async move {
                let mut guard = self
                    .tokens
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                let mut count = 0_u64;
                for rec in guard.iter_mut() {
                    if rec.family_id == family_id && rec.revoked_at.is_none() {
                        rec.revoked_at = Some(revoked_at);
                        count += 1;
                    }
                }
                self.audit.push_all(&[audit])?;
                Ok(count)
            })
        }
        fn revoke_reuse_incident(
            &self,
            family_id: Uuid,
            user_id: UserId,
            revoked_at: DateTime<Utc>,
            audit: &AuditEvent,
        ) -> BoxFuture<'_, Result<u64, AppError>> {
            let audit = audit.clone();
            Box::pin(async move {
                let mut guard = self
                    .tokens
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                let mut count = 0_u64;
                for rec in guard.iter_mut() {
                    if (rec.family_id == family_id || rec.user_id == user_id)
                        && rec.revoked_at.is_none()
                    {
                        rec.revoked_at = Some(revoked_at);
                        count += 1;
                    }
                }
                self.audit.push_all(&[audit])?;
                Ok(count)
            })
        }
        fn revoke_all_for_user(
            &self,
            user_id: UserId,
            revoked_at: DateTime<Utc>,
            audit: &AuditEvent,
        ) -> BoxFuture<'_, Result<u64, AppError>> {
            let audit = audit.clone();
            Box::pin(async move {
                let count = self.revoke_user_raw(user_id, revoked_at)?;
                self.audit.push_all(&[audit])?;
                Ok(count)
            })
        }
    }

    struct InMemoryUsers {
        users: Mutex<HashMap<UserId, UserAccount>>,
        tokens: Arc<InMemoryTokens>,
        audit: Arc<InMemoryAudit>,
    }

    impl InMemoryUsers {
        fn new(tokens: Arc<InMemoryTokens>, audit: Arc<InMemoryAudit>) -> Self {
            Self {
                users: Mutex::new(HashMap::new()),
                tokens,
                audit,
            }
        }
    }

    impl UserRepository for InMemoryUsers {
        fn find_by_id(&self, id: UserId) -> BoxFuture<'_, Result<Option<UserAccount>, AppError>> {
            Box::pin(async move {
                let guard = self
                    .users
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                Ok(guard.get(&id).cloned())
            })
        }
        fn find_by_email(
            &self,
            email: &Email,
        ) -> BoxFuture<'_, Result<Option<UserAccount>, AppError>> {
            let email = email.clone();
            Box::pin(async move {
                let guard = self
                    .users
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                Ok(guard.values().find(|u| u.email == email).cloned())
            })
        }
        fn list_all(&self) -> BoxFuture<'_, Result<Vec<UserAccount>, AppError>> {
            Box::pin(async move {
                let guard = self
                    .users
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                Ok(guard.values().cloned().collect())
            })
        }
        fn count_active_admins(&self) -> BoxFuture<'_, Result<i64, AppError>> {
            Box::pin(async move {
                let guard = self
                    .users
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                let count = guard
                    .values()
                    .filter(|u| u.role == Role::Admin && u.is_active)
                    .count();
                Ok(i64::try_from(count).unwrap_or(0))
            })
        }
        fn create(
            &self,
            new_user: NewUserRecord,
            audit: &AuditEvent,
        ) -> BoxFuture<'_, Result<UserAccount, AppError>> {
            let audit = audit.clone();
            Box::pin(async move {
                let now = Utc::now();
                let acc = UserAccount {
                    id: new_user.id,
                    full_name: new_user.full_name,
                    email: new_user.email,
                    phone: new_user.phone,
                    password_hash: new_user.password_hash,
                    role: new_user.role,
                    is_active: true,
                    failed_login_attempts: 0,
                    locked_until: None,
                    last_login_at: None,
                    created_at: now,
                    updated_at: now,
                };
                self.users
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?
                    .insert(acc.id, acc.clone());
                self.audit.push_all(&[audit])?;
                Ok(acc)
            })
        }
        fn update_login_state(
            &self,
            id: UserId,
            failed_attempts: i16,
            locked_until: Option<DateTime<Utc>>,
            last_login_at: Option<DateTime<Utc>>,
            audit_events: &[AuditEvent],
        ) -> BoxFuture<'_, Result<(), AppError>> {
            let events = audit_events.to_vec();
            Box::pin(async move {
                let mut guard = self
                    .users
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                if let Some(u) = guard.get_mut(&id) {
                    u.failed_login_attempts = failed_attempts;
                    u.locked_until = locked_until;
                    u.last_login_at = last_login_at;
                }
                self.audit.push_all(&events)
            })
        }
        fn complete_login_success(
            &self,
            id: UserId,
            last_login_at: DateTime<Utc>,
            refresh_record: RefreshTokenRecord,
            audit_events: &[AuditEvent],
        ) -> BoxFuture<'_, Result<(), AppError>> {
            let events = audit_events.to_vec();
            Box::pin(async move {
                let mut guard = self
                    .users
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                if let Some(u) = guard.get_mut(&id) {
                    u.failed_login_attempts = 0;
                    u.locked_until = None;
                    u.last_login_at = Some(last_login_at);
                }
                self.tokens.insert_raw(refresh_record)?;
                self.audit.push_all(&events)
            })
        }
        fn update_password(
            &self,
            id: UserId,
            new_password_hash: &str,
            clear_lockout: bool,
            revoke_tokens_at: Option<DateTime<Utc>>,
            audit: &AuditEvent,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            let hash = new_password_hash.to_owned();
            let audit = audit.clone();
            Box::pin(async move {
                let mut guard = self
                    .users
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                if let Some(u) = guard.get_mut(&id) {
                    u.password_hash = hash;
                    if clear_lockout {
                        u.failed_login_attempts = 0;
                        u.locked_until = None;
                    }
                }
                if let Some(ts) = revoke_tokens_at {
                    let _ = self.tokens.revoke_user_raw(id, ts)?;
                }
                self.audit.push_all(&[audit])
            })
        }
        fn update_role(
            &self,
            id: UserId,
            role: Role,
            audit: &AuditEvent,
        ) -> BoxFuture<'_, Result<UserAccount, AppError>> {
            let audit = audit.clone();
            Box::pin(async move {
                let mut guard = self
                    .users
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                let user = guard.get_mut(&id).ok_or(AppError::NotFound {
                    resource: "utilisateur",
                })?;
                user.role = role;
                let cloned = user.clone();
                self.audit.push_all(&[audit])?;
                Ok(cloned)
            })
        }
        fn update_active(
            &self,
            id: UserId,
            is_active: bool,
            revoke_tokens_at: Option<DateTime<Utc>>,
            audit: &AuditEvent,
        ) -> BoxFuture<'_, Result<UserAccount, AppError>> {
            let audit = audit.clone();
            Box::pin(async move {
                let mut guard = self
                    .users
                    .lock()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                let user = guard.get_mut(&id).ok_or(AppError::NotFound {
                    resource: "utilisateur",
                })?;
                user.is_active = is_active;
                let cloned = user.clone();
                if let Some(ts) = revoke_tokens_at {
                    let _ = self.tokens.revoke_user_raw(id, ts)?;
                }
                self.audit.push_all(&[audit])?;
                Ok(cloned)
            })
        }
    }

    fn setup() -> (AuthService, Arc<FakeClock>, Arc<InMemoryAudit>) {
        let t0 = Utc
            .with_ymd_and_hms(2026, 12, 3, 12, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        let clock = Arc::new(FakeClock::new(t0));
        let audit = Arc::new(InMemoryAudit::default());
        let tokens = Arc::new(InMemoryTokens::new(audit.clone()));
        let users = Arc::new(InMemoryUsers::new(tokens.clone(), audit.clone()));
        let svc = AuthService::new(
            users,
            tokens,
            audit.clone(),
            Arc::new(FakeHasher),
            Arc::new(FakeTokens(Mutex::new(0))),
            clock.clone(),
        );
        (svc, clock, audit)
    }

    #[tokio::test]
    async fn lockout_with_injected_clock_and_recovery_after_15_minutes() -> Result<(), AppError> {
        let (svc, clock, audit) = setup();
        let ctx = RequestContext {
            actor_ip: Some("127.0.0.1".to_owned()),
            ..RequestContext::default()
        };

        svc.create_initial_admin("Admin Zig", "admin@sunustock.sn", "StrongPass#2026")
            .await?;

        for _ in 0..5 {
            let err = svc
                .login("admin@sunustock.sn", "WrongPass#9999", &ctx)
                .await;
            assert_eq!(err, Err(AppError::InvalidCredentials));
        }

        let locked = svc
            .login("admin@sunustock.sn", "StrongPass#2026", &ctx)
            .await;
        assert!(matches!(locked, Err(AppError::AccountLocked { .. })));

        clock.advance(Duration::minutes(14));
        assert!(matches!(
            svc.login("admin@sunustock.sn", "StrongPass#2026", &ctx)
                .await,
            Err(AppError::AccountLocked { .. })
        ));

        clock.advance(Duration::minutes(1) + Duration::seconds(1));
        let res = svc
            .login("admin@sunustock.sn", "StrongPass#2026", &ctx)
            .await?;
        assert_eq!(res.token_type, "Bearer");

        let actions: Vec<AuditAction> = audit
            .0
            .lock()
            .map_or_else(|_| vec![], |g| g.iter().map(AuditEvent::action).collect());
        assert!(actions.contains(&AuditAction::AuthAccountLocked));
        assert!(actions.contains(&AuditAction::AuthLoginSuccess));
        Ok(())
    }

    #[tokio::test]
    async fn refresh_rotation_reuse_revokes_entire_family() -> Result<(), AppError> {
        let (svc, clock, audit) = setup();
        let ctx = RequestContext::default();
        svc.create_initial_admin("Admin Zig", "admin@sunustock.sn", "StrongPass#2026")
            .await?;

        let first = svc
            .login("admin@sunustock.sn", "StrongPass#2026", &ctx)
            .await?;
        let second = svc.refresh(&first.refresh_token, &ctx).await?;
        assert_ne!(first.refresh_token, second.refresh_token);

        clock.advance(Duration::seconds(16));
        assert_eq!(
            svc.refresh(&first.refresh_token, &ctx).await,
            Err(AppError::InvalidToken)
        );
        assert_eq!(
            svc.refresh(&second.refresh_token, &ctx).await,
            Err(AppError::InvalidToken)
        );

        let actions: Vec<AuditAction> = audit
            .0
            .lock()
            .map_or_else(|_| vec![], |g| g.iter().map(AuditEvent::action).collect());
        assert!(actions.contains(&AuditAction::AuthRefreshReuseDetected));
        Ok(())
    }

    #[tokio::test]
    async fn refresh_grace_window_accepts_concurrent_retry_without_revoking_family_and_denies_after_logout()
    -> Result<(), AppError> {
        let (svc, clock, audit) = setup();
        let svc = svc.with_refresh_grace_seconds(15);
        let ctx = RequestContext::default();
        svc.create_initial_admin("Admin Zig", "admin@sunustock.sn", "StrongPass#2026")
            .await?;

        // 1. Rotation R1 -> R2 à t0
        let first = svc
            .login("admin@sunustock.sn", "StrongPass#2026", &ctx)
            .await?;
        let r2_a = svc.refresh(&first.refresh_token, &ctx).await?;

        // 2. Rejeu concurrent de R1 à t0 + 10 s (dans la fenêtre de 15 s) -> toléré sans révocation
        clock.advance(Duration::seconds(10));
        let r2_b = svc.refresh(&first.refresh_token, &ctx).await?;
        assert_ne!(r2_b.refresh_token, r2_a.refresh_token);

        // 3. Rejeu de R1 exactement à la borne +15 s -> toléré
        clock.advance(Duration::seconds(5));
        let r2_c = svc.refresh(&first.refresh_token, &ctx).await?;
        assert_ne!(r2_c.refresh_token, r2_b.refresh_token);

        // 4. La famille est toujours valide : R2_a continue à tourner proprement
        let r3 = svc.refresh(&r2_a.refresh_token, &ctx).await?;
        assert_ne!(r3.refresh_token, r2_a.refresh_token);

        let actions: Vec<AuditAction> = audit
            .0
            .lock()
            .map_or_else(|_| vec![], |g| g.iter().map(AuditEvent::action).collect());
        assert_eq!(
            actions
                .iter()
                .filter(|a| **a == AuditAction::AuthRefreshGraceAccepted)
                .count(),
            2
        );
        assert!(
            !actions.contains(&AuditAction::AuthRefreshReuseDetected),
            "Aucune réutilisation suspecte ne doit être déclarée dans la fenêtre de grâce"
        );

        // 5. Réutilisation tardive à t0 + 16 s depuis la rotation initiale -> révocation globale
        clock.advance(Duration::seconds(1));
        assert_eq!(
            svc.refresh(&first.refresh_token, &ctx).await,
            Err(AppError::InvalidToken)
        );
        assert_eq!(
            svc.refresh(&r3.refresh_token, &ctx).await,
            Err(AppError::InvalidToken)
        );

        // 6. Logout révoque immédiatement la famille, même dans la fenêtre de grâce
        let s1 = svc
            .login("admin@sunustock.sn", "StrongPass#2026", &ctx)
            .await?;
        let s2 = svc.refresh(&s1.refresh_token, &ctx).await?;
        svc.logout(None, Some(&s2.refresh_token), &ctx).await?;
        clock.advance(Duration::seconds(2));
        assert_eq!(
            svc.refresh(&s1.refresh_token, &ctx).await,
            Err(AppError::InvalidToken)
        );
        Ok(())
    }

    #[tokio::test]
    async fn admin_cannot_deactivate_or_demote_last_active_admin() -> Result<(), AppError> {
        let (svc, _clock, _audit) = setup();
        let ctx = RequestContext::default();
        let admin_dto = svc
            .create_initial_admin("Admin Zig", "admin@sunustock.sn", "StrongPass#2026")
            .await?;
        let admin_principal = AuthenticatedPrincipal {
            user_id: UserId::from_uuid(admin_dto.id),
            email: Email::parse("admin@sunustock.sn")
                .map_err(|e| AppError::Internal(e.to_string()))?,
            role: Role::Admin,
        };

        assert!(matches!(
            svc.update_user_role(&admin_principal, admin_principal.user_id, "seller", &ctx)
                .await,
            Err(AppError::Conflict(_))
        ));
        assert!(matches!(
            svc.set_user_active(&admin_principal, admin_principal.user_id, false, &ctx)
                .await,
            Err(AppError::Conflict(_))
        ));
        Ok(())
    }

    #[tokio::test]
    async fn full_user_admin_and_session_edge_cases() -> Result<(), AppError> {
        let (svc, clock, _audit) = setup();
        let ctx = RequestContext::default();
        let admin_dto = svc
            .create_initial_admin("Admin Zig", "admin@sunustock.sn", "Casamance#2026!")
            .await?;
        let admin = AuthenticatedPrincipal {
            user_id: UserId::from_uuid(admin_dto.id),
            email: Email::parse("admin@sunustock.sn")
                .map_err(|e| AppError::Internal(e.to_string()))?,
            role: Role::Admin,
        };

        let create_req = CreateUserRequest {
            full_name: "Fatou Vendeuse".to_owned(),
            email: "fatou@sunustock.sn".to_owned(),
            phone: Some("+221771112233".to_owned()),
            password: "Boucotte#2026!".to_owned(),
            role: "seller".to_owned(),
        };
        let seller_dto = svc.create_user(&admin, &create_req, &ctx).await?;
        assert!(matches!(
            svc.create_user(&admin, &create_req, &ctx).await,
            Err(AppError::Conflict(_))
        ));

        assert_eq!(svc.list_users(&admin).await?.total, 2);
        let fetched = svc
            .get_user(&admin, UserId::from_uuid(seller_dto.id))
            .await?;
        assert_eq!(fetched.email, "fatou@sunustock.sn");
        let me = svc.me(UserId::from_uuid(seller_dto.id)).await?;
        assert_eq!(me.permissions.len(), 7);

        let seller_uid = UserId::from_uuid(seller_dto.id);
        assert_eq!(
            svc.change_password(seller_uid, "WrongPass#1", "NewStrong#2026!", &ctx)
                .await,
            Err(AppError::InvalidCredentials)
        );
        svc.change_password(seller_uid, "Boucotte#2026!", "NewStrong#2026!", &ctx)
            .await?;

        let session = svc
            .login("fatou@sunustock.sn", "NewStrong#2026!", &ctx)
            .await?;
        let principal = svc.authenticate_bearer(&session.access_token).await?;
        assert_eq!(principal.role, Role::Seller);

        svc.logout(Some(seller_uid), None, &ctx).await?;
        assert_eq!(
            svc.logout(None, None, &ctx).await,
            Err(AppError::InvalidToken)
        );

        let session2 = svc
            .login("fatou@sunustock.sn", "NewStrong#2026!", &ctx)
            .await?;
        clock.advance(Duration::days(8));
        assert_eq!(
            svc.refresh(&session2.refresh_token, &ctx).await,
            Err(AppError::InvalidToken)
        );

        svc.reset_user_password(&admin, seller_uid, "KandeReset#2026!", &ctx)
            .await?;
        assert!(matches!(
            svc.reset_user_password(&admin, seller_uid, "weak", &ctx)
                .await,
            Err(AppError::Validation { .. })
        ));
        Ok(())
    }

    struct MigratingFakeHasher;
    impl PasswordHasher for MigratingFakeHasher {
        fn active_algorithm_id(&self) -> &'static str {
            "v2:fake-upgraded"
        }
        fn identify_algorithm<'a>(&self, password_hash: &'a str) -> &'a str {
            if password_hash.starts_with("v2:fake-upgraded:") {
                "v2:fake-upgraded"
            } else {
                "v1:fake-legacy"
            }
        }
        fn needs_rehash(&self, password_hash: &str) -> bool {
            !password_hash.starts_with("v2:fake-upgraded:")
        }
        fn hash(&self, password: &str) -> Result<String, AppError> {
            Ok(format!("v2:fake-upgraded:{password}"))
        }
        fn verify(&self, password: &str, password_hash: &str) -> Result<bool, AppError> {
            Ok(password_hash == format!("v2:fake-upgraded:{password}")
                || password_hash == format!("v1:fake-legacy:{password}"))
        }
        fn verify_dummy(&self, _password: &str) {}
    }

    #[tokio::test]
    async fn login_transparently_migrates_legacy_password_hash_and_logs_audit()
    -> Result<(), AppError> {
        let t0 = Utc
            .with_ymd_and_hms(2026, 12, 6, 12, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        let audit = Arc::new(InMemoryAudit::default());
        let tokens = Arc::new(InMemoryTokens::new(audit.clone()));
        let users = Arc::new(InMemoryUsers::new(tokens.clone(), audit.clone()));
        let svc = AuthService::new(
            users.clone(),
            tokens,
            audit.clone(),
            Arc::new(MigratingFakeHasher),
            Arc::new(FakeTokens(Mutex::new(0))),
            Arc::new(FakeClock::new(t0)),
        );

        let uid = UserId::new();
        let email =
            Email::parse("legacy@sunustock.sn").map_err(|e| AppError::Internal(e.to_string()))?;
        let seed_audit = RequestContext::default().build_audit_event(
            Some(uid),
            AuditAction::UserCreated,
            AuditResourceType::User,
            Some(uid.as_uuid()),
            None,
            None,
            t0,
        );
        users
            .create(
                NewUserRecord {
                    id: uid,
                    full_name: "Utilisateur Legacy".to_owned(),
                    email: email.clone(),
                    phone: None,
                    password_hash: "v1:fake-legacy:Casamance#2026!".to_owned(),
                    role: Role::Seller,
                },
                &seed_audit,
            )
            .await?;

        let ctx = RequestContext {
            actor_ip: Some("127.0.0.1".to_owned()),
            ..RequestContext::default()
        };
        let session = svc
            .login("legacy@sunustock.sn", "Casamance#2026!", &ctx)
            .await?;
        assert_eq!(session.token_type, "Bearer");

        let updated = users
            .find_by_id(uid)
            .await?
            .ok_or(AppError::Internal("utilisateur introuvable".to_owned()))?;
        assert_eq!(updated.password_hash, "v2:fake-upgraded:Casamance#2026!");

        let rehash_events: Vec<AuditEvent> = audit.0.lock().map_or_else(
            |_| vec![],
            |g| {
                g.iter()
                    .filter(|e| e.action() == AuditAction::AuthPasswordRehashed)
                    .cloned()
                    .collect()
            },
        );
        assert_eq!(rehash_events.len(), 1);
        assert_eq!(
            rehash_events[0].before_state(),
            Some(&json!({ "algorithm": "v1:fake-legacy" }))
        );
        assert_eq!(
            rehash_events[0].after_state(),
            Some(&json!({ "algorithm": "v2:fake-upgraded" }))
        );

        let _ = svc
            .login("legacy@sunustock.sn", "Casamance#2026!", &ctx)
            .await?;
        let rehash_count = audit.0.lock().map_or(0, |g| {
            g.iter()
                .filter(|e| e.action() == AuditAction::AuthPasswordRehashed)
                .count()
        });
        assert_eq!(rehash_count, 1);
        Ok(())
    }
}
