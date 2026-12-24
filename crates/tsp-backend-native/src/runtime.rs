//! Target-independent LLVM IR runtime helpers emitted alongside every native
//! module.
//!
//! All helpers are expressed in portable LLVM IR using opaque pointers (`ptr`)
//! and standard C library declarations (`puts`, `malloc`, `realloc`,
//! `snprintf`, `strcmp`, `strlen`, `fmod`, `pow`, `exit`), so the emitted
//! `.ll` file compiles and links cleanly across architectures and operating
//! systems via `clang` (Linux glibc, macOS libSystem, Windows UCRT).

/// Emits the C library declarations, shared runtime string constants, and
/// target-independent runtime helper definitions, plus the C `main` wrapper
/// that invokes `@tsp_main`.
pub(crate) fn runtime_helpers() -> String {
    let mut out = String::from(RUNTIME_IR);
    out.push_str(crate::runtime_stdlib::stdlib_runtime_ir());
    out.push_str(crate::runtime_stdlib_more::stdlib_more_runtime_ir());
    out.push_str(crate::runtime_collections::stdlib_collections_runtime_ir());
    out.push_str(crate::runtime_iterators::stdlib_iterators_runtime_ir());
    out.push_str(crate::runtime_stdlib_extra::stdlib_extra_runtime_ir());
    out.push_str(crate::runtime_unicode_norm::stdlib_unicode_norm_ir());
    out.push_str(crate::runtime_math::stdlib_math_runtime_ir());
    out.push_str(crate::runtime_timer::timer_runtime_ir());
    out.push_str(&crate::runtime_time::time_runtime_ir());
    out.push_str(crate::runtime_encoding::stdlib_encoding_runtime_ir());
    out.push_str(crate::runtime_encoding::stdlib_json_runtime_ir());
    out
}

const RUNTIME_IR: &str = r#"; External C library and LLVM intrinsic declarations
declare i32 @puts(ptr)
declare ptr @malloc(i64)
declare ptr @realloc(ptr, i64)
declare void @free(ptr)
declare i32 @snprintf(ptr, i64, ptr, ...)
declare i32 @strcmp(ptr, ptr)
declare i64 @strlen(ptr)
declare double @fmod(double, double)
declare double @pow(double, double)
declare void @exit(i32)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg)
declare void @llvm.memset.p0.i64(ptr nocapture writeonly, i8, i64, i1 immarg)
declare {i64, i1} @llvm.sadd.with.overflow.i64(i64, i64)
declare {i64, i1} @llvm.ssub.with.overflow.i64(i64, i64)
declare {i64, i1} @llvm.smul.with.overflow.i64(i64, i64)


; Managed heap allocator (tracked table, clean teardown at process exit)
@.tsp_alloc_table = internal global ptr null
@.tsp_alloc_count = internal global i64 0
@.tsp_alloc_cap = internal global i64 0

; Registry of genuine TSP Array allocations (layout: [len, elem0, ...]).
@.tsp_array_list = internal global ptr null
@.tsp_array_count = internal global i64 0
@.tsp_array_cap = internal global i64 0

define internal i64 @tsp_is_array(i64 %word) {
entry:
  %cnt = load i64, ptr @.tsp_array_count
  %tab = load ptr, ptr @.tsp_array_list
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %inext, %next ]
  %done = icmp sge i64 %i, %cnt
  br i1 %done, label %no, label %check
check:
  %slot = getelementptr inbounds ptr, ptr %tab, i64 %i
  %p = load ptr, ptr %slot
  %pw = ptrtoint ptr %p to i64
  %eq = icmp eq i64 %pw, %word
  br i1 %eq, label %yes, label %next
next:
  %inext = add i64 %i, 1
  br label %loop
yes:
  ret i64 1
no:
  ret i64 0
}

define internal void @tsp_array_register(ptr %p) {
entry:
  %cnt = load i64, ptr @.tsp_array_count
  %cap = load i64, ptr @.tsp_array_cap
  %need_grow = icmp sge i64 %cnt, %cap
  br i1 %need_grow, label %grow, label %store
grow:
  %cap2 = mul i64 %cap, 2
  %newcap = add i64 %cap2, 64
  %oldtab = load ptr, ptr @.tsp_array_list
  %tabbytes = mul i64 %newcap, 8
  %newtab = call ptr @realloc(ptr %oldtab, i64 %tabbytes)
  store ptr %newtab, ptr @.tsp_array_list
  store i64 %newcap, ptr @.tsp_array_cap
  br label %store
store:
  %tab = load ptr, ptr @.tsp_array_list
  %slot = getelementptr inbounds ptr, ptr %tab, i64 %cnt
  store ptr %p, ptr %slot
  %next = add i64 %cnt, 1
  store i64 %next, ptr @.tsp_array_count
  ret void
}

define internal ptr @tsp_array_new(i64 %len) {
entry:
  %words = add i64 %len, 1
  %bytes = shl i64 %words, 3
  %p = call ptr @tsp_alloc(i64 %bytes)
  store i64 %len, ptr %p
  call void @tsp_array_register(ptr %p)
  ret ptr %p
}

define internal ptr @tsp_alloc(i64 %bytes) {
entry:
  %nonpos = icmp sle i64 %bytes, 0
  %sz = select i1 %nonpos, i64 1, i64 %bytes
  %p = call ptr @malloc(i64 %sz)
  %cnt = load i64, ptr @.tsp_alloc_count
  %cap = load i64, ptr @.tsp_alloc_cap
  %need_grow = icmp sge i64 %cnt, %cap
  br i1 %need_grow, label %grow, label %store_entry
grow:
  %cap2 = mul i64 %cap, 2
  %newcap = add i64 %cap2, 64
  %oldtab = load ptr, ptr @.tsp_alloc_table
  %tabbytes = mul i64 %newcap, 8
  %newtab = call ptr @realloc(ptr %oldtab, i64 %tabbytes)
  store ptr %newtab, ptr @.tsp_alloc_table
  store i64 %newcap, ptr @.tsp_alloc_cap
  br label %store_entry
store_entry:
  %tab = load ptr, ptr @.tsp_alloc_table
  %slot = getelementptr inbounds ptr, ptr %tab, i64 %cnt
  store ptr %p, ptr %slot
  %next = add i64 %cnt, 1
  store i64 %next, ptr @.tsp_alloc_count
  ret ptr %p
}

define internal ptr @tsp_realloc(ptr %p, i64 %bytes) {
entry:
  %is_null = icmp eq ptr %p, null
  br i1 %is_null, label %fresh, label %resize
fresh:
  %np0 = call ptr @tsp_alloc(i64 %bytes)
  ret ptr %np0
resize:
  %nonpos = icmp sle i64 %bytes, 0
  %sz = select i1 %nonpos, i64 1, i64 %bytes
  %pw = ptrtoint ptr %p to i64
  %isarr = call i64 @tsp_is_array(i64 %pw)
  %np = call ptr @realloc(ptr %p, i64 %sz)
  %cnt = load i64, ptr @.tsp_alloc_count
  %tab = load ptr, ptr @.tsp_alloc_table
  br label %loop
loop:
  %i = phi i64 [ 0, %resize ], [ %inext, %next ]
  %loop_done = icmp sge i64 %i, %cnt
  br i1 %loop_done, label %finish, label %check
check:
  %slot = getelementptr inbounds ptr, ptr %tab, i64 %i
  %cur = load ptr, ptr %slot
  %eq = icmp eq ptr %cur, %p
  br i1 %eq, label %update, label %next
update:
  store ptr %np, ptr %slot
  br label %finish
finish:
  %wasarr = icmp ne i64 %isarr, 0
  %changed = icmp ne ptr %np, %p
  %updarr = and i1 %wasarr, %changed
  br i1 %updarr, label %re_register, label %done
re_register:
  %acnt = load i64, ptr @.tsp_array_count
  %atab = load ptr, ptr @.tsp_array_list
  br label %arrloop
arrloop:
  %j = phi i64 [ 0, %re_register ], [ %jnext, %arrnext ]
  %adone = icmp sge i64 %j, %acnt
  br i1 %adone, label %done, label %arrcheck
arrcheck:
  %aslot = getelementptr inbounds ptr, ptr %atab, i64 %j
  %acur = load ptr, ptr %aslot
  %aeq = icmp eq ptr %acur, %p
  br i1 %aeq, label %arrupdate, label %arrnext
arrupdate:
  store ptr %np, ptr %aslot
  br label %done
arrnext:
  %jnext = add i64 %j, 1
  br label %arrloop
next:
  %inext = add i64 %i, 1
  br label %loop
done:
  ret ptr %np
}

define internal void @tsp_heap_shutdown() {
entry:
  %tab = load ptr, ptr @.tsp_alloc_table
  %cnt = load i64, ptr @.tsp_alloc_count
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %ni, %cont ]
  %done = icmp sge i64 %i, %cnt
  br i1 %done, label %finish, label %body
body:
  %slot = getelementptr inbounds ptr, ptr %tab, i64 %i
  %p = load ptr, ptr %slot
  call void @free(ptr %p)
  br label %cont
cont:
  %ni = add i64 %i, 1
  br label %loop
finish:
  %tab2 = load ptr, ptr @.tsp_alloc_table
  call void @free(ptr %tab2)
  store ptr null, ptr @.tsp_alloc_table
  store i64 0, ptr @.tsp_alloc_count
  store i64 0, ptr @.tsp_alloc_cap
  %arrtab = load ptr, ptr @.tsp_array_list
  call void @free(ptr %arrtab)
  store ptr null, ptr @.tsp_array_list
  store i64 0, ptr @.tsp_array_count
  store i64 0, ptr @.tsp_array_cap
  ret void
}

