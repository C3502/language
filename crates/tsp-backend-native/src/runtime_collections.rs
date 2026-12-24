//! Array/Map/Set runtime helpers for the native backend.

pub(crate) fn stdlib_collections_runtime_ir() -> &'static str {
    STD_COLLECTIONS_IR
}

const STD_COLLECTIONS_IR: &str = r#"
@.tsp_runtime_strings = private constant [6 x ptr] [
  ptr @.tsp_empty_str,
  ptr @.tsp_comma_str,
  ptr @.tsp_null_str,
  ptr @.tsp_undefined_str,
  ptr @.tsp_true_str,
  ptr @.tsp_false_str
]

define internal i64 @tsp_is_static_string_ptr(i64 %v) {
entry:
  br label %runtime_loop
runtime_loop:
  %ri = phi i64 [ 0, %entry ], [ %rnext, %runtime_next ]
  %rdone = icmp sge i64 %ri, 6
  br i1 %rdone, label %module_init, label %runtime_check
runtime_check:
  %rslot = getelementptr inbounds [6 x ptr], ptr @.tsp_runtime_strings, i64 0, i64 %ri
  %rptr = load ptr, ptr %rslot
  %rword = ptrtoint ptr %rptr to i64
  %req = icmp eq i64 %rword, %v
  br i1 %req, label %yes, label %runtime_next
runtime_next:
  %rnext = add i64 %ri, 1
  br label %runtime_loop
module_init:
  %mhead = load ptr, ptr @.tsp_module_strings
  br label %module_loop
module_loop:
  %mnode = phi ptr [ %mhead, %module_init ], [ %mnext, %module_next ]
  %mdone = icmp eq ptr %mnode, null
  br i1 %mdone, label %no, label %module_check
module_check:
  %mptrslot = getelementptr inbounds { ptr, ptr }, ptr %mnode, i64 0, i32 0
  %mptr = load ptr, ptr %mptrslot
  %mword = ptrtoint ptr %mptr to i64
  %meq = icmp eq i64 %mword, %v
  br i1 %meq, label %yes, label %module_next
module_next:
  %mnextslot = getelementptr inbounds { ptr, ptr }, ptr %mnode, i64 0, i32 1
  %mnext = load ptr, ptr %mnextslot
  br label %module_loop
yes:
  ret i64 1
no:
  ret i64 0
}

; ===== Array helpers =====
define internal i64 @tsp_array_pop(ptr %arr) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %zero, label %chk
chk:
  %len = load i64, ptr %arr
  %empty = icmp sle i64 %len, 0
  br i1 %empty, label %zero, label %pop
pop:
  %nl = sub i64 %len, 1
  store i64 %nl, ptr %arr
  %off = add i64 %nl, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %slot
  ret i64 %v
zero:
  ret i64 0
}

define internal i64 @tsp_array_shift(ptr %arr) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %zero, label %chk
chk:
  %len = load i64, ptr %arr
  %empty = icmp sle i64 %len, 0
  br i1 %empty, label %zero, label %shift
shift:
  %firstp = getelementptr inbounds i64, ptr %arr, i64 1
  %first = load i64, ptr %firstp
  %nl = sub i64 %len, 1
  store i64 %nl, ptr %arr
  %hasmore = icmp sgt i64 %nl, 0
  br i1 %hasmore, label %move, label %done
move:
  %src = getelementptr inbounds i64, ptr %arr, i64 2
  %dst = getelementptr inbounds i64, ptr %arr, i64 1
  %bytes = shl i64 %nl, 3
  call void @llvm.memmove.p0.p0.i64(ptr %dst, ptr %src, i64 %bytes, i1 false)
  br label %done
done:
  ret i64 %first
zero:
  ret i64 0
}

define internal ptr @tsp_array_unshift(ptr %arr, i64 %val) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %make, label %go
make:
  %e = call ptr @tsp_array_empty()
  br label %go
go:
  %a = phi ptr [ %arr, %entry ], [ %e, %make ]
  %oldlen = load i64, ptr %a
  %pushed = call ptr @tsp_array_push(ptr %a, i64 %val)
  %newlen = load i64, ptr %pushed
  %has = icmp sgt i64 %oldlen, 0
  br i1 %has, label %move, label %putfirst
move:
  %src = getelementptr inbounds i64, ptr %pushed, i64 1
  %dst = getelementptr inbounds i64, ptr %pushed, i64 2
  %bytes = shl i64 %oldlen, 3
  call void @llvm.memmove.p0.p0.i64(ptr %dst, ptr %src, i64 %bytes, i1 false)
  br label %putfirst
putfirst:
  %firstp = getelementptr inbounds i64, ptr %pushed, i64 1
  store i64 %val, ptr %firstp
  ret ptr %pushed
}

define internal i64 @tsp_array_at(ptr %arr, i64 %idx) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %zero, label %calc
calc:
  %len = load i64, ptr %arr
  %neg = icmp slt i64 %idx, 0
  %adj = add i64 %len, %idx
  %eff = select i1 %neg, i64 %adj, i64 %idx
  %lt = icmp slt i64 %eff, 0
  %ge = icmp sge i64 %eff, %len
  %bad = or i1 %lt, %ge
  br i1 %bad, label %zero, label %get
get:
  %off = add i64 %eff, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %slot
  ret i64 %v
zero:
  ret i64 0
}

define internal i64 @tsp_comparable_cmp_slot(i64 %w) {
entry:
  %slot = call i64 @tsp_class_slot(i64 %w, ptr @.tsp_class_comparable_cmp_slots)
  ret i64 %slot
}

define internal i64 @tsp_equatable_eq_slot(i64 %w) {
entry:
  %slot = call i64 @tsp_class_slot(i64 %w, ptr @.tsp_class_equatable_eq_slots)
  ret i64 %slot
}

define internal i64 @tsp_eq_tsp(i64 %a, i64 %b, i64 %kind) {
entry:
  %is_str = icmp eq i64 %kind, 2
  br i1 %is_str, label %str_cmp, label %not_str
str_cmp:
  %sr = call i64 @tsp_val_eq(i64 %a, i64 %b, i64 2)
  ret i64 %sr
not_str:
  %is_float = icmp eq i64 %kind, 3
  br i1 %is_float, label %float_cmp, label %hard
float_cmp:
  %fr = call i64 @tsp_val_eq(i64 %a, i64 %b, i64 3)
  ret i64 %fr
hard:
  %same = icmp eq i64 %a, %b
  br i1 %same, label %ret_true, label %try_equatable
try_equatable:
  %slot = call i64 @tsp_equatable_eq_slot(i64 %a)
  %has_slot = icmp sge i64 %slot, 0
  br i1 %has_slot, label %call_equals, label %ret_false
call_equals:
  %obj = inttoptr i64 %a to ptr
  %vtf = getelementptr inbounds i64, ptr %obj, i64 1
  %vt = load ptr, ptr %vtf
  %fslot = getelementptr inbounds ptr, ptr %vt, i64 %slot
  %fn = load ptr, ptr %fslot
  %argv = alloca [2 x i64]
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %a, ptr %a0
  store i64 %b, ptr %a1
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %res = call i64 %fn(ptr null, i64 2, ptr %ap)
  %truthy = icmp ne i64 %res, 0
  %out = zext i1 %truthy to i64
  ret i64 %out
ret_true:
  ret i64 1
ret_false:
  ret i64 0
}

