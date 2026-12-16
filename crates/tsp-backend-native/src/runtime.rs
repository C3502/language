//! Target-independent LLVM IR runtime helpers emitted alongside every native
//! module.
//!
//! All helpers are expressed in portable LLVM IR using opaque pointers (`ptr`)
//! and standard C library declarations (`puts`, `malloc`, `realloc`,
//! `snprintf`, `strcmp`, `strlen`, `fmod`, `pow`), so the emitted `.ll` file
//! compiles and links cleanly across architectures and operating systems via
//! `clang`.

/// Emits the C library declarations, shared runtime string constants, and
/// target-independent runtime helper definitions, plus the C `main` wrapper
/// that invokes `@tsp_main`.
pub(crate) fn runtime_helpers() -> &'static str {
    RUNTIME_IR
}

const RUNTIME_IR: &str = r#"; External C library and LLVM intrinsic declarations
declare i32 @puts(ptr)
declare ptr @malloc(i64)
declare ptr @realloc(ptr, i64)
declare i32 @snprintf(ptr, i64, ptr, ...)
declare i32 @strcmp(ptr, ptr)
declare i64 @strlen(ptr)
declare double @fmod(double, double)
declare double @pow(double, double)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg)
declare void @llvm.memset.p0.i64(ptr nocapture writeonly, i8, i64, i1 immarg)

; Shared runtime string constants
@.tsp_fmt_lld = private unnamed_addr constant [5 x i8] c"%lld\00"
@.tsp_fmt_g = private unnamed_addr constant [6 x i8] c"%.15g\00"
@.tsp_empty_str = private unnamed_addr constant [1 x i8] c"\00"
@.tsp_null_parens_str = private unnamed_addr constant [7 x i8] c"(null)\00"
@.tsp_null_str = private unnamed_addr constant [5 x i8] c"null\00"
@.tsp_undefined_str = private unnamed_addr constant [10 x i8] c"undefined\00"
@.tsp_true_str = private unnamed_addr constant [5 x i8] c"true\00"
@.tsp_false_str = private unnamed_addr constant [6 x i8] c"false\00"
@.tsp_space_str = private unnamed_addr constant [2 x i8] c" \00"

define internal void @tsp_console_log(ptr %s) {
entry:
  %is_null = icmp eq ptr %s, null
  %msg = select i1 %is_null, ptr @.tsp_null_parens_str, ptr %s
  call i32 @puts(ptr %msg)
  ret void
}

define internal i64 @tsp_strlen(ptr %s) {
entry:
  %is_null = icmp eq ptr %s, null
  br i1 %is_null, label %ret_zero, label %measure
ret_zero:
  ret i64 0
measure:
  %len = call i64 @strlen(ptr %s)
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
  %buf = call ptr @malloc(i64 %total)
  call void @llvm.memcpy.p0.p0.i64(ptr %buf, ptr %a_safe, i64 %len_a, i1 false)
  %dst_b = getelementptr inbounds i8, ptr %buf, i64 %len_a
  %len_b_nul = add i64 %len_b, 1
  call void @llvm.memcpy.p0.p0.i64(ptr %dst_b, ptr %b_safe, i64 %len_b_nul, i1 false)
  ret ptr %buf
}

define internal ptr @tsp_number_to_string_heap(i64 %val) {
entry:
  %buf = call ptr @malloc(i64 32)
  call i32 (ptr, i64, ptr, ...) @snprintf(ptr %buf, i64 32, ptr @.tsp_fmt_lld, i64 %val)
  ret ptr %buf
}

define internal ptr @tsp_float_to_string_heap(double %val) {
entry:
  %buf = call ptr @malloc(i64 32)
  call i32 (ptr, i64, ptr, ...) @snprintf(ptr %buf, i64 32, ptr @.tsp_fmt_g, double %val)
  ret ptr %buf
}

define internal ptr @tsp_array_push(ptr %arr, i64 %val) {
entry:
  %old_len = load i64, ptr %arr
  %new_len = add i64 %old_len, 1
  store i64 %new_len, ptr %arr
  %words = add i64 %new_len, 1
  %bytes = shl i64 %words, 3
  %grown = call ptr @realloc(ptr %arr, i64 %bytes)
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
  br i1 %is_null, label %out_of_bounds, label %check_bounds
check_bounds:
  %len = load i64, ptr %arr
  %neg = icmp slt i64 %idx, 0
  %ge_len = icmp sge i64 %idx, %len
  %oob = or i1 %neg, %ge_len
  br i1 %oob, label %out_of_bounds, label %in_bounds
in_bounds:
  %offset = add i64 %idx, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %offset
  %val = load i64, ptr %slot
  ret i64 %val
out_of_bounds:
  ret i64 0
}

define internal void @tsp_array_set(ptr %arr, i64 %idx, i64 %val) {
entry:
  %offset = add i64 %idx, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %offset
  store i64 %val, ptr %slot
  ret void
}

