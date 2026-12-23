use std::sync::{Arc, Mutex};

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use notch_prayer_lib::config::{AppConfig, ConfigStore, SharedConfigState};
use notch_prayer_lib::prayer::{
    calculate_validated_schedule, CalculationMethod, GpsFix, LocationSource, PrayerAdjustments,
    PrayerError, PrayerQueryRequest, PrayerScheduleStore, SharedPrayerState,
};
use notch_prayer_lib::scheduler::{
    compute_next_target, PrayerName, PrayerScheduler, ReminderKind,
};
use notch_prayer_lib::system_events::SystemWakeEvent;

fn gps_request(
    lat: f64,
    lon: f64,
    label: &str,
    date: &str,
    adjustments: PrayerAdjustments,
) -> PrayerQueryRequest {
    PrayerQueryRequest {
        gps: GpsFix {
            latitude: lat,
            longitude: lon,
            accuracy_meters: Some(12.0),
            source: LocationSource::Gps,
            region_label: Some(label.to_string()),
            utc_offset_minutes: None,
        },
        date: Some(date.to_string()),
        method: CalculationMethod::KemenagRi,
        adjustments,
    }
}

fn hhmm_to_minutes(hhmm: &str) -> i32 {
    let mut parts = hhmm.split(':');
    let h: i32 = parts.next().unwrap().parse().unwrap();
    let m: i32 = parts.next().unwrap().parse().unwrap();
    h * 60 + m
}

#[test]
fn kemenag_ri_regional_gps_matrix_all_zones_and_seasons() {
    let regions = [
        ("Banda Aceh", 5.5483, 95.3238, "WIB", 420, "+07:00"),
        ("Jakarta Pusat", -6.1754, 106.8272, "WIB", 420, "+07:00"),
        ("Surabaya", -7.2575, 112.7521, "WIB", 420, "+07:00"),
        ("Denpasar", -8.6705, 115.2126, "WITA", 480, "+08:00"),
        ("Makassar", -5.1477, 119.4327, "WITA", 480, "+08:00"),
        ("Jayapura", -2.5916, 140.6690, "WIT", 540, "+09:00"),
    ];
    let seasonal_dates = ["2026-01-15", "2026-03-21", "2026-06-21", "2026-12-21"];

    for (city, lat, lon, expected_zone, expected_offset, expected_suffix) in regions {
        for date in seasonal_dates {
            let req = gps_request(lat, lon, city, date, PrayerAdjustments::default());
            let schedule = calculate_validated_schedule(&req)
                .unwrap_or_else(|e| panic!("{city} on {date} failed: {e}"));

            assert!(schedule.validated);
            assert_eq!(schedule.date, date);
            assert_eq!(schedule.method, CalculationMethod::KemenagRi);
            assert_eq!(schedule.source, LocationSource::Gps);
            assert_eq!(schedule.region_zone, expected_zone, "city={city}");
            assert_eq!(schedule.utc_offset_minutes, expected_offset, "city={city}");

            // Every prayer timestamp must carry the exact regional timezone suffix.
            for entry in [
                &schedule.prayers.subuh,
                &schedule.prayers.syuruq,
                &schedule.prayers.dzuhur,
                &schedule.prayers.ashar,
                &schedule.prayers.maghrib,
                &schedule.prayers.isya,
            ] {
                assert!(
                    entry.rfc3339.ends_with(expected_suffix),
                    "{city} {date} {} had unexpected offset: {}",
                    entry.name,
                    entry.rfc3339
                );
            }

            // Tropical Indonesia sanity bounds so no prayer is wildly off.
            let subuh_m = hhmm_to_minutes(&schedule.prayers.subuh.local_time);
            let dzuhur_m = hhmm_to_minutes(&schedule.prayers.dzuhur.local_time);
            let ashar_m = hhmm_to_minutes(&schedule.prayers.ashar.local_time);
            let maghrib_m = hhmm_to_minutes(&schedule.prayers.maghrib.local_time);
            let isya_m = hhmm_to_minutes(&schedule.prayers.isya.local_time);

            assert!((225..=350).contains(&subuh_m), "{city} {date} Subuh={}", schedule.prayers.subuh.local_time);
            assert!((675..=785).contains(&dzuhur_m), "{city} {date} Dzuhur={}", schedule.prayers.dzuhur.local_time);
            assert!((870..=985).contains(&ashar_m), "{city} {date} Ashar={}", schedule.prayers.ashar.local_time);
            assert!((1035..=1145).contains(&maghrib_m), "{city} {date} Maghrib={}", schedule.prayers.maghrib.local_time);
            assert!((1105..=1220).contains(&isya_m), "{city} {date} Isya={}", schedule.prayers.isya.local_time);
        }
    }
}

