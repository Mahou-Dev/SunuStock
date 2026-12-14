//! Implémentations PostgreSQL (`SQLx`) des dépôts d'identité et sessions,
//! garantissant l'écriture atomique dans `audit_log` via [`AuditedTx`].

use crate::audit_repos::{AuditWriteFaultHook, AuditedTx};
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use std::str::FromStr;
use sunustock_application::{
    AppError, NewUserRecord, RefreshRotationOutcome, RefreshTokenRepository, RotateOrGraceCommand,
    UserRepository,
};
use sunustock_domain::{
    AuditEvent, BoxFuture, Email, RefreshTokenRecord, Role, UserAccount, UserId,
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

/// Dépôt PostgreSQL des utilisateurs (`users`) avec atomicité d'audit (`AuditedTx`).
#[derive(Clone)]
pub struct PgUserRepository {
    pool: PgPool,
    audit_fault_hook: Option<AuditWriteFaultHook>,
}

impl PgUserRepository {
    /// Crée le dépôt à partir du pool `SQLx`.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            audit_fault_hook: None,
        }
    }

    /// Attache un hook d'injection d'erreur d'audit (tests d'atomicité uniquement).
    #[must_use]
    pub fn with_audit_fault_hook(mut self, hook: AuditWriteFaultHook) -> Self {
        self.audit_fault_hook = Some(hook);
        self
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

    fn create(
        &self,
        new_user: NewUserRecord,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<UserAccount, AppError>> {
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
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
            .fetch_one(tx.conn())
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

            let account = UserAccount::try_from(row)?;
            tx.commit_with_audit(&[audit]).await?;
            Ok(account)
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
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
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
            .execute(tx.conn())
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            tx.commit_with_audit(&events).await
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
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            sqlx::query!(
                r#"
                UPDATE users
                SET failed_login_attempts = 0,
                    locked_until = NULL,
                    last_login_at = $2
                WHERE id = $1
                "#,
                id.as_uuid(),
                last_login_at
            )
            .execute(tx.conn())
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            sqlx::query!(
                r#"
                INSERT INTO refresh_tokens (id, user_id, token_hash, family_id, expires_at, created_at)
                VALUES ($1, $2, $3, $4, $5, $6)
                "#,
                refresh_record.id,
                refresh_record.user_id.as_uuid(),
                refresh_record.token_hash,
                refresh_record.family_id,
                refresh_record.expires_at,
                refresh_record.created_at
            )
            .execute(tx.conn())
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            tx.commit_with_audit(&events).await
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
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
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
                .execute(tx.conn())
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
                .execute(tx.conn())
                .await
            }
            .map_err(|err| AppError::Internal(err.to_string()))?;

            if let Some(revoked_at) = revoke_tokens_at {
                sqlx::query!(
                    r#"
                    UPDATE refresh_tokens
                    SET revoked_at = $2
                    WHERE user_id = $1 AND revoked_at IS NULL
                    "#,
                    id.as_uuid(),
                    revoked_at
                )
                .execute(tx.conn())
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;
            }

            tx.commit_with_audit(&[audit]).await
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
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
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
            .fetch_optional(tx.conn())
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?
            .ok_or(AppError::NotFound {
                resource: "utilisateur",
            })?;

            let account = UserAccount::try_from(row)?;
            tx.commit_with_audit(&[audit]).await?;
            Ok(account)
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
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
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
            .fetch_optional(tx.conn())
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?
            .ok_or(AppError::NotFound {
                resource: "utilisateur",
            })?;

            if let Some(revoked_at) = revoke_tokens_at {
                sqlx::query!(
                    r#"
                    UPDATE refresh_tokens
                    SET revoked_at = $2
                    WHERE user_id = $1 AND revoked_at IS NULL
                    "#,
                    id.as_uuid(),
                    revoked_at
                )
                .execute(tx.conn())
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;
            }

            let account = UserAccount::try_from(row)?;
            tx.commit_with_audit(&[audit]).await?;
            Ok(account)
        })
    }
}

/// Dépôt PostgreSQL des refresh tokens hachés (`refresh_tokens`) avec atomicité d'audit.
#[derive(Clone)]
pub struct PgRefreshTokenRepository {
    pool: PgPool,
    audit_fault_hook: Option<AuditWriteFaultHook>,
}

impl PgRefreshTokenRepository {
    /// Crée le dépôt à partir du pool `SQLx`.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            audit_fault_hook: None,
        }
    }

    /// Attache un hook d'injection d'erreur d'audit (tests d'atomicité uniquement).
    #[must_use]
    pub fn with_audit_fault_hook(mut self, hook: AuditWriteFaultHook) -> Self {
        self.audit_fault_hook = Some(hook);
        self
    }
}

async fn lock_refresh_family(
    conn: &mut sqlx::PgConnection,
    family_id: Uuid,
) -> Result<(), AppError> {
    let lock_key = format!("sunustock.refresh_family.{family_id}");
    sqlx::query!(
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        lock_key
    )
    .execute(conn)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;
    Ok(())
}

async fn insert_refresh_token_tx(
    conn: &mut sqlx::PgConnection,
    record: &RefreshTokenRecord,
) -> Result<(), AppError> {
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
    .execute(conn)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;
    Ok(())
}

