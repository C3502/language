//! Runtime helpers for the `std/time` module (1.15.9): immutable `Date`.
//!
//! A `Date` is a heap object with three 64-bit words: a type tag, the UTC
//! millisecond timestamp, and the JavaScript-style time zone offset in
//! minutes (`UTC - local`, so UTC+8 is `-480`). All derivation helpers return
//! fresh objects and never mutate the receiver.

pub(crate) fn time_runtime_ir() -> String {
    let mut out = String::new();
    out.push_str(&string_constants());
    out.push_str(TIME_IR_HEAD);
    if cfg!(windows) {
        out.push_str(WINDOWS_CLOCK_IR);
    } else {
        out.push_str(POSIX_CLOCK_IR);
    }
    out.push_str(TIME_IR_TAIL);
    out
}

/// Renders an LLVM `private unnamed_addr constant` for a NUL-terminated C
/// string, escaping non-printable bytes as `\XX`.
fn c_string_constant(name: &str, text: &str) -> String {
    let mut escaped = String::new();
    for byte in text.bytes() {
        match byte {
            b'"' => escaped.push_str("\\22"),
            b'\\' => escaped.push_str("\\5C"),
            0x20..=0x7E => escaped.push(byte as char),
            _ => escaped.push_str(&format!("\\{byte:02X}")),
        }
    }
    let len = text.len() + 1;
    format!("@{name} = private unnamed_addr constant [{len} x i8] c\"{escaped}\\00\"\n")
}

fn string_constants() -> String {
    let mut out = String::new();
    for (name, text) in [
        (".tsp_time_err_invalid_iso", "invalid ISO 8601 date-time"),
        (".tsp_time_err_month", "month must be between 1 and 12"),
        (".tsp_time_err_day", "day is outside the selected month"),
        (".tsp_time_err_hour", "hour must be between 0 and 23"),
        (".tsp_time_err_minute", "minute must be between 0 and 59"),
        (".tsp_time_err_second", "second must be between 0 and 59"),
        (
            ".tsp_time_err_millisecond",
            "millisecond must be between 0 and 999",
        ),
        (
            ".tsp_time_err_zone",
            "time zone offset is outside the legal range",
        ),
        (
            ".tsp_time_err_offset_minutes",
            "offsetMinutes is outside the legal range",
        ),
        (".tsp_time_err_range", "timestamp is outside the Int range"),
        (".tsp_time_fmt_year4", "%04lld"),
        (".tsp_time_fmt_year_ext", "%+07lld"),
        (
            ".tsp_time_fmt_iso_rest",
            "-%02lld-%02lldT%02lld:%02lld:%02lld.%03lldZ",
        ),
    ] {
        out.push_str(&c_string_constant(name, text));
    }
    out
}

const TIME_IR_HEAD: &str = r#"
; ===== std/time (1.15.9) =====
declare i32 @timespec_get(ptr, i32)

; Date heap object tag (distinct from Timer/controller/dispose tags).
; Layout: [tag, timestamp_ms, offset_minutes]

define internal i64 @tsp_date_new(i64 %ts, i64 %offset) {
entry:
  %p = call ptr @tsp_alloc(i64 24)
  store i64 -9000000000000000004, ptr %p
  %s1 = getelementptr i64, ptr %p, i64 1
  store i64 %ts, ptr %s1
  %s2 = getelementptr i64, ptr %p, i64 2
  store i64 %offset, ptr %s2
  %w = ptrtoint ptr %p to i64
  ret i64 %w
}

define internal i64 @tsp_date_timestamp(i64 %word) {
entry:
  %p = inttoptr i64 %word to ptr
  %s1 = getelementptr i64, ptr %p, i64 1
  %v = load i64, ptr %s1
  ret i64 %v
}

define internal i64 @tsp_date_offset(i64 %word) {
entry:
  %p = inttoptr i64 %word to ptr
  %s2 = getelementptr i64, ptr %p, i64 2
  %v = load i64, ptr %s2
  ret i64 %v
}

define internal i64 @tsp_time_floor_div(i64 %a, i64 %b) {
entry:
  %q = sdiv i64 %a, %b
  %r = srem i64 %a, %b
  %neg = icmp slt i64 %r, 0
  %qm1 = sub i64 %q, 1
  %out = select i1 %neg, i64 %qm1, i64 %q
  ret i64 %out
}

define internal i64 @tsp_time_floor_mod(i64 %a, i64 %b) {
entry:
  %r = srem i64 %a, %b
  %neg = icmp slt i64 %r, 0
  %rp = add i64 %r, %b
  %out = select i1 %neg, i64 %rp, i64 %r
  ret i64 %out
}

define internal i64 @tsp_time_is_leap_year(i64 %year) {
entry:
  %m4 = call i64 @tsp_time_floor_mod(i64 %year, i64 4)
  %is4 = icmp eq i64 %m4, 0
  br i1 %is4, label %check100, label %no
check100:
  %m100 = call i64 @tsp_time_floor_mod(i64 %year, i64 100)
  %is100 = icmp eq i64 %m100, 0
  br i1 %is100, label %check400, label %yes
check400:
  %m400 = call i64 @tsp_time_floor_mod(i64 %year, i64 400)
  %is400 = icmp eq i64 %m400, 0
  br i1 %is400, label %yes, label %no
yes:
  ret i64 1
no:
  ret i64 0
}

define internal i64 @tsp_time_days_in_month(i64 %year, i64 %month) {
entry:
  %is2 = icmp eq i64 %month, 2
  br i1 %is2, label %feb, label %other
feb:
  %leap = call i64 @tsp_time_is_leap_year(i64 %year)
  %is_leap = icmp ne i64 %leap, 0
  %febd = select i1 %is_leap, i64 29, i64 28
  ret i64 %febd
other:
  %is4 = icmp eq i64 %month, 4
  %is6 = icmp eq i64 %month, 6
  %is9 = icmp eq i64 %month, 9
  %is11 = icmp eq i64 %month, 11
  %a = or i1 %is4, %is6
  %b = or i1 %is9, %is11
  %thirty = or i1 %a, %b
  %d = select i1 %thirty, i64 30, i64 31
  ret i64 %d
}

; Howard Hinnant's civil <-> day-number algorithms (proleptic Gregorian).
define internal i64 @tsp_time_days_from_civil(i64 %year, i64 %month, i64 %day) {
entry:
  %m_le2 = icmp sle i64 %month, 2
  %year_sub = sub i64 %year, 1
  %shifted = select i1 %m_le2, i64 %year_sub, i64 %year
  %era = call i64 @tsp_time_floor_div(i64 %shifted, i64 400)
  %era400 = mul i64 %era, 400
  %yoe = sub i64 %shifted, %era400
  %m_gt2 = icmp sgt i64 %month, 2
  %m_minus = sub i64 %month, 3
  %m_plus = add i64 %month, 9
  %smonth = select i1 %m_gt2, i64 %m_minus, i64 %m_plus
  %sm153 = mul i64 153, %smonth
  %sm153p = add i64 %sm153, 2
  %doy_a = call i64 @tsp_time_floor_div(i64 %sm153p, i64 5)
  %doy_b = add i64 %doy_a, %day
  %doy = sub i64 %doy_b, 1
  %yoe365 = mul i64 %yoe, 365
  %yoe4 = call i64 @tsp_time_floor_div(i64 %yoe, i64 4)
  %yoe100 = call i64 @tsp_time_floor_div(i64 %yoe, i64 100)
  %t1 = add i64 %yoe365, %yoe4
  %t2 = sub i64 %t1, %yoe100
  %doe = add i64 %t2, %doy
  %era_days = mul i64 %era, 146097
  %total = add i64 %era_days, %doe
  %res = sub i64 %total, 719468
  ret i64 %res
}