#[test]
fn kemenag_ri_equinox_reference_accuracy_wib_wita_wit() {
    // Equinox (2026-03-21) reference checks across WIB, WITA, WIT within +/- 3 minutes.
    let checks = [
        (
            "Jakarta",
            -6.1754,
            106.8272,
            ["04:42", "12:02", "15:14", "18:04", "19:13"],
        ),
        (
            "Makassar",
            -5.1477,
            119.4327,
            ["04:52", "12:12", "15:24", "18:14", "19:23"],
        ),
        (
            "Jayapura",
            -2.5916,
            140.6690,
            ["04:27", "11:47", "14:52", "17:50", "18:59"],
        ),
    ];

    for (city, lat, lon, [exp_subuh, exp_dzuhur, exp_ashar, exp_maghrib, exp_isya]) in checks {
        let schedule = calculate_validated_schedule(&gps_request(
            lat,
            lon,
            city,
            "2026-03-21",
            PrayerAdjustments::default(),
        ))
        .unwrap();

        let pairs = [
            ("Subuh", &schedule.prayers.subuh.local_time, exp_subuh),
            ("Dzuhur", &schedule.prayers.dzuhur.local_time, exp_dzuhur),
            ("Ashar", &schedule.prayers.ashar.local_time, exp_ashar),
            ("Maghrib", &schedule.prayers.maghrib.local_time, exp_maghrib),
            ("Isya", &schedule.prayers.isya.local_time, exp_isya),
        ];

        for (name, actual, expected) in pairs {
            let diff = (hhmm_to_minutes(actual) - hhmm_to_minutes(expected)).abs();
            assert!(
                diff <= 3,
                "{city} {name}: got {actual}, expected ~{expected} (diff={diff}m)"
            );
        }
    }
}

#[test]
fn full_day_progression_never_misses_any_of_the_five_prayers() {
    let today = calculate_validated_schedule(&gps_request(
        -6.1754,
        106.8272,
        "Jakarta",
        "2026-03-21",
        PrayerAdjustments::default(),
    ))
    .unwrap();
    let tomorrow = calculate_validated_schedule(&gps_request(
        -6.1754,
        106.8272,
        "Jakarta",
        "2026-03-22",
        PrayerAdjustments::default(),
    ))
    .unwrap();

    let offset = FixedOffset::east_opt(7 * 3600).unwrap();
    let mut cursor = NaiveDate::from_ymd_opt(2026, 3, 21)
        .unwrap()
        .and_hms_opt(0, 1, 0)
        .unwrap()
        .and_local_timezone(offset)
        .unwrap()
        .with_timezone(&Utc);

    let expected_sequence = [
        (PrayerName::Subuh, ReminderKind::PreAzan),
        (PrayerName::Subuh, ReminderKind::Azan),
        (PrayerName::Dzuhur, ReminderKind::PreAzan),
        (PrayerName::Dzuhur, ReminderKind::Azan),
        (PrayerName::Ashar, ReminderKind::PreAzan),
        (PrayerName::Ashar, ReminderKind::Azan),
        (PrayerName::Maghrib, ReminderKind::PreAzan),
        (PrayerName::Maghrib, ReminderKind::Azan),
        (PrayerName::Isya, ReminderKind::PreAzan),
        (PrayerName::Isya, ReminderKind::Azan),
        // Transition past Isya into next day's Subuh
        (PrayerName::Subuh, ReminderKind::PreAzan),
    ];

    for (expected_prayer, expected_kind) in expected_sequence {
        let next = compute_next_target(cursor, &today, Some(&tomorrow), 10)
            .expect("must always find next prayer target");
        assert_eq!(next.prayer, expected_prayer);
        assert_eq!(next.kind, expected_kind);
        assert!(next.trigger_at_unix > cursor.timestamp());
        // Advance cursor to the exact trigger instant; next iteration must move strictly forward.
        cursor = DateTime::<Utc>::from_timestamp(next.trigger_at_unix, 0).unwrap();
    }
}

