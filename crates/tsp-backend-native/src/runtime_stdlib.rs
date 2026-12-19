//! Standard library runtime helper LLVM IR (portable C89/C99 libc + libm only).

pub(crate) fn stdlib_runtime_ir() -> &'static str {
    STD_RUNTIME_IR
}

const STD_RUNTIME_IR: &str = r#"; ===== Standard library runtime helpers =====
declare ptr @memmove(ptr, ptr, i64)
declare i32 @memcmp(ptr, ptr, i64)
declare double @strtod(ptr, ptr)
declare i64 @strtoll(ptr, ptr, i32)
declare double @floor(double)
declare double @ceil(double)
declare double @fabs(double)
declare double @sqrt(double)
declare double @cbrt(double)
declare double @sin(double)
declare double @cos(double)
declare double @tan(double)
declare double @asin(double)
declare double @acos(double)
declare double @atan(double)
declare double @atan2(double, double)
declare double @log(double)
declare double @log2(double)
declare double @log10(double)
declare double @exp(double)
declare double @hypot(double, double)
declare i16 @llvm.bswap.i16(i16)
declare i32 @llvm.bswap.i32(i32)
declare i64 @llvm.bswap.i64(i64)

@.tsp_fmt_fixed = private unnamed_addr constant [5 x i8] c"%.*f\00"
@.tsp_digits = private unnamed_addr constant [37 x i8] c"0123456789abcdefghijklmnopqrstuvwxyz\00"
@.tsp_json_quote = private unnamed_addr constant [2 x i8] c"\22\00"
@.tsp_json_lbrace = private unnamed_addr constant [2 x i8] c"{\00"
@.tsp_json_rbrace = private unnamed_addr constant [2 x i8] c"}\00"
@.tsp_json_lbrack = private unnamed_addr constant [2 x i8] c"[\00"
@.tsp_json_rbrack = private unnamed_addr constant [2 x i8] c"]\00"
@.tsp_json_colon = private unnamed_addr constant [2 x i8] c":\00"
@.tsp_sym_prefix = private unnamed_addr constant [8 x i8] c"Symbol(\00"
@.tsp_rparen = private unnamed_addr constant [2 x i8] c")\00"
@.tsp_err_colon = private unnamed_addr constant [3 x i8] c": \00"
@.tsp_err_name = private unnamed_addr constant [6 x i8] c"Error\00"
@.tsp_trap_ta_oob = private unnamed_addr constant [39 x i8] c"Trap: typed array index out of bounds!\00"
@.tsp_trap_json_str = private unnamed_addr constant [19 x i8] c"Trap: invalid JSON\00"
@.tsp_sym_next = internal global i64 1
@.tsp_rand_state = internal global i64 88172645463325252
@.tsp_wk_syms = internal global [16 x i64] zeroinitializer

define internal i64 @tsp_val_eq(i64 %a, i64 %b, i64 %kind) {
entry:
  %is_str = icmp eq i64 %kind, 2
  br i1 %is_str, label %str_cmp, label %other
str_cmp:
  %ap0 = inttoptr i64 %a to ptr
  %bp0 = inttoptr i64 %b to ptr
  %an = icmp eq ptr %ap0, null
  %bn = icmp eq ptr %bp0, null
  br i1 %an, label %a_null, label %b_chk
a_null:
  br i1 %bn, label %ret_true, label %ret_false
b_chk:
  br i1 %bn, label %ret_false, label %s_do
s_do:
  %sc = call i32 @strcmp(ptr %ap0, ptr %bp0)
  %seq = icmp eq i32 %sc, 0
  %sr = zext i1 %seq to i64
  ret i64 %sr
other:
  %is_float = icmp eq i64 %kind, 3
  br i1 %is_float, label %float_cmp, label %hard
float_cmp:
  %af = bitcast i64 %a to double
  %bf = bitcast i64 %b to double
  %feq = fcmp oeq double %af, %bf
  %fr = zext i1 %feq to i64
  ret i64 %fr
hard:
  %eq = icmp eq i64 %a, %b
  %r = zext i1 %eq to i64
  ret i64 %r
ret_true:
  ret i64 1
ret_false:
  ret i64 0
}