define internal void @tsp_time_civil_from_days(i64 %days, ptr %out) {
entry:
  %shifted = add i64 %days, 719468
  %era = call i64 @tsp_time_floor_div(i64 %shifted, i64 146097)
  %era_days = mul i64 %era, 146097
  %doe = sub i64 %shifted, %era_days
  %doe1460 = call i64 @tsp_time_floor_div(i64 %doe, i64 1460)
  %doe36524 = call i64 @tsp_time_floor_div(i64 %doe, i64 36524)
  %doe146096 = call i64 @tsp_time_floor_div(i64 %doe, i64 146096)
  %t1 = sub i64 %doe, %doe1460
  %t2 = add i64 %t1, %doe36524
  %t3 = sub i64 %t2, %doe146096
  %yoe = call i64 @tsp_time_floor_div(i64 %t3, i64 365)
  %era400 = mul i64 %era, 400
  %year0 = add i64 %yoe, %era400
  %yoe365 = mul i64 %yoe, 365
  %yoe4 = call i64 @tsp_time_floor_div(i64 %yoe, i64 4)
  %yoe100 = call i64 @tsp_time_floor_div(i64 %yoe, i64 100)
  %t4 = add i64 %yoe365, %yoe4
  %t5 = sub i64 %t4, %yoe100
  %doy = sub i64 %doe, %t5
  %doy5 = mul i64 5, %doy
  %doy5p = add i64 %doy5, 2
  %smonth = call i64 @tsp_time_floor_div(i64 %doy5p, i64 153)
  %sm153 = mul i64 153, %smonth
  %sm153p = add i64 %sm153, 2
  %sm5 = call i64 @tsp_time_floor_div(i64 %sm153p, i64 5)
  %day = sub i64 %doy, %sm5
  %day1 = add i64 %day, 1
  %sm_lt10 = icmp slt i64 %smonth, 10
  %sm_plus = add i64 %smonth, 3
  %sm_minus = sub i64 %smonth, 9
  %month0 = select i1 %sm_lt10, i64 %sm_plus, i64 %sm_minus
  %m_le2 = icmp sle i64 %month0, 2
  %year1 = add i64 %year0, 1
  %year = select i1 %m_le2, i64 %year1, i64 %year0
  store i64 %year, ptr %out
  %o1 = getelementptr i64, ptr %out, i64 1
  store i64 %month0, ptr %o1
  %o2 = getelementptr i64, ptr %out, i64 2
  store i64 %day1, ptr %o2
  ret void
}

; Writes eight fields into `%out`: year, month, day, weekday, hour, minute,
; second, millisecond.
define internal void @tsp_time_parts_from_timestamp(i64 %ts, i64 %offset, ptr %out) {
entry:
  %off_ms = mul i64 %offset, 60000
  %wall = sub i64 %ts, %off_ms
  %day_num = call i64 @tsp_time_floor_div(i64 %wall, i64 86400000)
  %day_ms = mul i64 %day_num, 86400000
  %tod = sub i64 %wall, %day_ms
  %hour = sdiv i64 %tod, 3600000
  %hour_ms = mul i64 %hour, 3600000
  %after_hour = sub i64 %tod, %hour_ms
  %minute = sdiv i64 %after_hour, 60000
  %min_ms = mul i64 %minute, 60000
  %after_min = sub i64 %after_hour, %min_ms
  %second = sdiv i64 %after_min, 1000
  %sec_ms = mul i64 %second, 1000
  %ms = sub i64 %after_min, %sec_ms
  %civil = alloca i64, i64 3
  call void @tsp_time_civil_from_days(i64 %day_num, ptr %civil)
  %year = load i64, ptr %civil
  %cp1 = getelementptr i64, ptr %civil, i64 1
  %month = load i64, ptr %cp1
  %cp2 = getelementptr i64, ptr %civil, i64 2
  %day = load i64, ptr %cp2
  %dn3 = add i64 %day_num, 3
  %wmod = call i64 @tsp_time_floor_mod(i64 %dn3, i64 7)
  %weekday = add i64 %wmod, 1
  store i64 %year, ptr %out
  %o1 = getelementptr i64, ptr %out, i64 1
  store i64 %month, ptr %o1
  %o2 = getelementptr i64, ptr %out, i64 2
  store i64 %day, ptr %o2
  %o3 = getelementptr i64, ptr %out, i64 3
  store i64 %weekday, ptr %o3
  %o4 = getelementptr i64, ptr %out, i64 4
  store i64 %hour, ptr %o4
  %o5 = getelementptr i64, ptr %out, i64 5
  store i64 %minute, ptr %o5
  %o6 = getelementptr i64, ptr %out, i64 6
  store i64 %second, ptr %o6
  %o7 = getelementptr i64, ptr %out, i64 7
  store i64 %ms, ptr %o7
  ret void
}

define internal i64 @tsp_time_add_ov(i64 %a, i64 %b, ptr %ov) {
entry:
  %pair = call {i64, i1} @llvm.sadd.with.overflow.i64(i64 %a, i64 %b)
  %val = extractvalue {i64, i1} %pair, 0
  %bad = extractvalue {i64, i1} %pair, 1
  %old = load i64, ptr %ov
  %badb = zext i1 %bad to i64
  %new = or i64 %old, %badb
  store i64 %new, ptr %ov
  ret i64 %val
}

define internal i64 @tsp_time_mul_ov(i64 %a, i64 %b, ptr %ov) {
entry:
  %pair = call {i64, i1} @llvm.smul.with.overflow.i64(i64 %a, i64 %b)
  %val = extractvalue {i64, i1} %pair, 0
  %bad = extractvalue {i64, i1} %pair, 1
  %old = load i64, ptr %ov
  %badb = zext i1 %bad to i64
  %new = or i64 %old, %badb
  store i64 %new, ptr %ov
  ret i64 %val
}

