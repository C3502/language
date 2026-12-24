//! Additional standard library runtime helpers (numeric, symbol, collection,
//! binary-data, and JSON operations).

pub(crate) fn stdlib_more_runtime_ir() -> &'static str {
    STD_MORE_IR
}

const STD_MORE_IR: &str = r#"
declare i32 @llvm.ctlz.i32(i32, i1)
declare ptr @strchr(ptr, i32)
; ===== Numeric, symbol, and error helpers =====
define internal ptr @tsp_int_to_base(i64 %val, i64 %radix) {
entry:
  %buf = call ptr @tsp_alloc(i64 96)
  %tmp = call ptr @tsp_alloc(i64 96)
  %rlo = icmp slt i64 %radix, 2
  %rhi = icmp sgt i64 %radix, 36
  %badr = or i1 %rlo, %rhi
  br i1 %badr, label %invalid_radix, label %format_start
invalid_radix:
  call void @tsp_trap(ptr @.tsp_trap_radix_str)
  unreachable
format_start:
  %base = add i64 %radix, 0
  %neg = icmp slt i64 %val, 0
  %abs = sub i64 0, %val
  %mag = select i1 %neg, i64 %abs, i64 %val
  %iszero = icmp eq i64 %mag, 0
  br i1 %iszero, label %zero_case, label %loop
zero_case:
  store i8 48, ptr %buf
  %o1 = getelementptr inbounds i8, ptr %buf, i64 1
  store i8 0, ptr %o1
  br i1 %neg, label %negzero, label %retbuf0
negzero:
  store i8 45, ptr %buf
  store i8 48, ptr %o1
  %o2 = getelementptr inbounds i8, ptr %buf, i64 2
  store i8 0, ptr %o2
  ret ptr %buf
retbuf0:
  ret ptr %buf
loop:
  %state = phi i64 [ %mag, %format_start ], [ %quot, %loop ]
  %cnt = phi i64 [ 0, %format_start ], [ %cntn, %loop ]
  %dig = srem i64 %state, %base
  %quot = sdiv i64 %state, %base
  %digp = getelementptr inbounds i8, ptr @.tsp_digits, i64 %dig
  %dc = load i8, ptr %digp
  %tp = getelementptr inbounds i8, ptr %tmp, i64 %cnt
  store i8 %dc, ptr %tp
  %cntn = add i64 %cnt, 1
  %done = icmp eq i64 %quot, 0
  br i1 %done, label %emit, label %loop
emit:
  %start = select i1 %neg, i64 1, i64 0
  br i1 %neg, label %putneg, label %copy_chk
putneg:
  store i8 45, ptr %buf
  br label %copy_chk
copy_chk:
  %j = phi i64 [ 0, %emit ], [ %jn, %copy_body ], [ 0, %putneg ]
  %copy = icmp slt i64 %j, %cntn
  br i1 %copy, label %copy_body, label %cf
copy_body:
  %srcidx = sub i64 %cntn, %j
  %srcidx1 = sub i64 %srcidx, 1
  %sp = getelementptr inbounds i8, ptr %tmp, i64 %srcidx1
  %ch = load i8, ptr %sp
  %dstidx = add i64 %j, %start
  %dp = getelementptr inbounds i8, ptr %buf, i64 %dstidx
  store i8 %ch, ptr %dp
  %jn = add i64 %j, 1
  br label %copy_chk
cf:
  %total = add i64 %cntn, %start
  %nulp = getelementptr inbounds i8, ptr %buf, i64 %total
  store i8 0, ptr %nulp
  ret ptr %buf
}

define internal ptr @tsp_double_to_fixed(i64 %bits, i64 %digits) {
entry:
  %buf = call ptr @tsp_alloc(i64 128)
  %d = bitcast i64 %bits to double
  %d32 = trunc i64 %digits to i32
  call i32 (ptr, i64, ptr, ...) @snprintf(ptr %buf, i64 128, ptr @.tsp_fmt_fixed, i32 %d32, double %d)
  ret ptr %buf
}

