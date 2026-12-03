//! Implémentations PostgreSQL (`SQLx`) des dépôts d'identité, sessions et audit.

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use std::str::FromStr;
use sunustock_application::{
    AppError, AuditLogRepository, NewUserRecord, RefreshTokenRepository, UserRepository,
};
use sunustock_domain::{
    AuditEntry, BoxFuture, Email, RefreshTokenRecord, Role, UserAccount, UserId,
};
use uuid::Uuid;

struct UserDbRow {
    id: Uuid,
    full_name: String,
    email: String,
    phone: Option<String>,
    password_hash: String,
    role: String,
    is_active: bool,
    failed_login_attempts: i16,
    locked_until: Option<DateTime<Utc>>,
    last_login_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<UserDbRow> for UserAccount {
    type Error = AppError;

    fn try_from(row: UserDbRow) -> Result<Self, Self::Error> {
        let email = Email::parse(&row.email)
            .map_err(|err| AppError::Internal(format!("email DB invalide: {err}")))?;
        let role = Role::from_str(&row.role)
            .map_err(|err| AppError::Internal(format!("rôle DB invalide: {err}")))?;
        Ok(Self {
            id: UserId::from_uuid(row.id),
            full_name: row.full_name,
            email,
            phone: row.phone,
            password_hash: row.password_hash,
            role,
            is_active: row.is_active,
            failed_login_attempts: row.failed_login_attempts,
            locked_until: row.locked_until,
            last_login_at: row.last_login_at,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

/// Dépôt PostgreSQL des utilisateurs (`users`).
#[derive(Clone)]
pub struct PgUserRepository {
    pool: PgPool,
}

impl PgUserRepository {
    /// Crée le dépôt à partir du pool `SQLx`.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl UserRepository for PgUserRepository {
    fn find_by_id(&self, id: UserId) -> BoxFuture<'_, Result<Option<UserAccount>, AppError>> {
        Box::pin(async move {
            let row = sqlx::query_as!(
                UserDbRow,
                r#"
                SELECT
                    id,
                    full_name,
                    email::TEXT AS "email!",
                    phone,
                    password_hash,
                    role::TEXT AS "role!",
                    is_active,
                    failed_login_attempts,
                    locked_until,
                    last_login_at,
                    created_at,
                    updated_at
                FROM users
                WHERE id = $1 AND deleted_at IS NULL
                "#,
                id.as_uuid()
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            row.map(UserAccount::try_from).transpose()
        })
    }

    fn find_by_email(&self, email: &Email) -> BoxFuture<'_, Result<Option<UserAccount>, AppError>> {
        let email_str = email.as_str().to_owned();
        Box::pin(async move {
            let row = sqlx::query_as!(
                UserDbRow,
                r#"
                SELECT
                    id,
                    full_name,
                    email::TEXT AS "email!",
                    phone,
                    password_hash,
                    role::TEXT AS "role!",
                    is_active,
                    failed_login_attempts,
                    locked_until,
                    last_login_at,
                    created_at,
                    updated_at
                FROM users
                WHERE email = $1::TEXT::CITEXT AND deleted_at IS NULL
                "#,
                email_str
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            row.map(UserAccount::try_from).transpose()
        })
    }

    fn list_all(&self) -> BoxFuture<'_, Result<Vec<UserAccount>, AppError>> {
        Box::pin(async move {
            let rows = sqlx::query_as!(
                UserDbRow,
                r#"
                SELECT
                    id,
                    full_name,
                    email::TEXT AS "email!",
                    phone,
                    password_hash,
                    role::TEXT AS "role!",
                    is_active,
                    failed_login_attempts,
                    locked_until,
                    last_login_at,
                    created_at,
                    updated_at
                FROM users
                WHERE deleted_at IS NULL
                ORDER BY created_at ASC
                "#
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            rows.into_iter().map(UserAccount::try_from).collect()
        })
    }

    fn count_active_admins(&self) -> BoxFuture<'_, Result<i64, AppError>> {
        Box::pin(async move {
            sqlx::query_scalar!(
                r#"
                SELECT COUNT(*) AS "count!"
                FROM users
                WHERE role = 'admin' AND is_active = TRUE AND deleted_at IS NULL
                "#
            )
            .fetch_one(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))
        })
    }

    fn create(&self, new_user: NewUserRecord) -> BoxFuture<'_, Result<UserAccount, AppError>> {
        Box::pin(async move {
            let role_str = new_user.role.as_str().to_owned();
            let email_str = new_user.email.as_str().to_owned();
            let row = sqlx::query_as!(
                UserDbRow,
                r#"
                INSERT INTO users (id, full_name, email, phone, password_hash, role)
                VALUES ($1, $2, $3::TEXT::CITEXT, $4, $5, $6::TEXT::user_role)
                RETURNING
                    id,
                    full_name,
                    email::TEXT AS "email!",
                    phone,
                    password_hash,
                    role::TEXT AS "role!",
                    is_active,
                    failed_login_attempts,
                    locked_until,
                    last_login_at,
                    created_at,
                    updated_at
                "#,
                new_user.id.as_uuid(),
                new_user.full_name,
                email_str,
                new_user.phone,
                new_user.password_hash,
                role_str
            )
            .fetch_one(&self.pool)
            .await
            .map_err(|err| {
                if let sqlx::Error::Database(db_err) = &err
                    && db_err.code().as_deref() == Some("23505")
                {
                    return AppError::Conflict(
                        "un compte existe déjà avec cette adresse email".to_owned(),
                    );
                }
                AppError::Internal(err.to_string())
            })?;

            UserAccount::try_from(row)
        })
    }

    fn update_login_state(
        &self,
        id: UserId,
        failed_attempts: i16,
        locked_until: Option<DateTime<Utc>>,
        last_login_at: Option<DateTime<Utc>>,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            sqlx::query!(
                r#"
                UPDATE users
                SET failed_login_attempts = $2,
                    locked_until = $3,
                    last_login_at = COALESCE($4, last_login_at)
                WHERE id = $1
                "#,
                id.as_uuid(),
                failed_attempts,
                locked_until,
                last_login_at
            )
            .execute(&self.pool)
            .await
            .map(|_| ())
            .map_err(|err| AppError::Internal(err.to_string()))
        })
    }