define internal ptr @tsp_string_new_len(ptr %s, i64 %len) {
entry:
  %sn = icmp eq ptr %s, null
  %safe = select i1 %sn, ptr @.tsp_empty_str, ptr %s
  %bytes = add i64 %len, 1
  %buf = call ptr @tsp_alloc(i64 %bytes)
  %has = icmp sgt i64 %len, 0
  br i1 %has, label %copy, label %zero
copy:
  call void @llvm.memcpy.p0.p0.i64(ptr %buf, ptr %safe, i64 %len, i1 false)
  br label %zero
zero:
  %end = getelementptr inbounds i8, ptr %buf, i64 %len
  store i8 0, ptr %end
  ret ptr %buf
}

define internal ptr @tsp_string_char_at2(ptr %s, i64 %idx) {
entry:
  %isn = icmp eq ptr %s, null
  %neg = icmp slt i64 %idx, 0
  %bad = or i1 %isn, %neg
  br i1 %bad, label %empty, label %chk
chk:
  %len = call i64 @strlen(ptr %s)
  %ge = icmp sge i64 %idx, %len
  br i1 %ge, label %empty, label %get
get:
  %buf = call ptr @tsp_alloc(i64 2)
  %p = getelementptr inbounds i8, ptr %s, i64 %idx
  %c = load i8, ptr %p
  store i8 %c, ptr %buf
  %nul = getelementptr inbounds i8, ptr %buf, i64 1
  store i8 0, ptr %nul
  ret ptr %buf
empty:
  ret ptr @.tsp_empty_str
}

define internal i64 @tsp_string_char_code_at(ptr %s, i64 %idx) {
entry:
  %isn = icmp eq ptr %s, null
  %neg = icmp slt i64 %idx, 0
  %bad = or i1 %isn, %neg
  br i1 %bad, label %zero, label %chk
chk:
  %len = call i64 @strlen(ptr %s)
  %ge = icmp sge i64 %idx, %len
  br i1 %ge, label %zero, label %get
get:
  %p = getelementptr inbounds i8, ptr %s, i64 %idx
  %c = load i8, ptr %p
  %r = zext i8 %c to i64
  ret i64 %r
zero:
  ret i64 ptrtoint (ptr @.tsp_undefined_str to i64)
}

define internal i64 @tsp_string_code_point_at(ptr %s, i64 %idx) {
entry:
  %value = call i64 @tsp_string_char_code_at(ptr %s, i64 %idx)
  ret i64 %value
}

define internal ptr @tsp_string_at(ptr %s, i64 %idx) {
entry:
  %isn = icmp eq ptr %s, null
  br i1 %isn, label %empty, label %calc
calc:
  %len = call i64 @strlen(ptr %s)
  %neg = icmp slt i64 %idx, 0
  %adj = add i64 %len, %idx
  %eff = select i1 %neg, i64 %adj, i64 %idx
  %lt0 = icmp slt i64 %eff, 0
  %ge = icmp sge i64 %eff, %len
  %bad = or i1 %lt0, %ge
  br i1 %bad, label %empty, label %get
get:
  %buf = call ptr @tsp_alloc(i64 2)
  %p = getelementptr inbounds i8, ptr %s, i64 %eff
  %c = load i8, ptr %p
  store i8 %c, ptr %buf
  %nul = getelementptr inbounds i8, ptr %buf, i64 1
  store i8 0, ptr %nul
  ret ptr %buf
empty:
  ret ptr @.tsp_empty_str
}

define internal i64 @tsp_string_index_of(ptr %s, ptr %sub, i64 %from) {
entry:
  %sn = icmp eq ptr %s, null
  %subn = icmp eq ptr %sub, null
  %hasnull = or i1 %sn, %subn
  br i1 %hasnull, label %notfound, label %start
start:
  %len = call i64 @strlen(ptr %s)
  %sublen = call i64 @strlen(ptr %sub)
  %fromneg = icmp slt i64 %from, 0
  %f0 = select i1 %fromneg, i64 0, i64 %from
  %last_start = sub i64 %len, %sublen
  %empty_sub = icmp eq i64 %sublen, 0
  br i1 %empty_sub, label %empty_ret, label %loop_chk
empty_ret:
  %clamped_e = icmp sgt i64 %f0, %len
  %er = select i1 %clamped_e, i64 %len, i64 %f0
  ret i64 %er
loop_chk:
  %gt_last = icmp sgt i64 %f0, %last_start
  br i1 %gt_last, label %notfound, label %loop
loop:
  %i = phi i64 [ %f0, %loop_chk ], [ %inext, %next ]
  %sp = getelementptr inbounds i8, ptr %s, i64 %i
  %cmp = call i32 @memcmp(ptr %sp, ptr %sub, i64 %sublen)
  %eq = icmp eq i32 %cmp, 0
  br i1 %eq, label %found_i, label %next
found_i:
  ret i64 %i
next:
  %inext = add i64 %i, 1
  %more = icmp sle i64 %inext, %last_start
  br i1 %more, label %loop, label %notfound
notfound:
  ret i64 -1
}