@.tsp_fmt_exp = private unnamed_addr constant [5 x i8] c"%.*e\00"
@.tsp_fmt_precision = private unnamed_addr constant [5 x i8] c"%.*g\00"

define internal ptr @tsp_double_to_exponential(i64 %bits, i64 %digits) {
entry:
  %buf = call ptr @tsp_alloc(i64 128)
  %d = bitcast i64 %bits to double
  %d32 = trunc i64 %digits to i32
  call i32 (ptr, i64, ptr, ...) @snprintf(ptr %buf, i64 128, ptr @.tsp_fmt_exp, i32 %d32, double %d)
  ret ptr %buf
}

define internal ptr @tsp_double_to_precision(i64 %bits, i64 %digits) {
entry:
  %buf = call ptr @tsp_alloc(i64 128)
  %d = bitcast i64 %bits to double
  %d32 = trunc i64 %digits to i32
  call i32 (ptr, i64, ptr, ...) @snprintf(ptr %buf, i64 128, ptr @.tsp_fmt_precision, i32 %d32, double %d)
  ret ptr %buf
}

define internal i64 @tsp_float_to_int_checked(i64 %bits) {
entry:
  %d = bitcast i64 %bits to double
  %nan = fcmp uno double %d, %d
  %low = fcmp olt double %d, 0xC3E0000000000000
  %high = fcmp oge double %d, 0x43E0000000000000
  %range_bad = or i1 %low, %high
  %bad = or i1 %nan, %range_bad
  br i1 %bad, label %trap, label %convert
trap:
  call void @tsp_trap(ptr @.tsp_trap_conversion_str)
  unreachable
convert:
  %result = fptosi double %d to i64
  ret i64 %result
}