; Validates components and computes the wall-clock milliseconds since the
; epoch. Returns 0 on success (storing the wall time in `%out_wall`), 1..6 for
; component errors, or 8 when the timestamp is outside the Int range.
define internal i64 @tsp_time_wall_from_parts(i64 %year, i64 %month, i64 %day, i64 %hour, i64 %minute, i64 %second, i64 %ms, ptr %out_wall) {
entry:
  %ov = alloca i64
  %m_lt1 = icmp slt i64 %month, 1
  %m_gt12 = icmp sgt i64 %month, 12
  %m_bad = or i1 %m_lt1, %m_gt12
  br i1 %m_bad, label %err1, label %check_day
err1:
  ret i64 1
check_day:
  %dim = call i64 @tsp_time_days_in_month(i64 %year, i64 %month)
  %d_lt1 = icmp slt i64 %day, 1
  %d_gt = icmp sgt i64 %day, %dim
  %d_bad = or i1 %d_lt1, %d_gt
  br i1 %d_bad, label %err2, label %check_hour
err2:
  ret i64 2
check_hour:
  %h_lt0 = icmp slt i64 %hour, 0
  %h_gt23 = icmp sgt i64 %hour, 23
  %h_bad = or i1 %h_lt0, %h_gt23
  br i1 %h_bad, label %err3, label %check_minute
err3:
  ret i64 3
check_minute:
  %mi_lt0 = icmp slt i64 %minute, 0
  %mi_gt59 = icmp sgt i64 %minute, 59
  %mi_bad = or i1 %mi_lt0, %mi_gt59
  br i1 %mi_bad, label %err4, label %check_second
err4:
  ret i64 4
check_second:
  %s_lt0 = icmp slt i64 %second, 0
  %s_gt59 = icmp sgt i64 %second, 59
  %s_bad = or i1 %s_lt0, %s_gt59
  br i1 %s_bad, label %err5, label %check_ms
err5:
  ret i64 5
check_ms:
  %ms_lt0 = icmp slt i64 %ms, 0
  %ms_gt999 = icmp sgt i64 %ms, 999
  %ms_bad = or i1 %ms_lt0, %ms_gt999
  br i1 %ms_bad, label %err6, label %check_year
err6:
  ret i64 6
check_year:
  %y_hi = icmp sgt i64 %year, 400000000
  %y_lo = icmp slt i64 %year, -400000000
  %y_bad = or i1 %y_hi, %y_lo
  br i1 %y_bad, label %err8, label %compute
err8:
  ret i64 8
compute:
  %days = call i64 @tsp_time_days_from_civil(i64 %year, i64 %month, i64 %day)
  store i64 0, ptr %ov
  %dms = call i64 @tsp_time_mul_ov(i64 %days, i64 86400000, ptr %ov)
  %hms = call i64 @tsp_time_mul_ov(i64 %hour, i64 3600000, ptr %ov)
  %mms = call i64 @tsp_time_mul_ov(i64 %minute, i64 60000, ptr %ov)
  %sms = call i64 @tsp_time_mul_ov(i64 %second, i64 1000, ptr %ov)
  %t1 = call i64 @tsp_time_add_ov(i64 %dms, i64 %hms, ptr %ov)
  %t2 = call i64 @tsp_time_add_ov(i64 %t1, i64 %mms, ptr %ov)
  %t3 = call i64 @tsp_time_add_ov(i64 %t2, i64 %sms, ptr %ov)
  %t4 = call i64 @tsp_time_add_ov(i64 %t3, i64 %ms, ptr %ov)
  %flag = load i64, ptr %ov
  %ovf = icmp ne i64 %flag, 0
  br i1 %ovf, label %err_range, label %ok
err_range:
  ret i64 8
ok:
  store i64 %t4, ptr %out_wall
  ret i64 0
}

define internal i64 @tsp_time_now_ms() {
entry:
  %buf = call ptr @tsp_alloc(i64 16)
  call void @llvm.memset.p0.i64(ptr %buf, i8 0, i64 16, i1 false)
  %r = call i32 @timespec_get(ptr %buf, i32 1)
  %sec = load i64, ptr %buf
  %nsp = getelementptr i8, ptr %buf, i64 8
  %nsec = load i32, ptr %nsp
  %nsec64 = sext i32 %nsec to i64
  %secms = mul i64 %sec, 1000
  %nsms = sdiv i64 %nsec64, 1000000
  %ms = add i64 %secms, %nsms
  ret i64 %ms
}

define internal i64 @tsp_time_resolve_local_offset(i64 %wall) {
entry:
  %off_slot = alloca i64
  %i_slot = alloca i64
  %off0 = call i64 @tsp_time_host_offset_at(i64 %wall)
  store i64 %off0, ptr %off_slot
  store i64 0, ptr %i_slot
  br label %loop
loop:
  %i = load i64, ptr %i_slot
  %done = icmp sge i64 %i, 4
  br i1 %done, label %ret, label %body
body:
  %off = load i64, ptr %off_slot
  %offms = mul i64 %off, 60000
  %cand = add i64 %wall, %offms
  %next = call i64 @tsp_time_host_offset_at(i64 %cand)
  %same = icmp eq i64 %next, %off
  br i1 %same, label %ret, label %cont
cont:
  store i64 %next, ptr %off_slot
  %ni = add i64 %i, 1
  store i64 %ni, ptr %i_slot
  br label %loop
ret:
  %result = load i64, ptr %off_slot
  ret i64 %result
}
"#;

const POSIX_CLOCK_IR: &str = r#"
declare ptr @localtime_r(ptr, ptr)

; Returns the JavaScript-style offset (UTC minus local, in minutes).
define internal i64 @tsp_time_host_offset_at(i64 %ts) {
entry:
  %sec = call i64 @tsp_time_floor_div(i64 %ts, i64 1000)
  %tslot = alloca i64
  store i64 %sec, ptr %tslot
  %tm = call ptr @tsp_alloc(i64 64)
  call void @llvm.memset.p0.i64(ptr %tm, i8 0, i64 64, i1 false)
  %res = call ptr @localtime_r(ptr %tslot, ptr %tm)
  %failed = icmp eq ptr %res, null
  br i1 %failed, label %zero, label %ok
zero:
  ret i64 0
ok:
  %secp = load i32, ptr %tm
  %minp = getelementptr i8, ptr %tm, i64 4
  %minl = load i32, ptr %minp
  %hourp = getelementptr i8, ptr %tm, i64 8
  %hourl = load i32, ptr %hourp
  %mdayp = getelementptr i8, ptr %tm, i64 12
  %mdayl = load i32, ptr %mdayp
  %monp = getelementptr i8, ptr %tm, i64 16
  %monl = load i32, ptr %monp
  %yearp = getelementptr i8, ptr %tm, i64 20
  %yearl = load i32, ptr %yearp
  %second = sext i32 %secp to i64
  %minute = sext i32 %minl to i64
  %hour = sext i32 %hourl to i64
  %mday = sext i32 %mdayl to i64
  %mon64 = sext i32 %monl to i64
  %month = add i64 %mon64, 1
  %year32 = sext i32 %yearl to i64
  %year = add i64 %year32, 1900
  %days = call i64 @tsp_time_days_from_civil(i64 %year, i64 %month, i64 %mday)
  %dsec = mul i64 %days, 86400
  %hsec = mul i64 %hour, 3600
  %msec = mul i64 %minute, 60
  %t1 = add i64 %dsec, %hsec
  %t2 = add i64 %t1, %msec
  %t3 = add i64 %t2, %second
  %diff = sub i64 %t3, %sec
  %offmin = call i64 @tsp_time_floor_div(i64 %diff, i64 60)
  %off = sub i64 0, %offmin
  ret i64 %off
}
"#;

const WINDOWS_CLOCK_IR: &str = r#"
declare i32 @_localtime64_s(ptr, ptr)