; Shared runtime string constants
@.tsp_fmt_lld = private unnamed_addr constant [5 x i8] c"%lld\00"
@.tsp_fmt_g = private unnamed_addr constant [6 x i8] c"%.15g\00"
@.tsp_empty_str = private unnamed_addr constant [1 x i8] c"\00"
@.tsp_comma_str = private unnamed_addr constant [2 x i8] c",\00"
@.tsp_null_parens_str = private unnamed_addr constant [7 x i8] c"(null)\00"
@.tsp_null_str = private unnamed_addr constant [5 x i8] c"null\00"
@.tsp_undefined_str = private unnamed_addr constant [10 x i8] c"undefined\00"
@.tsp_true_str = private unnamed_addr constant [5 x i8] c"true\00"
@.tsp_false_str = private unnamed_addr constant [6 x i8] c"false\00"
@.tsp_space_str = private unnamed_addr constant [2 x i8] c" \00"
@.tsp_trap_oob_str = private unnamed_addr constant [26 x i8] c"Trap: index out of bounds\00"
@.tsp_trap_null_str = private unnamed_addr constant [29 x i8] c"Trap: null index/dereference\00"
@.tsp_trap_div0_str = private unnamed_addr constant [23 x i8] c"Trap: division by zero\00"
@.tsp_trap_overflow_str = private unnamed_addr constant [23 x i8] c"Trap: integer overflow\00"
@.tsp_trap_conversion_str = private unnamed_addr constant [38 x i8] c"Trap: integer conversion out of range\00"
@.tsp_trap_radix_str = private unnamed_addr constant [20 x i8] c"Trap: invalid radix\00"
@.tsp_invalid_int_str = private unnamed_addr constant [28 x i8] c"Trap: invalid integer parse\00"
@.tsp_invalid_float_str = private unnamed_addr constant [26 x i8] c"Trap: invalid float parse\00"
@.tsp_invalid_regexp_str = private unnamed_addr constant [27 x i8] c"Trap: invalid RegExp parse\00"
@.tsp_trap_cast_str = private unnamed_addr constant [18 x i8] c"Trap: failed cast\00"
@.tsp_trap_generator_str = private unnamed_addr constant [27 x i8] c"Trap: generator reentrancy\00"
@.tsp_trap_empty_reduce_str = private unnamed_addr constant [32 x i8] c"Trap: reduce of empty container\00"
@.tsp_trap_negative_limit_str = private unnamed_addr constant [30 x i8] c"Trap: negative iterator limit\00"
@.tsp_trap_negative_depth_str = private unnamed_addr constant [29 x i8] c"Trap: negative flatten depth\00"
@.tsp_trap_unordered_str = private unnamed_addr constant [31 x i8] c"Trap: unordered compare result\00"
@.tsp_trap_set_like_size_str = private unnamed_addr constant [40 x i8] c"Trap: set-like size must be nonnegative\00"
@.tsp_trap_negative_timeout_str = private unnamed_addr constant [23 x i8] c"Trap: negative timeout\00"
@.tsp_trap_promise_self_str = private unnamed_addr constant [30 x i8] c"Trap: promise self-resolution\00"
@.tsp_timeout_err_str = private unnamed_addr constant [41 x i8] c"The operation was aborted due to timeout\00"
@.tsp_all_rejected_str = private unnamed_addr constant [27 x i8] c"All promises were rejected\00"

define internal void @tsp_trap(ptr %msg) {
entry:
  %is_null = icmp eq ptr %msg, null
  %safe = select i1 %is_null, ptr @.tsp_trap_oob_str, ptr %msg
  call i32 @puts(ptr %safe)
  call void @exit(i32 1)
  unreachable
}

define internal void @tsp_generator_trap_reentrant() {
entry:
  call void @tsp_trap(ptr @.tsp_trap_generator_str)
  unreachable
}

define internal i64 @tsp_strlen(ptr %s) {
entry:
  %is_null = icmp eq ptr %s, null
  br i1 %is_null, label %ret_zero, label %measure
ret_zero:
  ret i64 0
measure:
  %len = call i64 @tsp_string_utf16_length(ptr %s)
  ret i64 %len
}

define internal ptr @tsp_string_concat(ptr %a, ptr %b) {
entry:
  %a_null = icmp eq ptr %a, null
  %a_safe = select i1 %a_null, ptr @.tsp_empty_str, ptr %a
  %b_null = icmp eq ptr %b, null
  %b_safe = select i1 %b_null, ptr @.tsp_empty_str, ptr %b
  %len_a = call i64 @strlen(ptr %a_safe)
  %len_b = call i64 @strlen(ptr %b_safe)
  %sum = add i64 %len_a, %len_b
  %total = add i64 %sum, 1
  %buf = call ptr @tsp_alloc(i64 %total)
  call void @llvm.memcpy.p0.p0.i64(ptr %buf, ptr %a_safe, i64 %len_a, i1 false)
  %dst_b = getelementptr inbounds i8, ptr %buf, i64 %len_a
  %len_b_nul = add i64 %len_b, 1
  call void @llvm.memcpy.p0.p0.i64(ptr %dst_b, ptr %b_safe, i64 %len_b_nul, i1 false)
  ret ptr %buf
}

define internal ptr @tsp_int_to_string_heap(i64 %val) {
entry:
  %buf = call ptr @tsp_alloc(i64 32)
  call i32 (ptr, i64, ptr, ...) @snprintf(ptr %buf, i64 32, ptr @.tsp_fmt_lld, i64 %val)
  ret ptr %buf
}

define internal ptr @tsp_float_to_string_heap(double %val) {
entry:
  %buf = call ptr @tsp_alloc(i64 32)
  call i32 (ptr, i64, ptr, ...) @snprintf(ptr %buf, i64 32, ptr @.tsp_fmt_g, double %val)
  ret ptr %buf
}

define internal i64 @tsp_int_add_checked(i64 %a, i64 %b) {
entry:
  %pair = call {i64, i1} @llvm.sadd.with.overflow.i64(i64 %a, i64 %b)
  %bad = extractvalue {i64, i1} %pair, 1
  br i1 %bad, label %trap, label %ok
trap:
  call void @tsp_trap(ptr @.tsp_trap_overflow_str)
  unreachable
ok:
  %value = extractvalue {i64, i1} %pair, 0
  ret i64 %value
}

define internal i64 @tsp_int_sub_checked(i64 %a, i64 %b) {
entry:
  %pair = call {i64, i1} @llvm.ssub.with.overflow.i64(i64 %a, i64 %b)
  %bad = extractvalue {i64, i1} %pair, 1
  br i1 %bad, label %trap, label %ok
trap:
  call void @tsp_trap(ptr @.tsp_trap_overflow_str)
  unreachable
ok:
  %value = extractvalue {i64, i1} %pair, 0
  ret i64 %value
}

define internal i64 @tsp_int_mul_checked(i64 %a, i64 %b) {
entry:
  %pair = call {i64, i1} @llvm.smul.with.overflow.i64(i64 %a, i64 %b)
  %bad = extractvalue {i64, i1} %pair, 1
  br i1 %bad, label %trap, label %ok
trap:
  call void @tsp_trap(ptr @.tsp_trap_overflow_str)
  unreachable
ok:
  %value = extractvalue {i64, i1} %pair, 0
  ret i64 %value
}

define internal i64 @tsp_int_neg_checked(i64 %value) {
entry:
  %bad = icmp eq i64 %value, -9223372036854775808
  br i1 %bad, label %trap, label %ok
trap:
  call void @tsp_trap(ptr @.tsp_trap_overflow_str)
  unreachable
ok:
  %result = sub i64 0, %value
  ret i64 %result
}

define internal i64 @tsp_int_div_checked(i64 %a, i64 %b) {
entry:
  %zero = icmp eq i64 %b, 0
  %min = icmp eq i64 %a, -9223372036854775808
  %minus_one = icmp eq i64 %b, -1
  %overflow = and i1 %min, %minus_one
  %bad = or i1 %zero, %overflow
  br i1 %bad, label %trap, label %ok
trap:
  %message = select i1 %zero, ptr @.tsp_trap_div0_str, ptr @.tsp_trap_overflow_str
  call void @tsp_trap(ptr %message)
  unreachable
ok:
  %result = sdiv i64 %a, %b
  ret i64 %result
}

define internal i64 @tsp_int_rem_checked(i64 %a, i64 %b) {
entry:
  %zero = icmp eq i64 %b, 0
  %min = icmp eq i64 %a, -9223372036854775808
  %minus_one = icmp eq i64 %b, -1
  %overflow = and i1 %min, %minus_one
  %bad = or i1 %zero, %overflow
  br i1 %bad, label %trap, label %ok
trap:
  %message = select i1 %zero, ptr @.tsp_trap_div0_str, ptr @.tsp_trap_overflow_str
  call void @tsp_trap(ptr %message)
  unreachable
ok:
  %result = srem i64 %a, %b
  ret i64 %result
}

define internal i64 @tsp_int_pow_checked(i64 %base, i64 %exp) {
entry:
  %negative = icmp slt i64 %exp, 0
  br i1 %negative, label %trap, label %head
trap:
  call void @tsp_trap(ptr @.tsp_trap_overflow_str)
  unreachable
head:
  %acc = phi i64 [ 1, %entry ], [ %next_acc, %head_step ]
  %current = phi i64 [ %base, %entry ], [ %base_for_next, %head_step ]
  %remaining = phi i64 [ %exp, %entry ], [ %next_exp, %head_step ]
  %done = icmp eq i64 %remaining, 0
  br i1 %done, label %return, label %step
step:
  %bit = and i64 %remaining, 1
  %odd = icmp ne i64 %bit, 0
  br i1 %odd, label %multiply_acc, label %keep_acc
multiply_acc:
  %multiplied = call i64 @tsp_int_mul_checked(i64 %acc, i64 %current)
  br label %square_check
keep_acc:
  br label %square_check
square_check:
  %step_acc = phi i64 [ %multiplied, %multiply_acc ], [ %acc, %keep_acc ]
  %next_exp = lshr i64 %remaining, 1
  %has_next = icmp ne i64 %next_exp, 0
  br i1 %has_next, label %square_base, label %no_square
square_base:
  %next_base = call i64 @tsp_int_mul_checked(i64 %current, i64 %current)
  br label %head_step
no_square:
  br label %head_step
head_step:
  %base_for_next = phi i64 [ %next_base, %square_base ], [ %current, %no_square ]
  %next_acc = phi i64 [ %step_acc, %square_base ], [ %step_acc, %no_square ]
  br label %head
return:
  ret i64 %acc
}

define internal i64 @tsp_int_cast_checked(i64 %value, i64 %min, i64 %max) {
entry:
  %below = icmp slt i64 %value, %min
  %above = icmp sgt i64 %value, %max
  %bad = or i1 %below, %above
  br i1 %bad, label %trap, label %ok
trap:
  call void @tsp_trap(ptr @.tsp_trap_conversion_str)
  unreachable
ok:
  ret i64 %value
}

define internal ptr @tsp_array_push(ptr %arr, i64 %val) {
entry:
  %old_len = load i64, ptr %arr
  %new_len = add i64 %old_len, 1
  store i64 %new_len, ptr %arr
  %words = add i64 %new_len, 1
  %bytes = shl i64 %words, 3
  %grown = call ptr @tsp_realloc(ptr %arr, i64 %bytes)
  %slot = getelementptr inbounds i64, ptr %grown, i64 %new_len
  store i64 %val, ptr %slot
  ret ptr %grown
}

define internal i64 @tsp_array_length(ptr %arr) {
entry:
  %is_null = icmp eq ptr %arr, null
  br i1 %is_null, label %ret_zero, label %read_len
ret_zero:
  ret i64 0
read_len:
  %len = load i64, ptr %arr
  ret i64 %len
}

define internal i64 @tsp_array_index(ptr %arr, i64 %idx) {
entry:
  %is_null = icmp eq ptr %arr, null
  br i1 %is_null, label %trap_null, label %check_bounds
check_bounds:
  %len = load i64, ptr %arr
  %neg = icmp slt i64 %idx, 0
  %ge_len = icmp sge i64 %idx, %len
  %oob = or i1 %neg, %ge_len
  br i1 %oob, label %trap_oob, label %in_bounds
in_bounds:
  %offset = add i64 %idx, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %offset
  %val = load i64, ptr %slot
  ret i64 %val
trap_oob:
  call void @tsp_trap(ptr @.tsp_trap_oob_str)
  unreachable
trap_null:
  call void @tsp_trap(ptr @.tsp_trap_null_str)
  unreachable
}