define internal i64 @tsp_svz_eq(i64 %a, i64 %b, i64 %kind) {
entry:
  %is_str = icmp eq i64 %kind, 2
  br i1 %is_str, label %str_cmp, label %not_str
str_cmp:
  %sr = call i64 @tsp_val_eq(i64 %a, i64 %b, i64 2)
  ret i64 %sr
not_str:
  %is_float = icmp eq i64 %kind, 3
  br i1 %is_float, label %float_cmp, label %word_cmp
float_cmp:
  %af = bitcast i64 %a to double
  %bf = bitcast i64 %b to double
  %a_nan = fcmp uno double %af, %af
  %b_nan = fcmp uno double %bf, %bf
  %both_nan = and i1 %a_nan, %b_nan
  %feq = fcmp oeq double %af, %bf
  %fres = or i1 %feq, %both_nan
  %fr = zext i1 %fres to i64
  ret i64 %fr
word_cmp:
  %wr = call i64 @tsp_eq_tsp(i64 %a, i64 %b, i64 %kind)
  ret i64 %wr
}

define internal i64 @tsp_array_find_index(ptr %arr, i64 %val, i64 %from, i64 %last, i64 %kind) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %notfound, label %go
go:
  %len = load i64, ptr %arr
  %islast = icmp ne i64 %last, 0
  br i1 %islast, label %last_init, label %fwd_init
fwd_init:
  %fn = icmp slt i64 %from, 0
  %fadd = add i64 %len, %from
  %f0raw = select i1 %fn, i64 %fadd, i64 %from
  %f0neg = icmp slt i64 %f0raw, 0
  %f0 = select i1 %f0neg, i64 0, i64 %f0raw
  %ipf = alloca i64
  store i64 %f0, ptr %ipf
  br label %fchk
fchk:
  %fi = load i64, ptr %ipf
  %fmore = icmp slt i64 %fi, %len
  br i1 %fmore, label %fbody, label %notfound
fbody:
  %foff = add i64 %fi, 1
  %fslot = getelementptr inbounds i64, ptr %arr, i64 %foff
  %fv = load i64, ptr %fslot
  %feq = call i64 @tsp_eq_tsp(i64 %fv, i64 %val, i64 %kind)
  %fok = icmp ne i64 %feq, 0
  br i1 %fok, label %foundf, label %fnext
foundf:
  ret i64 %fi
fnext:
  %fni = add i64 %fi, 1
  store i64 %fni, ptr %ipf
  br label %fchk
last_init:
  %ln = icmp slt i64 %from, 0
  %lcap = sub i64 %len, 1
  %ladd = add i64 %len, %from
  %lsel = select i1 %ln, i64 %ladd, i64 %from
  %lpos = icmp sgt i64 %lsel, %lcap
  %lstart = select i1 %lpos, i64 %lcap, i64 %lsel
  %ipl = alloca i64
  store i64 %lstart, ptr %ipl
  br label %lchk
lchk:
  %li = load i64, ptr %ipl
  %lmore = icmp sge i64 %li, 0
  br i1 %lmore, label %lbody, label %notfound
lbody:
  %loff = add i64 %li, 1
  %lslot = getelementptr inbounds i64, ptr %arr, i64 %loff
  %lv = load i64, ptr %lslot
  %leq = call i64 @tsp_eq_tsp(i64 %lv, i64 %val, i64 %kind)
  %lok = icmp ne i64 %leq, 0
  br i1 %lok, label %foundl, label %lnext
foundl:
  ret i64 %li
lnext:
  %lni = sub i64 %li, 1
  store i64 %lni, ptr %ipl
  br label %lchk
notfound:
  ret i64 -1
}

define internal i64 @tsp_array_find_last(ptr %arr, i64 %clos, i64 %want_index) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %notfound, label %go
go:
  %len = load i64, ptr %arr
  %argv = alloca [3 x i64]
  %ip = alloca i64
  %last = sub i64 %len, 1
  store i64 %last, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp sge i64 %i, 0
  br i1 %more, label %body, label %notfound
body:
  %off = add i64 %i, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %slot
  %a0 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 1
  %a2 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 2
  store i64 %v, ptr %a0
  store i64 %i, ptr %a1
  %arrw = ptrtoint ptr %arr to i64
  store i64 %arrw, ptr %a2
  %ap = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %res = call i64 @tsp_call_handler(i64 %clos, i64 3, ptr %ap)
  %hit = icmp ne i64 %res, 0
  br i1 %hit, label %found, label %next
found:
  %wi = icmp ne i64 %want_index, 0
  %fr = select i1 %wi, i64 %i, i64 %v
  ret i64 %fr
next:
  %ni = sub i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
notfound:
  %wi2 = icmp ne i64 %want_index, 0
  %mr = select i1 %wi2, i64 -1, i64 0
  ret i64 %mr
}

define internal i64 @tsp_array_includes(ptr %arr, i64 %val, i64 %from, i64 %kind) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %notfound, label %go
go:
  %len = load i64, ptr %arr
  %fneg = icmp slt i64 %from, 0
  %fadd = add i64 %len, %from
  %fsel = select i1 %fneg, i64 %fadd, i64 %from
  %fclamp = icmp slt i64 %fsel, 0
  %start = select i1 %fclamp, i64 0, i64 %fsel
  %ip = alloca i64
  store i64 %start, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %notfound
body:
  %off = add i64 %i, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %slot
  %eq = call i64 @tsp_svz_eq(i64 %v, i64 %val, i64 %kind)
  %hit = icmp ne i64 %eq, 0
  br i1 %hit, label %found, label %next
found:
  ret i64 1
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
notfound:
  ret i64 0
}

define internal ptr @tsp_array_concat2(ptr %a, ptr %b) {
entry:
  %out = call ptr @tsp_array_empty()
  %a1 = call ptr @tsp_array_append_all(ptr %out, ptr %a)
  %a2 = call ptr @tsp_array_append_all(ptr %a1, ptr %b)
  ret ptr %a2
}

define internal ptr @tsp_array_copy(ptr %a) {
entry:
  %out = call ptr @tsp_array_empty()
  %r = call ptr @tsp_array_append_all(ptr %out, ptr %a)
  ret ptr %r
}

