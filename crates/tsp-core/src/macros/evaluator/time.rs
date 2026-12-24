//! Macro evaluator: `std/time` (immutable `Date` plus `Month`/`Weekday` enums).

use super::async_std::{error_value, settled_fulfilled, settled_rejected};
use super::*;

const DAY_MS: i128 = 86_400_000;

fn floor_div(left: i128, right: i128) -> i128 {
    left.div_euclid(right)
}

fn floor_mod(left: i128, right: i128) -> i128 {
    left.rem_euclid(right)
}

fn is_leap_year(year: i128) -> bool {
    floor_mod(year, 4) == 0 && (floor_mod(year, 100) != 0 || floor_mod(year, 400) == 0)
}

fn days_in_month(year: i128, month: i128) -> i128 {
    if month == 2 {
        return if is_leap_year(year) { 29 } else { 28 };
    }
    if matches!(month, 4 | 6 | 9 | 11) {
        return 30;
    }
    31
}

fn days_from_civil(year: i128, month: i128, day: i128) -> i128 {
    let shifted_year = year - if month <= 2 { 1 } else { 0 };
    let era = floor_div(shifted_year, 400);
    let year_of_era = shifted_year - era * 400;
    let shifted_month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = floor_div(153 * shifted_month + 2, 5) + day - 1;
    let day_of_era =
        year_of_era * 365 + floor_div(year_of_era, 4) - floor_div(year_of_era, 100) + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

struct Civil {
    year: i128,
    month: i128,
    day: i128,
}

fn civil_from_days(days: i128) -> Civil {
    let shifted = days + 719_468;
    let era = floor_div(shifted, 146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era = floor_div(
        day_of_era - floor_div(day_of_era, 1460) + floor_div(day_of_era, 36_524)
            - floor_div(day_of_era, 146_096),
        365,
    );
    let mut year = year_of_era + era * 400;
    let day_of_year =
        day_of_era - (365 * year_of_era + floor_div(year_of_era, 4) - floor_div(year_of_era, 100));
    let shifted_month = floor_div(5 * day_of_year + 2, 153);
    let day = day_of_year - floor_div(153 * shifted_month + 2, 5) + 1;
    let month = shifted_month + if shifted_month < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    Civil { year, month, day }
}

struct Parts {
    year: i128,
    month: i128,
    day: i128,
    weekday: i128,
    hour: i128,
    minute: i128,
    second: i128,
    millisecond: i128,
}

fn parts_from_timestamp(timestamp: i64, offset_minutes: i64) -> Parts {
    let wall = i128::from(timestamp) - i128::from(offset_minutes) * 60_000;
    let day_number = floor_div(wall, DAY_MS);
    let time_of_day = wall - day_number * DAY_MS;
    let hour = time_of_day / 3_600_000;
    let after_hour = time_of_day - hour * 3_600_000;
    let minute = after_hour / 60_000;
    let after_minute = after_hour - minute * 60_000;
    let second = after_minute / 1000;
    let millisecond = after_minute - second * 1000;
    let civil = civil_from_days(day_number);
    Parts {
        year: civil.year,
        month: civil.month,
        day: civil.day,
        weekday: floor_mod(day_number + 3, 7) + 1,
        hour,
        minute,
        second,
        millisecond,
    }
}

struct HostZone {
    transitions: Vec<i64>,
    types: Vec<i64>,
    type_indices: Vec<u8>,
    default_offset_seconds: i64,
}

impl HostZone {
    fn utc() -> Self {
        Self {
            transitions: Vec::new(),
            types: vec![0],
            type_indices: Vec::new(),
            default_offset_seconds: 0,
        }
    }

    fn offset_seconds_at(&self, timestamp_ms: i64) -> i64 {
        let seconds = timestamp_ms.div_euclid(1000);
        let index = self.transitions.partition_point(|&at| at <= seconds);
        if index == 0 {
            return self.default_offset_seconds;
        }
        let type_index = self
            .type_indices
            .get(index - 1)
            .copied()
            .map_or(0, usize::from);
        self.types
            .get(type_index)
            .copied()
            .unwrap_or(self.default_offset_seconds)
    }
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_i32(bytes: &[u8], offset: usize) -> Option<i32> {
    read_u32(bytes, offset).map(|value| value as i32)
}

fn read_i64(bytes: &[u8], offset: usize) -> Option<i64> {
    let slice = bytes.get(offset..offset + 8)?;
    Some(i64::from_be_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

#[allow(clippy::too_many_arguments)]
fn tzif_block_size(
    time_count: usize,
    type_count: usize,
    char_count: usize,
    leap_count: usize,
    std_count: usize,
    gmt_count: usize,
    time_size: usize,
    leap_size: usize,
) -> usize {
    time_count * time_size
        + time_count
        + type_count * 6
        + char_count
        + leap_count * (leap_size + 4)
        + std_count
        + gmt_count
}

fn parse_tzif(bytes: &[u8]) -> Option<HostZone> {
    if bytes.len() < 44 || &bytes[..4] != b"TZif" {
        return None;
    }
    let version = bytes[4];
    let header_counts = |offset: usize| -> Option<[usize; 6]> {
        let mut counts = [0usize; 6];
        for (index, count) in counts.iter_mut().enumerate() {
            *count = read_u32(bytes, offset + 20 + index * 4)? as usize;
        }
        Some(counts)
    };
    let [gmt_count, std_count, leap_count, time_count, type_count, char_count] = header_counts(0)?;
    let mut data_offset = 44usize;
    let mut time_size = 4usize;
    let mut leap_size = 4usize;
    if version >= b'2' {
        let second_header = 44
            + tzif_block_size(
                time_count, type_count, char_count, leap_count, std_count, gmt_count, time_size,
                leap_size,
            );
        if bytes.get(second_header..second_header + 4) != Some(b"TZif") {
            return None;
        }
        let [gmt_count, std_count, leap_count, time_count, type_count, char_count] =
            header_counts(second_header)?;
        data_offset = second_header + 44;
        time_size = 8;
        leap_size = 8;
        let _ = (gmt_count, std_count, leap_count);
        return parse_tzif_block(
            bytes,
            data_offset,
            time_count,
            type_count,
            char_count,
            leap_count,
            std_count,
            gmt_count,
            time_size,
            leap_size,
        );
    }
    parse_tzif_block(
        bytes,
        data_offset,
        time_count,
        type_count,
        char_count,
        leap_count,
        std_count,
        gmt_count,
        time_size,
        leap_size,
    )
}

#[allow(clippy::too_many_arguments)]
fn parse_tzif_block(
    bytes: &[u8],
    data_offset: usize,
    time_count: usize,
    type_count: usize,
    char_count: usize,
    leap_count: usize,
    std_count: usize,
    gmt_count: usize,
    time_size: usize,
    leap_size: usize,
) -> Option<HostZone> {
    let required = tzif_block_size(
        time_count, type_count, char_count, leap_count, std_count, gmt_count, time_size, leap_size,
    );
    if bytes.len() < data_offset + required || type_count == 0 {
        return None;
    }
    let mut offset = data_offset;
    let mut transitions = Vec::with_capacity(time_count);
    for _ in 0..time_count {
        let value = if time_size == 8 {
            read_i64(bytes, offset)?
        } else {
            i64::from(read_i32(bytes, offset)?)
        };
        transitions.push(value);
        offset += time_size;
    }
    let type_indices = bytes[offset..offset + time_count].to_vec();
    offset += time_count;
    let mut types = Vec::with_capacity(type_count);
    let mut first_standard = None;
    for index in 0..type_count {
        let utoff = i64::from(read_i32(bytes, offset + index * 6)?);
        let is_dst = bytes[offset + index * 6 + 4] != 0;
        types.push(utoff);
        if !is_dst && first_standard.is_none() {
            first_standard = Some(index);
        }
    }
    let default_index = first_standard.unwrap_or(0);
    let default_offset_seconds = types[default_index];
    Some(HostZone {
        transitions,
        types,
        type_indices,
        default_offset_seconds,
    })
}

fn read_tzif(path: &std::path::Path) -> Option<HostZone> {
    let bytes = std::fs::read(path).ok()?;
    parse_tzif(&bytes)
}

fn load_host_zone() -> HostZone {
    if let Ok(tz) = std::env::var("TZ") {
        let tz = tz.trim().trim_start_matches(':');
        if tz.is_empty() || matches!(tz, "UTC" | "GMT" | "Etc/UTC" | "Etc/GMT" | "Etc/UCT") {
            return HostZone::utc();
        }
        let candidates: Vec<PathBuf> = if tz.starts_with('/') {
            vec![PathBuf::from(tz)]
        } else {
            vec![
                PathBuf::from("/usr/share/zoneinfo").join(tz),
                PathBuf::from("/var/db/timezone/zoneinfo").join(tz),
                PathBuf::from("/usr/share/lib/zoneinfo").join(tz),
                PathBuf::from("/etc/zoneinfo").join(tz),
            ]
        };
        for candidate in candidates {
            if let Some(zone) = read_tzif(&candidate) {
                return zone;
            }
        }
        return HostZone::utc();
    }
    if let Some(zone) = read_tzif(std::path::Path::new("/etc/localtime")) {
        return zone;
    }
    HostZone::utc()
}

fn host_offset_minutes_at(timestamp_ms: i64) -> i64 {
    static HOST: std::sync::OnceLock<HostZone> = std::sync::OnceLock::new();
    let zone = HOST.get_or_init(load_host_zone);
    -(zone.offset_seconds_at(timestamp_ms) / 60)
}

fn resolve_local_offset(wall_ms: i128) -> i64 {
    let mut offset = host_offset_minutes_at(clamp_i64(wall_ms));
    for _ in 0..4 {
        let candidate = wall_ms + i128::from(offset) * 60_000;
        let next = host_offset_minutes_at(clamp_i64(candidate));
        if next == offset {
            return offset;
        }
        offset = next;
    }
    offset
}

fn clamp_i64(value: i128) -> i64 {
    i64::try_from(value).unwrap_or(if value < 0 { i64::MIN } else { i64::MAX })
}

fn now_millis() -> i64 {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_millis()).unwrap_or(i64::MAX),
        Err(error) => -i64::try_from(error.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

fn pad(value: i128, width: usize) -> String {
    let mut text = value.abs().to_string();
    while text.len() < width {
        text.insert(0, '0');
    }
    if value < 0 {
        text.insert(0, '-');
    }
    text
}

pub(in crate::macros) fn iso_string(date: MacroDate) -> String {
    let parts = parts_from_timestamp(date.timestamp, 0);
    let year = if (0..=9999).contains(&parts.year) {
        format!("{:04}", parts.year)
    } else if parts.year < 0 {
        format!("-{:06}", -parts.year)
    } else {
        format!("+{:06}", parts.year)
    };
    format!(
        "{year}-{}-{}T{}:{}:{}.{}Z",
        pad(parts.month, 2),
        pad(parts.day, 2),
        pad(parts.hour, 2),
        pad(parts.minute, 2),
        pad(parts.second, 2),
        pad(parts.millisecond, 3),
    )
}

fn require_int(value: Option<&MacroValue>, name: &str) -> Result<i128, String> {
    match value {
        Some(MacroValue::Int(value)) => Ok(i128::from(*value)),
        Some(MacroValue::UInt(value)) => Ok(i128::from(*value)),
        _ => Err(format!("{name} must be an Int")),
    }
}

fn validate_parts(
    year: i128,
    month: i128,
    day: i128,
    hour: i128,
    minute: i128,
    second: i128,
    millisecond: i128,
) -> Result<(), String> {
    if !(1..=12).contains(&month) {
        return Err("month must be between 1 and 12".to_owned());
    }
    if day < 1 || day > days_in_month(year, month) {
        return Err("day is outside the selected month".to_owned());
    }
    if !(0..=23).contains(&hour) {
        return Err("hour must be between 0 and 23".to_owned());
    }
    if !(0..=59).contains(&minute) {
        return Err("minute must be between 0 and 59".to_owned());
    }
    if !(0..=59).contains(&second) {
        return Err("second must be between 0 and 59".to_owned());
    }
    if !(0..=999).contains(&millisecond) {
        return Err("millisecond must be between 0 and 999".to_owned());
    }
    Ok(())
}

fn wall_from_parts(
    year: i128,
    month: i128,
    day: i128,
    hour: i128,
    minute: i128,
    second: i128,
    millisecond: i128,
) -> Result<i128, String> {
    validate_parts(year, month, day, hour, minute, second, millisecond)?;
    Ok(days_from_civil(year, month, day) * DAY_MS
        + hour * 3_600_000
        + minute * 60_000
        + second * 1000
        + millisecond)
}

fn timestamp_from_wall(wall: i128, offset_minutes: i64) -> Result<i64, String> {
    let timestamp = wall + i128::from(offset_minutes) * 60_000;
    i64::try_from(timestamp).map_err(|_| "timestamp is outside the Int range".to_owned())
}

#[allow(clippy::too_many_arguments)]
fn date_from_parts(
    year: i128,
    month: i128,
    day: i128,
    hour: i128,
    minute: i128,
    second: i128,
    millisecond: i128,
    offset_minutes: Option<&MacroValue>,
) -> Result<MacroDate, String> {
    let wall = wall_from_parts(year, month, day, hour, minute, second, millisecond)?;
    let offset = match offset_minutes {
        None | Some(MacroValue::Undefined) => resolve_local_offset(wall),
        Some(value) => {
            let minutes = require_int(Some(value), "offsetMinutes")?;
            if !(-840..=840).contains(&minutes) {
                return Err("offsetMinutes is outside the legal range".to_owned());
            }
            i64::try_from(-minutes).unwrap_or(0)
        }
    };
    let timestamp = timestamp_from_wall(wall, offset)?;
    Ok(MacroDate {
        timestamp,
        offset_minutes: offset,
    })
}

fn settled_date(result: Result<MacroDate, String>) -> MacroValue {
    match result {
        Ok(date) => settled_fulfilled(MacroValue::Date(date)),
        Err(message) => settled_rejected(error_value(message)),
    }
}

fn is_leap_digit(byte: u8) -> bool {
    byte.is_ascii_digit()
}

fn read_digits(bytes: &[u8], position: &mut usize, count: usize) -> Option<i128> {
    let end = position.checked_add(count)?;
    let slice = bytes.get(*position..end)?;
    if !slice.iter().all(|byte| is_leap_digit(*byte)) {
        return None;
    }
    *position = end;
    Some(
        slice
            .iter()
            .fold(0i128, |value, byte| value * 10 + i128::from(byte - b'0')),
    )
}

struct ParsedIso {
    year: i128,
    month: i128,
    day: i128,
    hour: i128,
    minute: i128,
    second: i128,
    millisecond: i128,
    offset: Option<i64>,
}

fn parse_iso(text: &str) -> Option<ParsedIso> {
    let bytes = text.as_bytes();
    let mut position = 0usize;
    let year = if matches!(bytes.first(), Some(b'+' | b'-')) {
        let sign = if bytes[0] == b'-' { -1 } else { 1 };
        position = 1;
        read_digits(bytes, &mut position, 6)? * sign
    } else {
        read_digits(bytes, &mut position, 4)?
    };
    if bytes.get(position) != Some(&b'-') {
        return None;
    }
    position += 1;
    let month = read_digits(bytes, &mut position, 2)?;
    if bytes.get(position) != Some(&b'-') {
        return None;
    }
    position += 1;
    let day = read_digits(bytes, &mut position, 2)?;
    let mut hour = 0;
    let mut minute = 0;
    let mut second = 0;
    let mut millisecond = 0;
    let mut offset = None;
    if position < bytes.len() {
        if !matches!(bytes.get(position), Some(b'T' | b't')) {
            return None;
        }
        position += 1;
        hour = read_digits(bytes, &mut position, 2)?;
        if bytes.get(position) != Some(&b':') {
            return None;
        }
        position += 1;
        minute = read_digits(bytes, &mut position, 2)?;
        if bytes.get(position) == Some(&b':') {
            position += 1;
            second = read_digits(bytes, &mut position, 2)?;
            if bytes.get(position) == Some(&b'.') {
                position += 1;
                let start = position;
                while position < bytes.len() && bytes[position].is_ascii_digit() {
                    position += 1;
                }
                let digits = &bytes[start..position];
                if digits.is_empty() || digits.len() > 9 {
                    return None;
                }
                let mut value = 0i128;
                for index in 0..3 {
                    value =
                        value * 10 + i128::from(digits.get(index).copied().unwrap_or(b'0') - b'0');
                }
                millisecond = value;
            }
        }
        match bytes.get(position) {
            Some(b'Z' | b'z') => {
                position += 1;
                offset = Some(0);
            }
            Some(sign @ (b'+' | b'-')) => {
                let negative = *sign == b'-';
                position += 1;
                let offset_hour = read_digits(bytes, &mut position, 2)?;
                let offset_minute = if bytes.get(position) == Some(&b':') {
                    position += 1;
                    read_digits(bytes, &mut position, 2)?
                } else {
                    read_digits(bytes, &mut position, 2).unwrap_or(0)
                };
                if offset_hour > 14
                    || offset_minute > 59
                    || (offset_hour == 14 && offset_minute != 0)
                {
                    return Some(ParsedIso {
                        year,
                        month,
                        day,
                        hour,
                        minute,
                        second,
                        millisecond,
                        offset: Some(i64::MAX),
                    });
                }
                let iso_offset =
                    (if negative { -1 } else { 1 }) * (offset_hour * 60 + offset_minute);
                offset = Some(i64::try_from(-iso_offset).unwrap_or(0));
            }
            _ => return None,
        }
    }
    if position != bytes.len() {
        return None;
    }
    Some(ParsedIso {
        year,
        month,
        day,
        hour,
        minute,
        second,
        millisecond,
        offset,
    })
}

fn parse_date(text: &MacroValue) -> Result<MacroDate, String> {
    let MacroValue::String(text) = text else {
        return Err("Date.parse requires a String".to_owned());
    };
    let Some(parsed) = parse_iso(text) else {
        return Err("invalid ISO 8601 date-time".to_owned());
    };
    if parsed.offset == Some(i64::MAX) {
        return Err("time zone offset is outside the legal range".to_owned());
    }
    let wall = wall_from_parts(
        parsed.year,
        parsed.month,
        parsed.day,
        parsed.hour,
        parsed.minute,
        parsed.second,
        parsed.millisecond,
    )?;
    let offset = match parsed.offset {
        Some(offset) => offset,
        None => resolve_local_offset(wall),
    };
    let timestamp = timestamp_from_wall(wall, offset)?;
    Ok(MacroDate {
        timestamp,
        offset_minutes: offset,
    })
}

fn create_date(arguments: &[MacroValue]) -> Result<MacroDate, String> {
    let year = require_int(arguments.first(), "year")?;
    let month = require_int(arguments.get(1), "month")?;
    let day = require_int(arguments.get(2), "day")?;
    let hour = match arguments.get(3) {
        None | Some(MacroValue::Undefined) => 0,
        value => require_int(value, "hour")?,
    };
    let minute = match arguments.get(4) {
        None | Some(MacroValue::Undefined) => 0,
        value => require_int(value, "minute")?,
    };
    let second = match arguments.get(5) {
        None | Some(MacroValue::Undefined) => 0,
        value => require_int(value, "second")?,
    };
    let millisecond = match arguments.get(6) {
        None | Some(MacroValue::Undefined) => 0,
        value => require_int(value, "millisecond")?,
    };
    date_from_parts(
        year,
        month,
        day,
        hour,
        minute,
        second,
        millisecond,
        arguments.get(7),
    )
}

pub(in crate::macros) fn call_date_static(
    span: Span,
    name: &str,
    arguments: &[MacroValue],
) -> MacroResult<MacroValue> {
    match name {
        "now" => {
            let timestamp = now_millis();
            Ok(MacroValue::Date(MacroDate {
                timestamp,
                offset_minutes: host_offset_minutes_at(timestamp),
            }))
        }
        "utc" => Ok(MacroValue::Date(MacroDate {
            timestamp: now_millis(),
            offset_minutes: 0,
        })),
        "timestamp" => Ok(MacroValue::Int(now_millis())),
        "fromTimestamp" => {
            let milliseconds = match arguments.first() {
                Some(MacroValue::Int(value)) => *value,
                Some(MacroValue::UInt(value)) => i64::try_from(*value).map_err(|_| {
                    MacroError::new(span, "macro-execution", "timestamp out of range")
                })?,
                _ => {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "Date.fromTimestamp requires an Int",
                    ))
                }
            };
            Ok(MacroValue::Date(MacroDate {
                timestamp: milliseconds,
                offset_minutes: host_offset_minutes_at(milliseconds),
            }))
        }
        "parse" => {
            let text = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
            Ok(settled_date(parse_date(&text)))
        }
        "create" => Ok(settled_date(create_date(arguments))),
        _ => Err(MacroError::new(
            span,
            "macro-execution",
            format!("`Date.{name}` is not supported in macro execution"),
        )),
    }
}

fn derive_date(date: MacroDate, parts: [i128; 7]) -> MacroValue {
    let result = wall_from_parts(
        parts[0], parts[1], parts[2], parts[3], parts[4], parts[5], parts[6],
    )
    .and_then(|wall| {
        let timestamp = timestamp_from_wall(wall, date.offset_minutes)?;
        Ok(MacroDate {
            timestamp,
            offset_minutes: date.offset_minutes,
        })
    });
    settled_date(result)
}

fn derive_argument(value: Option<&MacroValue>, name: &str) -> Result<i128, String> {
    require_int(value, name)
}

pub(in crate::macros) fn call_date_method(
    span: Span,
    date: MacroDate,
    name: &str,
    arguments: &[MacroValue],
) -> MacroResult<MacroValue> {
    let parts = parts_from_timestamp(date.timestamp, date.offset_minutes);
    let base = [
        parts.year,
        parts.month,
        parts.day,
        parts.hour,
        parts.minute,
        parts.second,
        parts.millisecond,
    ];
    match name {
        "getTimestamp" => Ok(MacroValue::Int(date.timestamp)),
        "getYear" => Ok(MacroValue::Int(parts.year as i64)),
        "getMonth" => Ok(MacroValue::Int(parts.month as i64)),
        "getDay" => Ok(MacroValue::Int(parts.day as i64)),
        "getWeekday" => Ok(MacroValue::Int(parts.weekday as i64)),
        "getHour" => Ok(MacroValue::Int(parts.hour as i64)),
        "getMinute" => Ok(MacroValue::Int(parts.minute as i64)),
        "getSecond" => Ok(MacroValue::Int(parts.second as i64)),
        "getMillisecond" => Ok(MacroValue::Int(parts.millisecond as i64)),
        "getTimezoneOffsetMinutes" => Ok(MacroValue::Int(date.offset_minutes)),
        "toUtc" => Ok(MacroValue::Date(MacroDate {
            timestamp: date.timestamp,
            offset_minutes: 0,
        })),
        "toLocal" => Ok(MacroValue::Date(MacroDate {
            timestamp: date.timestamp,
            offset_minutes: host_offset_minutes_at(date.timestamp),
        })),
        "toIsoString" | "toString" => Ok(MacroValue::String(iso_string(date))),
        "addMilliseconds" => {
            let offset = match arguments.first() {
                Some(MacroValue::Int(value)) => *value,
                Some(MacroValue::UInt(value)) => i64::try_from(*value)
                    .map_err(|_| MacroError::new(span, "macro-execution", "integer overflow"))?,
                _ => {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "Date.addMilliseconds requires an Int",
                    ))
                }
            };
            let timestamp = date
                .timestamp
                .checked_add(offset)
                .ok_or_else(|| MacroError::new(span, "macro-execution", "integer overflow"))?;
            Ok(MacroValue::Date(MacroDate {
                timestamp,
                offset_minutes: date.offset_minutes,
            }))
        }
        "withYear" => {
            let result = derive_argument(arguments.first(), "year").map(|value| {
                let mut derived = base;
                derived[0] = value;
                derived
            });
            Ok(match result {
                Ok(derived) => derive_date(date, derived),
                Err(message) => settled_rejected(error_value(message)),
            })
        }
        "withMonth" => {
            let result = derive_argument(arguments.first(), "month").map(|value| {
                let mut derived = base;
                derived[1] = value;
                derived
            });
            Ok(match result {
                Ok(derived) => derive_date(date, derived),
                Err(message) => settled_rejected(error_value(message)),
            })
        }
        "withDay" => {
            let result = derive_argument(arguments.first(), "day").map(|value| {
                let mut derived = base;
                derived[2] = value;
                derived
            });
            Ok(match result {
                Ok(derived) => derive_date(date, derived),
                Err(message) => settled_rejected(error_value(message)),
            })
        }
        "withHour" => {
            let result = derive_argument(arguments.first(), "hour").map(|value| {
                let mut derived = base;
                derived[3] = value;
                derived
            });
            Ok(match result {
                Ok(derived) => derive_date(date, derived),
                Err(message) => settled_rejected(error_value(message)),
            })
        }
        "withMinute" => {
            let result = derive_argument(arguments.first(), "minute").map(|value| {
                let mut derived = base;
                derived[4] = value;
                derived
            });
            Ok(match result {
                Ok(derived) => derive_date(date, derived),
                Err(message) => settled_rejected(error_value(message)),
            })
        }
        "withSecond" => {
            let result = derive_argument(arguments.first(), "second").map(|value| {
                let mut derived = base;
                derived[5] = value;
                derived
            });
            Ok(match result {
                Ok(derived) => derive_date(date, derived),
                Err(message) => settled_rejected(error_value(message)),
            })
        }
        "withMillisecond" => {
            let result = derive_argument(arguments.first(), "millisecond").map(|value| {
                let mut derived = base;
                derived[6] = value;
                derived
            });
            Ok(match result {
                Ok(derived) => derive_date(date, derived),
                Err(message) => settled_rejected(error_value(message)),
            })
        }
        "equals" => {
            let other = match arguments.first() {
                Some(MacroValue::Date(other)) => Some(other.timestamp),
                _ => None,
            };
            Ok(MacroValue::Boolean(other == Some(date.timestamp)))
        }
        "compareTo" => match arguments.first() {
            Some(MacroValue::Date(other)) => {
                let ordering = if date.timestamp < other.timestamp {
                    "Ordering.Less"
                } else if date.timestamp > other.timestamp {
                    "Ordering.Greater"
                } else {
                    "Ordering.Equal"
                };
                Ok(MacroValue::Opaque(ordering.to_owned()))
            }
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                "Date.compareTo requires a Date",
            )),
        },
        "hashCode" => Ok(MacroValue::Int(date.timestamp)),
        _ => Err(MacroError::new(
            span,
            "macro-execution",
            format!("Date does not support method `{name}` in macro execution"),
        )),
    }
}
