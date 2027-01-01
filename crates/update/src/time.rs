pub fn now() -> i64 {
    asterune_platform::time::SystemTime::now()
        .duration_since(asterune_platform::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or_default()
}

pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = month as i64;
    let day_of_year =
        (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146097 + day_of_era - 719468
}

pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719468;
    let era = days.div_euclid(146097);
    let day_of_era = days - era * 146097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

pub fn parse(text: &str) -> Option<i64> {
    let text = text.trim();
    let (date, time) = match text.split_once('T') {
        Some((date, time)) => (date, Some(time.strip_suffix('Z')?)),
        None => (text, None),
    };
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut seconds = days_from_civil(year, month, day) * 86400;
    if let Some(time) = time {
        let mut parts = time.split(':');
        let hours: i64 = parts.next()?.parse().ok()?;
        let minutes: i64 = parts.next()?.parse().ok()?;
        let secs: i64 = parts.next()?.split('.').next()?.parse().ok()?;
        if parts.next().is_some() || hours > 23 || minutes > 59 || secs > 60 {
            return None;
        }
        seconds += hours * 3600 + minutes * 60 + secs;
    }
    Some(seconds)
}

pub fn format(seconds: i64) -> String {
    let (year, month, day) = civil_from_days(seconds.div_euclid(86400));
    let rest = seconds.rem_euclid(86400);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

pub fn format_date(seconds: i64) -> String {
    let (year, month, day) = civil_from_days(seconds.div_euclid(86400));
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn day(seconds: i64) -> i64 {
    seconds.div_euclid(86400)
}

pub fn week(seconds: i64) -> i64 {
    (day(seconds) + 3).div_euclid(7)
}

pub fn month(seconds: i64) -> i64 {
    let (year, month, _) = civil_from_days(day(seconds));
    (year - 1970) * 12 + i64::from(month) - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_round_trip() {
        let at = parse("2026-12-06T03:12:00Z").unwrap();
        assert_eq!(format(at), "2026-12-06T03:12:00Z");
        assert_eq!(format_date(at), "2026-12-06");
        assert_eq!(parse("2026-12-06").unwrap(), at - 3 * 3600 - 12 * 60);
        assert_eq!(parse("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse("2024-02-29T00:00:00Z").map(format).as_deref(),
            Some("2024-02-29T00:00:00Z")
        );
        assert!(parse("2026-13-01").is_none());
        assert!(parse("2026-12-06T03:12:00").is_none());
    }

    #[test]
    fn weeks_start_on_monday_and_months_on_first() {
        let sunday = parse("2026-12-06T23:59:59Z").unwrap();
        let monday = parse("2026-12-07T00:00:00Z").unwrap();
        assert_eq!(week(sunday) + 1, week(monday));
        assert_eq!(week(parse("2026-12-01T00:00:00Z").unwrap()), week(sunday));
        assert_eq!(
            month(parse("2026-11-30T23:00:00Z").unwrap()) + 1,
            month(monday)
        );
        assert_eq!(
            month(parse("2027-01-01T00:00:00Z").unwrap()),
            month(monday) + 1
        );
    }
}
