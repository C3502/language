//! `std/math` and `std/process` runtime helper IR.

pub(crate) fn stdlib_math_runtime_ir() -> &'static str {
    STD_MATH_IR
}

const STD_MATH_IR: &str = r#"
; ===== std/math and std/process runtime helpers =====
declare double @trunc(double)
declare double @expm1(double)
declare double @log1p(double)
declare double @sinh(double)
declare double @cosh(double)
declare double @tanh(double)
declare double @asinh(double)
declare double @acosh(double)
declare double @atanh(double)
declare double @llvm.minimum.f64(double, double)
declare double @llvm.maximum.f64(double, double)
declare ptr @getenv(ptr)
declare ptr @getcwd(ptr, i64)
declare i64 @write(i32, ptr, i64)
declare i32 @fflush(ptr)

@.tsp_newline_str = private unnamed_addr constant [2 x i8] c"\0A\00"
@.tsp_trap_abs_overflow_str = private unnamed_addr constant [38 x i8] c"Trap: integer absolute value overflow\00"
@.tsp_trap_clamp_range_str = private unnamed_addr constant [30 x i8] c"Trap: clamp minimum > maximum\00"
@.tsp_trap_random_range_str = private unnamed_addr constant [31 x i8] c"Trap: random minimum > maximum\00"

; ----- Console (std/process) -----

define internal void @tsp_console_info(ptr %s) {
entry:
  %is_null = icmp eq ptr %s, null
  %msg = select i1 %is_null, ptr @.tsp_null_parens_str, ptr %s
  call i32 @puts(ptr %msg)
  ret void
}

define internal void @tsp_console_stream(ptr %s, i32 %fd) {
entry:
  %is_null = icmp eq ptr %s, null
  %msg = select i1 %is_null, ptr @.tsp_null_parens_str, ptr %s
  %len = call i64 @strlen(ptr %msg)
  %written = call i64 @write(i32 %fd, ptr %msg, i64 %len)
  %nl = call i64 @write(i32 %fd, ptr @.tsp_newline_str, i64 1)
  ret void
}

define internal void @tsp_console_warn(ptr %s) {
entry:
  call void @tsp_console_stream(ptr %s, i32 2)
  ret void
}

define internal void @tsp_console_error(ptr %s) {
entry:
  call void @tsp_console_stream(ptr %s, i32 2)
  ret void
}

; ----- Process (std/process) -----

define internal i64 @tsp_process_current() {
entry:
  ret i64 1
}

define internal i64 @tsp_process_arguments() {
entry:
  %argc = load i64, ptr @.tsp_argc
  %argv = load ptr, ptr @.tsp_argv
  %initial = call ptr @tsp_array_empty()
  %slot = alloca ptr
  store ptr %initial, ptr %slot
  %counter = alloca i64
  store i64 0, ptr %counter
  br label %loop
loop:
  %idx = load i64, ptr %counter
  %more = icmp slt i64 %idx, %argc
  br i1 %more, label %body, label %done
body:
  %entry_ptr = getelementptr inbounds ptr, ptr %argv, i64 %idx
  %raw = load ptr, ptr %entry_ptr
  %is_null = icmp eq ptr %raw, null
  %src = select i1 %is_null, ptr @.tsp_empty_str, ptr %raw
  %len = call i64 @strlen(ptr %src)
  %size = add i64 %len, 1
  %copy = call ptr @tsp_alloc(i64 %size)
  call void @llvm.memcpy.p0.p0.i64(ptr %copy, ptr %src, i64 %size, i1 false)
  %word = ptrtoint ptr %copy to i64
  %current = load ptr, ptr %slot
  %next = call ptr @tsp_array_push(ptr %current, i64 %word)
  store ptr %next, ptr %slot
  %next_idx = add i64 %idx, 1
  store i64 %next_idx, ptr %counter
  br label %loop
done:
  %arr = load ptr, ptr %slot
  %out = ptrtoint ptr %arr to i64
  ret i64 %out
}

define internal i64 @tsp_process_getenv(i64 %name_word) {
entry:
  %name = inttoptr i64 %name_word to ptr
  %is_null = icmp eq ptr %name, null
  %safe = select i1 %is_null, ptr @.tsp_empty_str, ptr %name
  %val = call ptr @getenv(ptr %safe)
  %missing = icmp eq ptr %val, null
  br i1 %missing, label %none, label %found
none:
  ret i64 0
found:
  %len = call i64 @strlen(ptr %val)
  %size = add i64 %len, 1
  %copy = call ptr @tsp_alloc(i64 %size)
  call void @llvm.memcpy.p0.p0.i64(ptr %copy, ptr %val, i64 %size, i1 false)
  %word = ptrtoint ptr %copy to i64
  ret i64 %word
}

define internal i64 @tsp_process_cwd() {
entry:
  %buf = call ptr @tsp_alloc(i64 4096)
  %res = call ptr @getcwd(ptr %buf, i64 4096)
  %ok = icmp ne ptr %res, null
  %out = select i1 %ok, ptr %res, ptr @.tsp_empty_str
  %word = ptrtoint ptr %out to i64
  ret i64 %word
}