define internal i64 @tsp_array_get_or_zero(ptr %arr, i64 %idx) {
entry:
  %is_null = icmp eq ptr %arr, null
  br i1 %is_null, label %ret_zero, label %check_bounds
check_bounds:
  %len = load i64, ptr %arr
  %neg = icmp slt i64 %idx, 0
  %ge_len = icmp sge i64 %idx, %len
  %oob = or i1 %neg, %ge_len
  br i1 %oob, label %ret_zero, label %in_bounds
in_bounds:
  %offset = add i64 %idx, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %offset
  %val = load i64, ptr %slot
  ret i64 %val
ret_zero:
  ret i64 0
}

define internal ptr @tsp_string_to_array(ptr %s) {
entry:
  %arr_value = call ptr @tsp_array_empty()
  %arr = alloca ptr
  store ptr %arr_value, ptr %arr
  %idx = alloca i64
  store i64 0, ptr %idx
  br label %loop
loop:
  %i = load i64, ptr %idx
  %len = call i64 @tsp_strlen(ptr %s)
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %value_ptr = call ptr @tsp_string_code_point_string_at(ptr %s, i64 %i)
  %value = ptrtoint ptr %value_ptr to i64
  %current_arr = load ptr, ptr %arr
  %next_arr = call ptr @tsp_array_push(ptr %current_arr, i64 %value)
  store ptr %next_arr, ptr %arr
  %step = call i64 @tsp_string_code_point_step(ptr %s, i64 %i)
  %next_i = add i64 %i, %step
  store i64 %next_i, ptr %idx
  br label %loop
done:
  %result = load ptr, ptr %arr
  ret ptr %result
}

define internal void @tsp_array_set(ptr %arr, i64 %idx, i64 %val) {
entry:
  %is_null = icmp eq ptr %arr, null
  br i1 %is_null, label %trap_null, label %check_bounds
check_bounds:
  %len = load i64, ptr %arr
  %neg = icmp slt i64 %idx, 0
  %ge_len = icmp sge i64 %idx, %len
  %oob = or i1 %neg, %ge_len
  br i1 %oob, label %trap_oob, label %in_bounds
in_bounds:
  %offset = add i64 %idx, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %offset
  store i64 %val, ptr %slot
  ret void
trap_oob:
  call void @tsp_trap(ptr @.tsp_trap_oob_str)
  unreachable
trap_null:
  call void @tsp_trap(ptr @.tsp_trap_null_str)
  unreachable
}

define internal ptr @tsp_array_slice(ptr %arr, i64 %start, i64 %count) {
entry:
  %is_null = icmp eq ptr %arr, null
  br i1 %is_null, label %alloc_empty, label %compute
alloc_empty:
  %empty = call ptr @tsp_array_new(i64 0)
  ret ptr %empty
compute:
  %len = load i64, ptr %arr
  %start_neg = icmp slt i64 %start, 0
  %start_nonneg = select i1 %start_neg, i64 0, i64 %start
  %start_gt_len = icmp sgt i64 %start_nonneg, %len
  %clamped_start = select i1 %start_gt_len, i64 %len, i64 %start_nonneg
  %avail = sub i64 %len, %clamped_start
  %count_neg = icmp slt i64 %count, 0
  %count_nonneg = select i1 %count_neg, i64 0, i64 %count
  %count_gt_avail = icmp sgt i64 %count_nonneg, %avail
  %copy_count = select i1 %count_gt_avail, i64 %avail, i64 %count_nonneg
  %words = add i64 %copy_count, 1
  %bytes = shl i64 %words, 3
  %dst = call ptr @tsp_array_new(i64 %copy_count)
  %has_elems = icmp sgt i64 %copy_count, 0
  br i1 %has_elems, label %do_copy, label %done
do_copy:
  %src_off = add i64 %clamped_start, 1
  %src_ptr = getelementptr inbounds i64, ptr %arr, i64 %src_off
  %dst_ptr = getelementptr inbounds i64, ptr %dst, i64 1
  %copy_bytes = shl i64 %copy_count, 3
  call void @llvm.memcpy.p0.p0.i64(ptr %dst_ptr, ptr %src_ptr, i64 %copy_bytes, i1 false)
  br label %done
done:
  ret ptr %dst
}

define internal ptr @tsp_string_char_at(ptr %s, i64 %idx) {
entry:
  %is_null = icmp eq ptr %s, null
  %neg = icmp slt i64 %idx, 0
  %bad = or i1 %is_null, %neg
  br i1 %bad, label %ret_empty, label %check_len
check_len:
  %len = call i64 @tsp_string_utf16_length(ptr %s)
  %oob = icmp sge i64 %idx, %len
  br i1 %oob, label %ret_empty, label %extract
extract:
  %buf = call ptr @tsp_string_code_unit_string(ptr %s, i64 %idx)
  ret ptr %buf
ret_empty:
  ret ptr @.tsp_empty_str
}

define internal ptr @tsp_string_index(ptr %s, i64 %idx) {
entry:
  %is_null = icmp eq ptr %s, null
  br i1 %is_null, label %trap_null, label %check_bounds
check_bounds:
  %neg = icmp slt i64 %idx, 0
  br i1 %neg, label %trap_oob, label %check_len
check_len:
  %len = call i64 @tsp_string_utf16_length(ptr %s)
  %oob = icmp sge i64 %idx, %len
  br i1 %oob, label %trap_oob, label %extract
extract:
  %buf = call ptr @tsp_string_code_unit_string(ptr %s, i64 %idx)
  ret ptr %buf
trap_oob:
  call void @tsp_trap(ptr @.tsp_trap_oob_str)
  unreachable
trap_null:
  call void @tsp_trap(ptr @.tsp_trap_null_str)
  unreachable
}

define internal i64 @tsp_pow(i64 %base, i64 %exp) {
entry:
  %neg = icmp slt i64 %exp, 0
  br i1 %neg, label %ret_zero, label %loop_head
ret_zero:
  ret i64 0
loop_head:
  %acc = phi i64 [ 1, %entry ], [ %acc_next, %loop_step ]
  %b = phi i64 [ %base, %entry ], [ %b_next, %loop_step ]
  %e = phi i64 [ %exp, %entry ], [ %e_next, %loop_step ]
  %done = icmp eq i64 %e, 0
  br i1 %done, label %ret_acc, label %loop_step
loop_step:
  %bit = and i64 %e, 1
  %is_odd = icmp ne i64 %bit, 0
  %acc_mul = mul i64 %acc, %b
  %acc_next = select i1 %is_odd, i64 %acc_mul, i64 %acc
  %e_next = lshr i64 %e, 1
  %b_next = mul i64 %b, %b
  br label %loop_head
ret_acc:
  ret i64 %acc
}

define internal ptr @tsp_array_empty() {
entry:
  %arr = call ptr @tsp_array_new(i64 0)
  ret ptr %arr
}

define internal ptr @tsp_array_append_all(ptr %dst, ptr %src) {
entry:
  %src_null = icmp eq ptr %src, null
  br i1 %src_null, label %done, label %copy
copy:
  %dst_len = load i64, ptr %dst
  %src_len = load i64, ptr %src
  %has_src = icmp sgt i64 %src_len, 0
  br i1 %has_src, label %grow, label %done
grow:
  %new_len = add i64 %dst_len, %src_len
  store i64 %new_len, ptr %dst
  %words = add i64 %new_len, 1
  %bytes = shl i64 %words, 3
  %grown = call ptr @tsp_realloc(ptr %dst, i64 %bytes)
  %dst_off = add i64 %dst_len, 1
  %dst_ptr = getelementptr inbounds i64, ptr %grown, i64 %dst_off
  %src_ptr = getelementptr inbounds i64, ptr %src, i64 1
  %copy_bytes = shl i64 %src_len, 3
  call void @llvm.memcpy.p0.p0.i64(ptr %dst_ptr, ptr %src_ptr, i64 %copy_bytes, i1 false)
  ret ptr %grown
done:
  ret ptr %dst
}

define internal ptr @tsp_array_from_argv(i64 %argc, ptr %argv, i64 %start) {
entry:
  %rem = sub i64 %argc, %start
  %pos = icmp sgt i64 %rem, 0
  %count = select i1 %pos, i64 %rem, i64 0
  %words = add i64 %count, 1
  %bytes = shl i64 %words, 3
  %arr = call ptr @tsp_array_new(i64 %count)
  %has_elems = icmp sgt i64 %count, 0
  br i1 %has_elems, label %do_copy, label %done
do_copy:
  %src_ptr = getelementptr inbounds i64, ptr %argv, i64 %start
  %dst_ptr = getelementptr inbounds i64, ptr %arr, i64 1
  %copy_bytes = shl i64 %count, 3
  call void @llvm.memcpy.p0.p0.i64(ptr %dst_ptr, ptr %src_ptr, i64 %copy_bytes, i1 false)
  br label %done
done:
  ret ptr %arr
}

define internal i64 @tsp_argv_get(i64 %argc, ptr %argv, i64 %index) {
entry:
  %in_range = icmp slt i64 %index, %argc
  br i1 %in_range, label %read, label %zero
read:
  %slot = getelementptr inbounds i64, ptr %argv, i64 %index
  %val = load i64, ptr %slot
  ret i64 %val
zero:
  ret i64 0
}

define internal i64 @tsp_is_nan(i64 %bits) {
entry:
  %d = bitcast i64 %bits to double
  %u = fcmp uno double %d, %d
  %res = zext i1 %u to i64
  ret i64 %res
}

define internal i64 @tsp_is_pos_inf(i64 %bits) {
entry:
  %is_inf = icmp eq i64 %bits, 9218868437227405312
  %res = zext i1 %is_inf to i64
  ret i64 %res
}

define internal i64 @tsp_is_neg_inf(i64 %bits) {
entry:
  %is_inf = icmp eq i64 %bits, -4503599627370496
  %res = zext i1 %is_inf to i64
  ret i64 %res
}

define internal i64 @tsp_is_inf(i64 %bits) {
entry:
  %abs_bits = and i64 %bits, 9223372036854775807
  %is_inf = icmp eq i64 %abs_bits, 9218868437227405312
  %res = zext i1 %is_inf to i64
  ret i64 %res
}