define internal i64 @tsp_string_last_index_of(ptr %s, ptr %sub, i64 %from) {
entry:
  %sn = icmp eq ptr %s, null
  %subn = icmp eq ptr %sub, null
  %hasnull = or i1 %sn, %subn
  br i1 %hasnull, label %notfound, label %start
start:
  %len = call i64 @strlen(ptr %s)
  %sublen = call i64 @strlen(ptr %sub)
  %last = sub i64 %len, %sublen
  %fromneg = icmp slt i64 %from, 0
  %min1 = icmp slt i64 %last, %from
  %cap = select i1 %min1, i64 %last, i64 %from
  %starti = select i1 %fromneg, i64 %last, i64 %cap
  %negstart = icmp slt i64 %starti, 0
  br i1 %negstart, label %notfound, label %loop
loop:
  %i = phi i64 [ %starti, %start ], [ %iprev, %next ]
  %sp = getelementptr inbounds i8, ptr %s, i64 %i
  %cmp = call i32 @memcmp(ptr %sp, ptr %sub, i64 %sublen)
  %eq = icmp eq i32 %cmp, 0
  br i1 %eq, label %found_i, label %next
found_i:
  ret i64 %i
next:
  %iprev = sub i64 %i, 1
  %more = icmp sge i64 %iprev, 0
  br i1 %more, label %loop, label %notfound
notfound:
  ret i64 -1
}

define internal i64 @tsp_string_includes(ptr %s, ptr %sub, i64 %from) {
entry:
  %idx = call i64 @tsp_string_index_of(ptr %s, ptr %sub, i64 %from)
  %ok = icmp sge i64 %idx, 0
  %r = zext i1 %ok to i64
  ret i64 %r
}

define internal i64 @tsp_string_starts_with(ptr %s, ptr %prefix, i64 %pos) {
entry:
  %sn = icmp eq ptr %s, null
  %pn = icmp eq ptr %prefix, null
  %bad0 = or i1 %sn, %pn
  br i1 %bad0, label %no, label %chk
chk:
  %len = call i64 @strlen(ptr %s)
  %plen = call i64 @strlen(ptr %prefix)
  %pneg = icmp slt i64 %pos, 0
  %pos0 = select i1 %pneg, i64 0, i64 %pos
  %end = add i64 %pos0, %plen
  %over = icmp sgt i64 %end, %len
  br i1 %over, label %no, label %cmpblk
cmpblk:
  %sp = getelementptr inbounds i8, ptr %s, i64 %pos0
  %c = call i32 @memcmp(ptr %sp, ptr %prefix, i64 %plen)
  %eq = icmp eq i32 %c, 0
  %r = zext i1 %eq to i64
  ret i64 %r
no:
  ret i64 0
}

define internal i64 @tsp_string_ends_with(ptr %s, ptr %suffix, i64 %endpos) {
entry:
  %sn = icmp eq ptr %s, null
  %sfx = icmp eq ptr %suffix, null
  %bad0 = or i1 %sn, %sfx
  br i1 %bad0, label %no, label %chk
chk:
  %len = call i64 @strlen(ptr %s)
  %slen = call i64 @strlen(ptr %suffix)
  %eneg = icmp slt i64 %endpos, 0
  %e0 = select i1 %eneg, i64 0, i64 %endpos
  %cap = icmp sgt i64 %e0, %len
  %end = select i1 %cap, i64 %len, i64 %e0
  %start = sub i64 %end, %slen
  %neg = icmp slt i64 %start, 0
  br i1 %neg, label %no, label %cmpblk
cmpblk:
  %sp = getelementptr inbounds i8, ptr %s, i64 %start
  %c = call i32 @memcmp(ptr %sp, ptr %suffix, i64 %slen)
  %eq = icmp eq i32 %c, 0
  %r = zext i1 %eq to i64
  ret i64 %r
no:
  ret i64 0
}