define internal i64 @tsp_time_host_offset_at(i64 %ts) {
entry:
  %sec = call i64 @tsp_time_floor_div(i64 %ts, i64 1000)
  %tslot = alloca i64
  store i64 %sec, ptr %tslot
  %tm = call ptr @tsp_alloc(i64 64)
  call void @llvm.memset.p0.i64(ptr %tm, i8 0, i64 64, i1 false)
  %res = call i32 @_localtime64_s(ptr %tm, ptr %tslot)
  %failed = icmp ne i32 %res, 0
  br i1 %failed, label %zero, label %ok
zero:
  ret i64 0
ok:
  %secp = load i32, ptr %tm
  %minp = getelementptr i8, ptr %tm, i64 4
  %minl = load i32, ptr %minp
  %hourp = getelementptr i8, ptr %tm, i64 8
  %hourl = load i32, ptr %hourp
  %mdayp = getelementptr i8, ptr %tm, i64 12
  %mdayl = load i32, ptr %mdayp
  %monp = getelementptr i8, ptr %tm, i64 16
  %monl = load i32, ptr %monp
  %yearp = getelementptr i8, ptr %tm, i64 20
  %yearl = load i32, ptr %yearp
  %second = sext i32 %secp to i64
  %minute = sext i32 %minl to i64
  %hour = sext i32 %hourl to i64
  %mday = sext i32 %mdayl to i64
  %mon64 = sext i32 %monl to i64
  %month = add i64 %mon64, 1
  %year32 = sext i32 %yearl to i64
  %year = add i64 %year32, 1900
  %days = call i64 @tsp_time_days_from_civil(i64 %year, i64 %month, i64 %mday)
  %dsec = mul i64 %days, 86400
  %hsec = mul i64 %hour, 3600
  %msec = mul i64 %minute, 60
  %t1 = add i64 %dsec, %hsec
  %t2 = add i64 %t1, %msec
  %t3 = add i64 %t2, %second
  %diff = sub i64 %t3, %sec
  %offmin = call i64 @tsp_time_floor_div(i64 %diff, i64 60)
  %off = sub i64 0, %offmin
  ret i64 %off
}
"#;

const TIME_IR_TAIL: &str = r#"
; ----- ISO 8601 parsing -----

; Reads exactly `%count` ASCII digits at `%pos`, storing their value in `%out`.
define internal i64 @tsp_time_parse_digits(ptr %s, i64 %pos, i64 %len, i64 %count, ptr %out) {
entry:
  %i_slot = alloca i64
  %end = add i64 %pos, %count
  %overflow = icmp sgt i64 %end, %len
  br i1 %overflow, label %fail, label %init
init:
  store i64 0, ptr %out
  store i64 %pos, ptr %i_slot
  br label %loop
loop:
  %i = load i64, ptr %i_slot
  %done = icmp sge i64 %i, %end
  br i1 %done, label %ok, label %body
body:
  %cp = getelementptr i8, ptr %s, i64 %i
  %c = load i8, ptr %cp
  %ge = icmp uge i8 %c, 48
  %le = icmp ule i8 %c, 57
  %isd = and i1 %ge, %le
  br i1 %isd, label %digit, label %fail
digit:
  %cv = zext i8 %c to i64
  %dv = sub i64 %cv, 48
  %acc = load i64, ptr %out
  %acc10 = mul i64 %acc, 10
  %nacc = add i64 %acc10, %dv
  store i64 %nacc, ptr %out
  %ni = add i64 %i, 1
  store i64 %ni, ptr %i_slot
  br label %loop
ok:
  ret i64 1
fail:
  ret i64 0
}

define internal i64 @tsp_time_expect_char(ptr %s, i64 %len, ptr %pos, i8 %ch) {
entry:
  %p = load i64, ptr %pos
  %in = icmp slt i64 %p, %len
  br i1 %in, label %check, label %fail
check:
  %cp = getelementptr i8, ptr %s, i64 %p
  %c = load i8, ptr %cp
  %eq = icmp eq i8 %c, %ch
  br i1 %eq, label %ok, label %fail
ok:
  %np = add i64 %p, 1
  store i64 %np, ptr %pos
  ret i64 1
fail:
  ret i64 0
}

define internal i64 @tsp_time_read_digits(ptr %s, i64 %len, ptr %pos, i64 %count, ptr %out) {
entry:
  %p = load i64, ptr %pos
  %ok = call i64 @tsp_time_parse_digits(ptr %s, i64 %p, i64 %len, i64 %count, ptr %out)
  %okb = icmp ne i64 %ok, 0
  br i1 %okb, label %advance, label %fail
advance:
  %np = add i64 %p, %count
  store i64 %np, ptr %pos
  ret i64 1
fail:
  ret i64 0
}

