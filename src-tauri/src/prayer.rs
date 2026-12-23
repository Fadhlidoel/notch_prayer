use std::fmt;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, FixedOffset, Local, NaiveDate, Utc};
use salah::prelude::{Adjustment, Configuration, Coordinates, Madhab, Method, Prayer, PrayerSchedule};
use serde::{Deserialize, Serialize};

pub const MAX_GPS_ACCURACY_METERS: f64 = 5_000.0;

/// Kemenag RI (Bimas Islam / SIHAT) official astronomical criteria.
pub const KEMENAG_FAJR_ANGLE: f64 = 20.0;
pub const KEMENAG_ISHA_ANGLE: f64 = 18.0;
pub const KEMENAG_IHTIYAT_MINUTES: i64 = 2;
pub const KEMENAG_SYURUQ_IHTIYAT_MINUTES: i64 = -2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CalculationMethod {
    #[default]
    KemenagRi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocationSource {
    Gps,
    Manual,
    IpGeolocation,
    Cache,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum IndonesiaZone {
    Wib,
    Wita,
    Wit,
}

impl IndonesiaZone {
    pub fn utc_offset_minutes(self) -> i32 {
        match self {
            Self::Wib => 7 * 60,
            Self::Wita => 8 * 60,
            Self::Wit => 9 * 60,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Wib => "WIB",
            Self::Wita => "WITA",
            Self::Wit => "WIT",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionalTimezone {
    pub zone_code: String,
    pub utc_offset_minutes: i32,
    pub indonesia_zone: Option<IndonesiaZone>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PrayerAdjustments {
    #[serde(default)]
    pub subuh: i64,
    #[serde(default)]
    pub syuruq: i64,
    #[serde(default)]
    pub dzuhur: i64,
    #[serde(default)]
    pub ashar: i64,
    #[serde(default)]
    pub maghrib: i64,
    #[serde(default)]
    pub isya: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpsFix {
    pub latitude: f64,
    pub longitude: f64,
    #[serde(default)]
    pub accuracy_meters: Option<f64>,
    pub source: LocationSource,
    #[serde(default)]
    pub region_label: Option<String>,
    #[serde(default)]
    pub utc_offset_minutes: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrayerQueryRequest {
    pub gps: GpsFix,
    /// Optional local date in `YYYY-MM-DD` format. Defaults to today in the resolved regional timezone.
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub method: CalculationMethod,
    #[serde(default)]
    pub adjustments: PrayerAdjustments,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrayerTimeEntry {
    pub name: String,
    /// Local 24-hour clock format (`HH:MM`).
    pub local_time: String,
    /// RFC 3339 timestamp with the resolved regional UTC offset.
    pub rfc3339: String,
    pub unix_timestamp: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FivePrayerTimes {
    pub subuh: PrayerTimeEntry,
    pub syuruq: PrayerTimeEntry,
    pub dzuhur: PrayerTimeEntry,
    pub ashar: PrayerTimeEntry,
    pub maghrib: PrayerTimeEntry,
    pub isya: PrayerTimeEntry,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DailyPrayerSchedule {
    pub date: String,
    pub method: CalculationMethod,
    pub region_zone: String,
    pub region_label: Option<String>,
    pub utc_offset_minutes: i32,
    pub latitude: f64,
    pub longitude: f64,
    pub source: LocationSource,
    pub prayers: FivePrayerTimes,
    pub validated: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PrayerError {
    UntrustedLocationSource {
        source: LocationSource,
    },
    InvalidGpsCoordinates {
        latitude: f64,
        longitude: f64,
        reason: &'static str,
    },
    LowGpsAccuracy {
        accuracy_meters: f64,
        max_allowed_meters: f64,
    },
    TimezoneRegionMismatch {
        expected_zone: String,
        expected_offset_minutes: i32,
        provided_offset_minutes: i32,
    },
    InvalidDateFormat(String),
    CalculationFailed(String),
    ValidationFailed(String),
}

impl fmt::Display for PrayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UntrustedLocationSource { source } => write!(
                f,
                "update rejected: location source '{source:?}' is not an authoritative GPS source"
            ),
            Self::InvalidGpsCoordinates {
                latitude,
                longitude,
                reason,
            } => write!(
                f,
                "invalid GPS coordinates ({latitude}, {longitude}): {reason}"
            ),
            Self::LowGpsAccuracy {
                accuracy_meters,
                max_allowed_meters,
            } => write!(
                f,
                "GPS accuracy ({accuracy_meters}m) exceeds maximum allowed ({max_allowed_meters}m)"
            ),
            Self::TimezoneRegionMismatch {
                expected_zone,
                expected_offset_minutes,
                provided_offset_minutes,
            } => write!(
                f,
                "timezone mismatch for GPS region {expected_zone}: expected UTC offset {expected_offset_minutes}m, got {provided_offset_minutes}m"
            ),
            Self::InvalidDateFormat(raw) => {
                write!(f, "invalid date '{raw}': expected YYYY-MM-DD")
            }
            Self::CalculationFailed(msg) => write!(f, "prayer calculation failed: {msg}"),
            Self::ValidationFailed(msg) => write!(f, "5-prayer validation failed: {msg}"),
        }
    }
}

impl std::error::Error for PrayerError {}

/// Resolves the regional timezone directly from GPS coordinates.
/// For coordinates within Indonesia, resolves to the official Kemenag RI regional zone (WIB/WITA/WIT).
pub fn resolve_regional_timezone(latitude: f64, longitude: f64) -> RegionalTimezone {
    if let Some(zone) = resolve_indonesia_zone(latitude, longitude) {
        return RegionalTimezone {
            zone_code: zone.code().to_string(),
            utc_offset_minutes: zone.utc_offset_minutes(),
            indonesia_zone: Some(zone),
        };
    }

    let offset_hours = (longitude / 15.0).round() as i32;
    let clamped_hours = offset_hours.clamp(-12, 14);
    let offset_minutes = clamped_hours * 60;
    let sign = if clamped_hours >= 0 { '+' } else { '-' };
    RegionalTimezone {
        zone_code: format!("UTC{}{:02}:00", sign, clamped_hours.abs()),
        utc_offset_minutes: offset_minutes,
        indonesia_zone: None,
    }
}

/// Classifies coordinates within Indonesia's geographic bounds into WIB (UTC+7), WITA (UTC+8), or WIT (UTC+9).
pub fn resolve_indonesia_zone(latitude: f64, longitude: f64) -> Option<IndonesiaZone> {
    let in_indonesia_bounds =
        (-11.5..=6.5).contains(&latitude) && (94.5..=141.5).contains(&longitude);
    if !in_indonesia_bounds {
        return None;
    }

    // North Sulawesi / Talaud islands (north of 3.0°N, west of 127.0°E) belong to WITA.
    if latitude >= 3.0 && longitude < 127.0 {
        return if longitude >= 114.5 {
            Some(IndonesiaZone::Wita)
        } else {
            Some(IndonesiaZone::Wib)
        };
    }

    if longitude >= 125.5 {
        Some(IndonesiaZone::Wit)
    } else if longitude >= 114.43 {
        Some(IndonesiaZone::Wita)
    } else {
        Some(IndonesiaZone::Wib)
    }
}

/// Validates that a location fix originates strictly from GPS and has valid coordinates,
/// acceptable accuracy, and consistent regional timezone metadata.
pub fn validate_gps_fix(fix: &GpsFix) -> Result<RegionalTimezone, PrayerError> {
    if fix.source != LocationSource::Gps {
        return Err(PrayerError::UntrustedLocationSource { source: fix.source });
    }

    if !fix.latitude.is_finite() || !fix.longitude.is_finite() {
        return Err(PrayerError::InvalidGpsCoordinates {
            latitude: fix.latitude,
            longitude: fix.longitude,
            reason: "coordinates must be finite numbers",
        });
    }

    if !(-90.0..=90.0).contains(&fix.latitude) || !(-180.0..=180.0).contains(&fix.longitude) {
        return Err(PrayerError::InvalidGpsCoordinates {
            latitude: fix.latitude,
            longitude: fix.longitude,
            reason: "latitude must be in [-90, 90] and longitude in [-180, 180]",
        });
    }

    if fix.latitude.abs() < 1e-6 && fix.longitude.abs() < 1e-6 {
        return Err(PrayerError::InvalidGpsCoordinates {
            latitude: fix.latitude,
            longitude: fix.longitude,
            reason: "null-island (0, 0) coordinates are not a valid GPS fix",
        });
    }

    if let Some(accuracy) = fix.accuracy_meters {
        if !accuracy.is_finite() || accuracy <= 0.0 || accuracy > MAX_GPS_ACCURACY_METERS {
            return Err(PrayerError::LowGpsAccuracy {
                accuracy_meters: accuracy,
                max_allowed_meters: MAX_GPS_ACCURACY_METERS,
            });
        }
    }

    let resolved = resolve_regional_timezone(fix.latitude, fix.longitude);

    if let Some(provided_offset) = fix.utc_offset_minutes {
        if resolved.indonesia_zone.is_some() {
            if provided_offset != resolved.utc_offset_minutes {
                return Err(PrayerError::TimezoneRegionMismatch {
                    expected_zone: resolved.zone_code,
                    expected_offset_minutes: resolved.utc_offset_minutes,
                    provided_offset_minutes: provided_offset,
                });
            }
        } else {
            if !(-720..=840).contains(&provided_offset)
                || (provided_offset - resolved.utc_offset_minutes).abs() > 180
            {
                return Err(PrayerError::TimezoneRegionMismatch {
                    expected_zone: resolved.zone_code,
                    expected_offset_minutes: resolved.utc_offset_minutes,
                    provided_offset_minutes: provided_offset,
                });
            }
            let hours = provided_offset / 60;
            let mins = (provided_offset % 60).abs();
            let sign = if provided_offset >= 0 { '+' } else { '-' };
            return Ok(RegionalTimezone {
                zone_code: format!("UTC{}{:02}:{:02}", sign, hours.abs(), mins),
                utc_offset_minutes: provided_offset,
                indonesia_zone: None,
            });
        }
    }

    Ok(resolved)
}

/// Calculates and validates the 5 daily prayers (+ Syuruq) offline using the Kemenag RI criteria
/// for the region derived from the verified GPS coordinates.
pub fn calculate_validated_schedule(
    request: &PrayerQueryRequest,
) -> Result<DailyPrayerSchedule, PrayerError> {
    let region = validate_gps_fix(&request.gps)?;

    let offset = FixedOffset::east_opt(region.utc_offset_minutes * 60)
        .ok_or_else(|| PrayerError::CalculationFailed("invalid UTC offset".to_string()))?;

    let target_date = match &request.date {
        Some(raw) => NaiveDate::parse_from_str(raw, "%Y-%m-%d")
            .map_err(|_| PrayerError::InvalidDateFormat(raw.clone()))?,
        None => Utc::now().with_timezone(&offset).date_naive(),
    };

    let coordinates = Coordinates::new(request.gps.latitude, request.gps.longitude);

    let params = match request.method {
        CalculationMethod::KemenagRi => {
            let mut params = Configuration::with(Method::Other, Madhab::Shafi);
            params.fajr_angle = KEMENAG_FAJR_ANGLE;
            params.isha_angle = KEMENAG_ISHA_ANGLE;
            params.adjustments = Adjustment::new()
                .fajr(KEMENAG_IHTIYAT_MINUTES + request.adjustments.subuh)
                .sunrise(KEMENAG_SYURUQ_IHTIYAT_MINUTES + request.adjustments.syuruq)
                .dhuhr(KEMENAG_IHTIYAT_MINUTES + request.adjustments.dzuhur)
                .asr(KEMENAG_IHTIYAT_MINUTES + request.adjustments.ashar)
                .maghrib(KEMENAG_IHTIYAT_MINUTES + request.adjustments.maghrib)
                .isha(KEMENAG_IHTIYAT_MINUTES + request.adjustments.isya)
                .done();
            params
        }
    };

    let raw_times = PrayerSchedule::new()
        .on(target_date)
        .for_location(coordinates)
        .with_configuration(params)
        .calculate()
        .map_err(|err| PrayerError::CalculationFailed(format!("{err:?}")))?;

    let subuh_dt = raw_times.time(Prayer::Fajr).with_timezone(&offset);
    let syuruq_dt = raw_times.time(Prayer::Sunrise).with_timezone(&offset);
    let dzuhur_dt = raw_times.time(Prayer::Dhuhr).with_timezone(&offset);
    let ashar_dt = raw_times.time(Prayer::Asr).with_timezone(&offset);
    let maghrib_dt = raw_times.time(Prayer::Maghrib).with_timezone(&offset);
    let isya_dt = raw_times.time(Prayer::Isha).with_timezone(&offset);

    validate_five_prayers(
        target_date,
        subuh_dt,
        syuruq_dt,
        dzuhur_dt,
        ashar_dt,
        maghrib_dt,
        isya_dt,
    )?;

    let prayers = FivePrayerTimes {
        subuh: to_entry("Subuh", subuh_dt),
        syuruq: to_entry("Syuruq", syuruq_dt),
        dzuhur: to_entry("Dzuhur", dzuhur_dt),
        ashar: to_entry("Ashar", ashar_dt),
        maghrib: to_entry("Maghrib", maghrib_dt),
        isya: to_entry("Isya", isya_dt),
    };

    Ok(DailyPrayerSchedule {
        date: target_date.format("%Y-%m-%d").to_string(),
        method: request.method,
        region_zone: region.zone_code,
        region_label: request.gps.region_label.clone(),
        utc_offset_minutes: region.utc_offset_minutes,
        latitude: request.gps.latitude,
        longitude: request.gps.longitude,
        source: request.gps.source,
        prayers,
        validated: true,
    })
}

fn to_entry(name: &str, dt: DateTime<FixedOffset>) -> PrayerTimeEntry {
    PrayerTimeEntry {
        name: name.to_string(),
        local_time: dt.format("%H:%M").to_string(),
        rfc3339: dt.to_rfc3339(),
        unix_timestamp: dt.timestamp(),
    }
}

/// Validates completeness, same-day regional date alignment, strict chronological ordering,
/// and non-degenerate intervals across all 5 obligatory prayers (plus Syuruq).
pub fn validate_five_prayers(
    expected_date: NaiveDate,
    subuh: DateTime<FixedOffset>,
    syuruq: DateTime<FixedOffset>,
    dzuhur: DateTime<FixedOffset>,
    ashar: DateTime<FixedOffset>,
    maghrib: DateTime<FixedOffset>,
    isya: DateTime<FixedOffset>,
) -> Result<(), PrayerError> {
    let entries = [
        ("Subuh", subuh),
        ("Syuruq", syuruq),
        ("Dzuhur", dzuhur),
        ("Ashar", ashar),
        ("Maghrib", maghrib),
        ("Isya", isya),
    ];

    for (label, dt) in entries {
        if dt.date_naive() != expected_date {
            return Err(PrayerError::ValidationFailed(format!(
                "{label} ({}) does not fall on expected local date {expected_date}",
                dt.to_rfc3339()
            )));
        }
    }

    let min_gap = Duration::minutes(15);
    for pair in entries.windows(2) {
        let (prev_name, prev_dt) = pair[0];
        let (next_name, next_dt) = pair[1];
        if next_dt <= prev_dt {
            return Err(PrayerError::ValidationFailed(format!(
                "{next_name} ({}) must be strictly after {prev_name} ({})",
                next_dt.format("%H:%M"),
                prev_dt.format("%H:%M")
            )));
        }
        if next_dt - prev_dt < min_gap {
            return Err(PrayerError::ValidationFailed(format!(
                "interval between {prev_name} and {next_name} is unusually short ({} min)",
                (next_dt - prev_dt).num_minutes()
            )));
        }
    }

    Ok(())
}

/// State store that holds the active validated prayer schedule.
/// Updates are strictly guarded so only authoritative GPS fixes can mutate the active schedule.
#[derive(Debug, Default)]
pub struct PrayerScheduleStore {
    active: Option<DailyPrayerSchedule>,
    last_updated_local: Option<String>,
}

impl PrayerScheduleStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active(&self) -> Option<DailyPrayerSchedule> {
        self.active.clone()
    }

    pub fn last_updated_local(&self) -> Option<&str> {
        self.last_updated_local.as_deref()
    }

    /// Updates the active schedule ONLY if the request comes from a verified GPS source
    /// and passes Kemenag RI regional + 5-prayer validation.
    /// On failure, the previously stored schedule remains untouched.
    pub fn update_from_gps(
        &mut self,
        request: &PrayerQueryRequest,
    ) -> Result<DailyPrayerSchedule, PrayerError> {
        let validated = calculate_validated_schedule(request)?;
        self.active = Some(validated.clone());
        self.last_updated_local = Some(Local::now().to_rfc3339());
        Ok(validated)
    }
}

pub type SharedPrayerState = Arc<Mutex<PrayerScheduleStore>>;

#[cfg(test)]
mod tests {
    use super::*;

    fn gps_fix(lat: f64, lon: f64, label: &str) -> GpsFix {
        GpsFix {
            latitude: lat,
            longitude: lon,
            accuracy_meters: Some(15.0),
            source: LocationSource::Gps,
            region_label: Some(label.to_string()),
            utc_offset_minutes: None,
        }
    }

    fn minutes_from_hhmm(hhmm: &str) -> i32 {
        let mut parts = hhmm.split(':');
        let h: i32 = parts.next().unwrap().parse().unwrap();
        let m: i32 = parts.next().unwrap().parse().unwrap();
        h * 60 + m
    }

    #[test]
    fn resolves_indonesia_regions_wib_wita_wit_accurately() {
        assert_eq!(
            resolve_indonesia_zone(-6.2088, 106.8456),
            Some(IndonesiaZone::Wib)
        ); // Jakarta
        assert_eq!(
            resolve_indonesia_zone(-7.2575, 112.7521),
            Some(IndonesiaZone::Wib)
        ); // Surabaya
        assert_eq!(
            resolve_indonesia_zone(-0.0263, 109.3425),
            Some(IndonesiaZone::Wib)
        ); // Pontianak
        assert_eq!(
            resolve_indonesia_zone(-8.6705, 115.2126),
            Some(IndonesiaZone::Wita)
        ); // Denpasar
        assert_eq!(
            resolve_indonesia_zone(-5.1477, 119.4327),
            Some(IndonesiaZone::Wita)
        ); // Makassar
        assert_eq!(
            resolve_indonesia_zone(-3.3186, 114.5944),
            Some(IndonesiaZone::Wita)
        ); // Banjarmasin
        assert_eq!(
            resolve_indonesia_zone(-3.6954, 128.1814),
            Some(IndonesiaZone::Wit)
        ); // Ambon
        assert_eq!(
            resolve_indonesia_zone(-2.5916, 140.6690),
            Some(IndonesiaZone::Wit)
        ); // Jayapura
    }

    #[test]
    fn calculates_and_validates_kemenag_ri_jakarta_wib() {
        // Jakarta (Monas): -6.1754, 106.8272 on 2026-03-21 (equinox)
        // Official Kemenag RI Jakarta around March 21:
        // Subuh ~04:42, Syuruq ~05:54, Dzuhur ~12:02, Ashar ~15:14, Maghrib ~18:04, Isya ~19:13
        let req = PrayerQueryRequest {
            gps: gps_fix(-6.1754, 106.8272, "Jakarta Pusat"),
            date: Some("2026-03-21".to_string()),
            method: CalculationMethod::KemenagRi,
            adjustments: PrayerAdjustments::default(),
        };

        let schedule = calculate_validated_schedule(&req).expect("Jakarta schedule must succeed");
        assert!(schedule.validated);
        assert_eq!(schedule.region_zone, "WIB");
        assert_eq!(schedule.utc_offset_minutes, 420);
        assert_eq!(schedule.source, LocationSource::Gps);
        assert_eq!(schedule.method, CalculationMethod::KemenagRi);

        // Verify accuracy within +/- 3 minutes of Kemenag RI reference for Jakarta on equinox
        assert!((minutes_from_hhmm(&schedule.prayers.subuh.local_time) - minutes_from_hhmm("04:42")).abs() <= 3,
            "unexpected Jakarta Subuh: {}", schedule.prayers.subuh.local_time);
        assert!((minutes_from_hhmm(&schedule.prayers.dzuhur.local_time) - minutes_from_hhmm("12:02")).abs() <= 3,
            "unexpected Jakarta Dzuhur: {}", schedule.prayers.dzuhur.local_time);
        assert!((minutes_from_hhmm(&schedule.prayers.ashar.local_time) - minutes_from_hhmm("15:14")).abs() <= 3,
            "unexpected Jakarta Ashar: {}", schedule.prayers.ashar.local_time);
        assert!((minutes_from_hhmm(&schedule.prayers.maghrib.local_time) - minutes_from_hhmm("18:04")).abs() <= 3,
            "unexpected Jakarta Maghrib: {}", schedule.prayers.maghrib.local_time);
        assert!((minutes_from_hhmm(&schedule.prayers.isya.local_time) - minutes_from_hhmm("19:13")).abs() <= 3,
            "unexpected Jakarta Isya: {}", schedule.prayers.isya.local_time);
    }

    #[test]
    fn calculates_and_validates_kemenag_ri_makassar_wita_and_jayapura_wit() {
        let makassar = calculate_validated_schedule(&PrayerQueryRequest {
            gps: gps_fix(-5.1477, 119.4327, "Makassar"),
            date: Some("2026-03-21".to_string()),
            method: CalculationMethod::KemenagRi,
            adjustments: PrayerAdjustments::default(),
        })
        .expect("Makassar WITA schedule must succeed");

        assert_eq!(makassar.region_zone, "WITA");
        assert_eq!(makassar.utc_offset_minutes, 480);
        assert!(makassar.prayers.subuh.rfc3339.ends_with("+08:00"));
        assert!(makassar.validated);

        let jayapura = calculate_validated_schedule(&PrayerQueryRequest {
            gps: gps_fix(-2.5916, 140.6690, "Jayapura"),
            date: Some("2026-03-21".to_string()),
            method: CalculationMethod::KemenagRi,
            adjustments: PrayerAdjustments::default(),
        })
        .expect("Jayapura WIT schedule must succeed");

        assert_eq!(jayapura.region_zone, "WIT");
        assert_eq!(jayapura.utc_offset_minutes, 540);
        assert!(jayapura.prayers.subuh.rfc3339.ends_with("+09:00"));
        assert!(jayapura.validated);
    }

    #[test]
    fn rejects_non_gps_sources_and_preserves_existing_schedule() {
        let mut store = PrayerScheduleStore::new();

        let valid_gps = PrayerQueryRequest {
            gps: gps_fix(-6.2088, 106.8456, "Jakarta"),
            date: Some("2026-06-15".to_string()),
            method: CalculationMethod::KemenagRi,
            adjustments: PrayerAdjustments::default(),
        };
        let initial = store
            .update_from_gps(&valid_gps)
            .expect("valid GPS update must succeed");

        for bad_source in [
            LocationSource::IpGeolocation,
            LocationSource::Manual,
            LocationSource::Cache,
            LocationSource::Unknown,
        ] {
            let mut bad_req = valid_gps.clone();
            bad_req.gps.source = bad_source;
            bad_req.gps.latitude = -7.2575;
            bad_req.gps.longitude = 112.7521;

            let err = store
                .update_from_gps(&bad_req)
                .expect_err("non-GPS update must be rejected");
            assert_eq!(err, PrayerError::UntrustedLocationSource { source: bad_source });
        }

        // Previous valid GPS schedule must remain completely unchanged.
        assert_eq!(store.active().as_ref(), Some(&initial));
    }

    #[test]
    fn rejects_mismatched_timezone_for_gps_region() {
        // Jakarta GPS (WIB = +420) paired with WITA (+480) must be rejected.
        let mut req = PrayerQueryRequest {
            gps: gps_fix(-6.2088, 106.8456, "Jakarta"),
            date: Some("2026-06-15".to_string()),
            method: CalculationMethod::KemenagRi,
            adjustments: PrayerAdjustments::default(),
        };
        req.gps.utc_offset_minutes = Some(480);

        let err = calculate_validated_schedule(&req)
            .expect_err("mismatched regional timezone must be rejected");
        assert!(matches!(err, PrayerError::TimezoneRegionMismatch { .. }));
    }

    #[test]
    fn rejects_invalid_or_low_accuracy_gps_fixes() {
        let null_island = PrayerQueryRequest {
            gps: gps_fix(0.0, 0.0, "Null Island"),
            date: Some("2026-06-15".to_string()),
            method: CalculationMethod::KemenagRi,
            adjustments: PrayerAdjustments::default(),
        };
        assert!(matches!(
            calculate_validated_schedule(&null_island),
            Err(PrayerError::InvalidGpsCoordinates { .. })
        ));

        let mut low_accuracy = PrayerQueryRequest {
            gps: gps_fix(-6.2088, 106.8456, "Jakarta"),
            date: Some("2026-06-15".to_string()),
            method: CalculationMethod::KemenagRi,
            adjustments: PrayerAdjustments::default(),
        };
        low_accuracy.gps.accuracy_meters = Some(25_000.0);
        assert!(matches!(
            calculate_validated_schedule(&low_accuracy),
            Err(PrayerError::LowGpsAccuracy { .. })
        ));
    }

    #[test]
    fn validator_rejects_out_of_order_or_cross_date_five_prayers() {
        let offset = FixedOffset::east_opt(7 * 3600).unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 3, 21).unwrap();
        let dt = |h, m| {
            date.and_hms_opt(h, m, 0)
                .unwrap()
                .and_local_timezone(offset)
                .unwrap()
        };

        // Out-of-order: Maghrib before Ashar
        let err = validate_five_prayers(
            date,
            dt(4, 42),
            dt(5, 54),
            dt(12, 2),
            dt(18, 10),
            dt(18, 4),
            dt(19, 13),
        )
        .expect_err("out-of-order 5 prayers must fail validation");
        assert!(matches!(err, PrayerError::ValidationFailed(_)));

        // Wrong local date: Isya on next day
        let next_day_isya = NaiveDate::from_ymd_opt(2026, 3, 22)
            .unwrap()
            .and_hms_opt(0, 5, 0)
            .unwrap()
            .and_local_timezone(offset)
            .unwrap();
        let err = validate_five_prayers(
            date,
            dt(4, 42),
            dt(5, 54),
            dt(12, 2),
            dt(15, 14),
            dt(18, 4),
            next_day_isya,
        )
        .expect_err("cross-date prayer time must fail validation");
        assert!(matches!(err, PrayerError::ValidationFailed(_)));
    }
}
