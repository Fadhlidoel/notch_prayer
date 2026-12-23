use std::fmt;

use crate::prayer::{resolve_regional_timezone, GpsFix, LocationSource};

/// Maximum distance (km) to snap a GPS coordinate to an offline Indonesian city label.
const MAX_CITY_LABEL_DISTANCE_KM: f64 = 75.0;

struct KnownCity {
    name: &'static str,
    lat: f64,
    lon: f64,
}

const INDONESIA_CITIES: &[KnownCity] = &[
    // WIB
    KnownCity { name: "Banda Aceh", lat: 5.5483, lon: 95.3238 },
    KnownCity { name: "Medan", lat: 3.5952, lon: 98.6722 },
    KnownCity { name: "Padang", lat: -0.9471, lon: 100.4172 },
    KnownCity { name: "Pekanbaru", lat: 0.5071, lon: 101.4478 },
    KnownCity { name: "Batam", lat: 1.0456, lon: 104.0305 },
    KnownCity { name: "Jambi", lat: -1.6101, lon: 103.6131 },
    KnownCity { name: "Palembang", lat: -2.9761, lon: 104.7754 },
    KnownCity { name: "Bandar Lampung", lat: -5.4292, lon: 105.2610 },
    KnownCity { name: "Serang", lat: -6.1200, lon: 106.1503 },
    KnownCity { name: "Jakarta", lat: -6.2088, lon: 106.8456 },
    KnownCity { name: "Bogor", lat: -6.5971, lon: 106.8060 },
    KnownCity { name: "Depok", lat: -6.4025, lon: 106.7942 },
    KnownCity { name: "Tangerang", lat: -6.1783, lon: 106.6319 },
    KnownCity { name: "Bekasi", lat: -6.2383, lon: 106.9756 },
    KnownCity { name: "Bandung", lat: -6.9175, lon: 107.6191 },
    KnownCity { name: "Cirebon", lat: -6.7320, lon: 108.5523 },
    KnownCity { name: "Semarang", lat: -6.9667, lon: 110.4167 },
    KnownCity { name: "Yogyakarta", lat: -7.7956, lon: 110.3695 },
    KnownCity { name: "Surakarta", lat: -7.5755, lon: 110.8243 },
    KnownCity { name: "Malang", lat: -7.9666, lon: 112.6326 },
    KnownCity { name: "Surabaya", lat: -7.2575, lon: 112.7521 },
    KnownCity { name: "Pontianak", lat: -0.0263, lon: 109.3425 },
    KnownCity { name: "Palangkaraya", lat: -2.2136, lon: 113.9108 },
    // WITA
    KnownCity { name: "Banjarmasin", lat: -3.3186, lon: 114.5944 },
    KnownCity { name: "Balikpapan", lat: -1.2379, lon: 116.8529 },
    KnownCity { name: "Samarinda", lat: -0.5022, lon: 117.1536 },
    KnownCity { name: "Denpasar", lat: -8.6705, lon: 115.2126 },
    KnownCity { name: "Mataram", lat: -8.5833, lon: 116.1167 },
    KnownCity { name: "Kupang", lat: -10.1772, lon: 123.6070 },
    KnownCity { name: "Makassar", lat: -5.1477, lon: 119.4327 },
    KnownCity { name: "Palu", lat: -0.8917, lon: 119.8707 },
    KnownCity { name: "Kendari", lat: -3.9985, lon: 122.5130 },
    KnownCity { name: "Gorontalo", lat: 0.5435, lon: 123.0568 },
    KnownCity { name: "Manado", lat: 1.4748, lon: 124.8421 },
    // WIT
    KnownCity { name: "Ternate", lat: 0.7893, lon: 127.3636 },
    KnownCity { name: "Ambon", lat: -3.6954, lon: 128.1814 },
    KnownCity { name: "Sorong", lat: -0.8762, lon: 131.2558 },
    KnownCity { name: "Manokwari", lat: -0.8615, lon: 134.0620 },
    KnownCity { name: "Jayapura", lat: -2.5916, lon: 140.6690 },
    KnownCity { name: "Merauke", lat: -8.4932, lon: 140.4018 },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeolocationError {
    PermissionDenied,
    Unavailable(String),
    UnsupportedPlatform,
}

impl fmt::Display for GeolocationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PermissionDenied => write!(
                f,
                "Izin lokasi Windows belum aktif. Aktifkan di Settings > Privacy & security > Location."
            ),
            Self::Unavailable(msg) => write!(f, "Gagal mendeteksi lokasi GPS: {msg}"),
            Self::UnsupportedPlatform => {
                write!(f, "Deteksi GPS otomatis hanya tersedia di Windows.")
            }
        }
    }
}

impl std::error::Error for GeolocationError {}

