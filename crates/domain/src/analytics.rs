//! Sous-domaine pur **Analytique, Tableaux de bord & Prévisions** (`SunuStock`).
//!
//! Zéro dépendance I/O, HTTP ou SQL : regroupe les types fortement typés,
//! le découpage calendaire `Africa/Dakar`, le calcul de marge HT arrondi par ligne,
//! les moyennes mobiles `MA7` / `MA30`, la prévision de réapprovisionnement
//! (exclusion stricte des ruptures journée complète) et l'export CSV typé (`AN7`).

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Datelike, Days, Duration, Months, NaiveDate, TimeZone, Utc};
use chrono_tz::Africa::Dakar;
use serde::{Deserialize, Serialize};

use crate::{DomainError, ProductId, escape_csv_cell};

// =============================================================================
// Constantes métier
// =============================================================================

/// Plage maximale pour une série journalière (`GET /api/v1/analytics/sales|margin|trends`).
pub const MAX_DAILY_RANGE_DAYS: i64 = 366;

/// Plage maximale pour une série mensuelle (24 mois glissants).
pub const MAX_MONTHLY_RANGE_DAYS: i64 = 730;

/// Fenêtre par défaut de consommation moyenne journalière (`CMD`) pour les prévisions.
pub const DEFAULT_FORECAST_WINDOW_DAYS: i64 = 30;

/// Fenêtre maximale autorisée pour le calcul de `CMD`.
pub const MAX_FORECAST_WINDOW_DAYS: i64 = 180;

/// Stock de sécurité par défaut (en jours).
pub const DEFAULT_SAFETY_DAYS: u16 = 7;

/// Stock de sécurité maximal paramétrable (en jours).
pub const MAX_SAFETY_DAYS: u16 = 90;

/// Seuil d'inactivité par défaut des produits dormants (en jours).
pub const DEFAULT_DORMANT_DAYS: i64 = 30;

/// Seuil d'inactivité maximal des produits dormants (en jours).
pub const MAX_DORMANT_DAYS: i64 = 365;

/// Nombre d'éléments par défaut pour le Top produits vendus.
pub const DEFAULT_TOP_PRODUCTS_LIMIT: usize = 10;

/// Plafond du Top produits vendus.
pub const MAX_TOP_PRODUCTS_LIMIT: usize = 50;

// =============================================================================
// Énumérations & Objets-valeurs
// =============================================================================

/// Granularité des séries temporelles analytiques.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TimeGranularity {
    #[default]
    Daily,
    Monthly,
}

impl TimeGranularity {
    /// Chaîne canonique d'API.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Monthly => "monthly",
        }
    }

    /// Plage maximale (en jours calendaires) autorisée pour cette granularité.
    #[must_use]
    pub const fn max_range_days(self) -> i64 {
        match self {
            Self::Daily => MAX_DAILY_RANGE_DAYS,
            Self::Monthly => MAX_MONTHLY_RANGE_DAYS,
        }
    }
}

impl fmt::Display for TimeGranularity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TimeGranularity {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "daily" => Ok(Self::Daily),
            "monthly" => Ok(Self::Monthly),
            other => Err(DomainError::InvalidAnalyticsGranularity(other.to_owned())),
        }
    }
}

/// Critère de tri du classement des meilleurs produits vendus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TopProductsSortBy {
    #[default]
    Revenue,
    Quantity,
}

impl TopProductsSortBy {
    /// Chaîne canonique d'API.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Revenue => "revenue",
            Self::Quantity => "quantity",
        }
    }
}

impl fmt::Display for TopProductsSortBy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TopProductsSortBy {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "revenue" => Ok(Self::Revenue),
            "quantity" => Ok(Self::Quantity),
            other => Err(DomainError::InvalidAnalyticsSort(other.to_owned())),
        }
    }
}

/// Origine explicite du délai d'approvisionnement fournisseur (`AN1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeadTimeSource {
    /// Délai configuré sur le fournisseur du dernier bon de commande non annulé pour ce produit.
    SupplierConfigured,
    /// Repli explicite (`DEFAULT_SUPPLIER_LEAD_TIME_DAYS = 7` j) en l'absence d'historique BC.
    DefaultFallback,
}

impl LeadTimeSource {
    /// Chaîne canonique d'API.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SupplierConfigured => "supplier_configured",
            Self::DefaultFallback => "default_fallback",
        }
    }
}

impl fmt::Display for LeadTimeSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Niveau de priorité d'un réapprovisionnement recommandé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReorderPriority {
    Ok,
    Medium,
    High,
    Critical,
}

impl ReorderPriority {
    /// Chaîne canonique d'API.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::High => "high",
            Self::Medium => "medium",
            Self::Ok => "ok",
        }
    }
}