define internal i64 @tsp_tagged_from_array(i64 %tag, i64 %arr_word) {
entry:
  %arr = inttoptr i64 %arr_word to ptr
  %len = call i64 @tsp_array_length(ptr %arr)
  %words = add i64 %len, 1
  %bytes = shl i64 %words, 3
  %obj = call ptr @tsp_alloc(i64 %bytes)
  store i64 %tag, ptr %obj
  %has_elems = icmp sgt i64 %len, 0
  br i1 %has_elems, label %copy, label %done
copy:
  %src = getelementptr inbounds i64, ptr %arr, i64 1
  %dst = getelementptr inbounds i64, ptr %obj, i64 1
  %copy_bytes = shl i64 %len, 3
  call void @llvm.memcpy.p0.p0.i64(ptr %dst, ptr %src, i64 %copy_bytes, i1 false)
  br label %done
done:
  %res = ptrtoint ptr %obj to i64
  ret i64 %res
}

define internal ptr @tsp_array_to_string(ptr %arr) {
entry:
  %result = call ptr @tsp_array_join(ptr %arr, ptr @.tsp_comma_str)
  ret ptr %result
}

@.tsp_rejected_flag = internal global i64 0
@.tsp_rejected_val = internal global i64 0
@.tsp_mt_head = internal global ptr null
@.tsp_mt_tail = internal global ptr null
@.tsp_promise_list = internal global ptr null
@.tsp_promise_count = internal global i64 0
@.tsp_promise_cap = internal global i64 0
@.tsp_timer_head = internal global ptr null
@.tsp_timer_next = internal global i64 1
@.tsp_clock = internal global i64 0
@.tsp_trap_aborted_str = private unnamed_addr constant [14 x i8] c"Trap: aborted\00"

define internal i64 @tsp_promise_alloc(i64 %state, i64 %value) {
entry:
  %p = call ptr @tsp_alloc(i64 32)
  store i64 %state, ptr %p
  %vslot = getelementptr inbounds i64, ptr %p, i64 1
  store i64 %value, ptr %vslot
  %hslot = getelementptr inbounds i64, ptr %p, i64 2
  store ptr null, ptr %hslot
  %tslot = getelementptr inbounds i64, ptr %p, i64 3
  store ptr null, ptr %tslot
  %cnt = load i64, ptr @.tsp_promise_count
  %cap = load i64, ptr @.tsp_promise_cap
  %grow = icmp sge i64 %cnt, %cap
  br i1 %grow, label %growbb, label %store
growbb:
  %cap2 = mul i64 %cap, 2
  %newcap = add i64 %cap2, 64
  %oldtab = load ptr, ptr @.tsp_promise_list
  %bytes = mul i64 %newcap, 8
  %newtab = call ptr @tsp_realloc(ptr %oldtab, i64 %bytes)
  store ptr %newtab, ptr @.tsp_promise_list
  store i64 %newcap, ptr @.tsp_promise_cap
  br label %store
store:
  %tab = load ptr, ptr @.tsp_promise_list
  %slot = getelementptr inbounds ptr, ptr %tab, i64 %cnt
  store ptr %p, ptr %slot
  %next = add i64 %cnt, 1
  store i64 %next, ptr @.tsp_promise_count
  %res = ptrtoint ptr %p to i64
  ret i64 %res
}

define internal i64 @tsp_is_promise(i64 %word) {
entry:
  %is_zero = icmp eq i64 %word, 0
  br i1 %is_zero, label %ret_false, label %scan
scan:
  %cnt = load i64, ptr @.tsp_promise_count
  %tab = load ptr, ptr @.tsp_promise_list
  br label %loop
loop:
  %i = phi i64 [ 0, %scan ], [ %inext, %next ]
  %done = icmp sge i64 %i, %cnt
  br i1 %done, label %ret_false, label %check
check:
  %slot = getelementptr inbounds ptr, ptr %tab, i64 %i
  %p = load ptr, ptr %slot
  %wordi = ptrtoint ptr %p to i64
  %eq = icmp eq i64 %wordi, %word
  br i1 %eq, label %ret_true, label %next
next:
  %inext = add i64 %i, 1
  br label %loop
ret_true:
  ret i64 1
ret_false:
  ret i64 0
}

define internal i64 @tsp_promise_resolve(i64 %val) {
entry:
  %isp = call i64 @tsp_is_promise(i64 %val)
  %is_yes = icmp ne i64 %isp, 0
  br i1 %is_yes, label %ret_input, label %make
ret_input:
  ret i64 %val
make:
  %p = call i64 @tsp_promise_alloc(i64 1, i64 %val)
  ret i64 %p
}

define internal i64 @tsp_promise_reject(i64 %err) {
entry:
  %p = call i64 @tsp_promise_alloc(i64 2, i64 %err)
  ret i64 %p
}

define internal void @tsp_enqueue_microtask(ptr %rec) {
entry:
  store ptr null, ptr %rec
  %tail = load ptr, ptr @.tsp_mt_tail
  %empty = icmp eq ptr %tail, null
  br i1 %empty, label %first, label %append
first:
  store ptr %rec, ptr @.tsp_mt_head
  store ptr %rec, ptr @.tsp_mt_tail
  ret void
append:
  store ptr %rec, ptr %tail
  store ptr %rec, ptr @.tsp_mt_tail
  ret void
}

define internal void @tsp_attach_reaction(i64 %p_word, ptr %rec) {
entry:
  %p = inttoptr i64 %p_word to ptr
  %state = load i64, ptr %p
  %pending = icmp eq i64 %state, 0
  br i1 %pending, label %attach_list, label %enqueue
attach_list:
  %hslot = getelementptr inbounds i64, ptr %p, i64 2
  %head = load ptr, ptr %hslot
  %tslot = getelementptr inbounds i64, ptr %p, i64 3
  %tail = load ptr, ptr %tslot
  %was_empty = icmp eq ptr %head, null
  br i1 %was_empty, label %set_head, label %append
set_head:
  store ptr %rec, ptr %hslot
  store ptr %rec, ptr %tslot
  br label %done
append:
  %tail_next = getelementptr inbounds i64, ptr %tail, i64 0
  store ptr %rec, ptr %tail_next
  store ptr %rec, ptr %tslot
  br label %done
enqueue:
  call void @tsp_enqueue_microtask(ptr %rec)
  br label %done
done:
  ret void
}

define internal void @tsp_deliver(i64 %p_word) {
entry:
  %p = inttoptr i64 %p_word to ptr
  %hslot = getelementptr inbounds i64, ptr %p, i64 2
  %head = load ptr, ptr %hslot
  %isnull = icmp eq ptr %head, null
  br i1 %isnull, label %done, label %start
start:
  store ptr null, ptr %hslot
  %tslot = getelementptr inbounds i64, ptr %p, i64 3
  store ptr null, ptr %tslot
  br label %loop
loop:
  %cur = phi ptr [ %head, %start ], [ %nextp, %advance ]
  %isend = icmp eq ptr %cur, null
  br i1 %isend, label %done, label %body
body:
  %nslot = getelementptr inbounds i64, ptr %cur, i64 0
  %nextp = load ptr, ptr %nslot
  call void @tsp_enqueue_microtask(ptr %cur)
  br label %advance
advance:
  br label %loop
done:
  ret void
}

define internal void @tsp_settle_resolve(i64 %p_word, i64 %val) {
entry:
  %is_zero = icmp eq i64 %p_word, 0
  br i1 %is_zero, label %done, label %check
check:
  %p = inttoptr i64 %p_word to ptr
  %state = load i64, ptr %p
  %pending = icmp eq i64 %state, 0
  br i1 %pending, label %adopt_check, label %done
adopt_check:
  %same = icmp eq i64 %val, %p_word
  br i1 %same, label %self_trap, label %isp_check
self_trap:
  call void @tsp_trap(ptr @.tsp_trap_promise_self_str)
  unreachable
isp_check:
  %isp = call i64 @tsp_is_promise(i64 %val)
  %is_prom = icmp ne i64 %isp, 0
  br i1 %is_prom, label %target, label %fulfill
target:
  %t = inttoptr i64 %val to ptr
  %tstate = load i64, ptr %t
  %tpending = icmp eq i64 %tstate, 0
  br i1 %tpending, label %wait_target, label %tcheck
wait_target:
  %rec = call ptr @tsp_alloc(i64 64)
  store ptr null, ptr %rec
  %r_onf = getelementptr inbounds i64, ptr %rec, i64 1
  store i64 0, ptr %r_onf
  %r_onr = getelementptr inbounds i64, ptr %rec, i64 2
  store i64 0, ptr %r_onr
  %r_child = getelementptr inbounds i64, ptr %rec, i64 3
  store i64 %p_word, ptr %r_child
  %r_p = getelementptr inbounds i64, ptr %rec, i64 4
  store i64 %val, ptr %r_p
  %r_kind = getelementptr inbounds i64, ptr %rec, i64 5
  store i64 3, ptr %r_kind
  call void @tsp_attach_reaction(i64 %val, ptr %rec)
  br label %done
tcheck:
  %tval_slot = getelementptr inbounds i64, ptr %t, i64 1
  %tval = load i64, ptr %tval_slot
  %trej = icmp eq i64 %tstate, 2
  br i1 %trej, label %t_reject, label %t_fulfill
t_reject:
  call void @tsp_settle_reject(i64 %p_word, i64 %tval)
  br label %done
t_fulfill:
  call void @tsp_settle_resolve(i64 %p_word, i64 %tval)
  br label %done
fulfill:
  store i64 1, ptr %p
  %vslot = getelementptr inbounds i64, ptr %p, i64 1
  store i64 %val, ptr %vslot
  call void @tsp_deliver(i64 %p_word)
  br label %done
done:
  ret void
}

define internal void @tsp_settle_reject(i64 %p_word, i64 %reason) {
entry:
  %is_zero = icmp eq i64 %p_word, 0
  br i1 %is_zero, label %done, label %check
check:
  %p = inttoptr i64 %p_word to ptr
  %state = load i64, ptr %p
  %pending = icmp eq i64 %state, 0
  br i1 %pending, label %reject, label %done
reject:
  store i64 2, ptr %p
  %vslot = getelementptr inbounds i64, ptr %p, i64 1
  store i64 %reason, ptr %vslot
  call void @tsp_deliver(i64 %p_word)
  br label %done
done:
  ret void
}

define internal i64 @tsp_call_handler(i64 %clos_word, i64 %argc, ptr %argv) {
entry:
  %is_zero = icmp eq i64 %clos_word, 0
  br i1 %is_zero, label %ret_zero, label %call
call:
  %clos = inttoptr i64 %clos_word to ptr
  %thunk = load ptr, ptr %clos
  %res = call i64 %thunk(ptr %clos, i64 %argc, ptr %argv)
  ret i64 %res
ret_zero:
  ret i64 0
}