; Parses a strict ISO 8601 date-time string. Returns 0 on success and stores
; `[timestamp, offset]` into `%out`; otherwise returns a status code (10 for
; syntax errors, 1..8 for calendar/range errors, 7 for zone errors).
define internal i64 @tsp_time_parse_iso(ptr %s, ptr %out) {
entry:
  %len = call i64 @strlen(ptr %s)
  %pos = alloca i64
  %parts = alloca i64, i64 8
  %has_zone = alloca i64
  %offset_slot = alloca i64
  %tmp = alloca i64
  %tmp2 = alloca i64
  %i_slot = alloca i64
  %frac_slot = alloca i64
  %wall_slot = alloca i64
  %zsign_slot = alloca i64
  %zone_bad = alloca i64
  %ov = alloca i64
  call void @llvm.memset.p0.i64(ptr %parts, i8 0, i64 64, i1 false)
  store i64 0, ptr %pos
  store i64 0, ptr %has_zone
  store i64 0, ptr %offset_slot
  store i64 0, ptr %zone_bad
  %c0p = getelementptr i8, ptr %s, i64 0
  %c0 = load i8, ptr %c0p
  %is_plus = icmp eq i8 %c0, 43
  %is_minus = icmp eq i8 %c0, 45
  %has_sign = or i1 %is_plus, %is_minus
  %ystart = select i1 %has_sign, i64 1, i64 0
  %ycount = select i1 %has_sign, i64 6, i64 4
  %ysign = select i1 %is_minus, i64 -1, i64 1
  %yok = call i64 @tsp_time_parse_digits(ptr %s, i64 %ystart, i64 %len, i64 %ycount, ptr %tmp)
  %yokb = icmp ne i64 %yok, 0
  br i1 %yokb, label %year_ok, label %invalid
year_ok:
  %yabs = load i64, ptr %tmp
  %year = mul i64 %yabs, %ysign
  store i64 %year, ptr %parts
  %ypos = add i64 %ystart, %ycount
  store i64 %ypos, ptr %pos
  %e1 = call i64 @tsp_time_expect_char(ptr %s, i64 %len, ptr %pos, i8 45)
  %e1b = icmp ne i64 %e1, 0
  br i1 %e1b, label %month_read, label %invalid
month_read:
  %mok = call i64 @tsp_time_read_digits(ptr %s, i64 %len, ptr %pos, i64 2, ptr %tmp)
  %mokb = icmp ne i64 %mok, 0
  br i1 %mokb, label %month_ok, label %invalid
month_ok:
  %month = load i64, ptr %tmp
  %mp1 = getelementptr i64, ptr %parts, i64 1
  store i64 %month, ptr %mp1
  %e2 = call i64 @tsp_time_expect_char(ptr %s, i64 %len, ptr %pos, i8 45)
  %e2b = icmp ne i64 %e2, 0
  br i1 %e2b, label %day_read, label %invalid
day_read:
  %dok = call i64 @tsp_time_read_digits(ptr %s, i64 %len, ptr %pos, i64 2, ptr %tmp)
  %dokb = icmp ne i64 %dok, 0
  br i1 %dokb, label %day_ok, label %invalid
day_ok:
  %day = load i64, ptr %tmp
  %dp1 = getelementptr i64, ptr %parts, i64 2
  store i64 %day, ptr %dp1
  %p0 = load i64, ptr %pos
  %at_end0 = icmp eq i64 %p0, %len
  br i1 %at_end0, label %finish_local, label %time_check
time_check:
  %tc = getelementptr i8, ptr %s, i64 %p0
  %tcv = load i8, ptr %tc
  %is_upper_t = icmp eq i8 %tcv, 84
  %is_lower_t = icmp eq i8 %tcv, 116
  %is_t = or i1 %is_upper_t, %is_lower_t
  br i1 %is_t, label %time_after_t, label %invalid
time_after_t:
  %p1 = add i64 %p0, 1
  store i64 %p1, ptr %pos
  %hok = call i64 @tsp_time_read_digits(ptr %s, i64 %len, ptr %pos, i64 2, ptr %tmp)
  %hokb = icmp ne i64 %hok, 0
  br i1 %hokb, label %hour_ok, label %invalid
hour_ok:
  %hour = load i64, ptr %tmp
  %hp1 = getelementptr i64, ptr %parts, i64 4
  store i64 %hour, ptr %hp1
  %e3 = call i64 @tsp_time_expect_char(ptr %s, i64 %len, ptr %pos, i8 58)
  %e3b = icmp ne i64 %e3, 0
  br i1 %e3b, label %minute_read, label %invalid
minute_read:
  %miok = call i64 @tsp_time_read_digits(ptr %s, i64 %len, ptr %pos, i64 2, ptr %tmp)
  %miokb = icmp ne i64 %miok, 0
  br i1 %miokb, label %minute_ok, label %invalid
minute_ok:
  %minute = load i64, ptr %tmp
  %mip1 = getelementptr i64, ptr %parts, i64 5
  store i64 %minute, ptr %mip1
  %p2 = load i64, ptr %pos
  %has_more = icmp slt i64 %p2, %len
  br i1 %has_more, label %check_sec_colon, label %check_zone
check_sec_colon:
  %scp = getelementptr i8, ptr %s, i64 %p2
  %scv = load i8, ptr %scp
  %is_colon = icmp eq i8 %scv, 58
  br i1 %is_colon, label %sec_read, label %check_zone
sec_read:
  %p3 = add i64 %p2, 1
  store i64 %p3, ptr %pos
  %sok = call i64 @tsp_time_read_digits(ptr %s, i64 %len, ptr %pos, i64 2, ptr %tmp)
  %sokb = icmp ne i64 %sok, 0
  br i1 %sokb, label %sec_ok, label %invalid
sec_ok:
  %second = load i64, ptr %tmp
  %sp1 = getelementptr i64, ptr %parts, i64 6
  store i64 %second, ptr %sp1
  %p4 = load i64, ptr %pos
  %has_frac_check = icmp slt i64 %p4, %len
  br i1 %has_frac_check, label %check_dot, label %check_zone
check_dot:
  %dpt = getelementptr i8, ptr %s, i64 %p4
  %dotv = load i8, ptr %dpt
  %is_dot = icmp eq i8 %dotv, 46
  br i1 %is_dot, label %frac_start, label %check_zone
frac_start:
  %p5 = add i64 %p4, 1
  store i64 %p5, ptr %pos
  store i64 0, ptr %i_slot
  store i64 0, ptr %frac_slot
  br label %frac_loop
frac_loop:
  %fi = load i64, ptr %i_slot
  %fp = load i64, ptr %pos
  %fi_ok = icmp slt i64 %fi, 9
  %fp_ok = icmp slt i64 %fp, %len
  %fcond = and i1 %fi_ok, %fp_ok
  br i1 %fcond, label %frac_digit_check, label %frac_done
frac_digit_check:
  %fcp = getelementptr i8, ptr %s, i64 %fp
  %fcv = load i8, ptr %fcp
  %fge = icmp uge i8 %fcv, 48
  %fle = icmp ule i8 %fcv, 57
  %fisd = and i1 %fge, %fle
  br i1 %fisd, label %frac_body, label %frac_done
frac_body:
  %fcv64 = zext i8 %fcv to i64
  %fdv = sub i64 %fcv64, 48
  %fold = load i64, ptr %frac_slot
  %flt3 = icmp slt i64 %fi, 3
  %fscaled = mul i64 %fold, 10
  %fadded = add i64 %fscaled, %fdv
  %fnew = select i1 %flt3, i64 %fadded, i64 %fold
  store i64 %fnew, ptr %frac_slot
  %fni = add i64 %fi, 1
  store i64 %fni, ptr %i_slot
  %fnp = add i64 %fp, 1
  store i64 %fnp, ptr %pos
  br label %frac_loop
frac_done:
  %fcount = load i64, ptr %i_slot
  %fzero = icmp eq i64 %fcount, 0
  br i1 %fzero, label %invalid, label %frac_pad
frac_pad:
  %frac0 = load i64, ptr %frac_slot
  %fc_is1 = icmp eq i64 %fcount, 1
  %fc_is2 = icmp eq i64 %fcount, 2
  %frac_x100 = mul i64 %frac0, 100
  %frac_x10 = mul i64 %frac0, 10
  %frac_a = select i1 %fc_is1, i64 %frac_x100, i64 %frac0
  %frac_b = select i1 %fc_is2, i64 %frac_x10, i64 %frac_a
  %msp1 = getelementptr i64, ptr %parts, i64 7
  store i64 %frac_b, ptr %msp1
  br label %check_zone
check_zone:
  %p6 = load i64, ptr %pos
  %zone_at_end = icmp eq i64 %p6, %len
  br i1 %zone_at_end, label %finish_local, label %zone_check
zone_check:
  %zcp = getelementptr i8, ptr %s, i64 %p6
  %zcv = load i8, ptr %zcp
  %is_zu = icmp eq i8 %zcv, 90
  %is_zl = icmp eq i8 %zcv, 122
  %is_z = or i1 %is_zu, %is_zl
  br i1 %is_z, label %zone_z, label %zone_sign_check
zone_z:
  %pz = add i64 %p6, 1
  store i64 %pz, ptr %pos
  store i64 0, ptr %offset_slot
  store i64 1, ptr %has_zone
  br label %after_zone
zone_sign_check:
  %z_plus = icmp eq i8 %zcv, 43
  %z_minus = icmp eq i8 %zcv, 45
  %z_has_sign = or i1 %z_plus, %z_minus
  br i1 %z_has_sign, label %zone_offset, label %invalid
zone_offset:
  %zsgn = select i1 %z_minus, i64 -1, i64 1
  store i64 %zsgn, ptr %zsign_slot
  %p7 = add i64 %p6, 1
  store i64 %p7, ptr %pos
  %ohok = call i64 @tsp_time_read_digits(ptr %s, i64 %len, ptr %pos, i64 2, ptr %tmp)
  %ohokb = icmp ne i64 %ohok, 0
  br i1 %ohokb, label %zone_hour_ok, label %invalid
zone_hour_ok:
  store i64 0, ptr %tmp2
  %p8 = load i64, ptr %pos
  %p8_lt = icmp slt i64 %p8, %len
  br i1 %p8_lt, label %zone_min_check, label %zone_validated
zone_min_check:
  %p8cp = getelementptr i8, ptr %s, i64 %p8
  %p8c = load i8, ptr %p8cp
  %p8_is_colon = icmp eq i8 %p8c, 58
  br i1 %p8_is_colon, label %zone_colon_min, label %zone_compact_check
zone_colon_min:
  %p9 = add i64 %p8, 1
  store i64 %p9, ptr %pos
  %omok = call i64 @tsp_time_read_digits(ptr %s, i64 %len, ptr %pos, i64 2, ptr %tmp2)
  %omokb = icmp ne i64 %omok, 0
  br i1 %omokb, label %zone_validated, label %invalid
zone_compact_check:
  %p9c = add i64 %p8, 1
  %p9c_ok = icmp slt i64 %p9c, %len
  br i1 %p9c_ok, label %zone_compact_digits, label %zone_validated
zone_compact_digits:
  %p9cp = getelementptr i8, ptr %s, i64 %p9c
  %p9c1 = load i8, ptr %p9cp
  %p8c64 = zext i8 %p8c to i64
  %p9c64 = zext i8 %p9c1 to i64
  %c1ge = icmp uge i64 %p8c64, 48
  %c1le = icmp ule i64 %p8c64, 57
  %c2ge = icmp uge i64 %p9c64, 48
  %c2le = icmp ule i64 %p9c64, 57
  %c1ok = and i1 %c1ge, %c1le
  %c2ok = and i1 %c2ge, %c2le
  %bothok = and i1 %c1ok, %c2ok
  br i1 %bothok, label %zone_compact_read, label %zone_validated
zone_compact_read:
  %omok2 = call i64 @tsp_time_read_digits(ptr %s, i64 %len, ptr %pos, i64 2, ptr %tmp2)
  %omok2b = icmp ne i64 %omok2, 0
  br i1 %omok2b, label %zone_validated, label %invalid
zone_validated:
  %p10 = load i64, ptr %pos
  %z_end = icmp eq i64 %p10, %len
  br i1 %z_end, label %zone_range, label %invalid
zone_range:
  %oh = load i64, ptr %tmp
  %om = load i64, ptr %tmp2
  %oh_gt14 = icmp sgt i64 %oh, 14
  %om_gt59 = icmp sgt i64 %om, 59
  %oh14 = icmp eq i64 %oh, 14
  %om_nz = icmp ne i64 %om, 0
  %bad14 = and i1 %oh14, %om_nz
  %zbad1 = or i1 %oh_gt14, %om_gt59
  %zbad = or i1 %zbad1, %bad14
  br i1 %zbad, label %zone_invalid, label %zone_store
zone_invalid:
  store i64 1, ptr %zone_bad
  store i64 0, ptr %has_zone
  store i64 0, ptr %offset_slot
  br label %compute
zone_store:
  %oh60 = mul i64 %oh, 60
  %zmin_total = add i64 %oh60, %om
  %zsgn2 = load i64, ptr %zsign_slot
  %iso_off = mul i64 %zsgn2, %zmin_total
  %off_val = sub i64 0, %iso_off
  store i64 %off_val, ptr %offset_slot
  store i64 1, ptr %has_zone
  br label %after_zone
after_zone:
  %p11 = load i64, ptr %pos
  %az_end = icmp eq i64 %p11, %len
  br i1 %az_end, label %compute, label %invalid
finish_local:
  store i64 0, ptr %has_zone
  br label %compute
compute:
  %cy = load i64, ptr %parts
  %cmp1 = getelementptr i64, ptr %parts, i64 1
  %cmo = load i64, ptr %cmp1
  %cmp2 = getelementptr i64, ptr %parts, i64 2
  %cda = load i64, ptr %cmp2
  %cmp4 = getelementptr i64, ptr %parts, i64 4
  %cho = load i64, ptr %cmp4
  %cmp5 = getelementptr i64, ptr %parts, i64 5
  %cmi = load i64, ptr %cmp5
  %cmp6 = getelementptr i64, ptr %parts, i64 6
  %cse = load i64, ptr %cmp6
  %cmp7 = getelementptr i64, ptr %parts, i64 7
  %cms = load i64, ptr %cmp7
  %wstatus = call i64 @tsp_time_wall_from_parts(i64 %cy, i64 %cmo, i64 %cda, i64 %cho, i64 %cmi, i64 %cse, i64 %cms, ptr %wall_slot)
  %wok = icmp eq i64 %wstatus, 0
  br i1 %wok, label %have_wall, label %wall_failed
wall_failed:
  ret i64 %wstatus
have_wall:
  %zb = load i64, ptr %zone_bad
  %zbad_after_wall = icmp ne i64 %zb, 0
  br i1 %zbad_after_wall, label %zone_error, label %have_wall_zone
zone_error:
  ret i64 7
have_wall_zone:
  %wall = load i64, ptr %wall_slot
  %hz = load i64, ptr %has_zone
  %hasz = icmp ne i64 %hz, 0
  br i1 %hasz, label %use_zone, label %use_local
use_zone:
  %zone_off = load i64, ptr %offset_slot
  br label %make_ts
use_local:
  %local_off = call i64 @tsp_time_resolve_local_offset(i64 %wall)
  br label %make_ts
make_ts:
  %final_off = phi i64 [ %zone_off, %use_zone ], [ %local_off, %use_local ]
  store i64 0, ptr %ov
  %off_ms = call i64 @tsp_time_mul_ov(i64 %final_off, i64 60000, ptr %ov)
  %ts = call i64 @tsp_time_add_ov(i64 %wall, i64 %off_ms, ptr %ov)
  %ovf = load i64, ptr %ov
  %bad_ts = icmp ne i64 %ovf, 0
  br i1 %bad_ts, label %range_err, label %success
range_err:
  ret i64 8
success:
  store i64 %ts, ptr %out
  %out1 = getelementptr i64, ptr %out, i64 1
  store i64 %final_off, ptr %out1
  ret i64 0
invalid:
  ret i64 10
}