impl fmt::Display for ReorderPriority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Convertit un `NaiveDate` (`00:00:00` dans le fuseau **`Africa/Dakar`**) en `DateTime<Utc>`.
pub fn dakar_naive_date_start_utc(date: NaiveDate) -> Result<DateTime<Utc>, DomainError> {
    let naive_dt = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| DomainError::InvalidAnalyticsDateRange(format!("date invalide: {date}")))?;
    Dakar
        .from_local_datetime(&naive_dt)
        .single()
        .map(|dt| dt.with_timezone(&Utc))
        .ok_or_else(|| {
            DomainError::InvalidAnalyticsDateRange(format!(
                "conversion Africa/Dakar impossible pour {date}"
            ))
        })
}

/// Plage calendaire inclusive `[from, to]` dans le fuseau **`Africa/Dakar`**.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DakarDateRange {
    from: NaiveDate,
    to: NaiveDate,
}

impl DakarDateRange {
    /// Construit et valide une plage `[from, to]` respectant `from <= to` et `day_count <= max_days`.
    pub fn new(from: NaiveDate, to: NaiveDate, max_days: i64) -> Result<Self, DomainError> {
        if max_days <= 0 {
            return Err(DomainError::InvalidAnalyticsParameter(
                "max_days doit être strictement positif".to_owned(),
            ));
        }
        if from > to {
            return Err(DomainError::InvalidAnalyticsDateRange(format!(
                "from ({from}) ne peut pas être postérieur à to ({to})"
            )));
        }
        let days = (to - from).num_days() + 1;
        if days > max_days {
            return Err(DomainError::InvalidAnalyticsDateRange(format!(
                "plage demandée ({days} jours) supérieure au maximum autorisé ({max_days} jours)"
            )));
        }
        Ok(Self { from, to })
    }

    /// Date de début (incluse, `Africa/Dakar`).
    #[must_use]
    pub const fn from(self) -> NaiveDate {
        self.from
    }

    /// Date de fin (incluse, `Africa/Dakar`).
    #[must_use]
    pub const fn to(self) -> NaiveDate {
        self.to
    }

    /// Nombre de jours calendaires inclus dans la plage.
    #[must_use]
    pub fn day_count(self) -> i64 {
        (self.to - self.from).num_days() + 1
    }

    /// Borne UTC de début (`from 00:00:00 Africa/Dakar`).
    pub fn start_utc(self) -> Result<DateTime<Utc>, DomainError> {
        dakar_naive_date_start_utc(self.from)
    }

    /// Borne UTC exclusive de fin (`(to + 1 jour) 00:00:00 Africa/Dakar`).
    pub fn end_exclusive_utc(self) -> Result<DateTime<Utc>, DomainError> {
        let next_day = self.to.checked_add_days(Days::new(1)).ok_or_else(|| {
            DomainError::InvalidAnalyticsDateRange("dépassement de date sur to + 1".to_owned())
        })?;
        dakar_naive_date_start_utc(next_day)
    }

    /// Période précédente de durée exactement égale, immédiatement antérieure à `self`.
    pub fn previous_period(self) -> Result<Self, DomainError> {
        let len = self.day_count();
        let prev_to = self.from - Duration::days(1);
        let prev_from = self.from - Duration::days(len);
        Ok(Self {
            from: prev_from,
            to: prev_to,
        })
    }

    /// Itère sur tous les jours inclus de `from` à `to` (utile pour combler les séries vides).
    #[must_use]
    pub fn days_vec(self) -> Vec<NaiveDate> {
        let count = usize::try_from(self.day_count()).unwrap_or(0);
        let mut out = Vec::with_capacity(count);
        let mut cursor = self.from;
        while cursor <= self.to {
            out.push(cursor);
            let Some(next) = cursor.checked_add_days(Days::new(1)) else {
                break;
            };
            cursor = next;
        }
        out
    }

    /// Liste les premiers jours de chaque mois couvert par `[from, to]`.
    #[must_use]
    pub fn month_starts_vec(self) -> Vec<NaiveDate> {
        let Some(start_month) = self.from.with_day(1) else {
            return Vec::new();
        };
        let Some(end_month) = self.to.with_day(1) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut cursor = start_month;
        while cursor <= end_month {
            out.push(cursor);
            let Some(next) = cursor.checked_add_months(Months::new(1)) else {
                break;
            };
            cursor = next;
        }
        out
    }
}

// =============================================================================
// Arrondi & Calculs financiers / statistiques purs
// =============================================================================

/// Arrondi commercial *half-away-from-zero* (`numerator / denominator`, `denominator > 0`).
///
/// Symétrique vis-à-vis du signe (`round(-x) == -round(x)`), ce qui garantit qu'un
/// retour client total sur une ligne de vente annule exactement la recette HT et la marge
/// de la ligne initiale.
pub fn round_half_away_from_zero_i128_to_i64(
    numerator: i128,
    denominator: i128,
) -> Result<i64, DomainError> {
    if denominator <= 0 {
        return Err(DomainError::ArithmeticOverflow);
    }
    if numerator == 0 {
        return Ok(0);
    }
    let abs_num = numerator.unsigned_abs();
    let abs_den = u128::try_from(denominator).map_err(|_| DomainError::ArithmeticOverflow)?;
    let abs_res = (abs_num + (abs_den / 2)) / abs_den;
    let abs_i128 = i128::try_from(abs_res).map_err(|_| DomainError::ArithmeticOverflow)?;
    let signed = if numerator < 0 { -abs_i128 } else { abs_i128 };
    i64::try_from(signed).map_err(|_| DomainError::ArithmeticOverflow)
}