define internal ptr @tsp_string_slice(ptr %s, i64 %start, i64 %end) {
entry:
  %sn = icmp eq ptr %s, null
  br i1 %sn, label %empty, label %calc
calc:
  %len = call i64 @strlen(ptr %s)
  %sneg = icmp slt i64 %start, 0
  %sadd = add i64 %len, %start
  %s1 = select i1 %sneg, i64 %sadd, i64 %start
  %s2 = icmp slt i64 %s1, 0
  %s3 = select i1 %s2, i64 0, i64 %s1
  %s4 = icmp sgt i64 %s3, %len
  %s5 = select i1 %s4, i64 %len, i64 %s3
  %eneg = icmp slt i64 %end, 0
  %eadd = add i64 %len, %end
  %e1 = select i1 %eneg, i64 %eadd, i64 %end
  %e2 = icmp slt i64 %e1, 0
  %e3 = select i1 %e2, i64 0, i64 %e1
  %e4 = icmp sgt i64 %e3, %len
  %e5 = select i1 %e4, i64 %len, i64 %e3
  %less = icmp slt i64 %e5, %s5
  %count = sub i64 %e5, %s5
  %n = select i1 %less, i64 0, i64 %count
  %src = getelementptr inbounds i8, ptr %s, i64 %s5
  %out = call ptr @tsp_string_new_len(ptr %src, i64 %n)
  ret ptr %out
empty:
  ret ptr @.tsp_empty_str
}

define internal ptr @tsp_string_substring(ptr %s, i64 %start, i64 %end) {
entry:
  %sn = icmp eq ptr %s, null
  br i1 %sn, label %empty, label %calc
calc:
  %len = call i64 @strlen(ptr %s)
  %s0 = icmp slt i64 %start, 0
  %s1 = select i1 %s0, i64 0, i64 %start
  %s2 = icmp sgt i64 %s1, %len
  %s3 = select i1 %s2, i64 %len, i64 %s1
  %e0 = icmp slt i64 %end, 0
  %e1 = select i1 %e0, i64 0, i64 %end
  %e2 = icmp sgt i64 %e1, %len
  %e3 = select i1 %e2, i64 %len, i64 %e1
  %swap = icmp sgt i64 %s3, %e3
  %lo = select i1 %swap, i64 %e3, i64 %s3
  %hi = select i1 %swap, i64 %s3, i64 %e3
  %n = sub i64 %hi, %lo
  %src = getelementptr inbounds i8, ptr %s, i64 %lo
  %out = call ptr @tsp_string_new_len(ptr %src, i64 %n)
  ret ptr %out
empty:
  ret ptr @.tsp_empty_str
}

define internal ptr @tsp_string_case(ptr %s, i64 %upper) {
entry:
  %sn = icmp eq ptr %s, null
  br i1 %sn, label %empty, label %alloc
alloc:
  %len = call i64 @strlen(ptr %s)
  %bytes = add i64 %len, 1
  %out = call ptr @tsp_alloc(i64 %bytes)
  %iszero = icmp eq i64 %len, 0
  br i1 %iszero, label %fin, label %loop
loop:
  %i = phi i64 [ 0, %alloc ], [ %inext, %loop ]
  %sp = getelementptr inbounds i8, ptr %s, i64 %i
  %c = load i8, ptr %sp
  %is_upper = icmp ne i64 %upper, 0
  %gea = icmp sge i8 %c, 65
  %lez = icmp sle i8 %c, 90
  %isup = and i1 %gea, %lez
  %lval = add i8 %c, 32
  %lowc = select i1 %isup, i8 %lval, i8 %c
  %geA = icmp sge i8 %c, 97
  %leZ = icmp sle i8 %c, 122
  %islo = and i1 %geA, %leZ
  %uval = sub i8 %c, 32
  %upc = select i1 %islo, i8 %uval, i8 %c
  %ch = select i1 %is_upper, i8 %upc, i8 %lowc
  %dp = getelementptr inbounds i8, ptr %out, i64 %i
  store i8 %ch, ptr %dp
  %inext = add i64 %i, 1
  %more = icmp slt i64 %inext, %len
  br i1 %more, label %loop, label %fin
fin:
  %endp = getelementptr inbounds i8, ptr %out, i64 %len
  store i8 0, ptr %endp
  ret ptr %out
empty:
  ret ptr @.tsp_empty_str
}

