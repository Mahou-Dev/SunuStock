//! Worker asynchrone `SunuStock` :
//! 1. Consommation temps-réel de `domain_events_outbox` (P8) → création / escalade / résolution
//!    d'alertes (< 1 s de latence) ;
//! 2. Balayage quotidien planifié à `07:00 Africa/Dakar` (`tokio-cron-scheduler`) sous verrou
//!    consultatif transactionnel `pg_try_advisory_xact_lock` (seuils + péremptions J-30/J-7/expiré) ;
//! 3. Expédition persistée (`notification_outbox`) par lots `FOR UPDATE SKIP LOCKED`, reprise après
//!    crash, digest SMS, plafond journalier avec bascule email/`in_app` et retry backoff + jitter ;
//! 4. Arrêt propre sur signal (`SIGINT` / `SIGTERM`) via [`CancellationToken`].

use chrono_tz::Africa::Dakar;
use std::time::Duration;
use sunustock_application::{AlertProcessorService, DEFAULT_RECONCILE_BATCH_SIZE, HealthService};
use sunustock_infrastructure::PgPaymentReconciler;
use tokio_cron_scheduler::{Job, JobScheduler};
use tokio_util::sync::CancellationToken;

/// Nom du service worker.
pub const WORKER_NAME: &str = "sunustock-worker";

/// Version issue de `Cargo.toml`.
pub const WORKER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Configuration opérationnelle des boucles du worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerRuntimeConfig {
    /// Cadence de polling de `domain_events_outbox` (ms, défaut `500`).
    pub outbox_poll_ms: u64,
    /// Cadence de polling de `notification_outbox` (ms, défaut `1000`).
    pub dispatch_poll_ms: u64,
    /// Expression CRON 6 champs (secondes incluses) exécutée en fuseau `Africa/Dakar`
    /// (défaut `"0 0 7 * * *"` = tous les jours à 07:00:00 `Africa/Dakar`).
    pub sweep_cron: String,
    /// Taille de lot pour la consommation d'événements de domaine.
    pub outbox_batch_size: i64,
    /// Taille de lot pour l'expédition de notifications.
    pub dispatch_batch_size: i64,
    /// Cadence de réconciliation des paiements Wave `pending/initiated` en secondes (défaut `60`).
    pub payment_reconcile_poll_secs: u64,
    /// Âge minimal (secondes) avant réconciliation automatique d'un paiement `initiated` (défaut `120`).
    pub payment_reconcile_min_age_secs: i64,
    /// Taille de lot pour la réconciliation des paiements Wave.
    pub payment_reconcile_batch_size: usize,
}

impl Default for WorkerRuntimeConfig {
    fn default() -> Self {
        Self {
            outbox_poll_ms: 500,
            dispatch_poll_ms: 1_000,
            sweep_cron: "0 0 7 * * *".to_owned(),
            outbox_batch_size: 50,
            dispatch_batch_size: 50,
            payment_reconcile_poll_secs: 60,
            payment_reconcile_min_age_secs: 120,
            payment_reconcile_batch_size: DEFAULT_RECONCILE_BATCH_SIZE,
        }
    }
}

/// Résultat d'une itération de vérification du worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerTickSummary {
    /// Indique si les dépendances du worker (PostgreSQL) sont prêtes.
    pub dependencies_ready: bool,
}

/// Exécute un cycle de vérification de santé du worker.
pub async fn run_health_tick(health: &HealthService) -> WorkerTickSummary {
    let report = health.readiness().await;
    WorkerTickSummary {
        dependencies_ready: report.is_ready(),
    }
}

/// Démarre le runtime complet du worker (planificateur CRON `Africa/Dakar`, consommateur outbox
/// temps-réel, dispatcher SMTP/SMS et réconciliation périodique des paiements Wave)
/// jusqu'à l'annulation de `shutdown`.
pub async fn run_worker_runtime(
    processor: AlertProcessorService,
    health: HealthService,
    config: WorkerRuntimeConfig,
    shutdown: CancellationToken,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    run_worker_runtime_with_payments(processor, None, health, config, shutdown).await
}

async fn start_daily_sweep_scheduler(
    processor: &AlertProcessorService,
    cron_expr: &str,
) -> Result<JobScheduler, Box<dyn std::error::Error + Send + Sync>> {
    let scheduler = JobScheduler::new().await?;
    let sweep_processor = processor.clone();
    let daily_job = Job::new_async_tz(cron_expr, Dakar, move |_job_id, _lock| {
        let proc_clone = sweep_processor.clone();
        Box::pin(async move {
            match proc_clone.run_scheduled_sweep().await {
                Ok(sum) => tracing::info!(
                    lock_acquired = sum.lock_acquired,
                    stock_pairs = sum.stock_pairs_evaluated,
                    batches = sum.batches_evaluated,
                    alerts_opened = sum.alerts_opened,
                    alerts_resolved = sum.alerts_resolved,
                    notifications_enqueued = sum.notifications_enqueued,
                    "Balayage quotidien alertes (Africa/Dakar) terminé"
                ),
                Err(err) => tracing::error!(error = %err, "Échec du balayage quotidien alertes"),
            }
        })
    })?;
    scheduler.add(daily_job).await?;
    scheduler.start().await?;
    Ok(scheduler)
}