/// Calcule une variation en points de base (`bps`, `100 bps = 1 %`) par rapport à `previous`.
///
/// Retourne `None` lorsque `previous == 0` (variation relative mathématiquement indéfinie).
pub fn compute_variation_bps(current: i64, previous: i64) -> Result<Option<i64>, DomainError> {
    if previous == 0 {
        return Ok(None);
    }
    let delta = i128::from(current) - i128::from(previous);
    let abs_prev = i128::from(previous).abs();
    let signed_num = delta * 10_000 * i128::from(previous.signum());
    round_half_away_from_zero_i128_to_i64(signed_num, abs_prev).map(Some)
}

/// Résultat du calcul de marge HT sur une ligne de vente ou un mouvement de retour client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineMarginHt {
    /// Montant TTC signé en centimes (`>= 0` pour une vente, `<= 0` pour un retour client).
    pub revenue_ttc_centimes: i64,
    /// Montant HT signé en centimes (`round(TTC * 10_000 / (10_000 + vat_rate_bps))`).
    pub revenue_ht_centimes: i64,
    /// Part TVA signée en centimes (`TTC - HT`).
    pub vat_centimes: i64,
    /// Coût d'achat HT (COGS) signé en centimes (`round(qty_millis * unit_cost_ht_centimes / 1_000)`).
    pub cogs_ht_centimes: i64,
    /// Marge brute HT signée en centimes (`revenue_ht_centimes - cogs_ht_centimes`).
    pub margin_ht_centimes: i64,
}

/// Calcule la recette HT, la TVA, le COGS HT et la marge brute HT sur une ligne ou un retour (`AN4`).
///
/// Règle d'arrondi explicite (`AN4` / amendement 5) : chaque ligne ou retour est arrondi
/// individuellement à l'entier en centimes le plus proche (*half-away-from-zero*) puis sommé
/// pour que la somme des séries journalières soit strictement égale au total de la période.
pub fn compute_line_margin_ht(
    signed_ttc_centimes: i64,
    vat_rate_bps: i16,
    signed_qty_millis: i64,
    unit_cost_ht_centimes: i64,
) -> Result<LineMarginHt, DomainError> {
    if !(0..=10_000).contains(&vat_rate_bps) {
        return Err(DomainError::InvalidVatRate(vat_rate_bps));
    }
    if unit_cost_ht_centimes < 0 {
        return Err(DomainError::NegativeMoney(unit_cost_ht_centimes));
    }
    let denom = 10_000 + i128::from(vat_rate_bps);
    let revenue_ht_centimes =
        round_half_away_from_zero_i128_to_i64(i128::from(signed_ttc_centimes) * 10_000, denom)?;
    let vat_centimes = signed_ttc_centimes
        .checked_sub(revenue_ht_centimes)
        .ok_or(DomainError::ArithmeticOverflow)?;
    let cogs_ht_centimes = round_half_away_from_zero_i128_to_i64(
        i128::from(signed_qty_millis) * i128::from(unit_cost_ht_centimes),
        1_000,
    )?;
    let margin_ht_centimes = revenue_ht_centimes
        .checked_sub(cogs_ht_centimes)
        .ok_or(DomainError::ArithmeticOverflow)?;

    Ok(LineMarginHt {
        revenue_ttc_centimes: signed_ttc_centimes,
        revenue_ht_centimes,
        vat_centimes,
        cogs_ht_centimes,
        margin_ht_centimes,
    })
}

/// Calcule le taux de marge HT sur CA HT en points de base (`bps`, `100 bps = 1 %`).
///
/// Retourne `None` lorsque `revenue_ht_centimes <= 0`.
pub fn compute_margin_rate_bps(
    margin_ht_centimes: i64,
    revenue_ht_centimes: i64,
) -> Result<Option<i64>, DomainError> {
    if revenue_ht_centimes <= 0 {
        return Ok(None);
    }
    round_half_away_from_zero_i128_to_i64(
        i128::from(margin_ht_centimes) * 10_000,
        i128::from(revenue_ht_centimes),
    )
    .map(Some)
}

/// Synthèse statistique sur une série temporelle complète (incluant les zéros).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SeriesSummaryStats {
    pub total: i64,
    pub mean: i64,
    pub median: i64,
    pub min: i64,
    pub max: i64,
    pub bucket_count: usize,
    pub active_bucket_count: usize,
}

