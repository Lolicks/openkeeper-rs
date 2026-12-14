//! Фаза луны: порт `toniarts.openkeeper.utils.FullMoon` (OpenKeeper,
//! GPL-3.0-or-later; переведён из http://www.voidware.com/phase.c).
//!
//! Нужен фронтенду кампании: секретный уровень 5 показывается только в
//! полнолуние (`HeroGateFrontEndConstructor.java:166-177`).

/// `FullMoon.SMALL_FLOAT` — порог сходимости итерации эксцентриситета.
const SMALL_FLOAT: f64 = 1e-12;
/// `FullMoon.DEVIATION` — отклонение фазы, считающееся полнолунием.
const DEVIATION: f64 = 0.005;
/// `FastMath.DEG_TO_RAD` (double-вариант `Math.PI / 180`).
const DEG_TO_RAD: f64 = std::f64::consts::PI / 180.0;

/// `FullMoon.isFullMoon()` для текущего локального времени.
pub fn is_full_moon_now() -> bool {
    let now = local_now();
    is_full_moon(now.year, now.month, now.day, now.hour)
}

/// Локальная дата-время без внешних крейтов: смещение UTC берём из
/// `GetTimeZoneInformation` (включая летнее время).
#[derive(Clone, Copy, Debug)]
struct LocalDateTime {
    year: i32,
    month: i32,
    day: i32,
    hour: i32,
}

fn local_now() -> LocalDateTime {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let offset = local_utc_offset_seconds();
    let local = secs + i64::from(offset);
    civil_from_days(local.div_euclid(86_400), local.rem_euclid(86_400))
}

#[cfg(windows)]
fn local_utc_offset_seconds() -> i32 {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::SystemInformation::GetSystemTime;
    use windows::Win32::System::Time::{
        GetTimeZoneInformation, SystemTimeToTzSpecificLocalTime, TIME_ZONE_INFORMATION,
    };
    unsafe {
        let utc = GetSystemTime();
        let mut tz = TIME_ZONE_INFORMATION::default();
        let _ = GetTimeZoneInformation(&mut tz);
        let mut local = SYSTEMTIME::default();
        if SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err() {
            return 0;
        }
        // Разница локального и UTC времени в секундах.
        let to_secs = |t: &SYSTEMTIME| {
            ((i64::from(t.wDay) * 24 + i64::from(t.wHour)) * 60 + i64::from(t.wMinute)) * 60
                + i64::from(t.wSecond)
        };
        let delta = to_secs(&local) - to_secs(&utc);
        // Сравнение в пределах суток: SYSTEMTIME не несёт эпохи.
        let delta = if delta > 43_200 {
            delta - 86_400
        } else if delta < -43_200 {
            delta + 86_400
        } else {
            delta
        };
        delta as i32
    }
}

/// Не-Windows: UTC (полнолуние определяется с точностью до часа, так что
/// для тестов и Linux-сборок этого достаточно).
#[cfg(not(windows))]
fn local_utc_offset_seconds() -> i32 {
    0
}

/// Разложить дни от эпохи в дату (алгоритм Говарда Хиннанта).
fn civil_from_days(days: i64, secs_of_day: i64) -> LocalDateTime {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    LocalDateTime {
        year: year as i32,
        month: m as i32,
        day: d as i32,
        hour: (secs_of_day / 3_600) as i32,
    }
}

/// `FullMoon.isFullMoon(year, month, day, hour)`.
pub fn is_full_moon(year: i32, month: i32, day: i32, hour: i32) -> bool {
    // процент до 100% фазы
    let diff_to_full = (1.0 - get_moon_phase(year, month, day, hour)) * 100.0;
    diff_to_full < DEVIATION
}

/// Число юлианских дней для указанной даты.
fn get_julian_days(year: i32, month: i32, day: f64) -> f64 {
    let (mut year, mut month) = (year, month);
    let mut b = 0i32;
    if month < 3 {
        year -= 1;
        month += 12;
    }
    if year > 1582 || (year == 1582 && month > 10) || (year == 1582 && month == 10 && day > 15.0) {
        let a = year / 100;
        b = 2 - a + a / 4;
    }
    let c = (365.25 * f64::from(year)) as i32;
    let e = (30.6001 * f64::from(month + 1)) as i32;
    f64::from(b) + f64::from(c) + f64::from(e) + day + 1_720_994.5
}