define internal ptr @tsp_value_to_string_heuristic(i64 %v) {
entry:
  %heap = call i64 @tsp_is_heap_ptr(i64 %v)
  %static = call i64 @tsp_is_static_string_ptr(i64 %v)
  %hasheap = icmp ne i64 %heap, 0
  %hasstatic = icmp ne i64 %static, 0
  %hasptr = or i1 %hasheap, %hasstatic
  br i1 %hasptr, label %asstr, label %asnum
asstr:
  %p = inttoptr i64 %v to ptr
  ret ptr %p
asnum:
  %s = call ptr @tsp_int_to_string_heap(i64 %v)
  ret ptr %s
}

define internal ptr @tsp_array_join(ptr %arr, ptr %sep) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %empty, label %go
empty:
  ret ptr @.tsp_empty_str
go:
  %sepuse = icmp eq ptr %sep, null
  %sepv = select i1 %sepuse, ptr @.tsp_comma_str, ptr %sep
  %len = load i64, ptr %arr
  %out = call ptr @tsp_alloc(i64 1)
  store i8 0, ptr %out
  %outp = alloca ptr
  store ptr %out, ptr %outp
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %fin
body:
  %first = icmp eq i64 %i, 0
  br i1 %first, label %nostr, label %putsep
putsep:
  %curp = load ptr, ptr %outp
  %c1 = call ptr @tsp_string_concat(ptr %curp, ptr %sepv)
  store ptr %c1, ptr %outp
  br label %nostr
nostr:
  %off = add i64 %i, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %slot
  %vs = call ptr @tsp_value_to_string_heuristic(i64 %v)
  %curp2 = load ptr, ptr %outp
  %c2 = call ptr @tsp_string_concat(ptr %curp2, ptr %vs)
  store ptr %c2, ptr %outp
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
fin:
  %res = load ptr, ptr %outp
  ret ptr %res
}

define internal ptr @tsp_array_reverse(ptr %arr) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %done, label %go
go:
  %len = load i64, ptr %arr
  %ip = alloca i64
  %jp = alloca i64
  store i64 0, ptr %ip
  %l1 = sub i64 %len, 1
  store i64 %l1, ptr %jp
  br label %loop
loop:
  %i = load i64, ptr %ip
  %j = load i64, ptr %jp
  %more = icmp slt i64 %i, %j
  br i1 %more, label %body, label %done
body:
  %ioff = add i64 %i, 1
  %joff = add i64 %j, 1
  %isl = getelementptr inbounds i64, ptr %arr, i64 %ioff
  %jsl = getelementptr inbounds i64, ptr %arr, i64 %joff
  %iv = load i64, ptr %isl
  %jv = load i64, ptr %jsl
  store i64 %jv, ptr %isl
  store i64 %iv, ptr %jsl
  %ni = add i64 %i, 1
  %nj = sub i64 %j, 1
  store i64 %ni, ptr %ip
  store i64 %nj, ptr %jp
  br label %loop
done:
  ret ptr %arr
}

define internal ptr @tsp_array_fill(ptr %arr, i64 %val, i64 %start, i64 %end) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %done, label %go
go:
  %len = load i64, ptr %arr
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
  %ip = alloca i64
  store i64 %s5, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %e5
  br i1 %more, label %body, label %done
body:
  %off = add i64 %i, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  store i64 %val, ptr %slot
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret ptr %arr
}

define internal ptr @tsp_array_splice(ptr %arr, i64 %start, i64 %del, ptr %items, ptr %out_removed) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %nullcase, label %go
nullcase:
  %e = call ptr @tsp_array_empty()
  store ptr %e, ptr %out_removed
  ret ptr %e
go:
  %len = load i64, ptr %arr
  %sneg = icmp slt i64 %start, 0
  %sadd = add i64 %len, %start
  %s1 = select i1 %sneg, i64 %sadd, i64 %start
  %s2 = icmp slt i64 %s1, 0
  %s3 = select i1 %s2, i64 0, i64 %s1
  %s4 = icmp sgt i64 %s3, %len
  %s5 = select i1 %s4, i64 %len, i64 %s3
  %rem = sub i64 %len, %s5
  %dneg = icmp slt i64 %del, 0
  %d0 = select i1 %dneg, i64 0, i64 %del
  %d1 = icmp sgt i64 %d0, %rem
  %d2 = select i1 %d1, i64 %rem, i64 %d0
  %removed = call ptr @tsp_array_slice(ptr %arr, i64 %s5, i64 %d2)
  store ptr %removed, ptr %out_removed
  %result = call ptr @tsp_array_empty()
  %prefix = call ptr @tsp_array_slice(ptr %arr, i64 0, i64 %s5)
  %r1 = call ptr @tsp_array_append_all(ptr %result, ptr %prefix)
  %r2 = call ptr @tsp_array_append_all(ptr %r1, ptr %items)
  %tail_start = add i64 %s5, %d2
  %tail_len = sub i64 %len, %tail_start
  %tail = call ptr @tsp_array_slice(ptr %arr, i64 %tail_start, i64 %tail_len)
  %r3 = call ptr @tsp_array_append_all(ptr %r2, ptr %tail)
  ret ptr %r3
}

define internal ptr @tsp_array_copy_within(ptr %arr, i64 %target, i64 %start, i64 %end) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %done, label %go
go:
  %len = load i64, ptr %arr
  %tneg = icmp slt i64 %target, 0
  %tadd = add i64 %len, %target
  %t1 = select i1 %tneg, i64 %tadd, i64 %target
  %t2 = icmp slt i64 %t1, 0
  %t3 = select i1 %t2, i64 0, i64 %t1
  %t4 = icmp sgt i64 %t3, %len
  %tn = select i1 %t4, i64 %len, i64 %t3
  %sneg = icmp slt i64 %start, 0
  %sadd = add i64 %len, %start
  %s1 = select i1 %sneg, i64 %sadd, i64 %start
  %s2 = icmp slt i64 %s1, 0
  %s3 = select i1 %s2, i64 0, i64 %s1
  %s4 = icmp sgt i64 %s3, %len
  %sn = select i1 %s4, i64 %len, i64 %s3
  %eneg = icmp slt i64 %end, 0
  %eadd = add i64 %len, %end
  %e1 = select i1 %eneg, i64 %eadd, i64 %end
  %e2 = icmp slt i64 %e1, 0
  %e3 = select i1 %e2, i64 0, i64 %e1
  %e4 = icmp sgt i64 %e3, %len
  %en = select i1 %e4, i64 %len, i64 %e3
  %srclen = sub i64 %en, %sn
  %dstlen = sub i64 %len, %tn
  %min1 = icmp slt i64 %srclen, %dstlen
  %count = select i1 %min1, i64 %srclen, i64 %dstlen
  %has = icmp sgt i64 %count, 0
  br i1 %has, label %copy, label %done
copy:
  %src_off = add i64 %sn, 1
  %dst_off = add i64 %tn, 1
  %src = getelementptr inbounds i64, ptr %arr, i64 %src_off
  %dst = getelementptr inbounds i64, ptr %arr, i64 %dst_off
  %bytes = shl i64 %count, 3
  call void @llvm.memmove.p0.p0.i64(ptr %dst, ptr %src, i64 %bytes, i1 false)
  br label %done