define internal void @tsp_process_exit(i64 %code) {
entry:
  %c = trunc i64 %code to i32
  %flushed = call i32 @fflush(ptr null)
  call void @exit(i32 %c)
  unreachable
}

; ----- Math helpers -----

define internal i64 @tsp_math_abs_int(i64 %v) {
entry:
  %ismin = icmp eq i64 %v, -9223372036854775808
  br i1 %ismin, label %trap, label %ok
trap:
  call void @tsp_trap(ptr @.tsp_trap_abs_overflow_str)
  unreachable
ok:
  %neg = icmp slt i64 %v, 0
  %n = sub i64 0, %v
  %r = select i1 %neg, i64 %n, i64 %v
  ret i64 %r
}

define internal i64 @tsp_math_sign_int(i64 %v) {
entry:
  %gt = icmp sgt i64 %v, 0
  %lt = icmp slt i64 %v, 0
  %p = select i1 %gt, i64 1, i64 0
  %r = select i1 %lt, i64 -1, i64 %p
  ret i64 %r
}

define internal i64 @tsp_math_sign_float(i64 %bits) {
entry:
  %d = bitcast i64 %bits to double
  %pos = fcmp ogt double %d, 0.0
  %neg = fcmp olt double %d, 0.0
  %p1 = select i1 %pos, double 1.0, double %d
  %p2 = select i1 %neg, double -1.0, double %p1
  %r = bitcast double %p2 to i64
  ret i64 %r
}

define internal i64 @tsp_math_round(i64 %bits) {
entry:
  %d = bitcast i64 %bits to double
  %isnan = fcmp uno double %d, %d
  %iszero = fcmp oeq double %d, 0.0
  %abs = call double @fabs(double %d)
  %isinf = fcmp oeq double %abs, 0x7FF0000000000000
  %passthru0 = or i1 %isnan, %iszero
  %passthru = or i1 %passthru0, %isinf
  br i1 %passthru, label %ret_d, label %round
ret_d:
  ret i64 %bits
round:
  %is_neg = fcmp olt double %d, 0.0
  %is_small = fcmp oge double %d, -5.0e-1
  %neg_small = and i1 %is_neg, %is_small
  br i1 %neg_small, label %ret_neg_zero, label %normal
ret_neg_zero:
  ret i64 -9223372036854775808
normal:
  %shifted = fadd double %d, 5.0e-1
  %r = call double @floor(double %shifted)
  %out = bitcast double %r to i64
  ret i64 %out
}

define internal i64 @tsp_math_clamp_int(i64 %v, i64 %lo, i64 %hi) {
entry:
  %bad = icmp sgt i64 %lo, %hi
  br i1 %bad, label %trap, label %ok
trap:
  call void @tsp_trap(ptr @.tsp_trap_clamp_range_str)
  unreachable
ok:
  %lt = icmp slt i64 %v, %lo
  %gt = icmp sgt i64 %v, %hi
  %a = select i1 %lt, i64 %lo, i64 %v
  %b = select i1 %gt, i64 %hi, i64 %a
  ret i64 %b
}

define internal i64 @tsp_math_clamp_float(i64 %vw, i64 %low, i64 %hiw) {
entry:
  %v = bitcast i64 %vw to double
  %lo = bitcast i64 %low to double
  %hi = bitcast i64 %hiw to double
  %bad = fcmp ogt double %lo, %hi
  br i1 %bad, label %trap, label %ok
trap:
  call void @tsp_trap(ptr @.tsp_trap_clamp_range_str)
  unreachable
ok:
  %m = call double @llvm.maximum.f64(double %v, double %lo)
  %c = call double @llvm.minimum.f64(double %m, double %hi)
  %r = bitcast double %c to i64
  ret i64 %r
}

define internal i64 @tsp_math_random_int(i64 %lo, i64 %hi) {
entry:
  %bad = icmp sgt i64 %lo, %hi
  br i1 %bad, label %trap, label %ok
trap:
  call void @tsp_trap(ptr @.tsp_trap_random_range_str)
  unreachable
ok:
  %span0 = sub i64 %hi, %lo
  %span = add i64 %span0, 1
  %full = icmp eq i64 %span, 0
  br i1 %full, label %full_range, label %mod
full_range:
  %r0 = call i64 @tsp_rand_next()
  ret i64 %r0
mod:
  %r = call i64 @tsp_rand_next()
  %rem = urem i64 %r, %span
  %res = add i64 %lo, %rem
  ret i64 %res
}

