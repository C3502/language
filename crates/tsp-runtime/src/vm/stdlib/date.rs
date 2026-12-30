use super::*;

pub fn date_new(milliseconds: f64, utc: bool) -> VmValue {
    crate::vm::object::install_date_hooks(date_member_get, date_call_method);
    alloc_object(HeapObject::Date(VmDate { milliseconds, utc }))
}
fn date_value(value: VmValue) -> VmDate {
    match crate::vm::object::object_snapshot(value) {
        Some(HeapObject::Date(d)) => d,
        _ => trap("expected a Date value"),
    }
}
pub fn date_builtin(name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "Date.now" => date_new(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64() * 1000.0),
            false,
        ),
        "Date.utc" => date_new(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64() * 1000.0),
            true,
        ),
        "Date.timestamp" => VmValue::int(
            date::checked_timestamp(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0.0, |d| d.as_secs_f64() * 1000.0),
            )
            .unwrap_or(0),
        ),
        "Date.fromTimestamp" => date_new(
            int_arg(
                args.first().copied().unwrap_or_else(VmValue::undefined),
                "Date.fromTimestamp expects Int",
            ) as f64,
            false,
        ),
        "Date.parse" => {
            let text = string_bytes(string_arg(args, 0, "Date.parse expects a String"), "String");
            let Some(parsed) = date::parse_iso(&text) else {
                return crate::vm::async_rt::promise_rejected(error::std_error_new(
                    "Error",
                    &format!(
                        "Date.parse: invalid date \"{}\"",
                        String::from_utf8_lossy(&text)
                    ),
                ));
            };
            date::resolve(parsed, |y, m, d, h, mi, s| {
                local_milliseconds(&date::Components {
                    year: y,
                    month_index: m,
                    day: d,
                    weekday: 0,
                    hour: h,
                    minute: mi,
                    second: s,
                    millisecond: 0,
                })
            })
            .map(|value| crate::vm::async_rt::promise_resolved(date_new(value, false)))
            .unwrap_or_else(|| {
                crate::vm::async_rt::promise_rejected(error::std_error_new(
                    "Error",
                    "Date.parse: invalid date",
                ))
            })
        }
        "Date.create" => {
            let year = int_arg(args[0], "Date.create year");
            let month = args[1]
                .as_int()
                .map(|v| v - 1)
                .or_else(|| crate::vm::object::enum_tag(args[1]).as_int())
                .unwrap_or_else(|| trap("Date.create month must be Int"));
            let day = int_arg(args[2], "Date.create day");
            if !(i32::MIN as i64..=i32::MAX as i64).contains(&day) {
                return crate::vm::async_rt::promise_rejected(error::std_error_new(
                    "Error",
                    "Date.create: invalid calendar date",
                ));
            }
            let c = date::Components {
                year,
                month_index: month as i32,
                day: day as i32,
                weekday: 0,
                hour: args.get(3).map_or(0, |v| int_arg(*v, "hour")) as i32,
                minute: args.get(4).map_or(0, |v| int_arg(*v, "minute")) as i32,
                second: args.get(5).map_or(0, |v| int_arg(*v, "second")) as i32,
                millisecond: args.get(6).map_or(0, |v| int_arg(*v, "millisecond")) as i32,
            };
            if !date::valid_components(&c) {
                return crate::vm::async_rt::promise_rejected(error::std_error_new(
                    "Error",
                    "Date.create: invalid calendar date",
                ));
            }
            let milliseconds = if args.get(7).is_some_and(|value| !value.is_nullish()) {
                date::utc_milliseconds(&c)
                    - int_arg(args[7], "Date.create offsetMinutes") as f64 * 60_000.0
            } else {
                local_milliseconds(&c).unwrap_or_else(|| trap("invalid Date"))
            };
            crate::vm::async_rt::promise_resolved(date_new(milliseconds, false))
        }
        _ => trap(&format!("unknown Date builtin: {name}")),
    }
}
pub fn date_member_get(receiver: VmValue, name: &str) -> VmValue {
    crate::vm::object::bound_method(receiver, name)
}