done:
  ret ptr %arr
}

define internal ptr @tsp_array_with(ptr %arr, i64 %idx, i64 %val) {
entry:
  %copy = call ptr @tsp_array_copy(ptr %arr)
  %len = load i64, ptr %copy
  %neg = icmp slt i64 %idx, 0
  %adj = add i64 %len, %idx
  %eff = select i1 %neg, i64 %adj, i64 %idx
  %lt = icmp slt i64 %eff, 0
  %ge = icmp sge i64 %eff, %len
  %bad = or i1 %lt, %ge
  br i1 %bad, label %trap, label %set
set:
  %off = add i64 %eff, 1
  %slot = getelementptr inbounds i64, ptr %copy, i64 %off
  store i64 %val, ptr %slot
  ret ptr %copy
trap:
  call void @tsp_trap(ptr @.tsp_trap_oob_str)
  unreachable
}

define internal ptr @tsp_array_to_spliced(ptr %arr, i64 %start, i64 %skip, ptr %items) {
entry:
  %copy = call ptr @tsp_array_copy(ptr %arr)
  %removed_slot = alloca ptr
  %result = call ptr @tsp_array_splice(ptr %copy, i64 %start, i64 %skip, ptr %items, ptr %removed_slot)
  ret ptr %result
}

define internal ptr @tsp_array_from_map(ptr %arr, i64 %clos) {
entry:
  %mapped = call ptr @tsp_array_map(ptr %arr, i64 %clos)
  ret ptr %mapped
}

define internal i64 @tsp_array_sum(ptr %arr) {
entry:
  %len = load i64, ptr %arr
  %sum = alloca i64
  store i64 0, ptr %sum
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %off = add i64 %i, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %slot
  %s = load i64, ptr %sum
  %ns = add i64 %s, %v
  store i64 %ns, ptr %sum
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  %r = load i64, ptr %sum
  ret i64 %r
}

define internal void @tsp_array_foreach(ptr %arr, i64 %clos) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %done, label %go
go:
  %len = load i64, ptr %arr
  %argv = alloca [3 x i64]
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %off = add i64 %i, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %slot
  %a0 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 1
  %a2 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 2
  store i64 %v, ptr %a0
  store i64 %i, ptr %a1
  %arrw = ptrtoint ptr %arr to i64
  store i64 %arrw, ptr %a2
  %ap = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %res = call i64 @tsp_call_handler(i64 %clos, i64 3, ptr %ap)
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret void
}

define internal ptr @tsp_array_map(ptr %arr, i64 %clos) {
entry:
  %out = call ptr @tsp_array_empty()
  %outp = alloca ptr
  store ptr %out, ptr %outp
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %done, label %go
go:
  %len = load i64, ptr %arr
  %argv = alloca [3 x i64]
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %off = add i64 %i, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %slot
  %a0 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 1
  %a2 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 2
  store i64 %v, ptr %a0
  store i64 %i, ptr %a1
  %arrw = ptrtoint ptr %arr to i64
  store i64 %arrw, ptr %a2
  %ap = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %res = call i64 @tsp_call_handler(i64 %clos, i64 3, ptr %ap)
  %curout = load ptr, ptr %outp
  %pushed = call ptr @tsp_array_push(ptr %curout, i64 %res)
  store ptr %pushed, ptr %outp
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  %rout = load ptr, ptr %outp
  ret ptr %rout
}

define internal ptr @tsp_array_filter(ptr %arr, i64 %clos) {
entry:
  %out = call ptr @tsp_array_empty()
  %outp = alloca ptr
  store ptr %out, ptr %outp
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %done, label %go
go:
  %len = load i64, ptr %arr
  %argv = alloca [3 x i64]
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %off = add i64 %i, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %slot
  %a0 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 1
  %a2 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 2
  store i64 %v, ptr %a0
  store i64 %i, ptr %a1
  %arrw = ptrtoint ptr %arr to i64
  store i64 %arrw, ptr %a2
  %ap = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %res = call i64 @tsp_call_handler(i64 %clos, i64 3, ptr %ap)
  %keep = icmp ne i64 %res, 0
  br i1 %keep, label %push, label %next
push:
  %curout2 = load ptr, ptr %outp
  %pushed = call ptr @tsp_array_push(ptr %curout2, i64 %v)
  store ptr %pushed, ptr %outp
  br label %next
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  %rout2 = load ptr, ptr %outp
  ret ptr %rout2
}

define internal i64 @tsp_array_find(ptr %arr, i64 %clos, i64 %want_index) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %notfound, label %go
go:
  %len = load i64, ptr %arr
  %argv = alloca [3 x i64]
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %notfound
body:
  %off = add i64 %i, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %slot
  %a0 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 1
  %a2 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 2
  store i64 %v, ptr %a0
  store i64 %i, ptr %a1
  %arrw = ptrtoint ptr %arr to i64
  store i64 %arrw, ptr %a2
  %ap = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %res = call i64 @tsp_call_handler(i64 %clos, i64 3, ptr %ap)
  %hit = icmp ne i64 %res, 0
  br i1 %hit, label %found, label %next
found:
  %wi = icmp ne i64 %want_index, 0
  %fr = select i1 %wi, i64 %i, i64 %v
  ret i64 %fr
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
notfound:
  %missidx = select i1 true, i64 -1, i64 -1
  %wi2 = icmp ne i64 %want_index, 0
  %mr = select i1 %wi2, i64 -1, i64 0
  ret i64 %mr
}

define internal i64 @tsp_array_some_every(ptr %arr, i64 %clos, i64 %want_every) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %empty, label %go
empty:
  %er = icmp ne i64 %want_every, 0
  %erv = zext i1 %er to i64
  ret i64 %erv
go:
  %len = load i64, ptr %arr
  %argv = alloca [3 x i64]
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %alldone
body:
  %off = add i64 %i, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %slot
  %a0 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 1
  %a2 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 2
  store i64 %v, ptr %a0
  store i64 %i, ptr %a1
  %arrw = ptrtoint ptr %arr to i64
  store i64 %arrw, ptr %a2
  %ap = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %res = call i64 @tsp_call_handler(i64 %clos, i64 3, ptr %ap)
  %truth = icmp ne i64 %res, 0
  %we = icmp ne i64 %want_every, 0
  br i1 %we, label %every_chk, label %some_chk
some_chk:
  br i1 %truth, label %ret_true, label %next
every_chk:
  br i1 %truth, label %next, label %ret_false
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
ret_true:
  ret i64 1
ret_false:
  ret i64 0
alldone:
  %rall = icmp ne i64 %want_every, 0
  %rallv = zext i1 %rall to i64
  ret i64 %rallv
}

define internal i64 @tsp_array_reduce(ptr %arr, i64 %clos, i64 %init, i64 %has_init, i64 %right) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %null_arr, label %go
null_arr:
  %null_hasinit = icmp ne i64 %has_init, 0
  br i1 %null_hasinit, label %ret_init, label %trap_empty