/// Calcule total, moyenne, médiane, min, max et nombre de périodes actives sur une série de `i64`.
pub fn compute_series_summary(values: &[i64]) -> Result<SeriesSummaryStats, DomainError> {
    if values.is_empty() {
        return Ok(SeriesSummaryStats::default());
    }
    let mut sum: i128 = 0;
    let mut min_val = values[0];
    let mut max_val = values[0];
    let mut active = 0usize;
    for &v in values {
        sum += i128::from(v);
        if v < min_val {
            min_val = v;
        }
        if v > max_val {
            max_val = v;
        }
        if v != 0 {
            active += 1;
        }
    }
    let total = i64::try_from(sum).map_err(|_| DomainError::ArithmeticOverflow)?;
    let n_i128 = i128::try_from(values.len()).map_err(|_| DomainError::ArithmeticOverflow)?;
    let mean = round_half_away_from_zero_i128_to_i64(sum, n_i128)?;

    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let mid = sorted.len() / 2;
    let median = if sorted.len() % 2 == 1 {
        sorted[mid]
    } else {
        round_half_away_from_zero_i128_to_i64(
            i128::from(sorted[mid - 1]) + i128::from(sorted[mid]),
            2,
        )?
    };

    Ok(SeriesSummaryStats {
        total,
        mean,
        median,
        min: min_val,
        max: max_val,
        bucket_count: values.len(),
        active_bucket_count: active,
    })
}

/// Moyenne mobile simple sur fenêtre glissante de taille `window` (`MA7`, `MA30`, etc.).
///
/// Les `window - 1` premiers points retournent `None` faute d'historique suffisant.
pub fn compute_moving_average(
    values: &[i64],
    window: usize,
) -> Result<Vec<Option<i64>>, DomainError> {
    if window == 0 {
        return Err(DomainError::InvalidAnalyticsParameter(
            "la fenêtre de moyenne mobile doit être >= 1".to_owned(),
        ));
    }
    let window_i128 = i128::try_from(window).map_err(|_| DomainError::ArithmeticOverflow)?;
    let mut out = Vec::with_capacity(values.len());
    let mut rolling_sum: i128 = 0;

    for (idx, &val) in values.iter().enumerate() {
        rolling_sum += i128::from(val);
        if idx >= window {
            rolling_sum -= i128::from(values[idx - window]);
        }
        if idx + 1 < window {
            out.push(None);
        } else {
            out.push(Some(round_half_away_from_zero_i128_to_i64(
                rolling_sum,
                window_i128,
            )?));
        }
    }
    Ok(out)
}

/// Moyenne mobile avec préfixe de préchauffage (`warmup_and_target`), ne renvoyant que
/// les `target_len` derniers points alignés sur la période affichée.
pub fn compute_moving_average_with_warmup(
    warmup_and_target: &[i64],
    target_len: usize,
    window: usize,
) -> Result<Vec<Option<i64>>, DomainError> {
    if target_len > warmup_and_target.len() {
        return Err(DomainError::InvalidAnalyticsParameter(
            "target_len dépasse la taille de warmup_and_target".to_owned(),
        ));
    }
    let all = compute_moving_average(warmup_and_target, window)?;
    let offset = all.len() - target_len;
    Ok(all.into_iter().skip(offset).collect())
}

// =============================================================================
// Prévision de réapprovisionnement
// =============================================================================

/// Observation journalière du stock d'un produit sur un jour civil `Africa/Dakar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DailyStockObservation {
    pub date: NaiveDate,
    /// Stock physique au début de la journée (`00:00:00` Dakar), en millièmes.
    pub opening_stock_millis: i64,
    /// Entrées positives de la journée (`reception`, `transfer_in`, ajustement > 0, etc.), en millièmes.
    pub received_millis: i64,
    /// Quantité vendue nette sur la journée (>= 0), en millièmes.
    pub sold_millis: i64,
    /// Stock physique en fin de journée (`23:59:59.999` Dakar), en millièmes.
    pub closing_stock_millis: i64,
}

/// Détermine si la journée correspond à une **rupture complète sur toute la journée**.
///
/// Règle métier (amendement 9) :
/// - Exclue (`true`) uniquement si le produit était à `0` en début ET en fin de journée,
///   sans aucune réception ni vente durant la journée ;
/// - Une réception en cours de journée (`received_millis > 0`, même sans vente le jour même)
///   ou une rupture partielle en cours de journée (`opening > 0`, `sold > 0`, `closing == 0`)
///   renvoie `false` et reste incluse dans le dénominateur des jours actifs.
#[must_use]
pub const fn is_full_day_stockout(obs: &DailyStockObservation) -> bool {
    obs.opening_stock_millis <= 0
        && obs.closing_stock_millis <= 0
        && obs.received_millis <= 0
        && obs.sold_millis <= 0
}

/// Entrée du calculateur pur de prévision de réapprovisionnement.
#[derive(Debug, Clone)]
pub struct ReorderForecastInput {
    pub product_id: ProductId,
    pub allow_fractional: bool,
    pub current_stock_millis: i64,
    pub min_stock_threshold_millis: i64,
    pub in_order_quantity_millis: i64,
    pub lead_time_days: i16,
    pub lead_time_source: LeadTimeSource,
    pub safety_days: u16,
    pub observations: Vec<DailyStockObservation>,
}