define internal i64 @tsp_await_unwrap(i64 %p_word) {
entry:
  %isp = call i64 @tsp_is_promise(i64 %p_word)
  %is_prom = icmp ne i64 %isp, 0
  br i1 %is_prom, label %wait, label %plain
plain:
  call i64 @tsp_drain_microtasks()
  ret i64 %p_word
wait:
  %p = inttoptr i64 %p_word to ptr
  br label %loop
loop:
  %state = load i64, ptr %p
  %settled = icmp ne i64 %state, 0
  br i1 %settled, label %finish, label %step
step:
  %did = call i64 @tsp_event_loop_step()
  %worked = icmp ne i64 %did, 0
  br i1 %worked, label %loop, label %finish
finish:
  %fstate = load i64, ptr %p
  %vslot = getelementptr inbounds i64, ptr %p, i64 1
  %val = load i64, ptr %vslot
  %is_rej = icmp eq i64 %fstate, 2
  br i1 %is_rej, label %rejected, label %fulfilled
rejected:
  store i64 1, ptr @.tsp_rejected_flag
  store i64 %val, ptr @.tsp_rejected_val
  ret i64 0
fulfilled:
  call i64 @tsp_drain_microtasks()
  %is_pend = icmp eq i64 %fstate, 0
  %out = select i1 %is_pend, i64 0, i64 %val
  ret i64 %out
}

define internal i64 @tsp_promise_resolve_cb(ptr %env, i64 %argc, ptr %argv) {
entry:
  %pslot = getelementptr inbounds i64, ptr %env, i64 2
  %pword = load i64, ptr %pslot
  %val = call i64 @tsp_argv_get(i64 %argc, ptr %argv, i64 0)
  call void @tsp_settle_resolve(i64 %pword, i64 %val)
  ret i64 0
}

define internal i64 @tsp_promise_reject_cb(ptr %env, i64 %argc, ptr %argv) {
entry:
  %pslot = getelementptr inbounds i64, ptr %env, i64 2
  %pword = load i64, ptr %pslot
  %val = call i64 @tsp_argv_get(i64 %argc, ptr %argv, i64 0)
  call void @tsp_settle_reject(i64 %pword, i64 %val)
  ret i64 0
}

define internal i64 @tsp_promise_new(i64 %exec_word) {
entry:
  %pword = call i64 @tsp_promise_alloc(i64 0, i64 0)
  %res_clos = call ptr @tsp_alloc(i64 24)
  store ptr @tsp_promise_resolve_cb, ptr %res_clos
  %res_c1 = getelementptr inbounds i64, ptr %res_clos, i64 1
  store i64 1, ptr %res_c1
  %res_c2 = getelementptr inbounds i64, ptr %res_clos, i64 2
  store i64 %pword, ptr %res_c2
  %res_word = ptrtoint ptr %res_clos to i64
  %rej_clos = call ptr @tsp_alloc(i64 24)
  store ptr @tsp_promise_reject_cb, ptr %rej_clos
  %rej_c1 = getelementptr inbounds i64, ptr %rej_clos, i64 1
  store i64 1, ptr %rej_c1
  %rej_c2 = getelementptr inbounds i64, ptr %rej_clos, i64 2
  store i64 %pword, ptr %rej_c2
  %rej_word = ptrtoint ptr %rej_clos to i64
  %argv = alloca [2 x i64]
  %a0 = getelementptr inbounds i64, ptr %argv, i64 0
  store i64 %res_word, ptr %a0
  %a1 = getelementptr inbounds i64, ptr %argv, i64 1
  store i64 %rej_word, ptr %a1
  call i64 @tsp_call_handler(i64 %exec_word, i64 2, ptr %argv)
  ret i64 %pword
}

define internal void @tsp_run_reaction(ptr %rec) {
entry:
  %pslot = getelementptr inbounds i64, ptr %rec, i64 4
  %p_word = load i64, ptr %pslot
  %p = inttoptr i64 %p_word to ptr
  %state = load i64, ptr %p
  %vslot = getelementptr inbounds i64, ptr %p, i64 1
  %value = load i64, ptr %vslot
  %child_slot = getelementptr inbounds i64, ptr %rec, i64 3
  %child = load i64, ptr %child_slot
  %kind_slot = getelementptr inbounds i64, ptr %rec, i64 5
  %kind = load i64, ptr %kind_slot
  %is_then = icmp eq i64 %kind, 0
  br i1 %is_then, label %then_entry, label %check_fin
check_fin:
  %is_fin = icmp eq i64 %kind, 1
  br i1 %is_fin, label %fin_entry, label %check_fwd
check_fwd:
  %is_fwd = icmp eq i64 %kind, 2
  br i1 %is_fwd, label %fwd_entry, label %adopt_entry
then_entry:
  %st_ful = icmp eq i64 %state, 1
  br i1 %st_ful, label %then_ful, label %then_rej_check
then_rej_check:
  %st_rej = icmp eq i64 %state, 2
  br i1 %st_rej, label %then_rej, label %done
then_ful:
  %onf_slot = getelementptr inbounds i64, ptr %rec, i64 1
  %onf = load i64, ptr %onf_slot
  %no_onf = icmp eq i64 %onf, 0
  br i1 %no_onf, label %then_ful_pass, label %then_ful_call
then_ful_pass:
  call void @tsp_settle_resolve(i64 %child, i64 %value)
  br label %done
then_ful_call:
  %argv1 = alloca [1 x i64]
  store i64 %value, ptr %argv1
  %res1 = call i64 @tsp_call_handler(i64 %onf, i64 1, ptr %argv1)
  call void @tsp_settle_resolve(i64 %child, i64 %res1)
  br label %done
then_rej:
  %onr_slot = getelementptr inbounds i64, ptr %rec, i64 2
  %onr = load i64, ptr %onr_slot
  %no_onr = icmp eq i64 %onr, 0
  br i1 %no_onr, label %then_rej_pass, label %then_rej_call
then_rej_pass:
  call void @tsp_settle_reject(i64 %child, i64 %value)
  br label %done
then_rej_call:
  %argv2 = alloca [1 x i64]
  store i64 %value, ptr %argv2
  %res2 = call i64 @tsp_call_handler(i64 %onr, i64 1, ptr %argv2)
  call void @tsp_settle_resolve(i64 %child, i64 %res2)
  br label %done
fin_entry:
  %onfin_slot = getelementptr inbounds i64, ptr %rec, i64 1
  %onfin = load i64, ptr %onfin_slot
  %res3 = call i64 @tsp_call_handler(i64 %onfin, i64 0, ptr null)
  %isp = call i64 @tsp_is_promise(i64 %res3)
  %has_p = icmp ne i64 %isp, 0
  br i1 %has_p, label %fin_prom, label %propagate
fin_prom:
  %rp = inttoptr i64 %res3 to ptr
  %rst = load i64, ptr %rp
  %rpending = icmp eq i64 %rst, 0
  br i1 %rpending, label %fin_wait, label %fin_settled
fin_wait:
  %rec2 = call ptr @tsp_alloc(i64 64)
  store ptr null, ptr %rec2
  %f1 = getelementptr inbounds i64, ptr %rec2, i64 1
  store i64 0, ptr %f1
  %f2 = getelementptr inbounds i64, ptr %rec2, i64 2
  store i64 0, ptr %f2
  %f3 = getelementptr inbounds i64, ptr %rec2, i64 3
  store i64 %child, ptr %f3
  %f4 = getelementptr inbounds i64, ptr %rec2, i64 4
  store i64 %res3, ptr %f4
  %f5 = getelementptr inbounds i64, ptr %rec2, i64 5
  store i64 2, ptr %f5
  %f6 = getelementptr inbounds i64, ptr %rec2, i64 6
  store i64 %state, ptr %f6
  %f7 = getelementptr inbounds i64, ptr %rec2, i64 7
  store i64 %value, ptr %f7
  call void @tsp_attach_reaction(i64 %res3, ptr %rec2)
  br label %done
fin_settled:
  %cleanup_rej = icmp eq i64 %rst, 2
  br i1 %cleanup_rej, label %fin_cleanup_reject, label %propagate
fin_cleanup_reject:
  %rvalslot = getelementptr inbounds i64, ptr %rp, i64 1
  %rval = load i64, ptr %rvalslot
  call void @tsp_settle_reject(i64 %child, i64 %rval)
  br label %done
propagate:
  %orig_ful = icmp eq i64 %state, 1
  br i1 %orig_ful, label %prop_ful, label %prop_rej
prop_ful:
  call void @tsp_settle_resolve(i64 %child, i64 %value)
  br label %done
prop_rej:
  call void @tsp_settle_reject(i64 %child, i64 %value)
  br label %done
fwd_entry:
  %fwd_rej = icmp eq i64 %state, 2
  br i1 %fwd_rej, label %fwd_reject, label %fwd_pass
fwd_reject:
  call void @tsp_settle_reject(i64 %child, i64 %value)
  br label %done
fwd_pass:
  %os_slot = getelementptr inbounds i64, ptr %rec, i64 6
  %orig_state = load i64, ptr %os_slot
  %ov_slot = getelementptr inbounds i64, ptr %rec, i64 7
  %orig_val = load i64, ptr %ov_slot
  %orig_ful2 = icmp eq i64 %orig_state, 1
  br i1 %orig_ful2, label %fwd_res, label %fwd_rej2
fwd_res:
  call void @tsp_settle_resolve(i64 %child, i64 %orig_val)
  br label %done
fwd_rej2:
  call void @tsp_settle_reject(i64 %child, i64 %orig_val)
  br label %done
adopt_entry:
  %adopt_ful = icmp eq i64 %state, 1
  br i1 %adopt_ful, label %adopt_res, label %adopt_rej_check
adopt_rej_check:
  %adopt_rej_st = icmp eq i64 %state, 2
  br i1 %adopt_rej_st, label %adopt_rej, label %done
adopt_res:
  call void @tsp_settle_resolve(i64 %child, i64 %value)
  br label %done
adopt_rej:
  call void @tsp_settle_reject(i64 %child, i64 %value)
  br label %done
done:
  ret void
}

define internal i64 @tsp_drain_microtasks() {
entry:
  br label %loop
loop:
  %count = phi i64 [ 0, %entry ], [ %count2, %cont ]
  %head = load ptr, ptr @.tsp_mt_head
  %isnull = icmp eq ptr %head, null
  br i1 %isnull, label %done, label %body
body:
  %nslot = getelementptr inbounds i64, ptr %head, i64 0
  %nextp = load ptr, ptr %nslot
  store ptr %nextp, ptr @.tsp_mt_head
  %nonext = icmp eq ptr %nextp, null
  br i1 %nonext, label %clear_tail, label %run
clear_tail:
  store ptr null, ptr @.tsp_mt_tail
  br label %run
run:
  call void @tsp_run_reaction(ptr %head)
  br label %cont
cont:
  %count2 = add i64 %count, 1
  br label %loop
done:
  ret i64 %count
}