ret_init:
  ret i64 %init
trap_empty:
  call void @tsp_trap(ptr @.tsp_trap_empty_reduce_str)
  unreachable
go:
  %len = load i64, ptr %arr
  %argv = alloca [2 x i64]
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %ip = alloca i64
  %acc = alloca i64
  %hasinit = icmp ne i64 %has_init, 0
  %hasany = icmp sgt i64 %len, 0
  %useinit = and i1 %hasinit, true
  br i1 %hasinit, label %store_acc_init, label %no_init_chk
store_acc_init:
  store i64 %init, ptr %acc
  %start_idx = icmp ne i64 %right, 0
  %s0 = sub i64 %len, 1
  %startv = select i1 %start_idx, i64 %s0, i64 0
  store i64 %startv, ptr %ip
  br label %loop
no_init_chk:
  br i1 %hasany, label %first_elem, label %trap_empty2
trap_empty2:
  call void @tsp_trap(ptr @.tsp_trap_empty_reduce_str)
  unreachable
first_elem:
  %right1 = icmp ne i64 %right, 0
  %lastidx = sub i64 %len, 1
  %seedoff = select i1 %right1, i64 %lastidx, i64 0
  %seedslot = getelementptr inbounds i64, ptr %arr, i64 %seedoff
  %seedv = load i64, ptr %seedslot
  store i64 %seedv, ptr %acc
  %nextidx = sub i64 %lastidx, 1
  %ipv = select i1 %right1, i64 %nextidx, i64 1
  store i64 %ipv, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %isright = icmp ne i64 %right, 0
  br i1 %isright, label %chk_right, label %chk_left
chk_left:
  %lmore = icmp slt i64 %i, %len
  br i1 %lmore, label %body, label %finish
chk_right:
  %rmore = icmp sge i64 %i, 0
  br i1 %rmore, label %body, label %finish
body:
  %off = add i64 %i, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %slot
  %a = load i64, ptr %acc
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %a, ptr %a0
  store i64 %v, ptr %a1
  %res = call i64 @tsp_call_handler(i64 %clos, i64 2, ptr %ap)
  store i64 %res, ptr %acc
  %isright2 = icmp ne i64 %right, 0
  %ni = add i64 %i, 1
  %pi = sub i64 %i, 1
  %nexti = select i1 %isright2, i64 %pi, i64 %ni
  store i64 %nexti, ptr %ip
  br label %loop
finish:
  %r = load i64, ptr %acc
  ret i64 %r
}

define internal ptr @tsp_array_flat(ptr %arr, i64 %depth) {
entry:
  %neg = icmp slt i64 %depth, 0
  br i1 %neg, label %trap_neg, label %ok
trap_neg:
  call void @tsp_trap(ptr @.tsp_trap_negative_depth_str)
  unreachable
ok:
  %out = call ptr @tsp_array_empty()
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %done, label %go
go:
  %flat = call ptr @tsp_array_flat_into(ptr %out, ptr %arr, i64 %depth)
  ret ptr %flat
done:
  ret ptr %out
}

define internal ptr @tsp_array_flat_into(ptr %out, ptr %src, i64 %depth) {
entry:
  %len = load i64, ptr %src
  %ip = alloca i64
  store i64 0, ptr %ip
  %res = alloca ptr
  store ptr %out, ptr %res
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %off = add i64 %i, 1
  %slot = getelementptr inbounds i64, ptr %src, i64 %off
  %v = load i64, ptr %slot
  %isptr = call i64 @tsp_is_array(i64 %v)
  %hasdepth = icmp sgt i64 %depth, 0
  %isptr_b = icmp ne i64 %isptr, 0
  %isarr = and i1 %isptr_b, %hasdepth
  br i1 %isarr, label %recurse, label %append
recurse:
  %sub = inttoptr i64 %v to ptr
  %cur = load ptr, ptr %res
  %nd = sub i64 %depth, 1
  %flattened = call ptr @tsp_array_flat_into(ptr %cur, ptr %sub, i64 %nd)
  store ptr %flattened, ptr %res
  br label %next
append:
  %cur2 = load ptr, ptr %res
  %pushed = call ptr @tsp_array_push(ptr %cur2, i64 %v)
  store ptr %pushed, ptr %res
  br label %next
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  %r = load ptr, ptr %res
  ret ptr %r
}

define internal ptr @tsp_array_flat_map(ptr %arr, i64 %clos) {
entry:
  %mapped = call ptr @tsp_array_map(ptr %arr, i64 %clos)
  %flat = call ptr @tsp_array_flat(ptr %mapped, i64 1)
  ret ptr %flat
}

; ===== Array sorting / Ordering contract =====
; Ordering: Less = 0, Equal = 1, Greater = 2, Unordered = 3.
define internal i64 @tsp_string_ordering(ptr %a, ptr %b) {
entry:
  %c = call i32 @tsp_string_compare_utf16(ptr %a, ptr %b)
  %zero = icmp eq i32 %c, 0
  %neg = icmp slt i32 %c, 0
  %ord = select i1 %neg, i64 0, i64 2
  %res = select i1 %zero, i64 1, i64 %ord
  ret i64 %res
}

define internal i64 @tsp_default_ordering(i64 %a, i64 %b, i64 %kind) {
entry:
  %is_float = icmp eq i64 %kind, 3
  br i1 %is_float, label %float_cmp, label %not_float
float_cmp:
  %af = bitcast i64 %a to double
  %bf = bitcast i64 %b to double
  %r = call i64 @tsp_float_compare(double %af, double %bf)
  ret i64 %r
not_float:
  %is_str = icmp eq i64 %kind, 2
  br i1 %is_str, label %str_cmp, label %int_or_obj
str_cmp:
  %ap = inttoptr i64 %a to ptr
  %bp = inttoptr i64 %b to ptr
  %sr = call i64 @tsp_string_ordering(ptr %ap, ptr %bp)
  ret i64 %sr
int_or_obj:
  %is_int = icmp eq i64 %kind, 1
  br i1 %is_int, label %int_cmp, label %obj_cmp
int_cmp:
  %ir = call i64 @tsp_int_compare(i64 %a, i64 %b)
  ret i64 %ir
obj_cmp:
  %slot = call i64 @tsp_comparable_cmp_slot(i64 %a)
  %present = icmp sge i64 %slot, 0
  br i1 %present, label %call_cmp, label %trap
call_cmp:
  %obj = inttoptr i64 %a to ptr
  %vtf = getelementptr inbounds i64, ptr %obj, i64 1
  %vt = load ptr, ptr %vtf
  %fslot = getelementptr inbounds ptr, ptr %vt, i64 %slot
  %fn = load ptr, ptr %fslot
  %argv = alloca [2 x i64]
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %a, ptr %a0
  store i64 %b, ptr %a1
  %ap2 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %res = call i64 %fn(ptr null, i64 2, ptr %ap2)
  ret i64 %res
trap:
  call void @tsp_trap(ptr @.tsp_trap_oob_str)
  unreachable
}