fn derived_date(receiver: &VmDate, components: date::Components, offset: Option<i64>) -> VmValue {
    if !date::valid_components(&components) {
        return crate::vm::async_rt::promise_rejected(error::std_error_new(
            "Error",
            "Date: invalid calendar date",
        ));
    }
    let milliseconds = match offset {
        Some(minutes) => date::utc_milliseconds(&components) - minutes as f64 * 60_000.0,
        None if receiver.utc => date::utc_milliseconds(&components),
        None => {
            local_milliseconds(&components).unwrap_or_else(|| trap("Date: invalid calendar date"))
        }
    };
    crate::vm::async_rt::promise_resolved(date_new(milliseconds, receiver.utc))
}

pub fn date_call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    let d = date_value(receiver);
    let c = if d.utc {
        date::utc_components(d.milliseconds)
    } else {
        local_date_components(d.milliseconds).unwrap_or_else(|| trap("invalid Date"))
    };
    match name {
        "getTimestamp"|"hashCode" => VmValue::int(date::checked_timestamp(d.milliseconds).unwrap_or_else(|| trap("Date timestamp is outside Int range"))),
        "toString"|"toIsoString" => crate::vm::primitive::str_from_str(&date::format_iso(d.milliseconds)),
        "toUtc" => date_new(d.milliseconds,true), "toLocal" => date_new(d.milliseconds,false),
        "addMilliseconds" => date_new(d.milliseconds + int_arg(args.first().copied().unwrap_or_else(VmValue::undefined),"addMilliseconds") as f64,d.utc),
        "getTimezoneOffsetMinutes" => VmValue::int(-local_offset_minutes(d.milliseconds)),
        "withYear"|"withMonth"|"withDay"|"withHour"|"withMinute"|"withSecond"|"withMillisecond" => {
            let mut updated = c;
            let value = args.first().copied().unwrap_or_else(VmValue::undefined);
            match name {
                "withYear" => updated.year = int_arg(value, "withYear"),
                "withMonth" => updated.month_index = crate::vm::object::enum_tag(value).as_int().unwrap_or_else(|| trap("withMonth expects a Month")) as i32,
                "withDay" => updated.day = int_arg(value, "withDay") as i32,
                "withHour" => updated.hour = int_arg(value, "withHour") as i32,
                "withMinute" => updated.minute = int_arg(value, "withMinute") as i32,
                "withSecond" => updated.second = int_arg(value, "withSecond") as i32,
                "withMillisecond" => updated.millisecond = int_arg(value, "withMillisecond") as i32,
                _ => {}
            }
            derived_date(&d, updated, None)
        },
        "equals" => VmValue::bool(args.first().is_some_and(|v| matches!(crate::vm::object::object_snapshot(*v),Some(HeapObject::Date(o)) if o.milliseconds==d.milliseconds))),
        "compareTo" => { let o=date_value(args.first().copied().unwrap_or_else(VmValue::undefined)); ordering(d.milliseconds.partial_cmp(&o.milliseconds).unwrap_or(std::cmp::Ordering::Equal)) },
        "getYear"=>VmValue::int(c.year), "getMonth"=>crate::vm::collections::standard_enum("Month",MONTH,&["January","February","March","April","May","June","July","August","September","October","November","December"],c.month_index as u32,&[]),
        "getDay"=>VmValue::int(c.day as i64), "getWeekday"=>crate::vm::collections::standard_enum("Weekday",WEEKDAY,&["Monday","Tuesday","Wednesday","Thursday","Friday","Saturday","Sunday"],c.weekday as u32,&[]),
        "getHour"=>VmValue::int(c.hour as i64), "getMinute"=>VmValue::int(c.minute as i64), "getSecond"=>VmValue::int(c.second as i64), "getMillisecond"=>VmValue::int(c.millisecond as i64),
        _=>trap(&format!("Date method not found: {name}"))
    }
}
