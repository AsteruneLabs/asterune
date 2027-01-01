use asterune_platform::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Civil {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millis: u32,
    pub offset: i32,
}

impl Civil {
    fn at(time: SystemTime, offset: i32) -> Self {
        let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
        let seconds = since.as_secs() as i64 + i64::from(offset);
        let days = seconds.div_euclid(86_400);
        let time_of_day = seconds.rem_euclid(86_400) as u32;
        let (year, month, day) = civil_from_days(days);
        Self {
            year,
            month,
            day,
            hour: time_of_day / 3600,
            minute: (time_of_day % 3600) / 60,
            second: time_of_day % 60,
            millis: since.subsec_millis(),
            offset,
        }
    }

    pub fn utc(time: SystemTime) -> Self {
        Self::at(time, 0)
    }

    pub fn local(time: SystemTime) -> Self {
        Self::at(time, local_offset(time))
    }

    pub fn date_time(&self) -> String {
        format!(
            "{:04}-{:02}-{:02} {}",
            self.year,
            self.month,
            self.day,
            self.clock()
        )
    }

    pub fn clock(&self) -> String {
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            self.hour, self.minute, self.second, self.millis
        )
    }

    pub fn zone(&self) -> String {
        let sign = if self.offset < 0 { '-' } else { '+' };
        let minutes = self.offset.unsigned_abs() / 60;
        format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60)
    }

    pub fn iso(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            self.year, self.month, self.day, self.hour, self.minute, self.second, self.millis
        )
    }

    pub fn file_stamp(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}-{:02}{:02}{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = (z - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(unix)]
fn local_offset(time: SystemTime) -> i32 {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs() as libc::time_t)
        .unwrap_or_default();
    // Safety: `localtime_r` writes only into `fields`, which outlives it.
    unsafe {
        let mut fields: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&seconds, &mut fields).is_null() {
            return 0;
        }
        fields.tm_gmtoff as i32
    }
}

#[cfg(windows)]
fn local_offset(_time: SystemTime) -> i32 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    const TIME_ZONE_ID_DAYLIGHT: u32 = 2;
    // Safety: the call writes only into `zone`.
    unsafe {
        let mut zone: TIME_ZONE_INFORMATION = std::mem::zeroed();
        let id = GetTimeZoneInformation(&mut zone);
        let mut bias = zone.Bias;
        if id == TIME_ZONE_ID_DAYLIGHT {
            bias += zone.DaylightBias;
        } else {
            bias += zone.StandardBias;
        }
        -bias * 60
    }
}

#[cfg(not(any(unix, windows)))]
fn local_offset(_time: SystemTime) -> i32 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_platform::time::Duration;

    #[test]
    fn fields_and_formats() {
        let moment = UNIX_EPOCH + Duration::from_millis(1_789_996_293_482);
        let utc = Civil::utc(moment);
        assert_eq!(utc.date_time(), "2026-09-21 13:11:33.482");
        assert_eq!(utc.iso(), "2026-09-21T13:11:33.482Z");
        assert_eq!(utc.file_stamp(), "2026-09-21-131133");
        assert_eq!(utc.zone(), "+00:00");
        let east = Civil::at(moment, 5 * 3600 + 30 * 60);
        assert_eq!(east.clock(), "18:41:33.482");
        assert_eq!(east.zone(), "+05:30");
        let west = Civil::at(moment, -14 * 3600);
        assert_eq!(west.date_time(), "2026-09-20 23:11:33.482");
        assert_eq!(west.zone(), "-14:00");
    }
}