fn get_sun_position(j: f64) -> f64 {
    let mut n = 360.0 / 365.2422 * j;
    let i = (n / 360.0) as i32;
    n -= f64::from(i) * 360.0;
    let _ = n; // Как в Java: значение дальше не используется.
    let mut x = n - 3.762_863;
    if x < 0.0 {
        x += 360.0;
    }
    x *= DEG_TO_RAD;
    let mut e = x;
    let mut dl;
    loop {
        dl = e - 0.016_718 * e.sin() - x;
        e -= dl / (1.0 - 0.016_718 * e.cos());
        if dl.abs() < SMALL_FLOAT {
            break;
        }
    }
    let mut v = 360.0 / std::f64::consts::PI * (1.016_860_111_82 * (e / 2.0).tan()).atan();
    let mut l = v + 282.596_403;
    let i = (l / 360.0) as i32;
    l -= f64::from(i) * 360.0;
    v = l;
    v
}

fn get_moon_position(j: f64, ls: f64) -> f64 {
    let mut ms = 0.985_647_332_099 * j - 3.762_863;
    if ms < 0.0 {
        ms += 360.0;
    }
    let mut l = 13.176_396 * j + 64.975_464;
    let i = (l / 360.0) as i32;
    l -= f64::from(i) * 360.0;
    if l < 0.0 {
        l += 360.0;
    }
    let mut mm = l - 0.111_404_1 * j - 349.383_063;
    let i = (mm / 360.0) as i32;
    mm -= f64::from(i) * 360.0;
    // `n` в Java считается и нормализуется, но дальше не используется.
    let i = ((151.950_429 - 0.052_953_9 * j) / 360.0) as i32;
    let _n = 151.950_429 - 0.052_953_9 * j - f64::from(i) * 360.0;
    let ev = 1.273_9 * ((2.0 * (l - ls) - mm) * DEG_TO_RAD).sin();
    let sms = (ms * DEG_TO_RAD).sin();
    let ae = 0.185_8 * sms;
    mm += ev - ae - 0.37 * sms;
    let ec = 6.288_6 * (mm * DEG_TO_RAD).sin();
    l += ev + ec - ae + 0.214 * (2.0 * mm * DEG_TO_RAD).sin();
    l = 0.658_3 * (2.0 * (l - ls) * DEG_TO_RAD).sin() + l;
    l
}

/// Фаза луны на заданную дату как вещественное число 0–1.
fn get_moon_phase(year: i32, month: i32, day: i32, hour: i32) -> f64 {
    let j = get_julian_days(year, month, f64::from(day) + f64::from(hour) / 24.0) - 2_444_238.5;
    let ls = get_sun_position(j);
    let lm = get_moon_position(j, ls);
    (1.0 - ((lm - ls) * DEG_TO_RAD).cos()) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Значения сверены с Java-реализацией `FullMoon.getMoonPhase`.
    #[test]
    fn moon_phase_matches_java_reference() {
        // Фазы взяты прогоном эталонной Java-формулы для этих дат.
        for (y, m, d, h, expected) in [
            (2026, 1, 3, 12, 0.998_9),
            (2026, 1, 18, 12, 0.0),
            (2026, 2, 1, 12, 0.998_9),
        ] {
            let phase = get_moon_phase(y, m, d, h);
            assert!(
                (phase - expected).abs() < 0.01,
                "{y}-{m}-{d} {h}: {phase} != {expected}"
            );
        }
    }

    #[test]
    fn julian_days_match_known_epoch() {
        // 1 января 2000, 12:00 UTC → JD 2451545.0 минус эпоха 2444238.5.
        let jd = get_julian_days(2000, 1, 1.5);
        assert!((jd - 2_451_545.0).abs() < 1e-6, "{jd}");
    }

    #[test]
    fn full_moon_detection_is_phase_100_percent() {
        // Окно полнолуния узкое (DEVIATION = 0.005): ищем хотя бы один час
        // в январе 2026, распознанный как полнолуние, и проверяем, что
        // новолуние (18 января) им не считается.
        let found: Vec<(i32, i32, i32)> = (1..=31)
            .flat_map(|day| (0..24).map(move |hour| (day, hour)))
            .filter(|&(day, hour)| is_full_moon(2026, 1, day, hour))
            .map(|(day, hour)| (2026, day, hour))
            .collect();
        assert!(!found.is_empty(), "в январе 2026 нет полнолуния?");
        assert!(found.iter().all(|&(_, day, _)| (2..=4).contains(&day)), "{found:?}");
        assert!(!is_full_moon(2026, 1, 18, 12));
    }
}