define internal ptr @tsp_string_trim(ptr %s, i64 %mode) {
entry:
  %sn = icmp eq ptr %s, null
  br i1 %sn, label %empty, label %calc
calc:
  %len = call i64 @strlen(ptr %s)
  %startp = alloca i64
  %endp = alloca i64
  store i64 0, ptr %startp
  store i64 %len, ptr %endp
  %trim_s = icmp eq i64 %mode, 0
  %trim_s2 = icmp eq i64 %mode, 1
  %do_s = or i1 %trim_s, %trim_s2
  br i1 %do_s, label %ls_chk, label %le_chk
ls_chk:
  %si = load i64, ptr %startp
  %sei = load i64, ptr %endp
  %sl = icmp slt i64 %si, %sei
  br i1 %sl, label %ls_body, label %le_chk
ls_body:
  %sp = getelementptr inbounds i8, ptr %s, i64 %si
  %sc = load i8, ptr %sp
  %scle = icmp sle i8 %sc, 32
  %nsi = add i64 %si, 1
  br i1 %scle, label %ls_adv, label %le_chk
ls_adv:
  store i64 %nsi, ptr %startp
  br label %ls_chk
le_chk:
  %trim_e = icmp eq i64 %mode, 0
  %trim_e2 = icmp eq i64 %mode, 2
  %do_e = or i1 %trim_e, %trim_e2
  br i1 %do_e, label %le_loop_chk, label %slice
le_loop_chk:
  %se = load i64, ptr %endp
  %ss = load i64, ptr %startp
  %el = icmp sgt i64 %se, %ss
  br i1 %el, label %le_body, label %slice
le_body:
  %eprev = sub i64 %se, 1
  %ep = getelementptr inbounds i8, ptr %s, i64 %eprev
  %ec = load i8, ptr %ep
  %ecle = icmp sle i8 %ec, 32
  br i1 %ecle, label %le_adv, label %slice
le_adv:
  store i64 %eprev, ptr %endp
  br label %le_loop_chk
slice:
  %fs = load i64, ptr %startp
  %fe = load i64, ptr %endp
  %n = sub i64 %fe, %fs
  %neg = icmp slt i64 %n, 0
  %nn = select i1 %neg, i64 0, i64 %n
  %src = getelementptr inbounds i8, ptr %s, i64 %fs
  %out = call ptr @tsp_string_new_len(ptr %src, i64 %nn)
  ret ptr %out
empty:
  ret ptr @.tsp_empty_str
}

define internal ptr @tsp_string_repeat(ptr %s, i64 %count) {
entry:
  %sn = icmp eq ptr %s, null
  %le0 = icmp sle i64 %count, 0
  %bad = or i1 %sn, %le0
  br i1 %bad, label %empty, label %calc
calc:
  %len = call i64 @strlen(ptr %s)
  %total = mul i64 %len, %count
  %bytes = add i64 %total, 1
  %out = call ptr @tsp_alloc(i64 %bytes)
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %k = load i64, ptr %ip
  %more = icmp slt i64 %k, %count
  br i1 %more, label %body, label %fin
body:
  %off = mul i64 %k, %len
  %dst = getelementptr inbounds i8, ptr %out, i64 %off
  %has = icmp sgt i64 %len, 0
  br i1 %has, label %copy, label %next
copy:
  call void @llvm.memcpy.p0.p0.i64(ptr %dst, ptr %s, i64 %len, i1 false)
  br label %next
next:
  %kn = add i64 %k, 1
  store i64 %kn, ptr %ip
  br label %loop
fin:
  %endp = getelementptr inbounds i8, ptr %out, i64 %total
  store i8 0, ptr %endp
  ret ptr %out
empty:
  ret ptr @.tsp_empty_str
}