; Copies a static message into a heap string so generic value-to-string
; conversions and string equality recognize it as a string.
define internal i64 @tsp_time_error_from_cstr(ptr %msg) {
entry:
  %len = call i64 @strlen(ptr %msg)
  %copy = call ptr @tsp_string_new_len(ptr %msg, i64 %len)
  %err = call i64 @tsp_error_new(ptr %copy, i64 0)
  ret i64 %err
}

define internal i64 @tsp_time_error_for_status(i64 %status) {
entry:
  switch i64 %status, label %default [
    i64 1, label %m1
    i64 2, label %m2
    i64 3, label %m3
    i64 4, label %m4
    i64 5, label %m5
    i64 6, label %m6
    i64 7, label %m7
    i64 8, label %m8
    i64 9, label %m9
  ]
default:
  br label %make
m1:
  br label %make
m2:
  br label %make
m3:
  br label %make
m4:
  br label %make
m5:
  br label %make
m6:
  br label %make
m7:
  br label %make
m8:
  br label %make
m9:
  br label %make
make:
  %msg = phi ptr [ @.tsp_time_err_invalid_iso, %default ], [ @.tsp_time_err_month, %m1 ], [ @.tsp_time_err_day, %m2 ], [ @.tsp_time_err_hour, %m3 ], [ @.tsp_time_err_minute, %m4 ], [ @.tsp_time_err_second, %m5 ], [ @.tsp_time_err_millisecond, %m6 ], [ @.tsp_time_err_zone, %m7 ], [ @.tsp_time_err_range, %m8 ], [ @.tsp_time_err_offset_minutes, %m9 ]
  %err = call i64 @tsp_time_error_from_cstr(ptr %msg)
  ret i64 %err
}