define internal i64 @tsp_event_loop_step() {
entry:
  %did = call i64 @tsp_drain_microtasks()
  %had_mt = icmp sgt i64 %did, 0
  br i1 %had_mt, label %ret_one, label %timers
timers:
  %best_slot = alloca ptr
  store ptr null, ptr %best_slot
  %best_fire = alloca i64
  store i64 0, ptr %best_fire
  %best_id = alloca i64
  store i64 0, ptr %best_id
  %cur_slot = alloca ptr
  %head = load ptr, ptr @.tsp_timer_head
  store ptr %head, ptr %cur_slot
  br label %scan
scan:
  %cur = load ptr, ptr %cur_slot
  %isnull = icmp eq ptr %cur, null
  br i1 %isnull, label %scan_done, label %check
check:
  %canc_slot = getelementptr inbounds i64, ptr %cur, i64 5
  %canc = load i64, ptr %canc_slot
  %iscancel = icmp ne i64 %canc, 0
  br i1 %iscancel, label %advance, label %consider
consider:
  %fire_slot = getelementptr inbounds i64, ptr %cur, i64 2
  %fire = load i64, ptr %fire_slot
  %id_slot = getelementptr inbounds i64, ptr %cur, i64 1
  %id = load i64, ptr %id_slot
  %best = load ptr, ptr %best_slot
  %no_best = icmp eq ptr %best, null
  br i1 %no_best, label %take, label %compare
compare:
  %bfire = load i64, ptr %best_fire
  %less_fire = icmp slt i64 %fire, %bfire
  %eq_fire = icmp eq i64 %fire, %bfire
  %bid = load i64, ptr %best_id
  %less_id = icmp slt i64 %id, %bid
  %tie = and i1 %eq_fire, %less_id
  %better = or i1 %less_fire, %tie
  br i1 %better, label %take, label %advance
take:
  store ptr %cur, ptr %best_slot
  store i64 %fire, ptr %best_fire
  store i64 %id, ptr %best_id
  br label %advance
advance:
  %next_slot = getelementptr inbounds i64, ptr %cur, i64 0
  %nextp = load ptr, ptr %next_slot
  store ptr %nextp, ptr %cur_slot
  br label %scan
scan_done:
  %best2 = load ptr, ptr %best_slot
  %no_work = icmp eq ptr %best2, null
  br i1 %no_work, label %ret_zero, label %fire_it
fire_it:
  %fcanc_slot = getelementptr inbounds i64, ptr %best2, i64 5
  store i64 1, ptr %fcanc_slot
  %ffire_slot = getelementptr inbounds i64, ptr %best2, i64 2
  %ffire = load i64, ptr %ffire_slot
  %now = load i64, ptr @.tsp_clock
  %advance_clock = icmp sgt i64 %ffire, %now
  %newn = select i1 %advance_clock, i64 %ffire, i64 %now
  store i64 %newn, ptr @.tsp_clock
  %cb_slot = getelementptr inbounds i64, ptr %best2, i64 3
  %cb = load i64, ptr %cb_slot
  %cb_zero = icmp eq i64 %cb, 0
  br i1 %cb_zero, label %ret_one, label %invoke
invoke:
  %args_slot = getelementptr inbounds i64, ptr %best2, i64 4
  %args_word = load i64, ptr %args_slot
  %args_zero = icmp eq i64 %args_word, 0
  br i1 %args_zero, label %invoke_noargs, label %invoke_args
invoke_noargs:
  %res0 = call i64 @tsp_call_handler(i64 %cb, i64 0, ptr null)
  br label %ret_one
invoke_args:
  %arr = inttoptr i64 %args_word to ptr
  %argc = load i64, ptr %arr
  %argv = getelementptr inbounds i64, ptr %arr, i64 1
  %res1 = call i64 @tsp_call_handler(i64 %cb, i64 %argc, ptr %argv)
  br label %ret_one
ret_one:
  ret i64 1
ret_zero:
  ret i64 0
}

define internal void @tsp_run_event_loop() {
entry:
  br label %loop
loop:
  %s = call i64 @tsp_event_loop_step()
  %more = icmp ne i64 %s, 0
  br i1 %more, label %loop, label %done
done:
  ret void
}

define internal i64 @tsp_promise_then(i64 %p_word, i64 %onf, i64 %onr) {
entry:
  %child = call i64 @tsp_promise_alloc(i64 0, i64 0)
  %rec = call ptr @tsp_alloc(i64 64)
  store ptr null, ptr %rec
  %s1 = getelementptr inbounds i64, ptr %rec, i64 1
  store i64 %onf, ptr %s1
  %s2 = getelementptr inbounds i64, ptr %rec, i64 2
  store i64 %onr, ptr %s2
  %s3 = getelementptr inbounds i64, ptr %rec, i64 3
  store i64 %child, ptr %s3
  %s4 = getelementptr inbounds i64, ptr %rec, i64 4
  store i64 %p_word, ptr %s4
  %s5 = getelementptr inbounds i64, ptr %rec, i64 5
  store i64 0, ptr %s5
  call void @tsp_attach_reaction(i64 %p_word, ptr %rec)
  ret i64 %child
}

define internal i64 @tsp_promise_finally(i64 %p_word, i64 %onfin) {
entry:
  %child = call i64 @tsp_promise_alloc(i64 0, i64 0)
  %rec = call ptr @tsp_alloc(i64 64)
  store ptr null, ptr %rec
  %s1 = getelementptr inbounds i64, ptr %rec, i64 1
  store i64 %onfin, ptr %s1
  %s2 = getelementptr inbounds i64, ptr %rec, i64 2
  store i64 0, ptr %s2
  %s3 = getelementptr inbounds i64, ptr %rec, i64 3
  store i64 %child, ptr %s3
  %s4 = getelementptr inbounds i64, ptr %rec, i64 4
  store i64 %p_word, ptr %s4
  %s5 = getelementptr inbounds i64, ptr %rec, i64 5
  store i64 1, ptr %s5
  call void @tsp_attach_reaction(i64 %p_word, ptr %rec)
  ret i64 %child
}

define internal i64 @tsp_promise_with_resolvers() {
entry:
  %pword = call i64 @tsp_promise_alloc(i64 0, i64 0)
  %res_clos = call ptr @tsp_alloc(i64 24)
  store ptr @tsp_promise_resolve_cb, ptr %res_clos
  %r1 = getelementptr inbounds i64, ptr %res_clos, i64 1
  store i64 1, ptr %r1
  %r2 = getelementptr inbounds i64, ptr %res_clos, i64 2
  store i64 %pword, ptr %r2
  %res_word = ptrtoint ptr %res_clos to i64
  %rej_clos = call ptr @tsp_alloc(i64 24)
  store ptr @tsp_promise_reject_cb, ptr %rej_clos
  %j1 = getelementptr inbounds i64, ptr %rej_clos, i64 1
  store i64 1, ptr %j1
  %j2 = getelementptr inbounds i64, ptr %rej_clos, i64 2
  store i64 %pword, ptr %j2
  %rej_word = ptrtoint ptr %rej_clos to i64
  %rec = call ptr @tsp_alloc(i64 24)
  store i64 %pword, ptr %rec
  %q1 = getelementptr inbounds i64, ptr %rec, i64 1
  store i64 %res_word, ptr %q1
  %q2 = getelementptr inbounds i64, ptr %rec, i64 2
  store i64 %rej_word, ptr %q2
  %out = ptrtoint ptr %rec to i64
  ret i64 %out
}

define internal i64 @tsp_set_timeout(i64 %cb, i64 %delay, i64 %args_word) {
entry:
  %neg = icmp slt i64 %delay, 0
  %d = select i1 %neg, i64 0, i64 %delay
  %now = load i64, ptr @.tsp_clock
  %fire = add i64 %now, %d
  %id = load i64, ptr @.tsp_timer_next
  %nid = add i64 %id, 1
  store i64 %nid, ptr @.tsp_timer_next
  %rec = call ptr @tsp_alloc(i64 48)
  %head = load ptr, ptr @.tsp_timer_head
  store ptr %head, ptr %rec
  %id_slot = getelementptr inbounds i64, ptr %rec, i64 1
  store i64 %id, ptr %id_slot
  %fire_slot = getelementptr inbounds i64, ptr %rec, i64 2
  store i64 %fire, ptr %fire_slot
  %cb_slot = getelementptr inbounds i64, ptr %rec, i64 3
  store i64 %cb, ptr %cb_slot
  %args_slot = getelementptr inbounds i64, ptr %rec, i64 4
  store i64 %args_word, ptr %args_slot
  %canc_slot = getelementptr inbounds i64, ptr %rec, i64 5
  store i64 0, ptr %canc_slot
  store ptr %rec, ptr @.tsp_timer_head
  ret i64 %id
}

define internal void @tsp_clear_timeout(i64 %handle) {
entry:
  %head = load ptr, ptr @.tsp_timer_head
  br label %loop
loop:
  %cur = phi ptr [ %head, %entry ], [ %nextp, %next ]
  %isnull = icmp eq ptr %cur, null
  br i1 %isnull, label %done, label %check
check:
  %id_slot = getelementptr inbounds i64, ptr %cur, i64 1
  %id = load i64, ptr %id_slot
  %eq = icmp eq i64 %id, %handle
  br i1 %eq, label %cancel, label %next
cancel:
  %canc_slot = getelementptr inbounds i64, ptr %cur, i64 5
  store i64 1, ptr %canc_slot
  ret void
next:
  %next_slot = getelementptr inbounds i64, ptr %cur, i64 0
  %nextp = load ptr, ptr %next_slot
  br label %loop
done:
  ret void
}

define internal void @tsp_wait_promise(i64 %p_word) {
entry:
  %isp = call i64 @tsp_is_promise(i64 %p_word)
  %notp = icmp eq i64 %isp, 0
  br i1 %notp, label %done, label %p
p:
  %ptr = inttoptr i64 %p_word to ptr
  br label %loop
loop:
  %state = load i64, ptr %ptr
  %settled = icmp ne i64 %state, 0
  br i1 %settled, label %done, label %step
step:
  %s = call i64 @tsp_event_loop_step()
  %worked = icmp ne i64 %s, 0
  br i1 %worked, label %loop, label %done
done:
  ret void
}