#[test]
fn midnight_transition_before_and_after_00_00_targets_subuh_correctly() {
    let day1 = calculate_validated_schedule(&gps_request(
        -5.1477,
        119.4327,
        "Makassar",
        "2026-03-21",
        PrayerAdjustments::default(),
    ))
    .unwrap();
    let day2 = calculate_validated_schedule(&gps_request(
        -5.1477,
        119.4327,
        "Makassar",
        "2026-03-22",
        PrayerAdjustments::default(),
    ))
    .unwrap();
    let wita = FixedOffset::east_opt(8 * 3600).unwrap();

    // 23:55 WITA on day1 -> day2 Subuh PreAzan
    let before_midnight = NaiveDate::from_ymd_opt(2026, 3, 21)
        .unwrap()
        .and_hms_opt(23, 55, 0)
        .unwrap()
        .and_local_timezone(wita)
        .unwrap()
        .with_timezone(&Utc);
    let target_before = compute_next_target(before_midnight, &day1, Some(&day2), 10).unwrap();
    assert_eq!(target_before.prayer, PrayerName::Subuh);
    assert_eq!(target_before.kind, ReminderKind::PreAzan);
    assert_eq!(
        target_before.trigger_at_unix,
        day2.prayers.subuh.unix_timestamp - 600
    );

    // 00:05 WITA on day2 -> still day2 Subuh PreAzan
    let after_midnight = NaiveDate::from_ymd_opt(2026, 3, 22)
        .unwrap()
        .and_hms_opt(0, 5, 0)
        .unwrap()
        .and_local_timezone(wita)
        .unwrap()
        .with_timezone(&Utc);
    let target_after = compute_next_target(after_midnight, &day2, None, 10).unwrap();
    assert_eq!(target_after.prayer, PrayerName::Subuh);
    assert_eq!(target_after.kind, ReminderKind::PreAzan);
    assert_eq!(
        target_after.trigger_at_unix,
        day2.prayers.subuh.unix_timestamp - 600
    );
}

#[test]
fn prayer_minute_offsets_and_pre_azan_minutes_shift_targets_precisely() {
    let base = calculate_validated_schedule(&gps_request(
        -7.2575,
        112.7521,
        "Surabaya",
        "2026-06-21",
        PrayerAdjustments::default(),
    ))
    .unwrap();

    let offsets = PrayerAdjustments {
        subuh: 3,
        syuruq: 0,
        dzuhur: -2,
        ashar: 4,
        maghrib: 2,
        isya: -1,
    };
    let shifted = calculate_validated_schedule(&gps_request(
        -7.2575,
        112.7521,
        "Surabaya",
        "2026-06-21",
        offsets,
    ))
    .unwrap();

    assert_eq!(
        shifted.prayers.subuh.unix_timestamp - base.prayers.subuh.unix_timestamp,
        3 * 60
    );
    assert_eq!(
        shifted.prayers.dzuhur.unix_timestamp - base.prayers.dzuhur.unix_timestamp,
        -2 * 60
    );
    assert_eq!(
        shifted.prayers.ashar.unix_timestamp - base.prayers.ashar.unix_timestamp,
        4 * 60
    );
    assert_eq!(
        shifted.prayers.maghrib.unix_timestamp - base.prayers.maghrib.unix_timestamp,
        2 * 60
    );
    assert_eq!(
        shifted.prayers.isya.unix_timestamp - base.prayers.isya.unix_timestamp,
        -60
    );

    // Verify pre_azan = 0 skips PreAzan and targets Azan directly.
    let wib = FixedOffset::east_opt(7 * 3600).unwrap();
    let noon_before_ashar = NaiveDate::from_ymd_opt(2026, 6, 21)
        .unwrap()
        .and_hms_opt(13, 30, 0)
        .unwrap()
        .and_local_timezone(wib)
        .unwrap()
        .with_timezone(&Utc);

    let no_pre = compute_next_target(noon_before_ashar, &shifted, None, 0).unwrap();
    assert_eq!(no_pre.prayer, PrayerName::Ashar);
    assert_eq!(no_pre.kind, ReminderKind::Azan);
    assert_eq!(no_pre.trigger_at_unix, shifted.prayers.ashar.unix_timestamp);

    // Verify pre_azan = 15 fires exactly 900 seconds before shifted Ashar.
    let pre_15 = compute_next_target(noon_before_ashar, &shifted, None, 15).unwrap();
    assert_eq!(pre_15.prayer, PrayerName::Ashar);
    assert_eq!(pre_15.kind, ReminderKind::PreAzan);
    assert_eq!(
        pre_15.trigger_at_unix,
        shifted.prayers.ashar.unix_timestamp - 15 * 60
    );
}