define internal i64 @tsp_parse_int_checked(ptr %s, i64 %radix, ptr %out) {
entry:
  %rlo = icmp slt i64 %radix, 2
  %rhi = icmp sgt i64 %radix, 36
  %badr = or i1 %rlo, %rhi
  br i1 %badr, label %radix_trap, label %parse
radix_trap:
  call void @tsp_trap(ptr @.tsp_trap_radix_str)
  unreachable
parse:
  %is_null = icmp eq ptr %s, null
  %safe = select i1 %is_null, ptr @.tsp_empty_str, ptr %s
  br label %skip_ws
skip_ws:
  %ws_i = phi i64 [ 0, %parse ], [ %ws_next, %skip_ws_body ]
  %ws_ptr = getelementptr inbounds i8, ptr %safe, i64 %ws_i
  %ws_ch = load i8, ptr %ws_ptr
  %is_space = icmp eq i8 %ws_ch, 32
  %is_tab = icmp eq i8 %ws_ch, 9
  %is_lf = icmp eq i8 %ws_ch, 10
  %is_vt = icmp eq i8 %ws_ch, 11
  %is_ff = icmp eq i8 %ws_ch, 12
  %is_cr = icmp eq i8 %ws_ch, 13
  %space_a = or i1 %is_space, %is_tab
  %space_b = or i1 %is_lf, %is_vt
  %space_c = or i1 %is_ff, %is_cr
  %space_d = or i1 %space_a, %space_b
  %space = or i1 %space_d, %space_c
  br i1 %space, label %skip_ws_body, label %read_sign
skip_ws_body:
  %ws_next = add i64 %ws_i, 1
  br label %skip_ws
read_sign:
  %minus = icmp eq i8 %ws_ch, 45
  %plus = icmp eq i8 %ws_ch, 43
  %has_sign = or i1 %minus, %plus
  %digit_start = add i64 %ws_i, 1
  %start = select i1 %has_sign, i64 %digit_start, i64 %ws_i
  br label %digit_loop
digit_loop:
  %pos = phi i64 [ %start, %read_sign ], [ %next_pos, %accumulate ]
  %acc = phi i64 [ 0, %read_sign ], [ %next_acc, %accumulate ]
  %count = phi i64 [ 0, %read_sign ], [ %next_count, %accumulate ]
  %digit_ptr = getelementptr inbounds i8, ptr %safe, i64 %pos
  %digit_ch = load i8, ptr %digit_ptr
  %is_num_lo = icmp uge i8 %digit_ch, 48
  %is_num_hi = icmp ule i8 %digit_ch, 57
  %is_num = and i1 %is_num_lo, %is_num_hi
  %is_lower_lo = icmp uge i8 %digit_ch, 97
  %is_lower_hi = icmp ule i8 %digit_ch, 122
  %is_lower = and i1 %is_lower_lo, %is_lower_hi
  %is_upper_lo = icmp uge i8 %digit_ch, 65
  %is_upper_hi = icmp ule i8 %digit_ch, 90
  %is_upper = and i1 %is_upper_lo, %is_upper_hi
  br i1 %is_num, label %digit_numeric, label %check_lower
check_lower:
  br i1 %is_lower, label %digit_lower, label %check_upper
check_upper:
  br i1 %is_upper, label %digit_upper, label %finish
digit_numeric:
  %numeric_value = sub i8 %digit_ch, 48
  %numeric_digit = zext i8 %numeric_value to i64
  br label %digit_check
digit_lower:
  %lower_value = sub i8 %digit_ch, 87
  %lower_digit = zext i8 %lower_value to i64
  br label %digit_check
digit_upper:
  %upper_value = sub i8 %digit_ch, 55
  %upper_digit = zext i8 %upper_value to i64
  br label %digit_check
digit_check:
  %digit = phi i64 [ %numeric_digit, %digit_numeric ], [ %lower_digit, %digit_lower ], [ %upper_digit, %digit_upper ]
  %in_radix = icmp ult i64 %digit, %radix
  br i1 %in_radix, label %range_check, label %finish
range_check:
  %negative_limit = select i1 %minus, i64 -9223372036854775808, i64 9223372036854775807
  %limit_div = udiv i64 %negative_limit, %radix
  %limit_rem = urem i64 %negative_limit, %radix
  %acc_too_large = icmp ugt i64 %acc, %limit_div
  %acc_equal_limit = icmp eq i64 %acc, %limit_div
  %digit_too_large = icmp ugt i64 %digit, %limit_rem
  %remainder_bad = and i1 %acc_equal_limit, %digit_too_large
  %overflow = or i1 %acc_too_large, %remainder_bad
  br i1 %overflow, label %invalid, label %accumulate
accumulate:
  %scaled = mul i64 %acc, %radix
  %next_acc = add i64 %scaled, %digit
  %next_pos = add i64 %pos, 1
  %next_count = add i64 %count, 1
  br label %digit_loop
finish:
  %has_digits = icmp ne i64 %count, 0
  br i1 %has_digits, label %finish_sign, label %invalid
finish_sign:
  br i1 %minus, label %negative_result, label %positive_result
negative_result:
  %negative_value = sub i64 0, %acc
  store i64 %negative_value, ptr %out
  ret i64 1
positive_result:
  store i64 %acc, ptr %out
  ret i64 1
invalid:
  ret i64 0
}

define internal i64 @tsp_parse_int_range_checked(ptr %s, i64 %radix, i64 %min, i64 %max, ptr %out) {
entry:
  %tmp = alloca i64
  %status = call i64 @tsp_parse_int_checked(ptr %s, i64 %radix, ptr %tmp)
  %ok = icmp ne i64 %status, 0
  br i1 %ok, label %check_range, label %invalid
check_range:
  %value = load i64, ptr %tmp
  %below = icmp slt i64 %value, %min
  %above = icmp sgt i64 %value, %max
  %bad = or i1 %below, %above
  br i1 %bad, label %invalid, label %success
success:
  store i64 %value, ptr %out
  ret i64 1
invalid:
  ret i64 0
}