async fn handle_active_token_rotation(
    tx: &mut AuditedTx<'_>,
    cmd: RotateOrGraceCommand,
    is_expired: bool,
) -> Result<RefreshRotationOutcome, AppError> {
    if is_expired {
        sqlx::query!(
            r#"
            UPDATE refresh_tokens
            SET revoked_at = $2
            WHERE family_id = $1 AND revoked_at IS NULL
            "#,
            cmd.family_id,
            cmd.now
        )
        .execute(tx.conn())
        .await
        .map_err(|err| AppError::Internal(err.to_string()))?;
        return Ok(RefreshRotationOutcome::Expired);
    }

    insert_refresh_token_tx(tx.conn(), &cmd.new_record).await?;
    sqlx::query!(
        r#"
        UPDATE refresh_tokens
        SET revoked_at = $2,
            replaced_by_token_id = $3
        WHERE id = $1
        "#,
        cmd.token_id,
        cmd.now,
        cmd.new_record.id
    )
    .execute(tx.conn())
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;
    Ok(RefreshRotationOutcome::Rotated)
}

impl RefreshTokenRepository for PgRefreshTokenRepository {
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
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            insert_refresh_token_tx(tx.conn(), &new_record).await?;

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
            .execute(tx.conn())
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            if updated.rows_affected() != 1 {
                return Err(AppError::InvalidToken);
            }

            tx.commit_with_audit(&[audit]).await
        })
    }

    fn rotate_with_grace(
        &self,
        cmd: RotateOrGraceCommand,
    ) -> BoxFuture<'_, Result<RefreshRotationOutcome, AppError>> {
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            lock_refresh_family(tx.conn(), cmd.family_id).await?;

            let row = sqlx::query!(
                r#"
                SELECT
                    id,
                    user_id,
                    family_id,
                    replaced_by_token_id,
                    expires_at,
                    revoked_at
                FROM refresh_tokens
                WHERE id = $1
                FOR UPDATE
                "#,
                cmd.token_id
            )
            .fetch_optional(tx.conn())
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?
            .ok_or(AppError::InvalidToken)?;

            if row.revoked_at.is_none() && row.replaced_by_token_id.is_none() {
                let is_expired = row.expires_at <= cmd.now;
                let audit = if is_expired {
                    cmd.expired_audit.clone()
                } else {
                    cmd.rotate_audit.clone()
                };
                let outcome = handle_active_token_rotation(&mut tx, cmd, is_expired).await?;
                tx.commit_with_audit(&[audit]).await?;
                return Ok(outcome);
            }

            if let (Some(revoked_at), Some(_)) = (row.revoked_at, row.replaced_by_token_id) {
                let elapsed = cmd.now.signed_duration_since(revoked_at);
                let within_window = cmd.grace_seconds > 0
                    && row.expires_at > cmd.now
                    && elapsed >= chrono::Duration::zero()
                    && elapsed <= chrono::Duration::seconds(cmd.grace_seconds);
                if within_window {
                    let has_active = sqlx::query_scalar!(
                        r#"
                        SELECT EXISTS(
                            SELECT 1
                            FROM refresh_tokens
                            WHERE family_id = $1
                              AND revoked_at IS NULL
                              AND expires_at > $2
                        ) AS "has_active!"
                        "#,
                        row.family_id,
                        cmd.now
                    )
                    .fetch_one(tx.conn())
                    .await
                    .map_err(|err| AppError::Internal(err.to_string()))?;

                    if has_active {
                        insert_refresh_token_tx(tx.conn(), &cmd.new_record).await?;
                        tx.commit_with_audit(&[cmd.grace_audit]).await?;
                        return Ok(RefreshRotationOutcome::GraceAccepted {
                            elapsed_seconds: elapsed.num_seconds(),
                        });
                    }
                }
            }

            sqlx::query!(
                r#"
                UPDATE refresh_tokens
                SET revoked_at = $3
                WHERE (family_id = $1 OR user_id = $2) AND revoked_at IS NULL
                "#,
                row.family_id,
                row.user_id,
                cmd.now
            )
            .execute(tx.conn())
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            tx.commit_with_audit(&[cmd.reuse_audit]).await?;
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
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            lock_refresh_family(tx.conn(), family_id).await?;
            let res = sqlx::query!(
                r#"
                UPDATE refresh_tokens
                SET revoked_at = $2
                WHERE family_id = $1 AND revoked_at IS NULL
                "#,
                family_id,
                revoked_at
            )
            .execute(tx.conn())
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            tx.commit_with_audit(&[audit]).await?;
            Ok(res.rows_affected())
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
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            lock_refresh_family(tx.conn(), family_id).await?;
            let res = sqlx::query!(
                r#"
                UPDATE refresh_tokens
                SET revoked_at = $3
                WHERE (family_id = $1 OR user_id = $2) AND revoked_at IS NULL
                "#,
                family_id,
                user_id.as_uuid(),
                revoked_at
            )
            .execute(tx.conn())
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            tx.commit_with_audit(&[audit]).await?;
            Ok(res.rows_affected())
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
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let res = sqlx::query!(
                r#"
                UPDATE refresh_tokens
                SET revoked_at = $2
                WHERE user_id = $1 AND revoked_at IS NULL
                "#,
                user_id.as_uuid(),
                revoked_at
            )
            .execute(tx.conn())
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            tx.commit_with_audit(&[audit]).await?;
            Ok(res.rows_affected())
        })
    }
}