define internal i64 @tsp_promise_all(i64 %values_word, i64 %mode) {
entry:
  %is_all = icmp ne i64 %mode, 0
  br i1 %is_all, label %allsettled, label %failfast
allsettled:
  %out2 = call i64 @tsp_promise_all_settled(i64 %values_word)
  ret i64 %out2
failfast:
  %out = call i64 @tsp_promise_alloc(i64 0, i64 0)
  %arr = inttoptr i64 %values_word to ptr
  %n = call i64 @tsp_array_length(ptr %arr)
  %idx = alloca i64
  %pending = alloca i64
  br label %round
round:
  store i64 0, ptr %idx
  store i64 0, ptr %pending
  br label %scan
scan:
  %i = load i64, ptr %idx
  %more = icmp slt i64 %i, %n
  br i1 %more, label %body, label %scan_done
body:
  %elem = call i64 @tsp_array_get_or_zero(ptr %arr, i64 %i)
  %isp = call i64 @tsp_is_promise(i64 %elem)
  %has_p = icmp ne i64 %isp, 0
  br i1 %has_p, label %check_p, label %next
check_p:
  %p = inttoptr i64 %elem to ptr
  %state = load i64, ptr %p
  %rej = icmp eq i64 %state, 2
  br i1 %rej, label %reject_now, label %check_pending
check_pending:
  %pend = icmp eq i64 %state, 0
  br i1 %pend, label %mark_pending, label %next
mark_pending:
  store i64 1, ptr %pending
  br label %next
reject_now:
  %vslot = getelementptr inbounds i64, ptr %p, i64 1
  %rval = load i64, ptr %vslot
  call void @tsp_settle_reject(i64 %out, i64 %rval)
  ret i64 %out
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %idx
  br label %scan
scan_done:
  %anyp = load i64, ptr %pending
  %hasp = icmp ne i64 %anyp, 0
  br i1 %hasp, label %step, label %build
step:
  %did = call i64 @tsp_event_loop_step()
  %worked = icmp ne i64 %did, 0
  br i1 %worked, label %round, label %ret_pending
build:
  %resptr = call ptr @tsp_array_new(i64 %n)
  %j = alloca i64
  store i64 0, ptr %j
  br label %fill
fill:
  %k = load i64, ptr %j
  %kmore = icmp slt i64 %k, %n
  br i1 %kmore, label %fill_body, label %finish
fill_body:
  %e2 = call i64 @tsp_array_get_or_zero(ptr %arr, i64 %k)
  %isp2 = call i64 @tsp_is_promise(i64 %e2)
  %hp2 = icmp ne i64 %isp2, 0
  br i1 %hp2, label %take_p, label %take_v
take_p:
  %p2 = inttoptr i64 %e2 to ptr
  %vslot2 = getelementptr inbounds i64, ptr %p2, i64 1
  %pv = load i64, ptr %vslot2
  br label %store
take_v:
  br label %store
store:
  %val = phi i64 [ %pv, %take_p ], [ %e2, %take_v ]
  %slot_idx = add i64 %k, 1
  %slot = getelementptr inbounds i64, ptr %resptr, i64 %slot_idx
  store i64 %val, ptr %slot
  %nk = add i64 %k, 1
  store i64 %nk, ptr %j
  br label %fill
finish:
  %resword = ptrtoint ptr %resptr to i64
  call void @tsp_settle_resolve(i64 %out, i64 %resword)
  ret i64 %out
ret_pending:
  ret i64 %out
}

define internal i64 @tsp_promise_race(i64 %values_word) {
entry:
  %out = call i64 @tsp_promise_alloc(i64 0, i64 0)
  %arr = inttoptr i64 %values_word to ptr
  %n = call i64 @tsp_array_length(ptr %arr)
  %pending = alloca i64
  %idx = alloca i64
  br label %round
round:
  store i64 0, ptr %pending
  store i64 0, ptr %idx
  br label %scan
scan:
  %i = load i64, ptr %idx
  %more = icmp slt i64 %i, %n
  br i1 %more, label %body, label %scan_done
body:
  %elem = call i64 @tsp_array_get_or_zero(ptr %arr, i64 %i)
  %isp = call i64 @tsp_is_promise(i64 %elem)
  %has_p = icmp ne i64 %isp, 0
  br i1 %has_p, label %check_p, label %immediate
immediate:
  call void @tsp_settle_resolve(i64 %out, i64 %elem)
  ret i64 %out
check_p:
  %p = inttoptr i64 %elem to ptr
  %state = load i64, ptr %p
  %ful = icmp eq i64 %state, 1
  br i1 %ful, label %p_ful, label %check_rej
p_ful:
  %vslot = getelementptr inbounds i64, ptr %p, i64 1
  %val = load i64, ptr %vslot
  call void @tsp_settle_resolve(i64 %out, i64 %val)
  ret i64 %out
check_rej:
  %rej = icmp eq i64 %state, 2
  br i1 %rej, label %p_rej, label %mark_pending
p_rej:
  %vslot2 = getelementptr inbounds i64, ptr %p, i64 1
  %rval = load i64, ptr %vslot2
  call void @tsp_settle_reject(i64 %out, i64 %rval)
  ret i64 %out
mark_pending:
  store i64 1, ptr %pending
  br label %next
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %idx
  br label %scan
scan_done:
  %anyp = load i64, ptr %pending
  %none = icmp eq i64 %anyp, 0
  br i1 %none, label %ret_out, label %step
step:
  %did = call i64 @tsp_event_loop_step()
  %worked = icmp ne i64 %did, 0
  br i1 %worked, label %round, label %ret_out
ret_out:
  ret i64 %out
}

define internal i64 @tsp_promise_all_settled(i64 %values_word) {
entry:
  %out = call i64 @tsp_promise_alloc(i64 0, i64 0)
  %arr = inttoptr i64 %values_word to ptr
  %n = call i64 @tsp_array_length(ptr %arr)
  %idx = alloca i64
  %pending = alloca i64
  br label %round
round:
  store i64 0, ptr %idx
  store i64 0, ptr %pending
  br label %scan
scan:
  %i = load i64, ptr %idx
  %more = icmp slt i64 %i, %n
  br i1 %more, label %body, label %scan_done
body:
  %elem = call i64 @tsp_array_get_or_zero(ptr %arr, i64 %i)
  %isp = call i64 @tsp_is_promise(i64 %elem)
  %has_p = icmp ne i64 %isp, 0
  br i1 %has_p, label %check_p, label %next
check_p:
  %p = inttoptr i64 %elem to ptr
  %state = load i64, ptr %p
  %pend = icmp eq i64 %state, 0
  br i1 %pend, label %mark_pending, label %next
mark_pending:
  store i64 1, ptr %pending
  br label %next
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %idx
  br label %scan
scan_done:
  %anyp = load i64, ptr %pending
  %hasp = icmp ne i64 %anyp, 0
  br i1 %hasp, label %step, label %build
step:
  %did = call i64 @tsp_event_loop_step()
  %worked = icmp ne i64 %did, 0
  br i1 %worked, label %round, label %ret_pending
build:
  %resptr = call ptr @tsp_array_new(i64 %n)
  %j = alloca i64
  store i64 0, ptr %j
  br label %fill
fill:
  %k = load i64, ptr %j
  %kmore = icmp slt i64 %k, %n
  br i1 %kmore, label %fill_body, label %finish
fill_body:
  %e2 = call i64 @tsp_array_get_or_zero(ptr %arr, i64 %k)
  %isp2 = call i64 @tsp_is_promise(i64 %e2)
  %hp2 = icmp ne i64 %isp2, 0
  br i1 %hp2, label %from_p, label %from_v
from_p:
  %p2 = inttoptr i64 %e2 to ptr
  %state2 = load i64, ptr %p2
  %vslot2 = getelementptr inbounds i64, ptr %p2, i64 1
  %pv = load i64, ptr %vslot2
  %isrej = icmp eq i64 %state2, 2
  br i1 %isrej, label %tag_rej, label %tag_ful
from_v:
  br label %store_obj
tag_rej:
  br label %store_obj
tag_ful:
  br label %store_obj
store_obj:
  %tag = phi i64 [ 0, %from_v ], [ 1, %tag_rej ], [ 0, %tag_ful ]
  %oval = phi i64 [ %e2, %from_v ], [ %pv, %tag_rej ], [ %pv, %tag_ful ]
  %entry_obj = call ptr @tsp_alloc(i64 16)
  store i64 %tag, ptr %entry_obj
  %vslot3 = getelementptr inbounds i64, ptr %entry_obj, i64 1
  store i64 %oval, ptr %vslot3
  %eword = ptrtoint ptr %entry_obj to i64
  %slot_idx = add i64 %k, 1
  %slot = getelementptr inbounds i64, ptr %resptr, i64 %slot_idx
  store i64 %eword, ptr %slot
  %nk = add i64 %k, 1
  store i64 %nk, ptr %j
  br label %fill
finish:
  %resword = ptrtoint ptr %resptr to i64
  call void @tsp_settle_resolve(i64 %out, i64 %resword)
  ret i64 %out
ret_pending:
  ret i64 %out
}

define internal i64 @tsp_promise_any(i64 %values_word) {
entry:
  %out = call i64 @tsp_promise_alloc(i64 0, i64 0)
  %arr = inttoptr i64 %values_word to ptr
  %n = call i64 @tsp_array_length(ptr %arr)
  %idx = alloca i64
  %pending = alloca i64
  br label %round
round:
  store i64 0, ptr %idx
  store i64 0, ptr %pending
  br label %scan
scan:
  %i = load i64, ptr %idx
  %more = icmp slt i64 %i, %n
  br i1 %more, label %body, label %scan_done
body:
  %elem = call i64 @tsp_array_get_or_zero(ptr %arr, i64 %i)
  %isp = call i64 @tsp_is_promise(i64 %elem)
  %has_p = icmp ne i64 %isp, 0
  br i1 %has_p, label %check_p, label %immediate
immediate:
  call void @tsp_settle_resolve(i64 %out, i64 %elem)
  ret i64 %out
check_p:
  %p = inttoptr i64 %elem to ptr
  %state = load i64, ptr %p
  %ful = icmp eq i64 %state, 1
  br i1 %ful, label %p_ful, label %check_rej
p_ful:
  %vslot = getelementptr inbounds i64, ptr %p, i64 1
  %val = load i64, ptr %vslot
  call void @tsp_settle_resolve(i64 %out, i64 %val)
  ret i64 %out
check_rej:
  %rej = icmp eq i64 %state, 2
  br i1 %rej, label %next, label %mark_pending
mark_pending:
  store i64 1, ptr %pending
  br label %next
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %idx
  br label %scan
scan_done:
  %anyp = load i64, ptr %pending
  %none = icmp eq i64 %anyp, 0
  br i1 %none, label %all_rejected, label %step
step:
  %did = call i64 @tsp_event_loop_step()
  %worked = icmp ne i64 %did, 0
  br i1 %worked, label %round, label %ret_out
all_rejected:
  %err = call i64 @tsp_error_new(ptr @.tsp_all_rejected_str, i64 0)
  call void @tsp_settle_reject(i64 %out, i64 %err)
  ret i64 %out
ret_out:
  ret i64 %out
}

define internal i64 @tsp_abort_signal_new(i64 %aborted, i64 %reason) {
entry:
  %sig = call ptr @tsp_alloc(i64 32)
  store i64 %aborted, ptr %sig
  %rslot = getelementptr inbounds i64, ptr %sig, i64 1
  store i64 %reason, ptr %rslot
  %hslot = getelementptr inbounds i64, ptr %sig, i64 2
  store ptr null, ptr %hslot
  %tslot = getelementptr inbounds i64, ptr %sig, i64 3
  store ptr null, ptr %tslot
  %out = ptrtoint ptr %sig to i64
  ret i64 %out
}

define internal i64 @tsp_abort_controller_new() {
entry:
  %sigword = call i64 @tsp_abort_signal_new(i64 0, i64 0)
  %ctrl = call ptr @tsp_alloc(i64 16)
  store i64 -9000000000000000001, ptr %ctrl
  %sslot = getelementptr inbounds i64, ptr %ctrl, i64 1
  store i64 %sigword, ptr %sslot
  %out = ptrtoint ptr %ctrl to i64
  ret i64 %out
}