define internal i64 @tsp_parse_float_checked(ptr %s, ptr %out) {
entry:
  %is_null = icmp eq ptr %s, null
  %safe = select i1 %is_null, ptr @.tsp_empty_str, ptr %s
  %end_slot = alloca ptr
  %value = call double @strtod(ptr %safe, ptr %end_slot)
  %end = load ptr, ptr %end_slot
  %no_digits = icmp eq ptr %end, %safe
  br i1 %no_digits, label %invalid, label %success
invalid:
  ret i64 0
success:
  %bits = bitcast double %value to i64
  store i64 %bits, ptr %out
  ret i64 1
}

define internal i64 @tsp_parse_float32_checked(ptr %s, ptr %out) {
entry:
  %tmp = alloca i64
  %status = call i64 @tsp_parse_float_checked(ptr %s, ptr %tmp)
  %ok = icmp ne i64 %status, 0
  br i1 %ok, label %convert, label %invalid
convert:
  %bits = load i64, ptr %tmp
  %double = bitcast i64 %bits to double
  %single = fptrunc double %double to float
  %rounded = fpext float %single to double
  %result = bitcast double %rounded to i64
  store i64 %result, ptr %out
  ret i64 1
invalid:
  ret i64 0
}

define internal i64 @tsp_regexp_parse_checked(ptr %pattern, ptr %flags, ptr %out) {
entry:
  %pattern_null = icmp eq ptr %pattern, null
  %flags_null = icmp eq ptr %flags, null
  %safe_pattern = select i1 %pattern_null, ptr @.tsp_empty_str, ptr %pattern
  %safe_flags = select i1 %flags_null, ptr @.tsp_empty_str, ptr %flags
  %open_bracket = call ptr @strchr(ptr %safe_pattern, i32 91)
  %close_bracket = call ptr @strchr(ptr %safe_pattern, i32 93)
  %has_open = icmp ne ptr %open_bracket, null
  %has_close = icmp ne ptr %close_bracket, null
  %unbalanced_brackets = xor i1 %has_open, %has_close
  br i1 %unbalanced_brackets, label %invalid, label %flag_loop
flag_loop:
  %i = phi i64 [ 0, %entry ], [ %next_i, %flag_next ]
  %ch_ptr = getelementptr inbounds i8, ptr %safe_flags, i64 %i
  %ch = load i8, ptr %ch_ptr
  %end = icmp eq i8 %ch, 0
  br i1 %end, label %allocate, label %validate
validate:
  %ch32 = zext i8 %ch to i32
  %known = call ptr @strchr(ptr @.tsp_regexp_flags, i32 %ch32)
  %unknown = icmp eq ptr %known, null
  br i1 %unknown, label %invalid, label %duplicate_check
duplicate_check:
  %before = getelementptr inbounds i8, ptr %safe_flags, i64 0
  br label %seen_loop
seen_loop:
  %j = phi i64 [ 0, %duplicate_check ], [ %next_j, %seen_next ]
  %same_pos = icmp eq i64 %j, %i
  br i1 %same_pos, label %flag_next, label %seen_check
seen_check:
  %seen_ptr = getelementptr inbounds i8, ptr %safe_flags, i64 %j
  %seen = load i8, ptr %seen_ptr
  %same = icmp eq i8 %seen, %ch
  br i1 %same, label %invalid, label %seen_next
seen_next:
  %next_j = add i64 %j, 1
  br label %seen_loop
flag_next:
  %next_i = add i64 %i, 1
  br label %flag_loop
invalid:
  ret i64 0
allocate:
  %obj = call ptr @tsp_alloc(i64 24)
  store i64 1380273474, ptr %obj
  %p_slot = getelementptr inbounds i64, ptr %obj, i64 1
  %p_word = ptrtoint ptr %safe_pattern to i64
  store i64 %p_word, ptr %p_slot
  %f_slot = getelementptr inbounds i64, ptr %obj, i64 2
  %f_word = ptrtoint ptr %safe_flags to i64
  store i64 %f_word, ptr %f_slot
  %word = ptrtoint ptr %obj to i64
  store i64 %word, ptr %out
  ret i64 1
}