/// Sortie du calculateur pur de prévision de réapprovisionnement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReorderForecastComputation {
    pub product_id: ProductId,
    pub observation_days: usize,
    pub active_days: usize,
    pub excluded_stockout_days: usize,
    pub total_sold_millis: i64,
    /// Consommation moyenne journalière (`CMD`) en millièmes / jour.
    pub avg_daily_consumption_millis: i64,
    /// Jours de couverture restants sur le stock actuel (`None` lorsque `CMD == 0`).
    pub days_of_stock_remaining: Option<i64>,
    pub target_stock_millis: i64,
    pub projected_stock_millis: i64,
    pub suggested_order_quantity_millis: i64,
    pub priority: ReorderPriority,
    pub lead_time_days: i16,
    pub lead_time_source: LeadTimeSource,
}

fn validate_reorder_input(input: &ReorderForecastInput) -> Result<(), DomainError> {
    if input.current_stock_millis < 0
        || input.min_stock_threshold_millis < 0
        || input.in_order_quantity_millis < 0
    {
        return Err(DomainError::InvalidAnalyticsParameter(
            "les quantités d'entrée de prévision doivent être >= 0".to_owned(),
        ));
    }
    if !(0..=365).contains(&input.lead_time_days) {
        return Err(DomainError::InvalidAnalyticsParameter(format!(
            "lead_time_days hors bornes 0..=365: {}",
            input.lead_time_days
        )));
    }
    if input.safety_days > MAX_SAFETY_DAYS {
        return Err(DomainError::InvalidAnalyticsParameter(format!(
            "safety_days hors bornes 0..={MAX_SAFETY_DAYS}: {}",
            input.safety_days
        )));
    }
    Ok(())
}

fn round_suggested_order_qty(
    raw_deficit_millis: i64,
    allow_fractional: bool,
) -> Result<i64, DomainError> {
    if raw_deficit_millis <= 0 {
        return Ok(0);
    }
    if allow_fractional {
        return Ok(raw_deficit_millis);
    }
    // Pour un produit indivisible (`allow_fractional == false`), arrondi au plafond
    // à l'unité entière supérieure (multiple de 1 000 millièmes) afin de couvrir le besoin.
    let rounded_units = raw_deficit_millis
        .checked_add(999)
        .ok_or(DomainError::ArithmeticOverflow)?
        / 1_000;
    rounded_units
        .checked_mul(1_000)
        .ok_or(DomainError::ArithmeticOverflow)
}

const fn classify_reorder_priority(
    input: &ReorderForecastInput,
    suggested_order_quantity_millis: i64,
    days_of_stock_remaining: Option<i64>,
) -> ReorderPriority {
    if suggested_order_quantity_millis == 0 {
        return ReorderPriority::Ok;
    }
    if input.current_stock_millis <= 0
        || matches!(days_of_stock_remaining, Some(d) if d < input.lead_time_days as i64)
    {
        return ReorderPriority::Critical;
    }
    let horizon_days = input.lead_time_days as i64 + input.safety_days as i64;
    if matches!(days_of_stock_remaining, Some(d) if d <= horizon_days)
        || (input.min_stock_threshold_millis > 0
            && input.current_stock_millis <= input.min_stock_threshold_millis)
    {
        return ReorderPriority::High;
    }
    ReorderPriority::Medium
}

/// Calcule la prévision de réapprovisionnement pour un produit donné (`RG-xx`, amendements 1 & 9).
pub fn compute_reorder_forecast(
    input: &ReorderForecastInput,
) -> Result<ReorderForecastComputation, DomainError> {
    validate_reorder_input(input)?;

    let observation_days = input.observations.len();
    let mut excluded_stockout_days = 0usize;
    let mut active_days = 0usize;
    let mut total_sold: i128 = 0;

    for obs in &input.observations {
        if is_full_day_stockout(obs) {
            excluded_stockout_days += 1;
        } else {
            active_days += 1;
            if obs.sold_millis > 0 {
                total_sold += i128::from(obs.sold_millis);
            }
        }
    }

    let total_sold_millis =
        i64::try_from(total_sold).map_err(|_| DomainError::ArithmeticOverflow)?;
    let avg_daily_consumption_millis = if active_days == 0 || total_sold <= 0 {
        0
    } else {
        let active_i128 =
            i128::try_from(active_days).map_err(|_| DomainError::ArithmeticOverflow)?;
        round_half_away_from_zero_i128_to_i64(total_sold, active_i128)?
    };

    let days_of_stock_remaining = (avg_daily_consumption_millis > 0)
        .then(|| input.current_stock_millis / avg_daily_consumption_millis);

    let horizon_days = i128::from(input.lead_time_days) + i128::from(input.safety_days);
    let demand_over_horizon_millis = if active_days == 0 || total_sold <= 0 || horizon_days == 0 {
        0
    } else {
        let active_i128 =
            i128::try_from(active_days).map_err(|_| DomainError::ArithmeticOverflow)?;
        round_half_away_from_zero_i128_to_i64(total_sold * horizon_days, active_i128)?
    };

    let target_stock_millis = demand_over_horizon_millis.max(input.min_stock_threshold_millis);
    let projected_stock_millis = input
        .current_stock_millis
        .checked_add(input.in_order_quantity_millis)
        .ok_or(DomainError::ArithmeticOverflow)?;
    let raw_deficit_millis = (target_stock_millis - projected_stock_millis).max(0);
    let suggested_order_quantity_millis =
        round_suggested_order_qty(raw_deficit_millis, input.allow_fractional)?;
    let priority = classify_reorder_priority(
        input,
        suggested_order_quantity_millis,
        days_of_stock_remaining,
    );

    Ok(ReorderForecastComputation {
        product_id: input.product_id,
        observation_days,
        active_days,
        excluded_stockout_days,
        total_sold_millis,
        avg_daily_consumption_millis,
        days_of_stock_remaining,
        target_stock_millis,
        projected_stock_millis,
        suggested_order_quantity_millis,
        priority,
        lead_time_days: input.lead_time_days,
        lead_time_source: input.lead_time_source,
    })
}