define internal ptr @tsp_string_pad(ptr %s, i64 %target, ptr %pad, i64 %at_start) {
entry:
  %sn = icmp eq ptr %s, null
  br i1 %sn, label %ret_empty, label %calc
ret_empty:
  ret ptr @.tsp_empty_str
calc:
  %len = call i64 @strlen(ptr %s)
  %ge = icmp sge i64 %len, %target
  br i1 %ge, label %ret_orig, label %padchk
ret_orig:
  ret ptr %s
padchk:
  %pnull = icmp eq ptr %pad, null
  %paduse = select i1 %pnull, ptr @.tsp_space_str, ptr %pad
  %plen = call i64 @strlen(ptr %paduse)
  %pzero = icmp eq i64 %plen, 0
  br i1 %pzero, label %ret_orig2, label %fill
ret_orig2:
  ret ptr %s
fill:
  %fat = icmp ne i64 %at_start, 0
  %bytes = add i64 %target, 1
  %out = call ptr @tsp_alloc(i64 %bytes)
  %padcount = sub i64 %target, %len
  %shift = select i1 %fat, i64 %padcount, i64 0
  %padoff = select i1 %fat, i64 0, i64 %len
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loopp
loopp:
  %pi = load i64, ptr %ip
  %pmore = icmp slt i64 %pi, %padcount
  br i1 %pmore, label %padbody, label %afterpad
padbody:
  %mod = srem i64 %pi, %plen
  %pp = getelementptr inbounds i8, ptr %paduse, i64 %mod
  %pc = load i8, ptr %pp
  %pd = add i64 %padoff, %pi
  %dst = getelementptr inbounds i8, ptr %out, i64 %pd
  store i8 %pc, ptr %dst
  %pn = add i64 %pi, 1
  store i64 %pn, ptr %ip
  br label %loopp
afterpad:
  %sdst = getelementptr inbounds i8, ptr %out, i64 %shift
  %haslen = icmp sgt i64 %len, 0
  br i1 %haslen, label %copy_s, label %fin
copy_s:
  call void @llvm.memcpy.p0.p0.i64(ptr %sdst, ptr %s, i64 %len, i1 false)
  br label %fin
fin:
  %endp = getelementptr inbounds i8, ptr %out, i64 %target
  store i8 0, ptr %endp
  ret ptr %out
}