define internal i64 @tsp_check_ordering(i64 %ord) {
entry:
  %unordered = icmp eq i64 %ord, 3
  br i1 %unordered, label %trap, label %ok
trap:
  call void @tsp_trap(ptr @.tsp_trap_unordered_str)
  unreachable
ok:
  ret i64 %ord
}

; Stable insertion sort using the Ordering contract (Less = 0, Equal = 1,
; Greater = 2, Unordered = 3).
define internal ptr @tsp_array_sort(ptr %arr, i64 %cmpclos, i64 %kind) {
entry:
  %isn = icmp eq ptr %arr, null
  br i1 %isn, label %done, label %go
go:
  %len = load i64, ptr %arr
  %has_cmp = icmp ne i64 %cmpclos, 0
  %argv = alloca [2 x i64]
  %ip = alloca i64
  store i64 1, ptr %ip
  br label %outer
outer:
  %i = load i64, ptr %ip
  %iok = icmp slt i64 %i, %len
  br i1 %iok, label %body, label %done
body:
  %off = add i64 %i, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  %key = load i64, ptr %slot
  %jp = alloca i64
  %j0 = sub i64 %i, 1
  store i64 %j0, ptr %jp
  br label %inner
inner:
  %j = load i64, ptr %jp
  %jok = icmp sge i64 %j, 0
  br i1 %jok, label %cmp_init, label %place
cmp_init:
  %joff = add i64 %j, 1
  %jslot = getelementptr inbounds i64, ptr %arr, i64 %joff
  %cur = load i64, ptr %jslot
  br i1 %has_cmp, label %call_cmp, label %default_cmp
call_cmp:
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %cur, ptr %a0
  store i64 %key, ptr %a1
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %raw = call i64 @tsp_call_handler(i64 %cmpclos, i64 2, ptr %ap)
  %ord = call i64 @tsp_check_ordering(i64 %raw)
  br label %cmp_done
default_cmp:
  %ord2 = call i64 @tsp_default_ordering(i64 %cur, i64 %key, i64 %kind)
  %ord3 = call i64 @tsp_check_ordering(i64 %ord2)
  br label %cmp_done
cmp_done:
  %ordv = phi i64 [ %ord, %call_cmp ], [ %ord3, %default_cmp ]
  %greater = icmp eq i64 %ordv, 2
  br i1 %greater, label %shift, label %place
shift:
  %nextoff = add i64 %j, 2
  %nextslot = getelementptr inbounds i64, ptr %arr, i64 %nextoff
  store i64 %cur, ptr %nextslot
  %nj = sub i64 %j, 1
  store i64 %nj, ptr %jp
  br label %inner
place:
  %pj = load i64, ptr %jp
  %poff = add i64 %pj, 2
  %pslot = getelementptr inbounds i64, ptr %arr, i64 %poff
  store i64 %key, ptr %pslot
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %outer
done:
  ret ptr %arr
}

; ===== Hashable Map / Set key protocol helpers =====
define internal i64 @tsp_class_slot(i64 %w, ptr %slots) {
entry:
  %zero = icmp eq i64 %w, 0
  br i1 %zero, label %ret_neg, label %check_heap
check_heap:
  %heap = call i64 @tsp_is_heap_ptr(i64 %w)
  %is_heap = icmp ne i64 %heap, 0
  br i1 %is_heap, label %read_cid, label %ret_neg
read_cid:
  %obj = inttoptr i64 %w to ptr
  %cid = load i64, ptr %obj
  %gt = icmp sgt i64 %cid, 0
  %len = load i64, ptr @.tsp_class_table_len
  %lt = icmp slt i64 %cid, %len
  %ok = and i1 %gt, %lt
  br i1 %ok, label %check_vtable, label %ret_neg
check_vtable:
  %vt_field = getelementptr inbounds i64, ptr %obj, i64 1
  %vt = load ptr, ptr %vt_field
  %expected_slot = getelementptr inbounds ptr, ptr @.tsp_class_vtables, i64 %cid
  %expected = load ptr, ptr %expected_slot
  %same_vt = icmp eq ptr %vt, %expected
  br i1 %same_vt, label %load_slot, label %ret_neg
load_slot:
  %slot_p = getelementptr inbounds i64, ptr %slots, i64 %cid
  %slot = load i64, ptr %slot_p
  ret i64 %slot
ret_neg:
  ret i64 -1
}

define internal i64 @tsp_hashable_eq_slot(i64 %w) {
entry:
  %slot = call i64 @tsp_class_slot(i64 %w, ptr @.tsp_class_hashable_eq_slots)
  ret i64 %slot
}

define internal i64 @tsp_hashable_hash_slot(i64 %w) {
entry:
  %slot = call i64 @tsp_class_slot(i64 %w, ptr @.tsp_class_hashable_hash_slots)
  ret i64 %slot
}

define internal i64 @tsp_hashable_hash(i64 %w) {
entry:
  %slot = call i64 @tsp_hashable_hash_slot(i64 %w)
  %missing = icmp slt i64 %slot, 0
  br i1 %missing, label %ret_zero, label %do_call
do_call:
  %obj = inttoptr i64 %w to ptr
  %vt_field = getelementptr inbounds i64, ptr %obj, i64 1
  %vt = load ptr, ptr %vt_field
  %fn_slot = getelementptr inbounds ptr, ptr %vt, i64 %slot
  %fn = load ptr, ptr %fn_slot
  %argv = alloca [1 x i64]
  %a0 = getelementptr inbounds [1 x i64], ptr %argv, i64 0, i64 0
  store i64 %w, ptr %a0
  %ap = getelementptr inbounds [1 x i64], ptr %argv, i64 0, i64 0
  %res = call i64 %fn(ptr null, i64 1, ptr %ap)
  ret i64 %res
ret_zero:
  ret i64 0
}

define internal i64 @tsp_hashable_equals(i64 %a, i64 %b) {
entry:
  %slot = call i64 @tsp_hashable_eq_slot(i64 %a)
  %missing = icmp slt i64 %slot, 0
  br i1 %missing, label %ret_zero, label %do_call
do_call:
  %obj = inttoptr i64 %a to ptr
  %vt_field = getelementptr inbounds i64, ptr %obj, i64 1
  %vt = load ptr, ptr %vt_field
  %fn_slot = getelementptr inbounds ptr, ptr %vt, i64 %slot
  %fn = load ptr, ptr %fn_slot
  %argv = alloca [2 x i64]
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  store i64 %a, ptr %a0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %b, ptr %a1
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %res = call i64 %fn(ptr null, i64 2, ptr %ap)
  %truthy = icmp ne i64 %res, 0
  %out = zext i1 %truthy to i64
  ret i64 %out
ret_zero:
  ret i64 0
}