/// Variante complète acceptant un [`PgPaymentReconciler`] pour la réconciliation périodique Wave.
pub async fn run_worker_runtime_with_payments(
    processor: AlertProcessorService,
    payment_reconciler: Option<PgPaymentReconciler>,
    health: HealthService,
    config: WorkerRuntimeConfig,
    shutdown: CancellationToken,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut scheduler = start_daily_sweep_scheduler(&processor, &config.sweep_cron).await?;

    tracing::info!(
        service = WORKER_NAME,
        version = WORKER_VERSION,
        sweep_cron = %config.sweep_cron,
        timezone = "Africa/Dakar",
        outbox_poll_ms = config.outbox_poll_ms,
        dispatch_poll_ms = config.dispatch_poll_ms,
        "Worker SunuStock opérationnel"
    );

    let mut outbox_tick =
        tokio::time::interval(Duration::from_millis(config.outbox_poll_ms.max(50)));
    let mut dispatch_tick =
        tokio::time::interval(Duration::from_millis(config.dispatch_poll_ms.max(100)));
    let mut payment_reconcile_tick = tokio::time::interval(Duration::from_secs(
        config.payment_reconcile_poll_secs.max(1),
    ));
    let mut health_tick = tokio::time::interval(Duration::from_secs(60));
    outbox_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    dispatch_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    payment_reconcile_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    health_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            biased;
            () = shutdown.cancelled() => {
                tracing::info!(service = WORKER_NAME, "Signal d'arrêt reçu — extinction propre du worker");
                break;
            }
            _ = outbox_tick.tick() => {
                match processor.process_domain_events(config.outbox_batch_size).await {
                    Ok(sum) if sum.events_processed > 0 => {
                        tracing::info!(
                            events_processed = sum.events_processed,
                            alerts_opened = sum.alerts_opened,
                            alerts_resolved = sum.alerts_resolved,
                            notifications_enqueued = sum.notifications_enqueued,
                            "Lot domain_events_outbox traité"
                        );
                    }
                    Ok(_) => {}
                    Err(err) => tracing::error!(error = %err, "Erreur consommation domain_events_outbox"),
                }
            }
            _ = dispatch_tick.tick() => {
                match processor.dispatch_pending_notifications(config.dispatch_batch_size).await {
                    Ok(sum) if sum.claimed > 0 || sum.recovered_stale > 0 => {
                        tracing::info!(
                            recovered_stale = sum.recovered_stale,
                            claimed = sum.claimed,
                            sent = sum.sent,
                            retried = sum.retried,
                            failed = sum.failed,
                            quota_fallbacks = sum.quota_fallbacks,
                            digests_merged = sum.digests_merged,
                            "Lot notification_outbox traité"
                        );
                    }
                    Ok(_) => {}
                    Err(err) => tracing::error!(error = %err, "Erreur dispatch notification_outbox"),
                }
            }
            _ = payment_reconcile_tick.tick() => {
                if let Some(ref reconciler) = payment_reconciler {
                    run_payment_reconcile_tick(reconciler, &config).await;
                }
            }
            _ = health_tick.tick() => {
                let summary = run_health_tick(&health).await;
                tracing::info!(
                    dependencies_ready = summary.dependencies_ready,
                    "Tick de supervision worker exécuté"
                );
            }
        }
    }

    scheduler.shutdown().await?;
    tracing::info!(service = WORKER_NAME, "Worker SunuStock arrêté proprement");
    Ok(())
}