// =============================================================================
// Export CSV typé (amendement AN7)
// =============================================================================

/// Cellule CSV typée séparant strictement texte (neutralisé OWASP) et nombres (non préfixés).
///
/// Amendement `AN7` : une valeur numérique négative (`-2500`) reste sérialisée telle quelle
/// (`-2500`), tandis qu'une chaîne commençant par `=`, `+`, `-`, `@`, `\t`, `\r`, `\n` est
/// préfixée par `'` via [`escape_csv_cell`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CsvCell {
    Text(String),
    Number(i64),
    OptionalNumber(Option<i64>),
}

impl CsvCell {
    /// Construit une cellule texte.
    #[must_use]
    pub fn text(value: impl Into<String>) -> Self {
        Self::Text(value.into())
    }

    /// Formate cette cellule selon RFC 4180 + neutralisation OWASP des textes uniquement.
    #[must_use]
    pub fn format(&self) -> String {
        match self {
            Self::Text(raw) => escape_csv_cell(raw),
            Self::Number(n) | Self::OptionalNumber(Some(n)) => n.to_string(),
            Self::OptionalNumber(None) => String::new(),
        }
    }
}

/// Formate une ligne CSV typée terminée par `\r\n` (RFC 4180).
#[must_use]
pub fn format_typed_csv_row(cells: &[CsvCell]) -> String {
    let mut line = String::new();
    for (idx, cell) in cells.iter().enumerate() {
        if idx > 0 {
            line.push(',');
        }
        line.push_str(&cell.format());
    }
    line.push_str("\r\n");
    line
}