define internal i64 @tsp_key_eq(i64 %a, i64 %b, i64 %kind) {
entry:
  %is_str = icmp eq i64 %kind, 2
  br i1 %is_str, label %str_cmp, label %not_str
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
not_str:
  %is_float = icmp eq i64 %kind, 3
  br i1 %is_float, label %float_cmp, label %hard
float_cmp:
  %af = bitcast i64 %a to double
  %bf = bitcast i64 %b to double
  %a_nan = fcmp uno double %af, %af
  %b_nan = fcmp uno double %bf, %bf
  %both_nan = and i1 %a_nan, %b_nan
  %feq = fcmp oeq double %af, %bf
  %fres = or i1 %feq, %both_nan
  %fr = zext i1 %fres to i64
  ret i64 %fr
hard:
  %same = icmp eq i64 %a, %b
  br i1 %same, label %ret_true, label %try_hashable
try_hashable:
  %a_slot = call i64 @tsp_hashable_eq_slot(i64 %a)
  %b_slot = call i64 @tsp_hashable_eq_slot(i64 %b)
  %a_ok = icmp sge i64 %a_slot, 0
  %b_ok = icmp sge i64 %b_slot, 0
  %both = and i1 %a_ok, %b_ok
  br i1 %both, label %cmp_hash, label %ret_false
cmp_hash:
  %ah = call i64 @tsp_hashable_hash(i64 %a)
  %bh = call i64 @tsp_hashable_hash(i64 %b)
  %heq = icmp eq i64 %ah, %bh
  br i1 %heq, label %call_equals, label %ret_false
call_equals:
  %eqr = call i64 @tsp_hashable_equals(i64 %a, i64 %b)
  ret i64 %eqr
ret_true:
  ret i64 1
ret_false:
  ret i64 0
}

define internal i64 @tsp_map_find_h(ptr %m, i64 %key, i64 %kind) {
entry:
  %len = load i64, ptr %m
  %kslot = getelementptr inbounds i64, ptr %m, i64 2
  %tslot = getelementptr inbounds i64, ptr %m, i64 4
  %kw = load i64, ptr %kslot
  %tw = load i64, ptr %tslot
  %keys = inttoptr i64 %kw to ptr
  %kinds = inttoptr i64 %tw to ptr
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %notfound
body:
  %kp = getelementptr inbounds i64, ptr %keys, i64 %i
  %kv = load i64, ptr %kp
  %tp = getelementptr inbounds i64, ptr %kinds, i64 %i
  %kvkind = load i64, ptr %tp
  %eq = call i64 @tsp_key_eq(i64 %kv, i64 %key, i64 %kvkind)
  %is = icmp ne i64 %eq, 0
  br i1 %is, label %found, label %next
found:
  ret i64 %i
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
notfound:
  ret i64 -1
}

define internal i64 @tsp_map_set_h(ptr %m, i64 %key, i64 %val, i64 %kind) {
entry:
  %idx = call i64 @tsp_map_find_h(ptr %m, i64 %key, i64 %kind)
  %found = icmp sge i64 %idx, 0
  br i1 %found, label %update, label %insert
update:
  %vslot = getelementptr inbounds i64, ptr %m, i64 3
  %vw = load i64, ptr %vslot
  %vals = inttoptr i64 %vw to ptr
  %vp = getelementptr inbounds i64, ptr %vals, i64 %idx
  store i64 %val, ptr %vp
  %mw = ptrtoint ptr %m to i64
  ret i64 %mw
insert:
  call void @tsp_map_grow(ptr %m)
  %len = load i64, ptr %m
  %kslot = getelementptr inbounds i64, ptr %m, i64 2
  %vslot2 = getelementptr inbounds i64, ptr %m, i64 3
  %tslot = getelementptr inbounds i64, ptr %m, i64 4
  %kw = load i64, ptr %kslot
  %vw2 = load i64, ptr %vslot2
  %tw = load i64, ptr %tslot
  %keys = inttoptr i64 %kw to ptr
  %vals2 = inttoptr i64 %vw2 to ptr
  %kinds = inttoptr i64 %tw to ptr
  %kp = getelementptr inbounds i64, ptr %keys, i64 %len
  %vp2 = getelementptr inbounds i64, ptr %vals2, i64 %len
  %tp = getelementptr inbounds i64, ptr %kinds, i64 %len
  store i64 %key, ptr %kp
  store i64 %val, ptr %vp2
  store i64 %kind, ptr %tp
  %nl = add i64 %len, 1
  store i64 %nl, ptr %m
  %mw2 = ptrtoint ptr %m to i64
  ret i64 %mw2
}

define internal i64 @tsp_map_get_h(ptr %m, i64 %key, i64 %kind) {
entry:
  %idx = call i64 @tsp_map_find_h(ptr %m, i64 %key, i64 %kind)
  %found = icmp sge i64 %idx, 0
  br i1 %found, label %getv, label %missing
getv:
  %vslot = getelementptr inbounds i64, ptr %m, i64 3
  %vw = load i64, ptr %vslot
  %vals = inttoptr i64 %vw to ptr
  %vp = getelementptr inbounds i64, ptr %vals, i64 %idx
  %v = load i64, ptr %vp
  ret i64 %v
missing:
  ret i64 0
}

define internal i64 @tsp_map_has_h(ptr %m, i64 %key, i64 %kind) {
entry:
  %idx = call i64 @tsp_map_find_h(ptr %m, i64 %key, i64 %kind)
  %found = icmp sge i64 %idx, 0
  %r = zext i1 %found to i64
  ret i64 %r
}

define internal i64 @tsp_map_delete_h(ptr %m, i64 %key, i64 %kind) {
entry:
  %idx = call i64 @tsp_map_find_h(ptr %m, i64 %key, i64 %kind)
  %found = icmp sge i64 %idx, 0
  br i1 %found, label %del, label %no
del:
  %len = load i64, ptr %m
  %nl = sub i64 %len, 1
  %kslot = getelementptr inbounds i64, ptr %m, i64 2
  %vslot = getelementptr inbounds i64, ptr %m, i64 3
  %tslot = getelementptr inbounds i64, ptr %m, i64 4
  %kw = load i64, ptr %kslot
  %vw = load i64, ptr %vslot
  %tw = load i64, ptr %tslot
  %keys = inttoptr i64 %kw to ptr
  %vals = inttoptr i64 %vw to ptr
  %kinds = inttoptr i64 %tw to ptr
  %shift = sub i64 %nl, %idx
  %bytes = shl i64 %shift, 3
  %has = icmp sgt i64 %shift, 0
  br i1 %has, label %move, label %setlen
move:
  %src_idx = add i64 %idx, 1
  %kdst = getelementptr inbounds i64, ptr %keys, i64 %idx
  %ksrc = getelementptr inbounds i64, ptr %keys, i64 %src_idx
  %vdst = getelementptr inbounds i64, ptr %vals, i64 %idx
  %vsrc = getelementptr inbounds i64, ptr %vals, i64 %src_idx
  %tdst = getelementptr inbounds i64, ptr %kinds, i64 %idx
  %tsrc = getelementptr inbounds i64, ptr %kinds, i64 %src_idx
  call void @llvm.memmove.p0.p0.i64(ptr %kdst, ptr %ksrc, i64 %bytes, i1 false)
  call void @llvm.memmove.p0.p0.i64(ptr %vdst, ptr %vsrc, i64 %bytes, i1 false)
  call void @llvm.memmove.p0.p0.i64(ptr %tdst, ptr %tsrc, i64 %bytes, i1 false)
  br label %setlen
setlen:
  store i64 %nl, ptr %m
  ret i64 1
no:
  ret i64 0
}