async fn run_payment_reconcile_tick(
    reconciler: &PgPaymentReconciler,
    config: &WorkerRuntimeConfig,
) {
    match reconciler
        .run_cycle(
            config.payment_reconcile_min_age_secs,
            config.payment_reconcile_batch_size,
        )
        .await
    {
        Ok(Some(sum)) if sum.inspected > 0 => {
            tracing::info!(
                inspected = sum.inspected,
                confirmed = sum.confirmed,
                failed = sum.failed,
                reference_attached = sum.reference_attached,
                still_pending = sum.still_pending,
                errors = sum.errors,
                "Cycle de réconciliation paiements Wave terminé"
            );
        }
        Ok(_) => {}
        Err(err) => tracing::error!(error = %err, "Erreur réconciliation paiements Wave"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, Utc};
    use std::sync::Arc;
    use sunustock_application::{
        AlertEvaluationEngine, AlertProcessorConfig, AppError, ClaimedNotification, Clock,
        EmailMessage, EmailSender, NewOutboxNotification, NotificationListQuery,
        NotificationOutboxRepository, NotificationPage, OutboxProcessSummary, SmsMessage,
        SmsSender, SweepSummary,
    };
    use sunustock_domain::{
        AlertChannel, AuditEvent, BoxFuture, DomainError, NotificationId, ReadinessProbe,
    };
    use sunustock_shared::NotificationOutboxDto;
    use uuid::Uuid;

    struct OkProbe;
    impl ReadinessProbe for OkProbe {
        fn name(&self) -> &'static str {
            "postgres"
        }

        fn check(&self) -> BoxFuture<'_, Result<(), DomainError>> {
            Box::pin(async { Ok(()) })
        }
    }

    struct StubEngine;
    impl AlertEvaluationEngine for StubEngine {
        fn process_outbox_batch(
            &self,
            _: DateTime<Utc>,
            _: i64,
        ) -> BoxFuture<'_, Result<OutboxProcessSummary, AppError>> {
            Box::pin(async { Ok(OutboxProcessSummary::default()) })
        }
        fn run_global_sweep(
            &self,
            _: DateTime<Utc>,
        ) -> BoxFuture<'_, Result<SweepSummary, AppError>> {
            Box::pin(async { Ok(SweepSummary::default()) })
        }
    }

    struct StubNotifs;
    impl NotificationOutboxRepository for StubNotifs {
        fn list(
            &self,
            _: &NotificationListQuery,
        ) -> BoxFuture<'_, Result<NotificationPage, AppError>> {
            Box::pin(async {
                Ok(NotificationPage {
                    items: Vec::new(),
                    next_cursor: None,
                    has_more: false,
                })
            })
        }
        fn find_by_id(
            &self,
            _: NotificationId,
        ) -> BoxFuture<'_, Result<Option<NotificationOutboxDto>, AppError>> {
            Box::pin(async { Ok(None) })
        }
        fn retry_failed(
            &self,
            _: NotificationId,
            _: DateTime<Utc>,
            _: &AuditEvent,
        ) -> BoxFuture<'_, Result<NotificationOutboxDto, AppError>> {
            Box::pin(async {
                Err(AppError::NotFound {
                    resource: "notification",
                })
            })
        }
        fn recover_stale_processing(
            &self,
            _: DateTime<Utc>,
        ) -> BoxFuture<'_, Result<u64, AppError>> {
            Box::pin(async { Ok(0) })
        }
        fn claim_due_batch(
            &self,
            _: DateTime<Utc>,
            _: i64,
        ) -> BoxFuture<'_, Result<Vec<ClaimedNotification>, AppError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn count_sent_since(
            &self,
            _: AlertChannel,
            _: &str,
            _: DateTime<Utc>,
        ) -> BoxFuture<'_, Result<u32, AppError>> {
            Box::pin(async { Ok(0) })
        }
        fn mark_sent(
            &self,
            _: NotificationId,
            _: DateTime<Utc>,
            _: Option<&[Uuid]>,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            Box::pin(async { Ok(()) })
        }
        fn mark_merged_into_digest(
            &self,
            _: NotificationId,
            _: NotificationId,
            _: DateTime<Utc>,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            Box::pin(async { Ok(()) })
        }
        fn schedule_retry(
            &self,
            _: NotificationId,
            _: i16,
            _: DateTime<Utc>,
            _: &str,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            Box::pin(async { Ok(()) })
        }
        fn mark_failed(
            &self,
            _: NotificationId,
            _: i16,
            _: &str,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            Box::pin(async { Ok(()) })
        }
        fn mark_quota_exceeded_with_fallback(
            &self,
            _: NotificationId,
            _: &str,
            _: AlertChannel,
            _: Option<&NewOutboxNotification>,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            Box::pin(async { Ok(()) })
        }
    }

    struct NoopEmail;
    impl EmailSender for NoopEmail {
        fn send(&self, _: &EmailMessage) -> BoxFuture<'_, Result<(), AppError>> {
            Box::pin(async { Ok(()) })
        }
    }

    struct NoopSms;
    impl SmsSender for NoopSms {
        fn provider_name(&self) -> &'static str {
            "noop"
        }
        fn send(&self, _: &SmsMessage) -> BoxFuture<'_, Result<(), AppError>> {
            Box::pin(async { Ok(()) })
        }
    }

    struct NowClock;
    impl Clock for NowClock {
        fn now(&self) -> DateTime<Utc> {
            Utc::now()
        }
    }

    #[tokio::test]
    async fn worker_tick_reports_ready() {
        let health = HealthService::new(WORKER_NAME, WORKER_VERSION, vec![Arc::new(OkProbe)]);
        let summary = run_health_tick(&health).await;
        assert!(summary.dependencies_ready);
    }

    struct ActiveEngine {
        fail: bool,
    }
    impl AlertEvaluationEngine for ActiveEngine {
        fn process_outbox_batch(
            &self,
            _: DateTime<Utc>,
            _: i64,
        ) -> BoxFuture<'_, Result<OutboxProcessSummary, AppError>> {
            let fail = self.fail;
            Box::pin(async move {
                if fail {
                    Err(AppError::Internal("erreur simulée outbox".to_owned()))
                } else {
                    Ok(OutboxProcessSummary {
                        events_processed: 2,
                        alerts_opened: 1,
                        alerts_resolved: 0,
                        notifications_enqueued: 1,
                    })
                }
            })
        }
        fn run_global_sweep(
            &self,
            _: DateTime<Utc>,
        ) -> BoxFuture<'_, Result<SweepSummary, AppError>> {
            let fail = self.fail;
            Box::pin(async move {
                if fail {
                    Err(AppError::Internal("erreur simulée sweep".to_owned()))
                } else {
                    Ok(SweepSummary {
                        lock_acquired: true,
                        stock_pairs_evaluated: 3,
                        batches_evaluated: 1,
                        alerts_opened: 1,
                        alerts_resolved: 0,
                        notifications_enqueued: 1,
                    })
                }
            })
        }
    }

    #[tokio::test]
    async fn worker_runtime_executes_poll_loops_cron_and_handles_errors()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        // 1. Flux actif avec CRON chaque seconde (`* * * * * *`) + ticks outbox/dispatch/health
        let processor_ok = AlertProcessorService::new(
            Arc::new(ActiveEngine { fail: false }),
            Arc::new(StubNotifs),
            Arc::new(NoopEmail),
            Arc::new(NoopSms),
            Arc::new(NowClock),
            AlertProcessorConfig::default(),
        );
        let health = HealthService::new(WORKER_NAME, WORKER_VERSION, vec![Arc::new(OkProbe)]);
        let token = CancellationToken::new();
        let cancel_clone = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1_150)).await;
            cancel_clone.cancel();
        });
        run_worker_runtime(
            processor_ok,
            health.clone(),
            WorkerRuntimeConfig {
                outbox_poll_ms: 40,
                dispatch_poll_ms: 40,
                sweep_cron: "* * * * * *".to_owned(),
                ..WorkerRuntimeConfig::default()
            },
            token,
        )
        .await?;

        // 2. Flux résilient face aux erreurs transitoires d'outbox/sweep
        let processor_err = AlertProcessorService::new(
            Arc::new(ActiveEngine { fail: true }),
            Arc::new(StubNotifs),
            Arc::new(NoopEmail),
            Arc::new(NoopSms),
            Arc::new(NowClock),
            AlertProcessorConfig::default(),
        );
        let token2 = CancellationToken::new();
        let cancel2 = token2.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            cancel2.cancel();
        });
        run_worker_runtime(
            processor_err,
            health.clone(),
            WorkerRuntimeConfig {
                outbox_poll_ms: 30,
                dispatch_poll_ms: 30,
                sweep_cron: "0 0 7 * * *".to_owned(),
                ..WorkerRuntimeConfig::default()
            },
            token2,
        )
        .await?;

        // 3. Expression CRON invalide rejetée proprement
        let processor_bad = AlertProcessorService::new(
            Arc::new(StubEngine),
            Arc::new(StubNotifs),
            Arc::new(NoopEmail),
            Arc::new(NoopSms),
            Arc::new(NowClock),
            AlertProcessorConfig::default(),
        );
        let bad_res = run_worker_runtime(
            processor_bad,
            health,
            WorkerRuntimeConfig {
                sweep_cron: "not-a-cron".to_owned(),
                ..WorkerRuntimeConfig::default()
            },
            CancellationToken::new(),
        )
        .await;
        assert!(bad_res.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn worker_runtime_starts_cron_and_shuts_down_cleanly()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let processor = AlertProcessorService::new(
            Arc::new(StubEngine),
            Arc::new(StubNotifs),
            Arc::new(NoopEmail),
            Arc::new(NoopSms),
            Arc::new(NowClock),
            AlertProcessorConfig::default(),
        );
        let health = HealthService::new(WORKER_NAME, WORKER_VERSION, vec![Arc::new(OkProbe)]);
        let token = CancellationToken::new();
        let cancel_clone = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            cancel_clone.cancel();
        });

        run_worker_runtime(
            processor,
            health,
            WorkerRuntimeConfig {
                outbox_poll_ms: 50,
                dispatch_poll_ms: 100,
                ..WorkerRuntimeConfig::default()
            },
            token,
        )
        .await
    }
}