    fn update_password(
        &self,
        id: UserId,
        new_password_hash: &str,
        clear_lockout: bool,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        let hash = new_password_hash.to_owned();
        Box::pin(async move {
            if clear_lockout {
                sqlx::query!(
                    r#"
                    UPDATE users
                    SET password_hash = $2,
                        failed_login_attempts = 0,
                        locked_until = NULL
                    WHERE id = $1
                    "#,
                    id.as_uuid(),
                    hash
                )
                .execute(&self.pool)
                .await
            } else {
                sqlx::query!(
                    r#"
                    UPDATE users
                    SET password_hash = $2
                    WHERE id = $1
                    "#,
                    id.as_uuid(),
                    hash
                )
                .execute(&self.pool)
                .await
            }
            .map(|_| ())
            .map_err(|err| AppError::Internal(err.to_string()))
        })
    }

    fn update_role(&self, id: UserId, role: Role) -> BoxFuture<'_, Result<UserAccount, AppError>> {
        Box::pin(async move {
            let role_str = role.as_str().to_owned();
            let row = sqlx::query_as!(
                UserDbRow,
                r#"
                UPDATE users
                SET role = $2::TEXT::user_role
                WHERE id = $1 AND deleted_at IS NULL
                RETURNING
                    id,
                    full_name,
                    email::TEXT AS "email!",
                    phone,
                    password_hash,
                    role::TEXT AS "role!",
                    is_active,
                    failed_login_attempts,
                    locked_until,
                    last_login_at,
                    created_at,
                    updated_at
                "#,
                id.as_uuid(),
                role_str
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?
            .ok_or(AppError::NotFound {
                resource: "utilisateur",
            })?;

            UserAccount::try_from(row)
        })
    }

    fn update_active(
        &self,
        id: UserId,
        is_active: bool,
    ) -> BoxFuture<'_, Result<UserAccount, AppError>> {
        Box::pin(async move {
            let row = sqlx::query_as!(
                UserDbRow,
                r#"
                UPDATE users
                SET is_active = $2
                WHERE id = $1 AND deleted_at IS NULL
                RETURNING
                    id,
                    full_name,
                    email::TEXT AS "email!",
                    phone,
                    password_hash,
                    role::TEXT AS "role!",
                    is_active,
                    failed_login_attempts,
                    locked_until,
                    last_login_at,
                    created_at,
                    updated_at
                "#,
                id.as_uuid(),
                is_active
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?
            .ok_or(AppError::NotFound {
                resource: "utilisateur",
            })?;

            UserAccount::try_from(row)
        })
    }
}

/// Dépôt PostgreSQL des refresh tokens hachés (`refresh_tokens`).
#[derive(Clone)]
pub struct PgRefreshTokenRepository {
    pool: PgPool,
}