define internal ptr @tsp_array_slice(ptr %arr, i64 %start, i64 %count) {
entry:
  %is_null = icmp eq ptr %arr, null
  br i1 %is_null, label %alloc_empty, label %compute
alloc_empty:
  %empty = call ptr @malloc(i64 8)
  store i64 0, ptr %empty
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
  %dst = call ptr @malloc(i64 %bytes)
  store i64 %copy_count, ptr %dst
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
  %len = call i64 @strlen(ptr %s)
  %oob = icmp sge i64 %idx, %len
  br i1 %oob, label %ret_empty, label %extract
extract:
  %buf = call ptr @malloc(i64 2)
  %src = getelementptr inbounds i8, ptr %s, i64 %idx
  %ch = load i8, ptr %src
  store i8 %ch, ptr %buf
  %nul = getelementptr inbounds i8, ptr %buf, i64 1
  store i8 0, ptr %nul
  ret ptr %buf
ret_empty:
  ret ptr @.tsp_empty_str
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
  %buf = call ptr @malloc(i64 8)
  store i64 0, ptr %buf
  ret ptr %buf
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
  %grown = call ptr @realloc(ptr %dst, i64 %bytes)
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
  %arr = call ptr @malloc(i64 %bytes)
  store i64 %count, ptr %arr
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

define internal i64 @tsp_is_inf(i64 %bits) {
entry:
  %abs_bits = and i64 %bits, 9223372036854775807
  %is_inf = icmp eq i64 %abs_bits, 9218868437227405312
  %res = zext i1 %is_inf to i64
  ret i64 %res
}

@.tsp_rejected_flag = internal global i64 0
@.tsp_rejected_val = internal global i64 0

define internal i64 @tsp_promise_resolve(i64 %val) {
entry:
  %p = call ptr @malloc(i64 16)
  store i64 1, ptr %p
  %vslot = getelementptr inbounds i64, ptr %p, i64 1
  store i64 %val, ptr %vslot
  %res = ptrtoint ptr %p to i64
  ret i64 %res
}

define internal i64 @tsp_promise_reject(i64 %err) {
entry:
  %p = call ptr @malloc(i64 16)
  store i64 2, ptr %p
  %vslot = getelementptr inbounds i64, ptr %p, i64 1
  store i64 %err, ptr %vslot
  %res = ptrtoint ptr %p to i64
  ret i64 %res
}

define internal i64 @tsp_await_unwrap(i64 %p_word) {
entry:
  %is_null = icmp eq i64 %p_word, 0
  br i1 %is_null, label %ret_zero, label %inspect
inspect:
  %p = inttoptr i64 %p_word to ptr
  %state = load i64, ptr %p
  %vslot = getelementptr inbounds i64, ptr %p, i64 1
  %val = load i64, ptr %vslot
  %is_rej = icmp eq i64 %state, 2
  br i1 %is_rej, label %rejected, label %fulfilled
rejected:
  store i64 1, ptr @.tsp_rejected_flag
  store i64 %val, ptr @.tsp_rejected_val
  ret i64 0
fulfilled:
  ret i64 %val
ret_zero:
  ret i64 0
}

define internal i64 @tsp_promise_resolve_cb(ptr %env, i64 %argc, ptr %argv) {
entry:
  %pslot = getelementptr inbounds i64, ptr %env, i64 2
  %pword = load i64, ptr %pslot
  %p = inttoptr i64 %pword to ptr
  %state = load i64, ptr %p
  %pending = icmp eq i64 %state, 0
  br i1 %pending, label %settle, label %done
settle:
  %val = call i64 @tsp_argv_get(i64 %argc, ptr %argv, i64 0)
  store i64 1, ptr %p
  %vslot = getelementptr inbounds i64, ptr %p, i64 1
  store i64 %val, ptr %vslot
  br label %done
done:
  ret i64 0
}

define internal i64 @tsp_promise_reject_cb(ptr %env, i64 %argc, ptr %argv) {
entry:
  %pslot = getelementptr inbounds i64, ptr %env, i64 2
  %pword = load i64, ptr %pslot
  %p = inttoptr i64 %pword to ptr
  %state = load i64, ptr %p
  %pending = icmp eq i64 %state, 0
  br i1 %pending, label %settle, label %done
settle:
  %val = call i64 @tsp_argv_get(i64 %argc, ptr %argv, i64 0)
  store i64 2, ptr %p
  %vslot = getelementptr inbounds i64, ptr %p, i64 1
  store i64 %val, ptr %vslot
  br label %done
done:
  ret i64 0
}

define internal i64 @tsp_promise_new(i64 %exec_word) {
entry:
  %p = call ptr @malloc(i64 16)
  store i64 0, ptr %p
  %p_v = getelementptr inbounds i64, ptr %p, i64 1
  store i64 0, ptr %p_v
  %pword = ptrtoint ptr %p to i64

  %res_clos = call ptr @malloc(i64 24)
  store ptr @tsp_promise_resolve_cb, ptr %res_clos
  %res_c1 = getelementptr inbounds i64, ptr %res_clos, i64 1
  store i64 1, ptr %res_c1
  %res_c2 = getelementptr inbounds i64, ptr %res_clos, i64 2
  store i64 %pword, ptr %res_c2
  %res_word = ptrtoint ptr %res_clos to i64

  %rej_clos = call ptr @malloc(i64 24)
  store ptr @tsp_promise_reject_cb, ptr %rej_clos
  %rej_c1 = getelementptr inbounds i64, ptr %rej_clos, i64 1
  store i64 1, ptr %rej_c1
  %rej_c2 = getelementptr inbounds i64, ptr %rej_clos, i64 2
  store i64 %pword, ptr %rej_c2
  %rej_word = ptrtoint ptr %rej_clos to i64

  %exec_ptr = inttoptr i64 %exec_word to ptr
  %thunk = load ptr, ptr %exec_ptr
  %argv = alloca [2 x i64]
  %a0 = getelementptr inbounds i64, ptr %argv, i64 0
  store i64 %res_word, ptr %a0
  %a1 = getelementptr inbounds i64, ptr %argv, i64 1
  store i64 %rej_word, ptr %a1
  call i64 %thunk(ptr %exec_ptr, i64 2, ptr %argv)
  ret i64 %pword
}

define i32 @main() {
entry:
  call i64 @tsp_main()
  ret i32 0
}
"#;