@.tsp_regexp_flags = private unnamed_addr constant [9 x i8] c"dgimsuvy\00"

define internal ptr @tsp_regexp_escape(ptr %text) {
entry:
  %is_null = icmp eq ptr %text, null
  %safe = select i1 %is_null, ptr @.tsp_empty_str, ptr %text
  %len = call i64 @strlen(ptr %safe)
  %bytes = add i64 %len, 1
  %max = mul i64 %bytes, 2
  %out = call ptr @tsp_alloc(i64 %max)
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next_i, %write ]
  %o = phi i64 [ 0, %entry ], [ %next_o, %write ]
  %done = icmp sge i64 %i, %len
  br i1 %done, label %finish, label %read
read:
  %src = getelementptr inbounds i8, ptr %safe, i64 %i
  %ch = load i8, ptr %src
  %ch32 = zext i8 %ch to i32
  %meta = call ptr @strchr(ptr @.tsp_regexp_meta, i32 %ch32)
  %is_meta = icmp ne ptr %meta, null
  br i1 %is_meta, label %write_meta, label %write
write_meta:
  %slash = getelementptr inbounds i8, ptr %out, i64 %o
  store i8 92, ptr %slash
  %o1 = add i64 %o, 1
  br label %write
write:
  %write_o = phi i64 [ %o, %read ], [ %o1, %write_meta ]
  %dest = getelementptr inbounds i8, ptr %out, i64 %write_o
  store i8 %ch, ptr %dest
  %next_i = add i64 %i, 1
  %o_plus_one = add i64 %o, 1
  %o_plus_two = add i64 %o, 2
  %next_o = select i1 %is_meta, i64 %o_plus_two, i64 %o_plus_one
  br label %loop
finish:
  %nul = getelementptr inbounds i8, ptr %out, i64 %o
  store i8 0, ptr %nul
  ret ptr %out
}

@.tsp_regexp_meta = private unnamed_addr constant [16 x i8] c"^$\\.*+?()[]{}|/\00"

define internal i64 @tsp_double_is_integer(i64 %bits) {
entry:
  %d = bitcast i64 %bits to double
  %uno = fcmp uno double %d, %d
  br i1 %uno, label %no, label %chk
chk:
  %inf1 = fcmp oeq double %d, 0x7ff0000000000000
  %inf2 = fcmp oeq double %d, 0xfff0000000000000
  %inf = or i1 %inf1, %inf2
  br i1 %inf, label %no, label %cmp
cmp:
  %fl = call double @floor(double %d)
  %eq = fcmp oeq double %fl, %d
  %r = zext i1 %eq to i64
  ret i64 %r
no:
  ret i64 0
}

define internal i64 @tsp_double_is_finite(i64 %bits) {
entry:
  %d = bitcast i64 %bits to double
  %inf1 = fcmp oeq double %d, 0x7ff0000000000000
  %inf2 = fcmp oeq double %d, 0xfff0000000000000
  %uno = fcmp uno double %d, %d
  %i1 = or i1 %inf1, %inf2
  %bad = or i1 %i1, %uno
  %r = zext i1 %bad to i64
  %ok = sub i64 1, %r
  ret i64 %ok
}

define internal i64 @tsp_object_is_float(i64 %a, i64 %b) {
entry:
  %ad = bitcast i64 %a to double
  %bd = bitcast i64 %b to double
  %au = fcmp uno double %ad, %ad
  %bu = fcmp uno double %bd, %bd
  %bothu = and i1 %au, %bu
  br i1 %bothu, label %yes, label %bits
bits:
  %eq = icmp eq i64 %a, %b
  %r = zext i1 %eq to i64
  ret i64 %r
yes:
  ret i64 1
}