impl PgRefreshTokenRepository {
    /// Crée le dépôt à partir du pool `SQLx`.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl RefreshTokenRepository for PgRefreshTokenRepository {
    fn insert(&self, record: RefreshTokenRecord) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            sqlx::query!(
                r#"
                INSERT INTO refresh_tokens (id, user_id, token_hash, family_id, expires_at, created_at)
                VALUES ($1, $2, $3, $4, $5, $6)
                "#,
                record.id,
                record.user_id.as_uuid(),
                record.token_hash,
                record.family_id,
                record.expires_at,
                record.created_at
            )
            .execute(&self.pool)
            .await
            .map(|_| ())
            .map_err(|err| AppError::Internal(err.to_string()))
        })
    }

    fn find_by_hash(
        &self,
        token_hash: &str,
    ) -> BoxFuture<'_, Result<Option<RefreshTokenRecord>, AppError>> {
        let hash = token_hash.to_owned();
        Box::pin(async move {
            let row = sqlx::query!(
                r#"
                SELECT
                    id,
                    user_id,
                    token_hash,
                    family_id,
                    replaced_by_token_id,
                    expires_at,
                    revoked_at,
                    created_at
                FROM refresh_tokens
                WHERE token_hash = $1
                "#,
                hash
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            Ok(row.map(|r| RefreshTokenRecord {
                id: r.id,
                user_id: UserId::from_uuid(r.user_id),
                token_hash: r.token_hash,
                family_id: r.family_id,
                replaced_by_token_id: r.replaced_by_token_id,
                expires_at: r.expires_at,
                revoked_at: r.revoked_at,
                created_at: r.created_at,
            }))
        })
    }

    fn rotate(
        &self,
        old_token_id: Uuid,
        new_record: RefreshTokenRecord,
        revoked_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let mut tx = self
                .pool
                .begin()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            sqlx::query!(
                r#"
                INSERT INTO refresh_tokens (id, user_id, token_hash, family_id, expires_at, created_at)
                VALUES ($1, $2, $3, $4, $5, $6)
                "#,
                new_record.id,
                new_record.user_id.as_uuid(),
                new_record.token_hash,
                new_record.family_id,
                new_record.expires_at,
                new_record.created_at
            )
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            let updated = sqlx::query!(
                r#"
                UPDATE refresh_tokens
                SET revoked_at = $2,
                    replaced_by_token_id = $3
                WHERE id = $1 AND revoked_at IS NULL
                "#,
                old_token_id,
                revoked_at,
                new_record.id
            )
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            if updated.rows_affected() != 1 {
                let _ = tx.rollback().await;
                return Err(AppError::InvalidToken);
            }

            tx.commit()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))
        })
    }

    fn revoke_family(
        &self,
        family_id: Uuid,
        revoked_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<u64, AppError>> {
        Box::pin(async move {
            sqlx::query!(
                r#"
                UPDATE refresh_tokens
                SET revoked_at = $2
                WHERE family_id = $1 AND revoked_at IS NULL
                "#,
                family_id,
                revoked_at
            )
            .execute(&self.pool)
            .await
            .map(|res| res.rows_affected())
            .map_err(|err| AppError::Internal(err.to_string()))
        })
    }

    fn revoke_all_for_user(
        &self,
        user_id: UserId,
        revoked_at: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<u64, AppError>> {
        Box::pin(async move {
            sqlx::query!(
                r#"
                UPDATE refresh_tokens
                SET revoked_at = $2
                WHERE user_id = $1 AND revoked_at IS NULL
                "#,
                user_id.as_uuid(),
                revoked_at
            )
            .execute(&self.pool)
            .await
            .map(|res| res.rows_affected())
            .map_err(|err| AppError::Internal(err.to_string()))
        })
    }
}

/// Dépôt PostgreSQL du journal d'audit chaîné SHA-256 (`audit_log`).
#[derive(Clone)]
pub struct PgAuditLogRepository {
    pool: PgPool,
}

impl PgAuditLogRepository {
    /// Crée le dépôt à partir du pool `SQLx`.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl AuditLogRepository for PgAuditLogRepository {
    fn append(&self, entry: AuditEntry) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let actor_uuid = entry.actor_id.map(UserId::as_uuid);
            let validated_ip: Option<String> = entry
                .actor_ip
                .as_deref()
                .and_then(|raw| raw.parse::<std::net::IpAddr>().ok())
                .map(|ip| ip.to_string());

            sqlx::query!(
                r#"
                INSERT INTO audit_log (
                    actor_id, actor_ip, action, resource_type, resource_id, before_state, after_state
                )
                VALUES ($1, $2::TEXT::INET, $3, $4, $5, $6, $7)
                "#,
                actor_uuid,
                validated_ip,
                entry.action,
                entry.resource_type,
                entry.resource_id,
                entry.before_state,
                entry.after_state
            )
            .execute(&self.pool)
            .await
            .map(|_| ())
            .map_err(|err| AppError::Internal(err.to_string()))
        })
    }
}