#[test]
fn rejects_non_gps_and_wrong_regional_offset_across_indonesia() {
    let mut store = PrayerScheduleStore::new();
    let valid_jayapura = gps_request(
        -2.5916,
        140.6690,
        "Jayapura",
        "2026-03-21",
        PrayerAdjustments::default(),
    );
    let saved = store.update_from_gps(&valid_jayapura).unwrap();
    assert_eq!(saved.region_zone, "WIT");

    // Non-GPS update must be rejected.
    let mut ip_req = valid_jayapura.clone();
    ip_req.gps.source = LocationSource::IpGeolocation;
    assert_eq!(
        store.update_from_gps(&ip_req),
        Err(PrayerError::UntrustedLocationSource {
            source: LocationSource::IpGeolocation
        })
    );

    // Jayapura (WIT +540) with WIB (+420) must be rejected.
    let mut wrong_tz = valid_jayapura.clone();
    wrong_tz.gps.utc_offset_minutes = Some(420);
    assert!(matches!(
        store.update_from_gps(&wrong_tz),
        Err(PrayerError::TimezoneRegionMismatch { .. })
    ));

    // Active schedule must remain untouched.
    assert_eq!(store.active().as_ref(), Some(&saved));
}

#[tokio::test]
async fn timechange_event_recalculates_schedule_and_skips_stale_prayers() {
    let temp_cfg_path = std::env::temp_dir()
        .join("notch_prayer_stage2_timechange_test")
        .join("config.json");
    let cfg_store: SharedConfigState =
        Arc::new(Mutex::new(ConfigStore::load_or_init(temp_cfg_path.clone())));
    {
        let mut guard = cfg_store.lock().unwrap();
        let mut cfg = AppConfig::default();
        cfg.pre_azan_reminder_minutes = 5;
        guard.save(cfg).unwrap();
    }

    let prayer_store: SharedPrayerState = Arc::new(Mutex::new(PrayerScheduleStore::new()));
    let req = gps_request(
        -8.6705,
        115.2126,
        "Denpasar",
        "2026-03-21",
        PrayerAdjustments::default(),
    );
    prayer_store.lock().unwrap().update_from_gps(&req).unwrap();

    // Note: PrayerScheduler::spawn uses tauri::async_runtime; use handle_system_event via reschedule_at
    // or spawn a Tauri-independent check via compute_next_target + handle_system_event.
    let wita = FixedOffset::east_opt(8 * 3600).unwrap();
    let afternoon_next_day = NaiveDate::from_ymd_opt(2026, 3, 22)
        .unwrap()
        .and_hms_opt(16, 30, 0)
        .unwrap()
        .and_local_timezone(wita)
        .unwrap()
        .with_timezone(&Utc);

    let scheduler = PrayerScheduler::spawn(|_| {});
    let (updated, summary) = scheduler
        .handle_system_event(
            SystemWakeEvent::TimeOrTimezoneChanged,
            afternoon_next_day,
            &prayer_store,
            &cfg_store,
        )
        .expect("timechange recalculation must succeed");

    assert!(summary.date_rolled_over);
    assert_eq!(updated.region_zone, "WITA");
    assert_eq!(updated.date, "2026-03-22");
    let next = summary.snapshot.next_target.unwrap();
    assert_eq!(next.prayer, PrayerName::Maghrib);
    assert_eq!(next.kind, ReminderKind::PreAzan);
    assert_eq!(next.pre_azan_minutes, 5);

    if let Some(parent) = temp_cfg_path.parent() {
        let _ = std::fs::remove_dir_all(parent);
    }
}