; ----- Date factories and conversions -----

define internal i64 @tsp_date_now() {
entry:
  %ts = call i64 @tsp_time_now_ms()
  %off = call i64 @tsp_time_host_offset_at(i64 %ts)
  %d = call i64 @tsp_date_new(i64 %ts, i64 %off)
  ret i64 %d
}

define internal i64 @tsp_date_utc() {
entry:
  %ts = call i64 @tsp_time_now_ms()
  %d = call i64 @tsp_date_new(i64 %ts, i64 0)
  ret i64 %d
}

define internal i64 @tsp_date_from_timestamp(i64 %ts) {
entry:
  %off = call i64 @tsp_time_host_offset_at(i64 %ts)
  %d = call i64 @tsp_date_new(i64 %ts, i64 %off)
  ret i64 %d
}

define internal i64 @tsp_date_parse(i64 %text_word) {
entry:
  %s = inttoptr i64 %text_word to ptr
  %out = alloca i64, i64 2
  %status = call i64 @tsp_time_parse_iso(ptr %s, ptr %out)
  %ok = icmp eq i64 %status, 0
  br i1 %ok, label %success, label %failure
success:
  %ts = load i64, ptr %out
  %offp = getelementptr i64, ptr %out, i64 1
  %off = load i64, ptr %offp
  %date = call i64 @tsp_date_new(i64 %ts, i64 %off)
  %prom = call i64 @tsp_promise_resolve(i64 %date)
  ret i64 %prom
failure:
  %err = call i64 @tsp_time_error_for_status(i64 %status)
  %rej = call i64 @tsp_promise_reject(i64 %err)
  ret i64 %rej
}

define internal i64 @tsp_date_create(i64 %year, i64 %month, i64 %day, i64 %hour, i64 %minute, i64 %second, i64 %ms, i64 %has_offset, i64 %offset_minutes) {
entry:
  %wall_slot = alloca i64
  %ov = alloca i64
  %status = call i64 @tsp_time_wall_from_parts(i64 %year, i64 %month, i64 %day, i64 %hour, i64 %minute, i64 %second, i64 %ms, ptr %wall_slot)
  %ok = icmp eq i64 %status, 0
  br i1 %ok, label %parts_ok, label %parts_failed
parts_failed:
  %err = call i64 @tsp_time_error_for_status(i64 %status)
  %rej = call i64 @tsp_promise_reject(i64 %err)
  ret i64 %rej
parts_ok:
  %wall = load i64, ptr %wall_slot
  %ho = icmp ne i64 %has_offset, 0
  br i1 %ho, label %explicit_offset, label %local_offset
explicit_offset:
  %lt = icmp slt i64 %offset_minutes, -840
  %gt = icmp sgt i64 %offset_minutes, 840
  %bad = or i1 %lt, %gt
  br i1 %bad, label %offset_failed, label %offset_ok
offset_failed:
  %oerr = call i64 @tsp_time_error_from_cstr(ptr @.tsp_time_err_offset_minutes)
  %orej = call i64 @tsp_promise_reject(i64 %oerr)
  ret i64 %orej
offset_ok:
  %off = sub i64 0, %offset_minutes
  br label %make_ts
local_offset:
  %loff = call i64 @tsp_time_resolve_local_offset(i64 %wall)
  br label %make_ts
make_ts:
  %final_off = phi i64 [ %off, %offset_ok ], [ %loff, %local_offset ]
  store i64 0, ptr %ov
  %offms = call i64 @tsp_time_mul_ov(i64 %final_off, i64 60000, ptr %ov)
  %ts = call i64 @tsp_time_add_ov(i64 %wall, i64 %offms, ptr %ov)
  %ovf = load i64, ptr %ov
  %range_bad = icmp ne i64 %ovf, 0
  br i1 %range_bad, label %range_failed, label %success
range_failed:
  %rerr = call i64 @tsp_time_error_from_cstr(ptr @.tsp_time_err_range)
  %rrej = call i64 @tsp_promise_reject(i64 %rerr)
  ret i64 %rrej
success:
  %d = call i64 @tsp_date_new(i64 %ts, i64 %final_off)
  %res = call i64 @tsp_promise_resolve(i64 %d)
  ret i64 %res
}

define internal i64 @tsp_date_derive(i64 %offset, i64 %year, i64 %month, i64 %day, i64 %hour, i64 %minute, i64 %second, i64 %ms) {
entry:
  %wall_slot = alloca i64
  %ov = alloca i64
  %status = call i64 @tsp_time_wall_from_parts(i64 %year, i64 %month, i64 %day, i64 %hour, i64 %minute, i64 %second, i64 %ms, ptr %wall_slot)
  %ok = icmp eq i64 %status, 0
  br i1 %ok, label %have_wall, label %failed
failed:
  %err = call i64 @tsp_time_error_for_status(i64 %status)
  %rej = call i64 @tsp_promise_reject(i64 %err)
  ret i64 %rej
have_wall:
  %wall = load i64, ptr %wall_slot
  store i64 0, ptr %ov
  %offms = call i64 @tsp_time_mul_ov(i64 %offset, i64 60000, ptr %ov)
  %ts = call i64 @tsp_time_add_ov(i64 %wall, i64 %offms, ptr %ov)
  %ovf = load i64, ptr %ov
  %bad = icmp ne i64 %ovf, 0
  br i1 %bad, label %range_fail, label %success
range_fail:
  %rerr = call i64 @tsp_time_error_for_status(i64 8)
  %rrej = call i64 @tsp_promise_reject(i64 %rerr)
  ret i64 %rrej
success:
  %d = call i64 @tsp_date_new(i64 %ts, i64 %offset)
  %res = call i64 @tsp_promise_resolve(i64 %d)
  ret i64 %res
}

; ----- Component getters -----

define internal i64 @tsp_date_part(i64 %word, i64 %index) {
entry:
  %ts = call i64 @tsp_date_timestamp(i64 %word)
  %off = call i64 @tsp_date_offset(i64 %word)
  %parts = alloca i64, i64 8
  call void @tsp_time_parts_from_timestamp(i64 %ts, i64 %off, ptr %parts)
  %slot = getelementptr i64, ptr %parts, i64 %index
  %v = load i64, ptr %slot
  ret i64 %v
}

define internal i64 @tsp_date_get_year(i64 %w) {
entry:
  %v = call i64 @tsp_date_part(i64 %w, i64 0)
  ret i64 %v
}

define internal i64 @tsp_date_get_month(i64 %w) {
entry:
  %v = call i64 @tsp_date_part(i64 %w, i64 1)
  ret i64 %v
}

define internal i64 @tsp_date_get_day(i64 %w) {
entry:
  %v = call i64 @tsp_date_part(i64 %w, i64 2)
  ret i64 %v
}

define internal i64 @tsp_date_get_weekday(i64 %w) {
entry:
  %v = call i64 @tsp_date_part(i64 %w, i64 3)
  ret i64 %v
}

define internal i64 @tsp_date_get_hour(i64 %w) {
entry:
  %v = call i64 @tsp_date_part(i64 %w, i64 4)
  ret i64 %v
}

define internal i64 @tsp_date_get_minute(i64 %w) {
entry:
  %v = call i64 @tsp_date_part(i64 %w, i64 5)
  ret i64 %v
}