define internal i64 @tsp_symbol_new(ptr %desc) {
entry:
  %p = call ptr @tsp_alloc(i64 24)
  %id = load i64, ptr @.tsp_sym_next
  %nid = add i64 %id, 1
  store i64 %nid, ptr @.tsp_sym_next
  store i64 %id, ptr %p
  %dslot = getelementptr inbounds i64, ptr %p, i64 1
  %dw = ptrtoint ptr %desc to i64
  store i64 %dw, ptr %dslot
  %w = ptrtoint ptr %p to i64
  ret i64 %w
}

define internal i64 @tsp_symbol_wellknown(i64 %idx, ptr %desc) {
entry:
  %ok = icmp ult i64 %idx, 16
  br i1 %ok, label %load_slot, label %fallback
load_slot:
  %slot = getelementptr inbounds i64, ptr @.tsp_wk_syms, i64 %idx
  %cur = load i64, ptr %slot
  %nz = icmp ne i64 %cur, 0
  br i1 %nz, label %ret_cur, label %create
ret_cur:
  ret i64 %cur
create:
  %s = call i64 @tsp_symbol_new(ptr %desc)
  store i64 %s, ptr %slot
  ret i64 %s
fallback:
  %s2 = call i64 @tsp_symbol_new(ptr %desc)
  ret i64 %s2
}

define internal ptr @tsp_symbol_to_string(i64 %sym) {
entry:
  %p = inttoptr i64 %sym to ptr
  %dslot = getelementptr inbounds i64, ptr %p, i64 1
  %dw = load i64, ptr %dslot
  %d = inttoptr i64 %dw to ptr
  %inner = call ptr @tsp_string_concat(ptr @.tsp_sym_prefix, ptr %d)
  %out = call ptr @tsp_string_concat(ptr %inner, ptr @.tsp_rparen)
  ret ptr %out
}

define internal ptr @tsp_symbol_desc(i64 %sym) {
entry:
  %p = inttoptr i64 %sym to ptr
  %dslot = getelementptr inbounds i64, ptr %p, i64 1
  %dw = load i64, ptr %dslot
  %d = inttoptr i64 %dw to ptr
  ret ptr %d
}

; Ordering: Less = 0, Equal = 1, Greater = 2, Unordered = 3.
define internal i64 @tsp_int_compare(i64 %a, i64 %b) {
entry:
  %eq = icmp eq i64 %a, %b
  %lt = icmp slt i64 %a, %b
  %ordered = select i1 %lt, i64 0, i64 2
  %result = select i1 %eq, i64 1, i64 %ordered
  ret i64 %result
}

define internal i64 @tsp_float_compare(double %a, double %b) {
entry:
  %unordered = fcmp uno double %a, %b
  %eq = fcmp oeq double %a, %b
  %lt = fcmp olt double %a, %b
  %different = select i1 %lt, i64 0, i64 2
  %ordered = select i1 %eq, i64 1, i64 %different
  %result = select i1 %unordered, i64 3, i64 %ordered
  ret i64 %result
}

define internal i64 @tsp_error_new(ptr %message, i64 %cause) {
entry:
  %p = call ptr @tsp_alloc(i64 48)
  store i64 1, ptr %p
  %vtable = getelementptr inbounds i64, ptr %p, i64 1
  store ptr @"tsp_vtable_Error", ptr %vtable
  %mslot = getelementptr inbounds i64, ptr %p, i64 2
  %mw = ptrtoint ptr %message to i64
  store i64 %mw, ptr %mslot
  %nslot = getelementptr inbounds i64, ptr %p, i64 3
  %nw = ptrtoint ptr @.tsp_err_name to i64
  store i64 %nw, ptr %nslot
  %cslot = getelementptr inbounds i64, ptr %p, i64 4
  store i64 %cause, ptr %cslot
  %sslot = getelementptr inbounds i64, ptr %p, i64 5
  store i64 0, ptr %sslot
  %w = ptrtoint ptr %p to i64
  ret i64 %w
}