define internal i64 @tsp_abort_controller_signal(i64 %ctrl_word) {
entry:
  %is_zero = icmp eq i64 %ctrl_word, 0
  br i1 %is_zero, label %ret_zero, label %read
read:
  %ctrl = inttoptr i64 %ctrl_word to ptr
  %sslot = getelementptr inbounds i64, ptr %ctrl, i64 1
  %sig = load i64, ptr %sslot
  ret i64 %sig
ret_zero:
  ret i64 0
}

define internal void @tsp_abort_signal_abort_impl(i64 %sig_word, i64 %reason) {
entry:
  %is_zero = icmp eq i64 %sig_word, 0
  br i1 %is_zero, label %done, label %check
check:
  %sig = inttoptr i64 %sig_word to ptr
  %state = load i64, ptr %sig
  %already = icmp ne i64 %state, 0
  br i1 %already, label %done, label %set
set:
  store i64 1, ptr %sig
  %rslot = getelementptr inbounds i64, ptr %sig, i64 1
  store i64 %reason, ptr %rslot
  %hslot = getelementptr inbounds i64, ptr %sig, i64 2
  %head = load ptr, ptr %hslot
  %argv = alloca [1 x i64]
  store i64 %reason, ptr %argv
  br label %notify
notify:
  %cur = phi ptr [ %head, %set ], [ %nextp, %advance ]
  %isend = icmp eq ptr %cur, null
  br i1 %isend, label %done, label %body
body:
  %nextp = load ptr, ptr %cur
  %aslot = getelementptr inbounds i64, ptr %cur, i64 2
  %active = load i64, ptr %aslot
  %is_active = icmp ne i64 %active, 0
  br i1 %is_active, label %invoke, label %advance
invoke:
  %lslot = getelementptr inbounds i64, ptr %cur, i64 1
  %listener = load i64, ptr %lslot
  %ignored = call i64 @tsp_call_handler(i64 %listener, i64 1, ptr %argv)
  br label %advance
advance:
  br label %notify
done:
  ret void
}

define internal void @tsp_abort_controller_abort(i64 %ctrl_word, i64 %reason) {
entry:
  %is_zero = icmp eq i64 %ctrl_word, 0
  br i1 %is_zero, label %done, label %read
read:
  %ctrl = inttoptr i64 %ctrl_word to ptr
  %sslot = getelementptr inbounds i64, ptr %ctrl, i64 1
  %sigword = load i64, ptr %sslot
  call void @tsp_abort_signal_abort_impl(i64 %sigword, i64 %reason)
  br label %done
done:
  ret void
}

define internal i64 @tsp_abort_signal_abort(i64 %reason) {
entry:
  %out = call i64 @tsp_abort_signal_new(i64 1, i64 %reason)
  ret i64 %out
}

define internal i64 @tsp_abort_signal_aborted(i64 %sig_word) {
entry:
  %is_zero = icmp eq i64 %sig_word, 0
  br i1 %is_zero, label %ret_zero, label %read
read:
  %sig = inttoptr i64 %sig_word to ptr
  %v = load i64, ptr %sig
  ret i64 %v
ret_zero:
  ret i64 0
}

define internal i64 @tsp_abort_signal_reason(i64 %sig_word) {
entry:
  %is_zero = icmp eq i64 %sig_word, 0
  br i1 %is_zero, label %ret_zero, label %read
read:
  %sig = inttoptr i64 %sig_word to ptr
  %rslot = getelementptr inbounds i64, ptr %sig, i64 1
  %v = load i64, ptr %rslot
  ret i64 %v
ret_zero:
  ret i64 0
}

define internal ptr @tsp_abort_signal_attach(i64 %sig_word, i64 %listener) {
entry:
  %is_zero = icmp eq i64 %sig_word, 0
  br i1 %is_zero, label %ret_null, label %check
check:
  %sig = inttoptr i64 %sig_word to ptr
  %state = load i64, ptr %sig
  %aborted = icmp ne i64 %state, 0
  br i1 %aborted, label %immediate, label %append_entry
immediate:
  %argv = alloca [1 x i64]
  %rslot = getelementptr inbounds i64, ptr %sig, i64 1
  %reason = load i64, ptr %rslot
  store i64 %reason, ptr %argv
  %ignored = call i64 @tsp_call_handler(i64 %listener, i64 1, ptr %argv)
  ret ptr null
append_entry:
  %rec = call ptr @tsp_alloc(i64 24)
  store ptr null, ptr %rec
  %ls = getelementptr inbounds i64, ptr %rec, i64 1
  store i64 %listener, ptr %ls
  %as = getelementptr inbounds i64, ptr %rec, i64 2
  store i64 1, ptr %as
  %hslot = getelementptr inbounds i64, ptr %sig, i64 2
  %head = load ptr, ptr %hslot
  %empty = icmp eq ptr %head, null
  br i1 %empty, label %set_head, label %append_tail
set_head:
  store ptr %rec, ptr %hslot
  %tslot0 = getelementptr inbounds i64, ptr %sig, i64 3
  store ptr %rec, ptr %tslot0
  ret ptr %rec
append_tail:
  %tslot = getelementptr inbounds i64, ptr %sig, i64 3
  %tail = load ptr, ptr %tslot
  store ptr %rec, ptr %tail
  store ptr %rec, ptr %tslot
  ret ptr %rec
ret_null:
  ret ptr null
}

define internal i64 @tsp_abort_signal_on_abort(i64 %sig_word, i64 %listener) {
entry:
  %rec = call ptr @tsp_abort_signal_attach(i64 %sig_word, i64 %listener)
  %disp = call ptr @tsp_alloc(i64 24)
  store i64 -9000000000000000002, ptr %disp
  %ds = getelementptr inbounds i64, ptr %disp, i64 1
  store i64 %sig_word, ptr %ds
  %es = getelementptr inbounds i64, ptr %disp, i64 2
  %ew = ptrtoint ptr %rec to i64
  store i64 %ew, ptr %es
  %out = ptrtoint ptr %disp to i64
  ret i64 %out
}

define internal i64 @tsp_abort_wait_promise_thunk(ptr %env, i64 %argc, ptr %argv) {
entry:
  %pslot = getelementptr inbounds i64, ptr %env, i64 2
  %p = load i64, ptr %pslot
  %reason = call i64 @tsp_argv_get(i64 %argc, ptr %argv, i64 0)
  call void @tsp_settle_resolve(i64 %p, i64 %reason)
  ret i64 0
}

define internal i64 @tsp_abort_signal_wait_aborted(i64 %sig_word) {
entry:
  %p = call i64 @tsp_promise_alloc(i64 0, i64 0)
  %clos = call ptr @tsp_alloc(i64 24)
  store ptr @tsp_abort_wait_promise_thunk, ptr %clos
  %c1 = getelementptr inbounds i64, ptr %clos, i64 1
  store i64 1, ptr %c1
  %c2 = getelementptr inbounds i64, ptr %clos, i64 2
  store i64 %p, ptr %c2
  %closw = ptrtoint ptr %clos to i64
  %rec = call ptr @tsp_abort_signal_attach(i64 %sig_word, i64 %closw)
  ret i64 %p
}

define internal i64 @tsp_abort_timeout_thunk(ptr %env, i64 %argc, ptr %argv) {
entry:
  %sslot = getelementptr inbounds i64, ptr %env, i64 2
  %sigw = load i64, ptr %sslot
  %err = call i64 @tsp_error_new(ptr @.tsp_timeout_err_str, i64 0)
  call void @tsp_abort_signal_abort_impl(i64 %sigw, i64 %err)
  ret i64 0
}

define internal i64 @tsp_abort_signal_timeout(i64 %milliseconds) {
entry:
  %neg = icmp slt i64 %milliseconds, 0
  br i1 %neg, label %trap, label %make
trap:
  call void @tsp_trap(ptr @.tsp_trap_negative_timeout_str)
  unreachable
make:
  %sigword = call i64 @tsp_abort_signal_new(i64 0, i64 0)
  %clos = call ptr @tsp_alloc(i64 24)
  store ptr @tsp_abort_timeout_thunk, ptr %clos
  %c1 = getelementptr inbounds i64, ptr %clos, i64 1
  store i64 1, ptr %c1
  %c2 = getelementptr inbounds i64, ptr %clos, i64 2
  store i64 %sigword, ptr %c2
  %closw = ptrtoint ptr %clos to i64
  %ignored = call i64 @tsp_set_timeout(i64 %closw, i64 %milliseconds, i64 0)
  ret i64 %sigword
}

define internal i64 @tsp_abort_any_thunk(ptr %env, i64 %argc, ptr %argv) {
entry:
  %oslot = getelementptr inbounds i64, ptr %env, i64 2
  %out = load i64, ptr %oslot
  %reason = call i64 @tsp_argv_get(i64 %argc, ptr %argv, i64 0)
  call void @tsp_abort_signal_abort_impl(i64 %out, i64 %reason)
  ret i64 0
}

define internal i64 @tsp_abort_signal_any(i64 %values_word) {
entry:
  %arr = inttoptr i64 %values_word to ptr
  %n = call i64 @tsp_array_length(ptr %arr)
  %out = call i64 @tsp_abort_signal_new(i64 0, i64 0)
  %idx = alloca i64
  store i64 0, ptr %idx
  br label %loop
loop:
  %i = load i64, ptr %idx
  %more = icmp slt i64 %i, %n
  br i1 %more, label %body, label %done
body:
  %elem = call i64 @tsp_array_get_or_zero(ptr %arr, i64 %i)
  %st = call i64 @tsp_abort_signal_aborted(i64 %elem)
  %is_ab = icmp ne i64 %st, 0
  br i1 %is_ab, label %abort_now, label %subscribe
abort_now:
  %reason = call i64 @tsp_abort_signal_reason(i64 %elem)
  call void @tsp_abort_signal_abort_impl(i64 %out, i64 %reason)
  ret i64 %out
subscribe:
  %clos = call ptr @tsp_alloc(i64 24)
  store ptr @tsp_abort_any_thunk, ptr %clos
  %c1 = getelementptr inbounds i64, ptr %clos, i64 1
  store i64 1, ptr %c1
  %c2 = getelementptr inbounds i64, ptr %clos, i64 2
  store i64 %out, ptr %c2
  %closw = ptrtoint ptr %clos to i64
  %rec = call ptr @tsp_abort_signal_attach(i64 %elem, i64 %closw)
  %ni = add i64 %i, 1
  store i64 %ni, ptr %idx
  br label %loop
done:
  ret i64 %out
}

@.tsp_argc = internal global i64 0
@.tsp_argv = internal global ptr null

define i32 @main(i32 %argc, ptr %argv) {
entry:
  %argc64 = sext i32 %argc to i64
  store i64 %argc64, ptr @.tsp_argc
  store ptr %argv, ptr @.tsp_argv
  call i64 @tsp_main()
  call void @tsp_run_event_loop()
  call void @tsp_heap_shutdown()
  ret i32 0
}
"#;