// =============================================================================
// Tests unitaires exhaustifs
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap_or(NaiveDate::MIN)
    }

    fn day_obs(
        d: NaiveDate,
        opening_millis: i64,
        received_millis: i64,
        sold_millis: i64,
        closing_millis: i64,
    ) -> DailyStockObservation {
        DailyStockObservation {
            date: d,
            opening_stock_millis: opening_millis,
            received_millis,
            sold_millis,
            closing_stock_millis: closing_millis,
        }
    }

    #[test]
    fn dakar_date_range_validates_bounds_and_computes_previous_period() -> Result<(), DomainError> {
        let range =
            DakarDateRange::new(date(2026, 12, 1), date(2026, 12, 7), MAX_DAILY_RANGE_DAYS)?;
        assert_eq!(range.day_count(), 7);
        let prev = range.previous_period()?;
        assert_eq!(prev.from(), date(2026, 11, 24));
        assert_eq!(prev.to(), date(2026, 11, 30));
        assert_eq!(prev.day_count(), 7);

        assert_eq!(range.days_vec().len(), 7);
        assert_eq!(range.start_utc()?.to_rfc3339(), "2026-12-01T00:00:00+00:00");
        assert_eq!(
            range.end_exclusive_utc()?.to_rfc3339(),
            "2026-12-08T00:00:00+00:00"
        );

        assert!(DakarDateRange::new(date(2026, 12, 8), date(2026, 12, 1), 366).is_err());
        assert!(DakarDateRange::new(date(2025, 1, 1), date(2026, 12, 31), 366).is_err());
        Ok(())
    }

    #[test]
    fn month_starts_spans_multi_month_range() -> Result<(), DomainError> {
        let r = DakarDateRange::new(
            date(2026, 10, 15),
            date(2026, 12, 7),
            MAX_MONTHLY_RANGE_DAYS,
        )?;
        assert_eq!(
            r.month_starts_vec(),
            vec![date(2026, 10, 1), date(2026, 11, 1), date(2026, 12, 1)]
        );
        Ok(())
    }

    #[test]
    fn margin_ht_line_by_line_cancels_symmetrically_on_full_return() -> Result<(), DomainError> {
        // 3 unités à 11 805 centimes TTC total, TVA 18%, CUMP 2 500 centimes HT/u
        let sale = compute_line_margin_ht(11_805, 1_800, 3_000, 2_500)?;
        // 11805 * 10000 / 11800 = 10004.237 -> 10004 HT ; TVA = 1801 ; COGS = 7500 ; Marge = 2504
        assert_eq!(sale.revenue_ht_centimes, 10_004);
        assert_eq!(sale.vat_centimes, 1_801);
        assert_eq!(sale.cogs_ht_centimes, 7_500);
        assert_eq!(sale.margin_ht_centimes, 2_504);

        // Retour total sur cette ligne : doit annuler exactement la vente au centime près
        let ret = compute_line_margin_ht(-11_805, 1_800, -3_000, 2_500)?;
        assert_eq!(sale.revenue_ht_centimes + ret.revenue_ht_centimes, 0);
        assert_eq!(sale.vat_centimes + ret.vat_centimes, 0);
        assert_eq!(sale.cogs_ht_centimes + ret.cogs_ht_centimes, 0);
        assert_eq!(sale.margin_ht_centimes + ret.margin_ht_centimes, 0);

        // Deux retours partiels successifs d'1 unité chacun (1/3 de 11 805 = 3 935 TTC)
        let part1 = compute_line_margin_ht(-3_935, 1_800, -1_000, 2_500)?;
        let part2 = compute_line_margin_ht(-3_935, 1_800, -1_000, 2_500)?;
        assert_eq!(part1.revenue_ht_centimes, -3_335);
        assert_eq!(part1.cogs_ht_centimes, -2_500);
        assert_eq!(part1.margin_ht_centimes, -835);
        assert_eq!(
            sale.margin_ht_centimes + part1.margin_ht_centimes + part2.margin_ht_centimes,
            2_504 - 835 - 835
        );

        assert_eq!(compute_margin_rate_bps(2_504, 10_004)?, Some(2_503));
        assert_eq!(compute_margin_rate_bps(0, 0)?, None);
        assert_eq!(compute_margin_rate_bps(-500, -1_000)?, None);
        Ok(())
    }

    #[test]
    fn variation_bps_handles_zero_previous_and_growth() -> Result<(), DomainError> {
        assert_eq!(compute_variation_bps(12_500, 10_000)?, Some(2_500));
        assert_eq!(compute_variation_bps(7_500, 10_000)?, Some(-2_500));
        assert_eq!(compute_variation_bps(10_000, 0)?, None);
        assert_eq!(compute_variation_bps(0, 0)?, None);
        Ok(())
    }

    #[test]
    fn series_summary_and_moving_averages_with_warmup() -> Result<(), DomainError> {
        let stats = compute_series_summary(&[0, 100, 200, 500])?;
        assert_eq!(stats.total, 800);
        assert_eq!(stats.mean, 200);
        assert_eq!(stats.median, 150);
        assert_eq!(stats.min, 0);
        assert_eq!(stats.max, 500);
        assert_eq!(stats.bucket_count, 4);
        assert_eq!(stats.active_bucket_count, 3);

        let empty = compute_series_summary(&[])?;
        assert_eq!(empty.total, 0);
        assert_eq!(empty.bucket_count, 0);

        let ma = compute_moving_average(&[100, 200, 300, 400, 500], 3)?;
        assert_eq!(ma, vec![None, None, Some(200), Some(300), Some(400)]);

        // Avec 2 jours de préchauffage, tous les 3 points cibles ont une MA3 définie
        let ma_warm = compute_moving_average_with_warmup(&[100, 200, 300, 400, 500], 3, 3)?;
        assert_eq!(ma_warm, vec![Some(200), Some(300), Some(400)]);
        Ok(())
    }

    #[test]
    fn reorder_forecast_excludes_full_day_but_keeps_midday_reception_and_partial_stockout()
    -> Result<(), DomainError> {
        let pid = ProductId::new();

        // Cas 1 : journée en rupture complète (stock début 0, fin 0, reçu 0, vendu 0) -> exclue
        let obs_cas1 = vec![
            day_obs(date(2026, 12, 1), 10_000, 0, 4_000, 6_000),
            day_obs(date(2026, 12, 2), 6_000, 0, 6_000, 0),
            day_obs(date(2026, 12, 3), 0, 0, 0, 0),
        ];
        let res1 = compute_reorder_forecast(&ReorderForecastInput {
            product_id: pid,
            allow_fractional: false,
            current_stock_millis: 5_000,
            min_stock_threshold_millis: 0,
            in_order_quantity_millis: 0,
            lead_time_days: 5,
            lead_time_source: LeadTimeSource::SupplierConfigured,
            safety_days: 3,
            observations: obs_cas1,
        })?;
        assert_eq!(res1.excluded_stockout_days, 1);
        assert_eq!(res1.active_days, 2);
        assert_eq!(res1.avg_daily_consumption_millis, 5_000);
        assert_eq!(res1.suggested_order_quantity_millis, 35_000);
        assert_eq!(res1.priority, ReorderPriority::Critical);

        // Cas 2 : réception en cours de journée (opening=0, received=5_000, sold=0, closing=5_000) -> NON exclue
        let obs_cas2 = vec![
            day_obs(date(2026, 12, 1), 10_000, 0, 10_000, 0),
            day_obs(date(2026, 12, 2), 0, 5_000, 0, 5_000),
        ];
        let res2 = compute_reorder_forecast(&ReorderForecastInput {
            product_id: pid,
            allow_fractional: false,
            current_stock_millis: 5_000,
            min_stock_threshold_millis: 0,
            in_order_quantity_millis: 0,
            lead_time_days: 4,
            lead_time_source: LeadTimeSource::DefaultFallback,
            safety_days: 2,
            observations: obs_cas2,
        })?;
        assert_eq!(res2.excluded_stockout_days, 0);
        assert_eq!(res2.active_days, 2);
        assert_eq!(res2.avg_daily_consumption_millis, 5_000);

        // Cas 3 : rupture partielle en cours de journée (opening=3_000, sold=3_000, closing=0) -> NON exclue
        let obs_cas3 = vec![
            day_obs(date(2026, 12, 1), 3_000, 0, 3_000, 0),
            day_obs(date(2026, 12, 2), 5_000, 0, 5_000, 0),
        ];
        let res3 = compute_reorder_forecast(&ReorderForecastInput {
            product_id: pid,
            allow_fractional: false,
            current_stock_millis: 0,
            min_stock_threshold_millis: 2_000,
            in_order_quantity_millis: 0,
            lead_time_days: 7,
            lead_time_source: LeadTimeSource::DefaultFallback,
            safety_days: 7,
            observations: obs_cas3,
        })?;
        assert_eq!(res3.excluded_stockout_days, 0);
        assert_eq!(res3.active_days, 2);
        assert_eq!(res3.avg_daily_consumption_millis, 4_000);
        Ok(())
    }

    #[test]
    fn reorder_forecast_handles_zero_cmd_zero_threshold_and_fractional_units()
    -> Result<(), DomainError> {
        let pid = ProductId::new();

        // Cas 4 : aucun historique de vente -> CMD = 0, couverture = None
        let res4 = compute_reorder_forecast(&ReorderForecastInput {
            product_id: pid,
            allow_fractional: false,
            current_stock_millis: 10_000,
            min_stock_threshold_millis: 5_000,
            in_order_quantity_millis: 0,
            lead_time_days: 7,
            lead_time_source: LeadTimeSource::DefaultFallback,
            safety_days: 7,
            observations: vec![day_obs(date(2026, 12, 1), 10_000, 0, 0, 10_000)],
        })?;
        assert_eq!(res4.avg_daily_consumption_millis, 0);
        assert_eq!(res4.days_of_stock_remaining, None);
        assert_eq!(res4.suggested_order_quantity_millis, 0);
        assert_eq!(res4.priority, ReorderPriority::Ok);

        // Cas 5 : seuil minimum à 0 ET aucune vente -> aucune commande suggérée
        let res5 = compute_reorder_forecast(&ReorderForecastInput {
            product_id: pid,
            allow_fractional: false,
            current_stock_millis: 0,
            min_stock_threshold_millis: 0,
            in_order_quantity_millis: 0,
            lead_time_days: 7,
            lead_time_source: LeadTimeSource::DefaultFallback,
            safety_days: 7,
            observations: vec![day_obs(date(2026, 12, 1), 0, 0, 0, 0)],
        })?;
        assert_eq!(res5.suggested_order_quantity_millis, 0);
        assert_eq!(res5.priority, ReorderPriority::Ok);
        assert_eq!(res5.days_of_stock_remaining, None);

        // Cas 6 : fractionnable vs non-fractionnable avec commande en cours déduite
        let obs_cas6 = vec![day_obs(date(2026, 12, 1), 10_000, 0, 1_500, 8_500)];
        let frac = compute_reorder_forecast(&ReorderForecastInput {
            product_id: pid,
            allow_fractional: true,
            current_stock_millis: 1_000,
            min_stock_threshold_millis: 0,
            in_order_quantity_millis: 500,
            lead_time_days: 1,
            lead_time_source: LeadTimeSource::SupplierConfigured,
            safety_days: 1,
            observations: obs_cas6.clone(),
        })?;
        assert_eq!(frac.suggested_order_quantity_millis, 1_500);

        let whole = compute_reorder_forecast(&ReorderForecastInput {
            product_id: pid,
            allow_fractional: false,
            current_stock_millis: 1_000,
            min_stock_threshold_millis: 0,
            in_order_quantity_millis: 500,
            lead_time_days: 1,
            lead_time_source: LeadTimeSource::SupplierConfigured,
            safety_days: 1,
            observations: obs_cas6,
        })?;
        assert_eq!(whole.suggested_order_quantity_millis, 2_000);

        Ok(())
    }

    #[test]
    fn typed_csv_neutralizes_dangerous_text_but_preserves_negative_numbers() {
        let row = format_typed_csv_row(&[
            CsvCell::text("Ciment 50kg"),
            CsvCell::text("=SUM(A1:A2)"),
            CsvCell::text("-CMD"),
            CsvCell::Number(-2_500),
            CsvCell::Number(42_000),
            CsvCell::OptionalNumber(None),
            CsvCell::OptionalNumber(Some(-125)),
        ]);
        assert_eq!(
            row,
            "Ciment 50kg,\"'=SUM(A1:A2)\",\"'-CMD\",-2500,42000,,-125\r\n"
        );
    }
}