define internal ptr @tsp_string_split(ptr %s, ptr %sep, i64 %limit) {
entry:
  %sn = icmp eq ptr %s, null
  br i1 %sn, label %empty_arr, label %limchk
empty_arr:
  %e0 = call ptr @tsp_array_empty()
  ret ptr %e0
limchk:
  %lim0 = icmp eq i64 %limit, 0
  br i1 %lim0, label %empty_arr2, label %go
empty_arr2:
  %e1 = call ptr @tsp_array_empty()
  ret ptr %e1
go:
  %len = call i64 @strlen(ptr %s)
  %sepn = icmp eq ptr %sep, null
  br i1 %sepn, label %chars, label %sepchk
sepchk:
  %sl = call i64 @strlen(ptr %sep)
  %sl0 = icmp eq i64 %sl, 0
  br i1 %sl0, label %chars, label %dom
chars:
  %arrc = call ptr @tsp_array_empty()
  %arrcp = alloca ptr
  store ptr %arrc, ptr %arrcp
  %limnegc = icmp slt i64 %limit, 0
  %maxc = select i1 %limnegc, i64 %len, i64 %limit
  %icp = alloca i64
  store i64 0, ptr %icp
  br label %cchk
cchk:
  %ci = load i64, ptr %icp
  %cm1 = icmp slt i64 %ci, %len
  %cm2 = icmp slt i64 %ci, %maxc
  %cgo = and i1 %cm1, %cm2
  br i1 %cgo, label %cbody, label %cdone
cbody:
  %cp = getelementptr inbounds i8, ptr %s, i64 %ci
  %cs = call ptr @tsp_string_new_len(ptr %cp, i64 1)
  %csw = ptrtoint ptr %cs to i64
  %carcur = load ptr, ptr %arrcp
  %cap = call ptr @tsp_array_push(ptr %carcur, i64 %csw)
  store ptr %cap, ptr %arrcp
  %cnext = add i64 %ci, 1
  store i64 %cnext, ptr %icp
  br label %cchk
cdone:
  %cres = load ptr, ptr %arrcp
  ret ptr %cres
dom:
  %slen = call i64 @strlen(ptr %sep)
  %res = call ptr @tsp_array_empty()
  %resp = alloca ptr
  store ptr %res, ptr %resp
  %pos = alloca i64
  %cnt = alloca i64
  store i64 0, ptr %pos
  store i64 0, ptr %cnt
  br label %outer
outer:
  %o_pos = load i64, ptr %pos
  %o_cnt = load i64, ptr %cnt
  %limpos = icmp sge i64 %limit, 0
  %atlim = icmp sge i64 %o_cnt, %limit
  %stop = and i1 %limpos, %atlim
  br i1 %stop, label %done, label %search_start
search_start:
  %ip = alloca i64
  store i64 %o_pos, ptr %ip
  br label %inner
inner:
  %si = load i64, ptr %ip
  %too_far = icmp sgt i64 %si, %len
  br i1 %too_far, label %no_sep, label %try_here
try_here:
  %endpos = add i64 %si, %slen
  %fits = icmp sle i64 %endpos, %len
  br i1 %fits, label %check_sep, label %no_sep
check_sep:
  %sp0 = getelementptr inbounds i8, ptr %s, i64 %si
  %scmp = call i32 @memcmp(ptr %sp0, ptr %sep, i64 %slen)
  %iseq = icmp eq i32 %scmp, 0
  br i1 %iseq, label %found_sep, label %inner_next
inner_next:
  %snext = add i64 %si, 1
  store i64 %snext, ptr %ip
  br label %inner
found_sep:
  %seglen = sub i64 %si, %o_pos
  %srcp = getelementptr inbounds i8, ptr %s, i64 %o_pos
  %seg = call ptr @tsp_string_new_len(ptr %srcp, i64 %seglen)
  %segw = ptrtoint ptr %seg to i64
  %rescur = load ptr, ptr %resp
  %newres = call ptr @tsp_array_push(ptr %rescur, i64 %segw)
  store ptr %newres, ptr %resp
  %newpos = add i64 %si, %slen
  store i64 %newpos, ptr %pos
  %newcnt = add i64 %o_cnt, 1
  store i64 %newcnt, ptr %cnt
  br label %outer
no_sep:
  %tail_len = sub i64 %len, %o_pos
  %tail_src = getelementptr inbounds i8, ptr %s, i64 %o_pos
  %tail = call ptr @tsp_string_new_len(ptr %tail_src, i64 %tail_len)
  %tailw = ptrtoint ptr %tail to i64
  %rescur2 = load ptr, ptr %resp
  %finalres = call ptr @tsp_array_push(ptr %rescur2, i64 %tailw)
  store ptr %finalres, ptr %resp
  br label %done
done:
  %fres = load ptr, ptr %resp
  ret ptr %fres
}

