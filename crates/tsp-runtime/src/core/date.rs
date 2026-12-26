//! Proleptic Gregorian Date arithmetic, ISO-8601 parsing, and formatting.
//!
//! Local-zone conversion is supplied by a callback so this module stays pure
//! and deterministic. The FFI layer connects that callback to the host C
//! library's time-zone database.

pub const MAX_MILLISECONDS: f64 = 8_640_000_000_000_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Components {
    pub year: i64,
    pub month_index: i32,
    pub day: i32,
    pub weekday: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
    pub millisecond: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Utc,
    Local,
    Offset(i64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParsedDate {
    pub components: Components,
    pub zone: Zone,
}

pub fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i64, month_index: i32) -> i32 {
    const LENGTHS: [i32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    match usize::try_from(month_index)
        .ok()
        .filter(|index| *index < 12)
    {
        Some(1) if is_leap(year) => 29,
        Some(index) => LENGTHS[index],
        None => 0,
    }
}

pub fn days_from_civil(year: i64, month: i32, day: i32) -> i64 {
    let adjusted_year = year - i64::from(month <= 2);
    let era = if adjusted_year >= 0 {
        adjusted_year
    } else {
        adjusted_year - 399
    } / 400;
    let year_of_era = adjusted_year - era * 400;
    let shifted_month = i64::from(month + if month > 2 { -3 } else { 9 });
    let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

pub fn civil_from_days(days: i64) -> (i64, i32, i32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as i32;
    let month = (shifted_month + if shifted_month < 10 { 3 } else { -9 }) as i32;
    year += i64::from(month <= 2);
    (year, month, day)
}

fn split_ms(milliseconds: f64) -> (i64, i32) {
    let floored = (milliseconds / 1000.0).floor();
    let seconds = floored as i64;
    let millis = (milliseconds - floored * 1000.0).clamp(0.0, 999.0) as i32;
    (seconds, millis)
}

pub fn valid_components(components: &Components) -> bool {
    let in_range = (-271_821..=275_760).contains(&components.year)
        && (0..=11).contains(&components.month_index)
        && (0..=23).contains(&components.hour)
        && (0..=59).contains(&components.minute)
        && (0..=59).contains(&components.second)
        && (0..=999).contains(&components.millisecond);
    in_range
        && components.day >= 1
        && components.day <= days_in_month(components.year, components.month_index)
}

pub fn utc_milliseconds(components: &Components) -> f64 {
    let days = days_from_civil(components.year, components.month_index + 1, components.day);
    (days as f64) * 86_400_000.0
        + f64::from(components.hour) * 3_600_000.0
        + f64::from(components.minute) * 60_000.0
        + f64::from(components.second) * 1000.0
        + f64::from(components.millisecond)
}

pub fn from_parts<F>(components: &Components, zone: Zone, local: F) -> Option<f64>
where
    F: FnOnce(i64, i32, i32, i32, i32, i32) -> Option<f64>,
{
    if !valid_components(components) {
        return None;
    }
    let result = match zone {
        Zone::Utc => utc_milliseconds(components),
        Zone::Offset(minutes) => utc_milliseconds(components) - (minutes as f64) * 60_000.0,
        Zone::Local => {
            // The host hook reports Unix seconds; convert to milliseconds before
            // adding the sub-second field.
            local(
                components.year,
                components.month_index,
                components.day,
                components.hour,
                components.minute,
                components.second,
            )? * 1000.0
                + f64::from(components.millisecond)
        }
    };
    (result.is_finite() && result.abs() <= MAX_MILLISECONDS).then_some(result)
}

fn digits(text: &[u8], position: &mut usize, count: usize) -> Option<i64> {
    let end = position.checked_add(count)?;
    let slice = text.get(*position..end)?;
    if !slice.iter().all(u8::is_ascii_digit) {
        return None;
    }
    *position = end;
    Some(
        slice
            .iter()
            .fold(0i64, |value, byte| value * 10 + i64::from(byte - b'0')),
    )
}

pub fn parse_iso(text: &[u8]) -> Option<ParsedDate> {
    let mut position = 0usize;
    let year = match text.first().copied() {
        Some(b'+' | b'-') => {
            let negative = text[0] == b'-';
            position += 1;
            let magnitude = digits(text, &mut position, 6)?;
            if negative {
                -magnitude
            } else {
                magnitude
            }
        }
        _ => digits(text, &mut position, 4)?,
    };
    if text.get(position).copied()? != b'-' {
        return None;
    }
    position += 1;
    let month = digits(text, &mut position, 2)?;
    if month == 0 || text.get(position).copied()? != b'-' {
        return None;
    }
    position += 1;
    let day = digits(text, &mut position, 2)?;
    if day == 0 {
        return None;
    }
    let mut hour = 0;
    let mut minute = 0;
    let mut second = 0;
    let mut millisecond = 0;
    let mut zone = Zone::Utc;
    let has_time = matches!(text.get(position), Some(b'T' | b't'));
    if has_time {
        position += 1;
        hour = digits(text, &mut position, 2)? as i32;
        if text.get(position).copied()? != b':' {
            return None;
        }
        position += 1;
        minute = digits(text, &mut position, 2)? as i32;
        if text.get(position) == Some(&b':') {
            position += 1;
            second = digits(text, &mut position, 2)? as i32;
            if text.get(position) == Some(&b'.') {
                position += 1;
                let mut fraction = 0i32;
                let mut used = 0usize;
                while text.get(position).is_some_and(u8::is_ascii_digit) {
                    if used < 3 {
                        fraction = fraction * 10 + i32::from(text[position] - b'0');
                    }
                    used += 1;
                    position += 1;
                }
                if !(1..=9).contains(&used) {
                    return None;
                }
                for _ in used..3 {
                    fraction *= 10;
                }
                millisecond = fraction;
            }
        }
        zone = Zone::Local;
        match text.get(position).copied() {
            Some(b'Z' | b'z') => {
                position += 1;
                zone = Zone::Utc;
            }
            Some(sign @ (b'+' | b'-')) => {
                position += 1;
                let offset_hour = digits(text, &mut position, 2)?;
                if text.get(position) == Some(&b':') {
                    position += 1;
                }
                let offset_minute = digits(text, &mut position, 2)?;
                if offset_hour > 23 || offset_minute > 59 {
                    return None;
                }
                let magnitude = offset_hour * 60 + offset_minute;
                zone = Zone::Offset(if sign == b'-' { -magnitude } else { magnitude });
            }
            _ => {}
        }
    }
    if position != text.len() || !(1..=12).contains(&month) {
        return None;
    }
    let components = Components {
        year,
        month_index: (month - 1) as i32,
        day: day as i32,
        weekday: 0,
        hour,
        minute,
        second,
        millisecond,
    };
    valid_components(&components).then_some(ParsedDate { components, zone })
}

pub fn resolve(
    parsed: ParsedDate,
    local: impl FnOnce(i64, i32, i32, i32, i32, i32) -> Option<f64>,
) -> Option<f64> {
    from_parts(&parsed.components, parsed.zone, local)
}

pub fn format_iso(milliseconds: f64) -> String {
    if !milliseconds.is_finite() || milliseconds.abs() > MAX_MILLISECONDS {
        return "Invalid Date".to_owned();
    }
    let (seconds, millis) = split_ms(milliseconds);
    let mut days = seconds / 86_400;
    let mut remainder = seconds % 86_400;
    if remainder < 0 {
        remainder += 86_400;
        days -= 1;
    }
    let (year, month, day) = civil_from_days(days);
    let hour = remainder / 3600;
    let minute = (remainder % 3600) / 60;
    let second = remainder % 60;
    let year = if (0..=9999).contains(&year) {
        format!("{year:04}")
    } else {
        format!("{year:+07}")
    };
    format!("{year}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

pub fn utc_components(milliseconds: f64) -> Components {
    let (seconds, millisecond) = split_ms(milliseconds);
    let mut days = seconds / 86_400;
    let mut remainder = seconds % 86_400;
    if remainder < 0 {
        remainder += 86_400;
        days -= 1;
    }
    let (year, month, day) = civil_from_days(days);
    let mut weekday = (days + 4) % 7;
    if weekday < 0 {
        weekday += 7;
    }
    Components {
        year,
        month_index: month - 1,
        day,
        weekday: weekday as i32,
        hour: (remainder / 3600) as i32,
        minute: ((remainder % 3600) / 60) as i32,
        second: (remainder % 60) as i32,
        millisecond,
    }
}

pub fn checked_timestamp(milliseconds: f64) -> Option<i64> {
    if !milliseconds.is_finite() {
        return None;
    }
    let truncated = milliseconds.trunc();
    if truncated < -9_223_372_036_854_775_808.0 || truncated >= 9_223_372_036_854_775_808.0 {
        return None;
    }
    Some(truncated as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn civil_roundtrip_and_iso() {
        let days = days_from_civil(2000, 2, 29);
        assert_eq!(civil_from_days(days), (2000, 2, 29));
        assert_eq!(
            format_iso(days as f64 * 86_400_000.0),
            "2000-02-29T00:00:00.000Z"
        );
        let parsed = parse_iso(b"2000-02-29T00:00:00Z").unwrap();
        assert_eq!(
            resolve(parsed, |_, _, _, _, _, _| None),
            Some(days as f64 * 86_400_000.0)
        );
    }
    #[test]
    fn extreme_timestamps_are_checked() {
        assert_eq!(checked_timestamp(9_223_372_036_854_775_808.0), None);
        assert_eq!(checked_timestamp(f64::NAN), None);
    }
}