define internal ptr @tsp_error_message(i64 %err) {
entry:
  %p = inttoptr i64 %err to ptr
  %mslot = getelementptr inbounds i64, ptr %p, i64 2
  %mw = load i64, ptr %mslot
  %m = inttoptr i64 %mw to ptr
  %missing = icmp eq ptr %m, null
  %message = select i1 %missing, ptr @.tsp_empty_str, ptr %m
  ret ptr %message
}

define internal ptr @tsp_error_name(i64 %err) {
entry:
  %p = inttoptr i64 %err to ptr
  %nslot = getelementptr inbounds i64, ptr %p, i64 3
  %nw = load i64, ptr %nslot
  %n = inttoptr i64 %nw to ptr
  ret ptr %n
}

define internal i64 @tsp_error_cause(i64 %err) {
entry:
  %p = inttoptr i64 %err to ptr
  %cslot = getelementptr inbounds i64, ptr %p, i64 4
  %cw = load i64, ptr %cslot
  ret i64 %cw
}

define internal i64 @tsp_error_stack(i64 %err) {
entry:
  %p = inttoptr i64 %err to ptr
  %sslot = getelementptr inbounds i64, ptr %p, i64 5
  %sw = load i64, ptr %sslot
  ret i64 %sw
}

define internal ptr @tsp_error_to_string(i64 %err) {
entry:
  %n = call ptr @tsp_error_name(i64 %err)
  %m = call ptr @tsp_error_message(i64 %err)
  %first_name_byte = load i8, ptr %n
  %name_empty = icmp eq i8 %first_name_byte, 0
  br i1 %name_empty, label %justmessage, label %checkmessage
justmessage:
  ret ptr %m
checkmessage:
  %first_message_byte = load i8, ptr %m
  %message_empty = icmp eq i8 %first_message_byte, 0
  br i1 %message_empty, label %justname, label %both
both:
  %c = call ptr @tsp_string_concat(ptr %n, ptr @.tsp_err_colon)
  %out = call ptr @tsp_string_concat(ptr %c, ptr %m)
  ret ptr %out
justname:
  ret ptr %n
}

define internal i64 @tsp_rand_next() {
entry:
  %s = load i64, ptr @.tsp_rand_state
  %s1 = shl i64 %s, 13
  %s2 = xor i64 %s, %s1
  %s3 = lshr i64 %s2, 7
  %s4 = xor i64 %s2, %s3
  %s5 = shl i64 %s4, 17
  %s6 = xor i64 %s4, %s5
  store i64 %s6, ptr @.tsp_rand_state
  ret i64 %s6
}

define internal i64 @tsp_math_rand_bits() {
entry:
  %r = call i64 @tsp_rand_next()
  %mask = and i64 %r, 9007199254740991
  %d = sitofp i64 %mask to double
  %scaled = fdiv double %d, 9007199254740992.0
  %bits = bitcast double %scaled to i64
  ret i64 %bits
}

define internal i64 @tsp_int_clamp_u8(i64 %v) {
entry:
  %lo = icmp slt i64 %v, 0
  %hi = icmp sgt i64 %v, 255
  %v1 = select i1 %lo, i64 0, i64 %v
  %v2 = select i1 %hi, i64 255, i64 %v1
  ret i64 %v2
}

define internal ptr @tsp_render_unknown(i64 %w) {
entry:
  %heap = call i64 @tsp_is_heap_ptr(i64 %w)
  %static = call i64 @tsp_is_static_string_ptr(i64 %w)
  %hasheap = icmp ne i64 %heap, 0
  %hasstatic = icmp ne i64 %static, 0
  %isstr = or i1 %hasheap, %hasstatic
  br i1 %isstr, label %str, label %num
num:
  %p = call ptr @tsp_int_to_string_heap(i64 %w)
  ret ptr %p
str:
  %p2 = inttoptr i64 %w to ptr
  ret ptr %p2
}

define internal i64 @tsp_str_is_array(i64 %w) {
entry:
  %is_ptr = icmp ugt i64 %w, 65536
  %r = zext i1 %is_ptr to i64
  ret i64 %r
}
"#;