define internal i64 @tsp_math_sum_precise(ptr %arr) {
entry:
  %len = load i64, ptr %arr
  %cap = add i64 %len, 1
  %bytes = shl i64 %cap, 3
  %buf = call ptr @tsp_alloc(i64 %bytes)
  %count_slot = alloca i64
  store i64 0, ptr %count_slot
  %nan_slot = alloca i1
  store i1 false, ptr %nan_slot
  %pinf_slot = alloca i1
  store i1 false, ptr %pinf_slot
  %ninf_slot = alloca i1
  store i1 false, ptr %ninf_slot
  br label %loop

loop:
  %i = phi i64 [ 0, %entry ], [ %inext, %cont ]
  %done = icmp sge i64 %i, %len
  br i1 %done, label %finish, label %body

body:
  %idx1 = add i64 %i, 1
  %ep = getelementptr inbounds i64, ptr %arr, i64 %idx1
  %xbits = load i64, ptr %ep
  %x = bitcast i64 %xbits to double
  %isnan = fcmp uno double %x, %x
  br i1 %isnan, label %set_nan, label %check_inf

set_nan:
  store i1 true, ptr %nan_slot
  br label %cont

check_inf:
  %ispinf = fcmp oeq double %x, 0x7FF0000000000000
  br i1 %ispinf, label %set_pinf, label %check_ninf

set_pinf:
  store i1 true, ptr %pinf_slot
  br label %cont

check_ninf:
  %isninf = fcmp oeq double %x, 0xFFF0000000000000
  br i1 %isninf, label %set_ninf, label %add

set_ninf:
  store i1 true, ptr %ninf_slot
  br label %cont

add:
  %m = load i64, ptr %count_slot
  br label %add_loop

add_loop:
  %j = phi i64 [ 0, %add ], [ %jnext, %add_loop_cont ]
  %cur = phi double [ %x, %add ], [ %newcur, %add_loop_cont ]
  %outn = phi i64 [ 0, %add ], [ %outnext, %add_loop_cont ]
  %jdone = icmp sge i64 %j, %m
  br i1 %jdone, label %add_done, label %add_body

add_body:
  %p = getelementptr inbounds double, ptr %buf, i64 %j
  %y = load double, ptr %p
  %absx = call double @fabs(double %cur)
  %absy = call double @fabs(double %y)
  %swap = fcmp olt double %absx, %absy
  %xh = select i1 %swap, double %y, double %cur
  %yl = select i1 %swap, double %cur, double %y
  %hi = fadd double %xh, %yl
  %d1 = fsub double %hi, %xh
  %lo = fsub double %yl, %d1
  %lozero = fcmp oeq double %lo, 0.0
  br i1 %lozero, label %add_loop_cont, label %store_lo

store_lo:
  %op = getelementptr inbounds double, ptr %buf, i64 %outn
  store double %lo, ptr %op
  %outn1 = add i64 %outn, 1
  br label %add_loop_cont

add_loop_cont:
  %outnext = phi i64 [ %outn, %add_body ], [ %outn1, %store_lo ]
  %newcur = phi double [ %hi, %add_body ], [ %hi, %store_lo ]
  %jnext = add i64 %j, 1
  br label %add_loop

add_done:
  %dp = getelementptr inbounds double, ptr %buf, i64 %outn
  store double %cur, ptr %dp
  %newn = add i64 %outn, 1
  store i64 %newn, ptr %count_slot
  br label %cont

cont:
  %inext = add i64 %i, 1
  br label %loop

finish:
  %nan = load i1, ptr %nan_slot
  %pinf = load i1, ptr %pinf_slot
  %ninf = load i1, ptr %ninf_slot
  %both = and i1 %pinf, %ninf
  %any_bad = or i1 %nan, %both
  br i1 %any_bad, label %ret_nan, label %check_infs

ret_nan:
  ret i64 9221120237041090560

check_infs:
  br i1 %pinf, label %ret_pinf, label %check_ninf2

ret_pinf:
  ret i64 9218868437227405312

check_ninf2:
  br i1 %ninf, label %ret_ninf, label %sum_partials

ret_ninf:
  ret i64 -4503599627370496

sum_partials:
  %cnt = load i64, ptr %count_slot
  %empty = icmp sle i64 %cnt, 0
  br i1 %empty, label %ret_neg_zero, label %sum_loop_init

ret_neg_zero:
  ret i64 -9223372036854775808

sum_loop_init:
  %p0 = getelementptr inbounds double, ptr %buf, i64 0
  %acc0 = load double, ptr %p0
  br label %sum_loop

sum_loop:
  %k = phi i64 [ 1, %sum_loop_init ], [ %knext, %sum_body ]
  %acc = phi double [ %acc0, %sum_loop_init ], [ %accnext, %sum_body ]
  %kdone = icmp sge i64 %k, %cnt
  br i1 %kdone, label %sum_done, label %sum_body

sum_body:
  %pk = getelementptr inbounds double, ptr %buf, i64 %k
  %vk = load double, ptr %pk
  %accnext = fadd double %acc, %vk
  %knext = add i64 %k, 1
  br label %sum_loop

sum_done:
  %res = bitcast double %acc to i64
  ret i64 %res
}
"#;
