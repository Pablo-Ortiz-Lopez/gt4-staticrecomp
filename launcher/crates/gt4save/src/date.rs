//! The game's calendar day: a day count where 2453515 is 2005-05-25 (the Julian day number minus one, proleptic
//! Gregorian). GT4's calendar starts on 2005-04-02.

/// The day count of 1970-01-01.
const UNIX_EPOCH_DAY: i64 = 2_440_587;
const ORIGIN: (i64, u32, u32) = (2005, 4, 2);

/// Days since 1970-01-01 of a Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, month, day)
}

pub fn from_raw(raw: i32) -> (i64, u32, u32) {
    civil_from_days(i64::from(raw) - UNIX_EPOCH_DAY)
}

pub fn to_raw(year: i64, month: u32, day: u32) -> i32 {
    (days_from_civil(year, month, day) + UNIX_EPOCH_DAY) as i32
}

pub fn days_since_origin(year: i64, month: u32, day: u32) -> i64 {
    days_from_civil(year, month, day) - days_from_civil(ORIGIN.0, ORIGIN.1, ORIGIN.2)
}

pub fn origin_plus(days: i64) -> (i64, u32, u32) {
    civil_from_days(days_from_civil(ORIGIN.0, ORIGIN.1, ORIGIN.2) + days)
}

/// The raw day for `days` after the game's first day.
pub fn raw_for_day(days: i64) -> i32 {
    let (y, m, d) = origin_plus(days);
    to_raw(y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_save_day_reads_as_its_date() {
        assert_eq!(from_raw(2_453_515), (2005, 5, 25));
        assert_eq!(days_since_origin(2005, 5, 25), 53);
        assert_eq!(raw_for_day(53), 2_453_515);
    }

    #[test]
    fn every_calendar_day_round_trips() {
        for day in 0..2922 {
            let raw = raw_for_day(day);
            let (y, m, d) = from_raw(raw);
            assert_eq!(days_since_origin(y, m, d), day);
        }
    }
}