define internal i64 @tsp_set_find_h(ptr %s, i64 %val, i64 %kind) {
entry:
  %len = load i64, ptr %s
  %vslot = getelementptr inbounds i64, ptr %s, i64 2
  %tslot = getelementptr inbounds i64, ptr %s, i64 3
  %vw = load i64, ptr %vslot
  %tw = load i64, ptr %tslot
  %vals = inttoptr i64 %vw to ptr
  %kinds = inttoptr i64 %tw to ptr
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %notfound
body:
  %vp = getelementptr inbounds i64, ptr %vals, i64 %i
  %vv = load i64, ptr %vp
  %tp = getelementptr inbounds i64, ptr %kinds, i64 %i
  %vk = load i64, ptr %tp
  %eq = call i64 @tsp_key_eq(i64 %vv, i64 %val, i64 %vk)
  %is = icmp ne i64 %eq, 0
  br i1 %is, label %found, label %next
found:
  ret i64 %i
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
notfound:
  ret i64 -1
}

define internal i64 @tsp_set_add_h(ptr %s, i64 %val, i64 %kind) {
entry:
  %idx = call i64 @tsp_set_find_h(ptr %s, i64 %val, i64 %kind)
  %found = icmp sge i64 %idx, 0
  br i1 %found, label %ret_s, label %insert
ret_s:
  %sw1 = ptrtoint ptr %s to i64
  ret i64 %sw1
insert:
  call void @tsp_set_grow(ptr %s)
  %len = load i64, ptr %s
  %vslot = getelementptr inbounds i64, ptr %s, i64 2
  %tslot = getelementptr inbounds i64, ptr %s, i64 3
  %vw = load i64, ptr %vslot
  %tw = load i64, ptr %tslot
  %vals = inttoptr i64 %vw to ptr
  %kinds = inttoptr i64 %tw to ptr
  %vp = getelementptr inbounds i64, ptr %vals, i64 %len
  %tp = getelementptr inbounds i64, ptr %kinds, i64 %len
  store i64 %val, ptr %vp
  store i64 %kind, ptr %tp
  %nl = add i64 %len, 1
  store i64 %nl, ptr %s
  %sw2 = ptrtoint ptr %s to i64
  ret i64 %sw2
}

define internal i64 @tsp_set_has_h(ptr %s, i64 %val, i64 %kind) {
entry:
  %idx = call i64 @tsp_set_find_h(ptr %s, i64 %val, i64 %kind)
  %found = icmp sge i64 %idx, 0
  %r = zext i1 %found to i64
  ret i64 %r
}

define internal i64 @tsp_set_delete_h(ptr %s, i64 %val, i64 %kind) {
entry:
  %idx = call i64 @tsp_set_find_h(ptr %s, i64 %val, i64 %kind)
  %found = icmp sge i64 %idx, 0
  br i1 %found, label %del, label %no
del:
  %len = load i64, ptr %s
  %nl = sub i64 %len, 1
  %vslot = getelementptr inbounds i64, ptr %s, i64 2
  %tslot = getelementptr inbounds i64, ptr %s, i64 3
  %vw = load i64, ptr %vslot
  %tw = load i64, ptr %tslot
  %vals = inttoptr i64 %vw to ptr
  %kinds = inttoptr i64 %tw to ptr
  %shift = sub i64 %nl, %idx
  %bytes = shl i64 %shift, 3
  %has = icmp sgt i64 %shift, 0
  br i1 %has, label %move, label %setlen
move:
  %src_idx = add i64 %idx, 1
  %vdst = getelementptr inbounds i64, ptr %vals, i64 %idx
  %vsrc = getelementptr inbounds i64, ptr %vals, i64 %src_idx
  %tdst = getelementptr inbounds i64, ptr %kinds, i64 %idx
  %tsrc = getelementptr inbounds i64, ptr %kinds, i64 %src_idx
  call void @llvm.memmove.p0.p0.i64(ptr %vdst, ptr %vsrc, i64 %bytes, i1 false)
  call void @llvm.memmove.p0.p0.i64(ptr %tdst, ptr %tsrc, i64 %bytes, i1 false)
  br label %setlen
setlen:
  store i64 %nl, ptr %s
  ret i64 1
no:
  ret i64 0
}

define internal ptr @tsp_map_clone(ptr %m) {
entry:
  %out = call ptr @tsp_map_init()
  %len = load i64, ptr %m
  %kslot = getelementptr inbounds i64, ptr %m, i64 2
  %vslot = getelementptr inbounds i64, ptr %m, i64 3
  %tslot = getelementptr inbounds i64, ptr %m, i64 4
  %kw = load i64, ptr %kslot
  %vw = load i64, ptr %vslot
  %tw = load i64, ptr %tslot
  %keys = inttoptr i64 %kw to ptr
  %vals = inttoptr i64 %vw to ptr
  %kinds = inttoptr i64 %tw to ptr
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %kp = getelementptr inbounds i64, ptr %keys, i64 %i
  %k = load i64, ptr %kp
  %vp = getelementptr inbounds i64, ptr %vals, i64 %i
  %v = load i64, ptr %vp
  %tp = getelementptr inbounds i64, ptr %kinds, i64 %i
  %kd = load i64, ptr %tp
  %r = call i64 @tsp_map_set_h(ptr %out, i64 %k, i64 %v, i64 %kd)
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret ptr %out
}

define internal ptr @tsp_set_clone(ptr %s) {
entry:
  %out = call ptr @tsp_set_init()
  %len = load i64, ptr %s
  %vslot = getelementptr inbounds i64, ptr %s, i64 2
  %tslot = getelementptr inbounds i64, ptr %s, i64 3
  %vw = load i64, ptr %vslot
  %tw = load i64, ptr %tslot
  %vals = inttoptr i64 %vw to ptr
  %kinds = inttoptr i64 %tw to ptr
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %vp = getelementptr inbounds i64, ptr %vals, i64 %i
  %v = load i64, ptr %vp
  %tp = getelementptr inbounds i64, ptr %kinds, i64 %i
  %kd = load i64, ptr %tp
  %r = call i64 @tsp_set_add_h(ptr %out, i64 %v, i64 %kd)
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret ptr %out
}
"#;