define internal i64 @tsp_date_get_second(i64 %w) {
entry:
  %v = call i64 @tsp_date_part(i64 %w, i64 6)
  ret i64 %v
}

define internal i64 @tsp_date_get_millisecond(i64 %w) {
entry:
  %v = call i64 @tsp_date_part(i64 %w, i64 7)
  ret i64 %v
}

; ----- Conversions and derivations -----

define internal i64 @tsp_date_to_utc(i64 %word) {
entry:
  %ts = call i64 @tsp_date_timestamp(i64 %word)
  %d = call i64 @tsp_date_new(i64 %ts, i64 0)
  ret i64 %d
}

define internal i64 @tsp_date_to_local(i64 %word) {
entry:
  %ts = call i64 @tsp_date_timestamp(i64 %word)
  %off = call i64 @tsp_time_host_offset_at(i64 %ts)
  %d = call i64 @tsp_date_new(i64 %ts, i64 %off)
  ret i64 %d
}

define internal ptr @tsp_date_iso_string(i64 %word) {
entry:
  %ts = call i64 @tsp_date_timestamp(i64 %word)
  %parts = alloca i64, i64 8
  call void @tsp_time_parts_from_timestamp(i64 %ts, i64 0, ptr %parts)
  %year = load i64, ptr %parts
  %p1 = getelementptr i64, ptr %parts, i64 1
  %month = load i64, ptr %p1
  %p2 = getelementptr i64, ptr %parts, i64 2
  %day = load i64, ptr %p2
  %p4 = getelementptr i64, ptr %parts, i64 4
  %hour = load i64, ptr %p4
  %p5 = getelementptr i64, ptr %parts, i64 5
  %minute = load i64, ptr %p5
  %p6 = getelementptr i64, ptr %parts, i64 6
  %second = load i64, ptr %p6
  %p7 = getelementptr i64, ptr %parts, i64 7
  %ms = load i64, ptr %p7
  %ybuf = call ptr @tsp_alloc(i64 32)
  %ge0 = icmp sge i64 %year, 0
  %le9999 = icmp sle i64 %year, 9999
  %is4 = and i1 %ge0, %le9999
  %yfmt = select i1 %is4, ptr @.tsp_time_fmt_year4, ptr @.tsp_time_fmt_year_ext
  %yign = call i32 (ptr, i64, ptr, ...) @snprintf(ptr %ybuf, i64 32, ptr %yfmt, i64 %year)
  %rbuf = call ptr @tsp_alloc(i64 64)
  %rign = call i32 (ptr, i64, ptr, ...) @snprintf(ptr %rbuf, i64 64, ptr @.tsp_time_fmt_iso_rest, i64 %month, i64 %day, i64 %hour, i64 %minute, i64 %second, i64 %ms)
  %out = call ptr @tsp_string_concat(ptr %ybuf, ptr %rbuf)
  ret ptr %out
}

define internal i64 @tsp_date_add_milliseconds(i64 %word, i64 %ms) {
entry:
  %ts = call i64 @tsp_date_timestamp(i64 %word)
  %off = call i64 @tsp_date_offset(i64 %word)
  %newts = call i64 @tsp_int_add_checked(i64 %ts, i64 %ms)
  %d = call i64 @tsp_date_new(i64 %newts, i64 %off)
  ret i64 %d
}

define internal i64 @tsp_date_with_field(i64 %word, i64 %index, i64 %value) {
entry:
  %ts = call i64 @tsp_date_timestamp(i64 %word)
  %off = call i64 @tsp_date_offset(i64 %word)
  %parts = alloca i64, i64 8
  call void @tsp_time_parts_from_timestamp(i64 %ts, i64 %off, ptr %parts)
  %slot = getelementptr i64, ptr %parts, i64 %index
  store i64 %value, ptr %slot
  %y = load i64, ptr %parts
  %p1 = getelementptr i64, ptr %parts, i64 1
  %mo = load i64, ptr %p1
  %p2 = getelementptr i64, ptr %parts, i64 2
  %da = load i64, ptr %p2
  %p4 = getelementptr i64, ptr %parts, i64 4
  %ho = load i64, ptr %p4
  %p5 = getelementptr i64, ptr %parts, i64 5
  %mi = load i64, ptr %p5
  %p6 = getelementptr i64, ptr %parts, i64 6
  %se = load i64, ptr %p6
  %p7 = getelementptr i64, ptr %parts, i64 7
  %ms = load i64, ptr %p7
  %res = call i64 @tsp_date_derive(i64 %off, i64 %y, i64 %mo, i64 %da, i64 %ho, i64 %mi, i64 %se, i64 %ms)
  ret i64 %res
}

define internal i64 @tsp_date_with_year(i64 %w, i64 %v) {
entry:
  %r = call i64 @tsp_date_with_field(i64 %w, i64 0, i64 %v)
  ret i64 %r
}

define internal i64 @tsp_date_with_month(i64 %w, i64 %v) {
entry:
  %r = call i64 @tsp_date_with_field(i64 %w, i64 1, i64 %v)
  ret i64 %r
}

define internal i64 @tsp_date_with_day(i64 %w, i64 %v) {
entry:
  %r = call i64 @tsp_date_with_field(i64 %w, i64 2, i64 %v)
  ret i64 %r
}

define internal i64 @tsp_date_with_hour(i64 %w, i64 %v) {
entry:
  %r = call i64 @tsp_date_with_field(i64 %w, i64 4, i64 %v)
  ret i64 %r
}

define internal i64 @tsp_date_with_minute(i64 %w, i64 %v) {
entry:
  %r = call i64 @tsp_date_with_field(i64 %w, i64 5, i64 %v)
  ret i64 %r
}

define internal i64 @tsp_date_with_second(i64 %w, i64 %v) {
entry:
  %r = call i64 @tsp_date_with_field(i64 %w, i64 6, i64 %v)
  ret i64 %r
}

define internal i64 @tsp_date_with_millisecond(i64 %w, i64 %v) {
entry:
  %r = call i64 @tsp_date_with_field(i64 %w, i64 7, i64 %v)
  ret i64 %r
}

; ----- Protocol methods -----

define internal i64 @tsp_date_equals(i64 %a, i64 %b) {
entry:
  %az = icmp eq i64 %a, 0
  %bz = icmp eq i64 %b, 0
  %anyz = or i1 %az, %bz
  br i1 %anyz, label %false, label %check
check:
  %pa = inttoptr i64 %a to ptr
  %ta = load i64, ptr %pa
  %isda = icmp eq i64 %ta, -9000000000000000004
  br i1 %isda, label %check_b, label %false
check_b:
  %pb = inttoptr i64 %b to ptr
  %tb = load i64, ptr %pb
  %isdb = icmp eq i64 %tb, -9000000000000000004
  br i1 %isdb, label %compare, label %false
compare:
  %tsa = call i64 @tsp_date_timestamp(i64 %a)
  %tsb = call i64 @tsp_date_timestamp(i64 %b)
  %eq = icmp eq i64 %tsa, %tsb
  %res = zext i1 %eq to i64
  ret i64 %res
false:
  ret i64 0
}

define internal i64 @tsp_date_compare(i64 %a, i64 %b) {
entry:
  %ta = call i64 @tsp_date_timestamp(i64 %a)
  %tb = call i64 @tsp_date_timestamp(i64 %b)
  %res = call i64 @tsp_int_compare(i64 %ta, i64 %tb)
  ret i64 %res
}
"#;
