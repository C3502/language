//! Additional standard library runtime helpers (numbers, symbols, collections, binary data, JSON).

pub(crate) fn stdlib_more_runtime_ir() -> &'static str {
    STD_MORE_IR
}

const STD_MORE_IR: &str = r#"
declare i32 @llvm.ctlz.i32(i32, i1)
; ===== Numbers, symbols, errors, weak refs =====
define internal ptr @tsp_int_to_base(i64 %val, i64 %radix) {
entry:
  %buf = call ptr @tsp_alloc(i64 96)
  %tmp = call ptr @tsp_alloc(i64 96)
  %rlo = icmp slt i64 %radix, 2
  %rhi = icmp sgt i64 %radix, 36
  %badr = or i1 %rlo, %rhi
  %base = select i1 %badr, i64 10, i64 %radix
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
  %state = phi i64 [ %mag, %entry ], [ %quot, %loop ]
  %cnt = phi i64 [ 0, %entry ], [ %cntn, %loop ]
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

define internal i64 @tsp_parse_float(ptr %s) {
entry:
  %sn = icmp eq ptr %s, null
  %safe = select i1 %sn, ptr @.tsp_empty_str, ptr %s
  %d = call double @strtod(ptr %safe, ptr null)
  %bits = bitcast double %d to i64
  ret i64 %bits
}

define internal i64 @tsp_parse_int_radix(ptr %s, i64 %radix) {
entry:
  %sn = icmp eq ptr %s, null
  %safe = select i1 %sn, ptr @.tsp_empty_str, ptr %s
  %r32 = trunc i64 %radix to i32
  %v = call i64 @strtoll(ptr %safe, ptr null, i32 %r32)
  ret i64 %v
}

define internal i64 @tsp_parse_int10(ptr %s) {
entry:
  %v = call i64 @tsp_parse_int_radix(ptr %s, i64 10)
  ret i64 %v
}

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

define internal i64 @tsp_error_new(ptr %message) {
entry:
  %p = call ptr @tsp_alloc(i64 32)
  store i64 1162297697, ptr %p
  %nslot = getelementptr inbounds i64, ptr %p, i64 1
  %nw = ptrtoint ptr @.tsp_err_name to i64
  store i64 %nw, ptr %nslot
  %mslot = getelementptr inbounds i64, ptr %p, i64 2
  %mw = ptrtoint ptr %message to i64
  store i64 %mw, ptr %mslot
  %w = ptrtoint ptr %p to i64
  ret i64 %w
}

define internal ptr @tsp_error_message(i64 %err) {
entry:
  %p = inttoptr i64 %err to ptr
  %mslot = getelementptr inbounds i64, ptr %p, i64 2
  %mw = load i64, ptr %mslot
  %m = inttoptr i64 %mw to ptr
  ret ptr %m
}

define internal ptr @tsp_error_name(i64 %err) {
entry:
  %p = inttoptr i64 %err to ptr
  %nslot = getelementptr inbounds i64, ptr %p, i64 1
  %nw = load i64, ptr %nslot
  %n = inttoptr i64 %nw to ptr
  ret ptr %n
}

define internal ptr @tsp_error_to_string(i64 %err) {
entry:
  %n = call ptr @tsp_error_name(i64 %err)
  %m = call ptr @tsp_error_message(i64 %err)
  %mn = icmp eq ptr %m, null
  br i1 %mn, label %justname, label %chklen
chklen:
  %len = call i64 @strlen(ptr %m)
  %zero = icmp eq i64 %len, 0
  br i1 %zero, label %justname, label %both
both:
  %c = call ptr @tsp_string_concat(ptr %n, ptr @.tsp_err_colon)
  %out = call ptr @tsp_string_concat(ptr %c, ptr %m)
  ret ptr %out
justname:
  ret ptr %n
}

define internal i64 @tsp_weakref_new(i64 %target) {
entry:
  %p = call ptr @tsp_alloc(i64 16)
  store i64 1162297700, ptr %p
  %ts = getelementptr inbounds i64, ptr %p, i64 1
  store i64 %target, ptr %ts
  %w = ptrtoint ptr %p to i64
  ret i64 %w
}

define internal i64 @tsp_weakref_deref(i64 %ref) {
entry:
  %p = inttoptr i64 %ref to ptr
  %ts = getelementptr inbounds i64, ptr %p, i64 1
  %t = load i64, ptr %ts
  ret i64 %t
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
  %small = icmp ult i64 %w, 65536
  br i1 %small, label %num, label %str
num:
  %p = call ptr @tsp_number_to_string_heap(i64 %w)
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