define internal ptr @tsp_string_replace(ptr %s, ptr %search, ptr %repl, i64 %all) {
entry:
  %sn = icmp eq ptr %s, null
  br i1 %sn, label %empty, label %go
go:
  %ssn = icmp eq ptr %search, null
  %suse = select i1 %ssn, ptr @.tsp_empty_str, ptr %search
  %rnn = icmp eq ptr %repl, null
  %ruse = select i1 %rnn, ptr @.tsp_empty_str, ptr %repl
  %len = call i64 @strlen(ptr %s)
  %slen = call i64 @strlen(ptr %suse)
  %rlen = call i64 @strlen(ptr %ruse)
  %slen0 = icmp eq i64 %slen, 0
  br i1 %slen0, label %empty_search, label %count_phase
empty_search:
  %pre = call ptr @tsp_string_concat(ptr %ruse, ptr %s)
  ret ptr %pre
count_phase:
  %idx = alloca i64
  %occ = alloca i64
  store i64 0, ptr %idx
  store i64 0, ptr %occ
  br label %cnt_loop
cnt_loop:
  %ci = load i64, ptr %idx
  %rem = sub i64 %len, %ci
  %enough = icmp sge i64 %rem, %slen
  br i1 %enough, label %cnt_try, label %cnt_done
cnt_try:
  %cp = getelementptr inbounds i8, ptr %s, i64 %ci
  %cc = call i32 @memcmp(ptr %cp, ptr %suse, i64 %slen)
  %cmeq = icmp eq i32 %cc, 0
  br i1 %cmeq, label %cnt_hit, label %cnt_adv
cnt_hit:
  %co = load i64, ptr %occ
  %con = add i64 %co, 1
  store i64 %con, ptr %occ
  %cjump = add i64 %ci, %slen
  store i64 %cjump, ptr %idx
  %stop_all = icmp eq i64 %all, 0
  br i1 %stop_all, label %cnt_done, label %cnt_loop
cnt_adv:
  %cinc = add i64 %ci, 1
  store i64 %cinc, ptr %idx
  br label %cnt_loop
cnt_done:
  %total_occ = load i64, ptr %occ
  %addlen = mul i64 %total_occ, %rlen
  %subparts = mul i64 %total_occ, %slen
  %sum1 = add i64 %len, %addlen
  %sum2 = sub i64 %sum1, %subparts
  %bytes = add i64 %sum2, 1
  %out = call ptr @tsp_alloc(i64 %bytes)
  %opos = alloca i64
  %wpos = alloca i64
  %done_occ = alloca i64
  store i64 0, ptr %opos
  store i64 0, ptr %wpos
  store i64 0, ptr %done_occ
  br label %rep_outer
rep_outer:
  %do = load i64, ptr %done_occ
  %tocc = load i64, ptr %occ
  %all_done = icmp sge i64 %do, %tocc
  br i1 %all_done, label %rep_tail, label %rep_find_start
rep_find_start:
  %fip = alloca i64
  %from = load i64, ptr %opos
  store i64 %from, ptr %fip
  br label %rep_find
rep_find:
  %fi = load i64, ptr %fip
  %frem = sub i64 %len, %fi
  %fok = icmp sge i64 %frem, %slen
  br i1 %fok, label %rep_cmp, label %rep_tail
rep_cmp:
  %fp = getelementptr inbounds i8, ptr %s, i64 %fi
  %fc = call i32 @memcmp(ptr %fp, ptr %suse, i64 %slen)
  %feq = icmp eq i32 %fc, 0
  br i1 %feq, label %rep_hit, label %rep_adv
rep_adv:
  %fnext = add i64 %fi, 1
  store i64 %fnext, ptr %fip
  br label %rep_find
rep_hit:
  %seg_len = sub i64 %fi, %from
  %has_seg = icmp sgt i64 %seg_len, 0
  %wpos0 = load i64, ptr %wpos
  br i1 %has_seg, label %copy_seg, label %after_seg
copy_seg:
  %seg_src = getelementptr inbounds i8, ptr %s, i64 %from
  %seg_dst = getelementptr inbounds i8, ptr %out, i64 %wpos0
  call void @llvm.memcpy.p0.p0.i64(ptr %seg_dst, ptr %seg_src, i64 %seg_len, i1 false)
  br label %after_seg
after_seg:
  %wpos1 = add i64 %wpos0, %seg_len
  %has_r = icmp sgt i64 %rlen, 0
  br i1 %has_r, label %copy_r, label %after_r
copy_r:
  %rep_dst = getelementptr inbounds i8, ptr %out, i64 %wpos1
  call void @llvm.memcpy.p0.p0.i64(ptr %rep_dst, ptr %ruse, i64 %rlen, i1 false)
  br label %after_r
after_r:
  %wpos2 = add i64 %wpos1, %rlen
  store i64 %wpos2, ptr %wpos
  %new_from = add i64 %fi, %slen
  store i64 %new_from, ptr %opos
  %done_n = add i64 %do, 1
  store i64 %done_n, ptr %done_occ
  br label %rep_outer
rep_tail:
  %o_end = load i64, ptr %opos
  %tail_len = sub i64 %len, %o_end
  %has_tail = icmp sgt i64 %tail_len, 0
  %wpos3 = load i64, ptr %wpos
  br i1 %has_tail, label %copy_tail, label %rep_finish
copy_tail:
  %tail_src = getelementptr inbounds i8, ptr %s, i64 %o_end
  %tail_dst = getelementptr inbounds i8, ptr %out, i64 %wpos3
  call void @llvm.memcpy.p0.p0.i64(ptr %tail_dst, ptr %tail_src, i64 %tail_len, i1 false)
  br label %rep_finish
rep_finish:
  %wfin = add i64 %wpos3, %tail_len
  store i64 %wfin, ptr %wpos
  %nul = getelementptr inbounds i8, ptr %out, i64 %wfin
  store i8 0, ptr %nul
  ret ptr %out
empty:
  ret ptr @.tsp_empty_str
}
"#;