/// Haversine distance in kilometers between two WGS84 coordinates.
pub fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let earth_radius_km = 6371.0_f64;
    let d_lat = (lat2 - lat1).to_radians();
    let d_lon = (lon2 - lon1).to_radians();
    let a = (d_lat / 2.0).sin().powi(2)
        + lat1.to_radians().cos() * lat2.to_radians().cos() * (d_lon / 2.0).sin().powi(2);
    let c = 2.0 * a.sqrt().atan2((1.0 - a).sqrt());
    earth_radius_km * c
}

/// Offline region label resolver: maps GPS coordinates to the nearest major Indonesian city
/// (within 75 km) or falls back to `GPS (WIB/WITA/WIT)`.
pub fn resolve_offline_region_label(latitude: f64, longitude: f64) -> String {
    let mut nearest: Option<(&'static str, f64)> = None;
    for city in INDONESIA_CITIES {
        let dist = haversine_km(latitude, longitude, city.lat, city.lon);
        if dist <= MAX_CITY_LABEL_DISTANCE_KM {
            if nearest.map(|(_, best)| dist < best).unwrap_or(true) {
                nearest = Some((city.name, dist));
            }
        }
    }

    if let Some((name, _)) = nearest {
        return name.to_string();
    }

    let zone = resolve_regional_timezone(latitude, longitude);
    format!("GPS ({})", zone.zone_code)
}

/// Performs a single one-shot location query via native Windows `Geolocator` API.
/// Releases the OS location handle immediately after reading one fix (0% idle CPU).
#[cfg(windows)]
pub fn detect_windows_gps_once() -> Result<GpsFix, GeolocationError> {
    use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator, PositionAccuracy};
    use windows::Foundation::TimeSpan;

    // Request access (non-blocking if already granted/denied in Windows Privacy settings).
    if let Ok(op) = Geolocator::RequestAccessAsync() {
        if let Ok(status) = op.join() {
            if status == GeolocationAccessStatus::Denied {
                return Err(GeolocationError::PermissionDenied);
            }
        }
    }

    let geolocator =
        Geolocator::new().map_err(|e| GeolocationError::Unavailable(e.message().to_string()))?;
    let _ = geolocator.SetDesiredAccuracy(PositionAccuracy::Default);

    // 100-nanosecond ticks: allow cached OS fix up to 5 minutes old; hard timeout 8 seconds.
    let max_age = TimeSpan {
        Duration: 5 * 60 * 10_000_000,
    };
    let timeout = TimeSpan {
        Duration: 8 * 10_000_000,
    };

    let position = geolocator
        .GetGeopositionAsyncWithAgeAndTimeout(max_age, timeout)
        .map_err(|e| GeolocationError::Unavailable(e.message().to_string()))?
        .join()
        .map_err(|e| {
            let msg = e.message().to_string();
            if msg.to_lowercase().contains("denied") || msg.to_lowercase().contains("access") {
                GeolocationError::PermissionDenied
            } else {
                GeolocationError::Unavailable(msg)
            }
        })?;

    let coordinate = position
        .Coordinate()
        .map_err(|e| GeolocationError::Unavailable(e.message().to_string()))?;
    let point = coordinate
        .Point()
        .map_err(|e| GeolocationError::Unavailable(e.message().to_string()))?;
    let basic = point
        .Position()
        .map_err(|e| GeolocationError::Unavailable(e.message().to_string()))?;
    let accuracy = coordinate.Accuracy().ok();

    let latitude = basic.Latitude;
    let longitude = basic.Longitude;
    let region_label = resolve_offline_region_label(latitude, longitude);

    Ok(GpsFix {
        latitude,
        longitude,
        accuracy_meters: accuracy,
        source: LocationSource::Gps,
        region_label: Some(region_label),
        utc_offset_minutes: None,
    })
}

#[cfg(not(windows))]
pub fn detect_windows_gps_once() -> Result<GpsFix, GeolocationError> {
    Err(GeolocationError::UnsupportedPlatform)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_nearest_indonesia_city_offline_without_internet() {
        assert_eq!(resolve_offline_region_label(-6.1754, 106.8272), "Jakarta");
        assert_eq!(resolve_offline_region_label(-6.9147, 107.6098), "Bandung");
        assert_eq!(resolve_offline_region_label(-7.2650, 112.7400), "Surabaya");
        assert_eq!(resolve_offline_region_label(-5.1500, 119.4300), "Makassar");
        assert_eq!(resolve_offline_region_label(-2.5900, 140.6700), "Jayapura");
    }

    #[test]
    fn falls_back_to_gps_zone_label_for_remote_coordinates() {
        // Remote location in East Nusa Tenggara / Flores sea (>75km from listed cities)
        assert_eq!(resolve_offline_region_label(-8.5, 121.0), "GPS (WITA)");
        // Remote location in Papua interior
        assert_eq!(resolve_offline_region_label(-4.1, 138.9), "GPS (WIT)");
    }
}
