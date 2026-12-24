//! Runtime helpers for `Iterator.Object`, `Iterator.from`, `Iterator.concat`
//! and the 11 default iterator helper methods.

pub(crate) fn stdlib_iterators_runtime_ir() -> &'static str {
    ITERATORS_IR
}

const ITERATORS_IR: &str = r#"
; ===== Iterator.Object helpers (map/filter/flatMap/take/drop/terminals) =====
@.tsp_iterator_done_result = private constant [2 x i64] [i64 1, i64 0]
@.tsp_trap_iterator_source_str = private unnamed_addr constant [53 x i8] c"Trap: Iterator.from requires an iterable or iterator\00"
@.tsp_trap_iterator_flatmap_str = private unnamed_addr constant [68 x i8] c"Trap: Iterator.flatMap callback must return an iterable or iterator\00"

define internal i64 @tsp_iterator_unused_thunk(ptr %env, i64 %argc, ptr %argv) {
entry:
  ret i64 0
}

define internal i64 @tsp_iterator_step_done() {
entry:
  ret i64 ptrtoint (ptr @.tsp_iterator_done_result to i64)
}

define internal i64 @tsp_iterator_step_yield(i64 %value) {
entry:
  %res = call ptr @tsp_alloc(i64 16)
  store i64 0, ptr %res
  %vp = getelementptr inbounds i64, ptr %res, i64 1
  store i64 %value, ptr %vp
  %w = ptrtoint ptr %res to i64
  ret i64 %w
}

define internal i64 @tsp_iterator_dispose_virtual(i64 %word, i64 %slot) {
entry:
  %bad0 = icmp eq i64 %word, 0
  %bad1 = icmp slt i64 %slot, 0
  %bad = or i1 %bad0, %bad1
  br i1 %bad, label %done, label %call
done:
  ret i64 0
call:
  %obj = inttoptr i64 %word to ptr
  %vtf = getelementptr inbounds i64, ptr %obj, i64 1
  %vt = load ptr, ptr %vtf
  %fslot = getelementptr inbounds ptr, ptr %vt, i64 %slot
  %fn = load ptr, ptr %fslot
  %argv = alloca i64
  store i64 %word, ptr %argv
  %res = call i64 %fn(ptr null, i64 1, ptr %argv)
  ret i64 %res
}

define internal i64 @tsp_iterator_is_object(i64 %word) {
entry:
  %zero = icmp eq i64 %word, 0
  br i1 %zero, label %no, label %check
check:
  %p = inttoptr i64 %word to ptr
  %cid = load i64, ptr %p
  %len = load i64, ptr @.tsp_class_table_len
  %pos = icmp sgt i64 %cid, 0
  %inb = icmp slt i64 %cid, %len
  %ok1 = and i1 %pos, %inb
  br i1 %ok1, label %vtcheck, label %no
vtcheck:
  %vtf = getelementptr inbounds i64, ptr %p, i64 1
  %vt = load ptr, ptr %vtf
  %slot = getelementptr inbounds ptr, ptr @.tsp_class_vtables, i64 %cid
  %expected = load ptr, ptr %slot
  %eq = icmp eq ptr %vt, %expected
  br i1 %eq, label %yes, label %no
yes:
  ret i64 1
no:
  ret i64 0
}

define internal i64 @tsp_iterator_is_helper_object(i64 %word) {
entry:
  %iso = call i64 @tsp_iterator_is_object(i64 %word)
  %notobj = icmp eq i64 %iso, 0
  br i1 %notobj, label %no, label %check
check:
  %p = inttoptr i64 %word to ptr
  %cid = load i64, ptr %p
  %lslot = getelementptr inbounds i64, ptr @.tsp_class_vtable_lens, i64 %cid
  %vlen = load i64, ptr %lslot
  %enough = icmp sgt i64 %vlen, 3
  br i1 %enough, label %thunk, label %no
thunk:
  %vtf = getelementptr inbounds i64, ptr %p, i64 1
  %vt = load ptr, ptr %vtf
  %f3slot = getelementptr inbounds ptr, ptr %vt, i64 3
  %fn = load ptr, ptr %f3slot
  %want = load ptr, ptr @.tsp_iter_helper_map_thunk
  %eq = icmp eq ptr %fn, %want
  br i1 %eq, label %yes, label %no
yes:
  ret i64 1
no:
  ret i64 0
}

define internal i64 @tsp_iterator_helper_alloc(i64 %kind) {
entry:
  %p = call ptr @tsp_alloc(i64 128)
  call void @llvm.memset.p0.i64(ptr %p, i8 0, i64 128, i1 false)
  %cid = load i64, ptr @.tsp_iter_io_class_id
  store i64 %cid, ptr %p
  %vtf = getelementptr inbounds i64, ptr %p, i64 1
  %vt = load ptr, ptr @.tsp_iter_io_vtable
  store ptr %vt, ptr %vtf
  %kf = getelementptr inbounds i64, ptr %p, i64 2
  store i64 %kind, ptr %kf
  %w = ptrtoint ptr %p to i64
  ret i64 %w
}

define internal i64 @tsp_iterator_wrap(i64 %source, i64 %next_slot, i64 %dispose_slot) {
entry:
  %w = call i64 @tsp_iterator_helper_alloc(i64 6)
  %p = inttoptr i64 %w to ptr
  %f3 = getelementptr inbounds i64, ptr %p, i64 3
  store i64 %source, ptr %f3
  %f6 = getelementptr inbounds i64, ptr %p, i64 6
  store i64 %next_slot, ptr %f6
  %f9 = getelementptr inbounds i64, ptr %p, i64 9
  store i64 %dispose_slot, ptr %f9
  ret i64 %w
}

define internal i64 @tsp_iterator_open_shape(i64 %source, ptr %desc) {
entry:
  %kf = load i64, ptr %desc
  %is1 = icmp eq i64 %kf, 1
  br i1 %is1, label %arr, label %not1
not1:
  %is2 = icmp eq i64 %kf, 2
  br i1 %is2, label %str, label %not2
not2:
  %is3 = icmp eq i64 %kf, 3
  br i1 %is3, label %map, label %not3
not3:
  %is4 = icmp eq i64 %kf, 4
  br i1 %is4, label %set, label %not4
not4:
  %is5 = icmp eq i64 %kf, 5
  br i1 %is5, label %cls, label %dyn
arr:
  %aptr = inttoptr i64 %source to ptr
  %acid = load i64, ptr @.tsp_iter_array_class_id
  %avt = load ptr, ptr @.tsp_iter_array_vtable
  %ait = call i64 @tsp_collection_iterator_init(ptr %aptr, i64 %acid, ptr %avt, i64 1)
  ret i64 %ait
str:
  %sptr = inttoptr i64 %source to ptr
  %scid = load i64, ptr @.tsp_iter_string_class_id
  %svt = load ptr, ptr @.tsp_iter_string_vtable
  %sit = call i64 @tsp_string_iterator_new(ptr %sptr, i64 %scid, ptr %svt)
  ret i64 %sit
map:
  %mptr = inttoptr i64 %source to ptr
  %mcid = load i64, ptr @.tsp_iter_map_class_id
  %mvt = load ptr, ptr @.tsp_iter_map_vtable
  %mit = call i64 @tsp_collection_iterator_init(ptr %mptr, i64 %mcid, ptr %mvt, i64 2)
  ret i64 %mit
set:
  %septr = inttoptr i64 %source to ptr
  %secid = load i64, ptr @.tsp_iter_set_class_id
  %sevt = load ptr, ptr @.tsp_iter_set_vtable
  %seit = call i64 @tsp_collection_iterator_init(ptr %septr, i64 %secid, ptr %sevt, i64 1)
  ret i64 %seit
cls:
  %d1p = getelementptr inbounds i64, ptr %desc, i64 1
  %islot = load i64, ptr %d1p
  %d2p = getelementptr inbounds i64, ptr %desc, i64 2
  %nslot = load i64, ptr %d2p
  %d4p = getelementptr inbounds i64, ptr %desc, i64 4
  %isio = load i64, ptr %d4p
  %d5p = getelementptr inbounds i64, ptr %desc, i64 5
  %dslot = load i64, ptr %d5p
  %hasiter = icmp sge i64 %islot, 0
  br i1 %hasiter, label %cls_iter, label %cls_check
cls_iter:
  %cursor = call i64 @tsp_iterator_next_virtual(i64 %source, i64 %islot)
  br label %cls_check
cls_check:
  %cur = phi i64 [ %cursor, %cls_iter ], [ %source, %cls ]
  %iszero = icmp eq i64 %cur, 0
  br i1 %iszero, label %cls_trap, label %cls_io
cls_io:
  %io = icmp ne i64 %isio, 0
  br i1 %io, label %cls_return, label %cls_wrap
cls_return:
  ret i64 %cur
cls_wrap:
  %wrapped = call i64 @tsp_iterator_wrap(i64 %cur, i64 %nslot, i64 %dslot)
  ret i64 %wrapped
cls_trap:
  call void @tsp_trap(ptr @.tsp_trap_iterator_source_str)
  unreachable
dyn:
  %dynw = call i64 @tsp_iterator_open_dynamic_impl(i64 %source)
  %dynzero = icmp eq i64 %dynw, 0
  br i1 %dynzero, label %dyn_trap, label %dyn_done
dyn_done:
  ret i64 %dynw
dyn_trap:
  call void @tsp_trap(ptr @.tsp_trap_iterator_source_str)
  unreachable
}

define internal i64 @tsp_iterator_from(i64 %source, ptr %desc) {
entry:
  %iszero = icmp eq i64 %source, 0
  br i1 %iszero, label %trap, label %open
trap:
  call void @tsp_trap(ptr @.tsp_trap_iterator_source_str)
  unreachable
open:
  %cursor = call i64 @tsp_iterator_open_shape(i64 %source, ptr %desc)
  %cz = icmp eq i64 %cursor, 0
  br i1 %cz, label %trap2, label %ok
trap2:
  call void @tsp_trap(ptr @.tsp_trap_iterator_source_str)
  unreachable
ok:
  ret i64 %cursor
}

define internal i64 @tsp_iterator_concat(i64 %count, ptr %values, ptr %desc) {
entry:
  %w = call i64 @tsp_iterator_helper_alloc(i64 5)
  %p = inttoptr i64 %w to ptr
  %f6 = getelementptr inbounds i64, ptr %p, i64 6
  store ptr %values, ptr %f6
  %f9 = getelementptr inbounds i64, ptr %p, i64 9
  store ptr %desc, ptr %f9
  %f11 = getelementptr inbounds i64, ptr %p, i64 11
  store i64 %count, ptr %f11
  ret i64 %w
}

define internal i64 @tsp_iterator_open_dynamic_impl(i64 %value) {
entry:
  %iszero = icmp eq i64 %value, 0
  br i1 %iszero, label %fail, label %checkarr
checkarr:
  %isarr = call i64 @tsp_is_array(i64 %value)
  %arr = icmp ne i64 %isarr, 0
  br i1 %arr, label %mk_arr, label %obj
mk_arr:
  %aptr = inttoptr i64 %value to ptr
  %acid = load i64, ptr @.tsp_iter_array_class_id
  %avt = load ptr, ptr @.tsp_iter_array_vtable
  %it = call i64 @tsp_collection_iterator_init(ptr %aptr, i64 %acid, ptr %avt, i64 1)
  ret i64 %it
obj:
  %ishelper = call i64 @tsp_iterator_is_helper_object(i64 %value)
  %hel = icmp ne i64 %ishelper, 0
  br i1 %hel, label %ret_direct, label %other
ret_direct:
  ret i64 %value
other:
  %isobj = call i64 @tsp_iterator_is_object(i64 %value)
  %ob = icmp ne i64 %isobj, 0
  br i1 %ob, label %cls, label %fail
cls:
  %p = inttoptr i64 %value to ptr
  %cid = load i64, ptr %p
  %islotp = getelementptr inbounds i64, ptr @.tsp_class_iter_iterator_slots, i64 %cid
  %islot = load i64, ptr %islotp
  %hasit = icmp sge i64 %islot, 0
  br i1 %hasit, label %call_iter, label %next_check
call_iter:
  %cur = call i64 @tsp_iterator_next_virtual(i64 %value, i64 %islot)
  %czero = icmp eq i64 %cur, 0
  br i1 %czero, label %fail, label %iter_result
iter_result:
  %same = icmp eq i64 %cur, %value
  br i1 %same, label %next_check, label %recurse
recurse:
  %opened = call i64 @tsp_iterator_open_dynamic_impl(i64 %cur)
  ret i64 %opened
next_check:
  %nslotp = getelementptr inbounds i64, ptr @.tsp_class_iter_next_slots, i64 %cid
  %nslot = load i64, ptr %nslotp
  %hasnext = icmp sge i64 %nslot, 0
  br i1 %hasnext, label %wrap, label %fail
wrap:
  %dslotp = getelementptr inbounds i64, ptr @.tsp_class_iter_dispose_slots, i64 %cid
  %dslot = load i64, ptr %dslotp
  %w = call i64 @tsp_iterator_wrap(i64 %value, i64 %nslot, i64 %dslot)
  ret i64 %w
fail:
  ret i64 0
}

define internal i64 @tsp_iterator_open_dynamic(i64 %value) {
entry:
  %res = call i64 @tsp_iterator_open_dynamic_impl(i64 %value)
  %zero = icmp eq i64 %res, 0
  br i1 %zero, label %trap, label %ok
trap:
  call void @tsp_trap(ptr @.tsp_trap_iterator_flatmap_str)
  unreachable
ok:
  ret i64 %res
}

; ===== helper cursor step =====
define internal i64 @tsp_iterator_helper_next(i64 %self_word) {
entry:
  %p = inttoptr i64 %self_word to ptr
  %donep = getelementptr inbounds i64, ptr %p, i64 7
  %done = load i64, ptr %donep
  %isdone = icmp ne i64 %done, 0
  br i1 %isdone, label %done_bb, label %dispatch
done_bb:
  ret i64 ptrtoint (ptr @.tsp_iterator_done_result to i64)
dispatch:
  %kindp = getelementptr inbounds i64, ptr %p, i64 2
  %kind = load i64, ptr %kindp
  switch i64 %kind, label %done_bb [
    i64 0, label %k_map
    i64 1, label %k_filter
    i64 2, label %k_flat
    i64 3, label %k_take
    i64 4, label %k_drop
    i64 5, label %k_concat
    i64 6, label %k_wrap
  ]
k_map:
  %r0 = call i64 @tsp_iterator_map_next(i64 %self_word)
  ret i64 %r0
k_filter:
  %r1 = call i64 @tsp_iterator_filter_next(i64 %self_word)
  ret i64 %r1
k_flat:
  %r2 = call i64 @tsp_iterator_flat_map_next(i64 %self_word)
  ret i64 %r2
k_take:
  %r3 = call i64 @tsp_iterator_take_next(i64 %self_word)
  ret i64 %r3
k_drop:
  %r4 = call i64 @tsp_iterator_drop_next(i64 %self_word)
  ret i64 %r4
k_concat:
  %r5 = call i64 @tsp_iterator_concat_next(i64 %self_word)
  ret i64 %r5
k_wrap:
  %r6 = call i64 @tsp_iterator_wrap_next(i64 %self_word)
  ret i64 %r6
}

define internal i64 @tsp_iterator_map_next(i64 %self_word) {
entry:
  %p = inttoptr i64 %self_word to ptr
  %upf = getelementptr inbounds i64, ptr %p, i64 3
  %up = load i64, ptr %upf
  %cbf = getelementptr inbounds i64, ptr %p, i64 5
  %cb = load i64, ptr %cbf
  %idxp = getelementptr inbounds i64, ptr %p, i64 8
  %donep = getelementptr inbounds i64, ptr %p, i64 7
  %argv = alloca [2 x i64]
  %step = call i64 @tsp_iterator_next_virtual(i64 %up, i64 0)
  %sp = inttoptr i64 %step to ptr
  %tag = load i64, ptr %sp
  %isdone = icmp ne i64 %tag, 0
  br i1 %isdone, label %finish, label %body
finish:
  store i64 1, ptr %donep
  ret i64 ptrtoint (ptr @.tsp_iterator_done_result to i64)
body:
  %vp = getelementptr inbounds i64, ptr %sp, i64 1
  %val = load i64, ptr %vp
  %idx = load i64, ptr %idxp
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %val, ptr %a0
  store i64 %idx, ptr %a1
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %mapped = call i64 @tsp_call_handler(i64 %cb, i64 2, ptr %ap)
  %nidx = add i64 %idx, 1
  store i64 %nidx, ptr %idxp
  %out = call i64 @tsp_iterator_step_yield(i64 %mapped)
  ret i64 %out
}

define internal i64 @tsp_iterator_filter_next(i64 %self_word) {
entry:
  %p = inttoptr i64 %self_word to ptr
  %upf = getelementptr inbounds i64, ptr %p, i64 3
  %up = load i64, ptr %upf
  %cbf = getelementptr inbounds i64, ptr %p, i64 5
  %cb = load i64, ptr %cbf
  %idxp = getelementptr inbounds i64, ptr %p, i64 8
  %donep = getelementptr inbounds i64, ptr %p, i64 7
  %argv = alloca [2 x i64]
  br label %loop
loop:
  %step = call i64 @tsp_iterator_next_virtual(i64 %up, i64 0)
  %sp = inttoptr i64 %step to ptr
  %tag = load i64, ptr %sp
  %isdone = icmp ne i64 %tag, 0
  br i1 %isdone, label %finish, label %body
finish:
  store i64 1, ptr %donep
  ret i64 ptrtoint (ptr @.tsp_iterator_done_result to i64)
body:
  %vp = getelementptr inbounds i64, ptr %sp, i64 1
  %val = load i64, ptr %vp
  %idx = load i64, ptr %idxp
  %nidx = add i64 %idx, 1
  store i64 %nidx, ptr %idxp
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %val, ptr %a0
  store i64 %idx, ptr %a1
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %keep = call i64 @tsp_call_handler(i64 %cb, i64 2, ptr %ap)
  %kept = icmp ne i64 %keep, 0
  br i1 %kept, label %yield, label %loop
yield:
  %out = call i64 @tsp_iterator_step_yield(i64 %val)
  ret i64 %out
}

define internal i64 @tsp_iterator_flat_map_next(i64 %self_word) {
entry:
  %p = inttoptr i64 %self_word to ptr
  %upf = getelementptr inbounds i64, ptr %p, i64 3
  %up = load i64, ptr %upf
  %cbf = getelementptr inbounds i64, ptr %p, i64 5
  %cb = load i64, ptr %cbf
  %idxp = getelementptr inbounds i64, ptr %p, i64 8
  %innerp = getelementptr inbounds i64, ptr %p, i64 6
  %donep = getelementptr inbounds i64, ptr %p, i64 7
  %argv = alloca [2 x i64]
  br label %loop
loop:
  %inner = load i64, ptr %innerp
  %hasinner = icmp ne i64 %inner, 0
  br i1 %hasinner, label %inner_next, label %outer
inner_next:
  %istep = call i64 @tsp_iterator_next_virtual(i64 %inner, i64 0)
  %isp = inttoptr i64 %istep to ptr
  %itag = load i64, ptr %isp
  %idone = icmp ne i64 %itag, 0
  br i1 %idone, label %inner_end, label %inner_yield
inner_yield:
  ret i64 %istep
inner_end:
  store i64 0, ptr %innerp
  br label %outer
outer:
  %step = call i64 @tsp_iterator_next_virtual(i64 %up, i64 0)
  %sp = inttoptr i64 %step to ptr
  %tag = load i64, ptr %sp
  %isdone = icmp ne i64 %tag, 0
  br i1 %isdone, label %finish, label %body
finish:
  store i64 1, ptr %donep
  ret i64 ptrtoint (ptr @.tsp_iterator_done_result to i64)
body:
  %vp = getelementptr inbounds i64, ptr %sp, i64 1
  %val = load i64, ptr %vp
  %idx = load i64, ptr %idxp
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %val, ptr %a0
  store i64 %idx, ptr %a1
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %mapped = call i64 @tsp_call_handler(i64 %cb, i64 2, ptr %ap)
  %nidx = add i64 %idx, 1
  store i64 %nidx, ptr %idxp
  %opened = call i64 @tsp_iterator_open_dynamic(i64 %mapped)
  store i64 %opened, ptr %innerp
  br label %loop
}

define internal i64 @tsp_iterator_take_next(i64 %self_word) {
entry:
  %p = inttoptr i64 %self_word to ptr
  %upf = getelementptr inbounds i64, ptr %p, i64 3
  %up = load i64, ptr %upf
  %remp = getelementptr inbounds i64, ptr %p, i64 4
  %rem = load i64, ptr %remp
  %donep = getelementptr inbounds i64, ptr %p, i64 7
  %noneleft = icmp sle i64 %rem, 0
  br i1 %noneleft, label %exhaust, label %pull
exhaust:
  %d0 = call i64 @tsp_iterator_dispose_virtual(i64 %up, i64 2)
  store i64 1, ptr %donep
  ret i64 ptrtoint (ptr @.tsp_iterator_done_result to i64)
pull:
  %step = call i64 @tsp_iterator_next_virtual(i64 %up, i64 0)
  %sp = inttoptr i64 %step to ptr
  %tag = load i64, ptr %sp
  %isdone = icmp ne i64 %tag, 0
  br i1 %isdone, label %finish, label %body
finish:
  store i64 1, ptr %donep
  ret i64 ptrtoint (ptr @.tsp_iterator_done_result to i64)
body:
  %vp = getelementptr inbounds i64, ptr %sp, i64 1
  %val = load i64, ptr %vp
  %nrem = sub i64 %rem, 1
  store i64 %nrem, ptr %remp
  %nowzero = icmp sle i64 %nrem, 0
  br i1 %nowzero, label %last, label %yield
last:
  %d1 = call i64 @tsp_iterator_dispose_virtual(i64 %up, i64 2)
  store i64 1, ptr %donep
  br label %yield
yield:
  %out = call i64 @tsp_iterator_step_yield(i64 %val)
  ret i64 %out
}

define internal i64 @tsp_iterator_drop_next(i64 %self_word) {
entry:
  %p = inttoptr i64 %self_word to ptr
  %upf = getelementptr inbounds i64, ptr %p, i64 3
  %up = load i64, ptr %upf
  %remp = getelementptr inbounds i64, ptr %p, i64 4
  %donep = getelementptr inbounds i64, ptr %p, i64 7
  br label %loop
loop:
  %step = call i64 @tsp_iterator_next_virtual(i64 %up, i64 0)
  %sp = inttoptr i64 %step to ptr
  %tag = load i64, ptr %sp
  %isdone = icmp ne i64 %tag, 0
  br i1 %isdone, label %finish, label %body
finish:
  store i64 1, ptr %donep
  ret i64 ptrtoint (ptr @.tsp_iterator_done_result to i64)
body:
  %rem = load i64, ptr %remp
  %skip = icmp sgt i64 %rem, 0
  br i1 %skip, label %do_skip, label %yield
do_skip:
  %nrem = sub i64 %rem, 1
  store i64 %nrem, ptr %remp
  br label %loop
yield:
  ret i64 %step
}

define internal i64 @tsp_iterator_concat_next(i64 %self_word) {
entry:
  %p = inttoptr i64 %self_word to ptr
  %valf = getelementptr inbounds i64, ptr %p, i64 6
  %values = load ptr, ptr %valf
  %descf = getelementptr inbounds i64, ptr %p, i64 9
  %desc = load ptr, ptr %descf
  %cntf = getelementptr inbounds i64, ptr %p, i64 11
  %count = load i64, ptr %cntf
  %statef = getelementptr inbounds i64, ptr %p, i64 4
  %curf = getelementptr inbounds i64, ptr %p, i64 10
  %donep = getelementptr inbounds i64, ptr %p, i64 7
  br label %loop
loop:
  %cur = load i64, ptr %curf
  %hascur = icmp ne i64 %cur, 0
  br i1 %hascur, label %advance, label %open
open:
  %idx = load i64, ptr %statef
  %inrange = icmp slt i64 %idx, %count
  br i1 %inrange, label %do_open, label %finish
do_open:
  %vslot = getelementptr inbounds i64, ptr %values, i64 %idx
  %src = load i64, ptr %vslot
  %doff = mul i64 %idx, 6
  %dptr = getelementptr inbounds i64, ptr %desc, i64 %doff
  %opened = call i64 @tsp_iterator_open_shape(i64 %src, ptr %dptr)
  store i64 %opened, ptr %curf
  br label %advance
advance:
  %c = load i64, ptr %curf
  %step = call i64 @tsp_iterator_next_virtual(i64 %c, i64 0)
  %sp = inttoptr i64 %step to ptr
  %tag = load i64, ptr %sp
  %isdone = icmp ne i64 %tag, 0
  br i1 %isdone, label %next_src, label %yield
next_src:
  store i64 0, ptr %curf
  %st = load i64, ptr %statef
  %nst = add i64 %st, 1
  store i64 %nst, ptr %statef
  br label %loop
yield:
  ret i64 %step
finish:
  store i64 1, ptr %donep
  ret i64 ptrtoint (ptr @.tsp_iterator_done_result to i64)
}

define internal i64 @tsp_iterator_wrap_next(i64 %self_word) {
entry:
  %p = inttoptr i64 %self_word to ptr
  %upf = getelementptr inbounds i64, ptr %p, i64 3
  %up = load i64, ptr %upf
  %slotf = getelementptr inbounds i64, ptr %p, i64 6
  %slot = load i64, ptr %slotf
  %donep = getelementptr inbounds i64, ptr %p, i64 7
  %step = call i64 @tsp_iterator_next_virtual(i64 %up, i64 %slot)
  %sp = inttoptr i64 %step to ptr
  %tag = load i64, ptr %sp
  %isdone = icmp ne i64 %tag, 0
  br i1 %isdone, label %finish, label %yield
finish:
  store i64 1, ptr %donep
  ret i64 %step
yield:
  ret i64 %step
}

define internal i64 @tsp_iterator_helper_dispose(i64 %self_word) {
entry:
  %iszero = icmp eq i64 %self_word, 0
  br i1 %iszero, label %ret, label %check
check:
  %p = inttoptr i64 %self_word to ptr
  %donep = getelementptr inbounds i64, ptr %p, i64 7
  %done = load i64, ptr %donep
  %isdone = icmp ne i64 %done, 0
  br i1 %isdone, label %ret, label %mark
mark:
  store i64 1, ptr %donep
  %kindp = getelementptr inbounds i64, ptr %p, i64 2
  %kind = load i64, ptr %kindp
  switch i64 %kind, label %ret [
    i64 0, label %d_lazy
    i64 1, label %d_lazy
    i64 2, label %d_flat
    i64 3, label %d_lazy
    i64 4, label %d_lazy
    i64 5, label %d_concat
    i64 6, label %d_wrap
  ]
d_lazy:
  %upf = getelementptr inbounds i64, ptr %p, i64 3
  %up = load i64, ptr %upf
  %r0 = call i64 @tsp_iterator_dispose_virtual(i64 %up, i64 2)
  br label %ret
d_flat:
  %innerf = getelementptr inbounds i64, ptr %p, i64 6
  %inner = load i64, ptr %innerf
  %r1 = call i64 @tsp_iterator_dispose_virtual(i64 %inner, i64 2)
  %upf2 = getelementptr inbounds i64, ptr %p, i64 3
  %up2 = load i64, ptr %upf2
  %r2 = call i64 @tsp_iterator_dispose_virtual(i64 %up2, i64 2)
  br label %ret
d_concat:
  %curf = getelementptr inbounds i64, ptr %p, i64 10
  %cur = load i64, ptr %curf
  %r3 = call i64 @tsp_iterator_dispose_virtual(i64 %cur, i64 2)
  store i64 0, ptr %curf
  br label %ret
d_wrap:
  %dslotf = getelementptr inbounds i64, ptr %p, i64 9
  %dslot = load i64, ptr %dslotf
  %upf3 = getelementptr inbounds i64, ptr %p, i64 3
  %up3 = load i64, ptr %upf3
  %r4 = call i64 @tsp_iterator_dispose_virtual(i64 %up3, i64 %dslot)
  br label %ret
ret:
  ret i64 0
}

; ===== lazy helper constructors =====
define internal i64 @tsp_iterator_helper_map(i64 %upstream, i64 %cb) {
entry:
  %w = call i64 @tsp_iterator_helper_alloc(i64 0)
  %p = inttoptr i64 %w to ptr
  %f3 = getelementptr inbounds i64, ptr %p, i64 3
  store i64 %upstream, ptr %f3
  %f5 = getelementptr inbounds i64, ptr %p, i64 5
  store i64 %cb, ptr %f5
  ret i64 %w
}

define internal i64 @tsp_iterator_helper_filter(i64 %upstream, i64 %cb) {
entry:
  %w = call i64 @tsp_iterator_helper_alloc(i64 1)
  %p = inttoptr i64 %w to ptr
  %f3 = getelementptr inbounds i64, ptr %p, i64 3
  store i64 %upstream, ptr %f3
  %f5 = getelementptr inbounds i64, ptr %p, i64 5
  store i64 %cb, ptr %f5
  ret i64 %w
}

define internal i64 @tsp_iterator_helper_flat_map(i64 %upstream, i64 %cb) {
entry:
  %w = call i64 @tsp_iterator_helper_alloc(i64 2)
  %p = inttoptr i64 %w to ptr
  %f3 = getelementptr inbounds i64, ptr %p, i64 3
  store i64 %upstream, ptr %f3
  %f5 = getelementptr inbounds i64, ptr %p, i64 5
  store i64 %cb, ptr %f5
  ret i64 %w
}

define internal i64 @tsp_iterator_helper_take(i64 %upstream, i64 %limit) {
entry:
  %neg = icmp slt i64 %limit, 0
  br i1 %neg, label %trap, label %ok
trap:
  call void @tsp_trap(ptr @.tsp_trap_negative_limit_str)
  unreachable
ok:
  %w = call i64 @tsp_iterator_helper_alloc(i64 3)
  %p = inttoptr i64 %w to ptr
  %f3 = getelementptr inbounds i64, ptr %p, i64 3
  store i64 %upstream, ptr %f3
  %f4 = getelementptr inbounds i64, ptr %p, i64 4
  store i64 %limit, ptr %f4
  %iszero = icmp eq i64 %limit, 0
  br i1 %iszero, label %zero, label %ret
zero:
  %d = call i64 @tsp_iterator_dispose_virtual(i64 %upstream, i64 2)
  %f7 = getelementptr inbounds i64, ptr %p, i64 7
  store i64 1, ptr %f7
  br label %ret
ret:
  ret i64 %w
}

define internal i64 @tsp_iterator_helper_drop(i64 %upstream, i64 %limit) {
entry:
  %neg = icmp slt i64 %limit, 0
  br i1 %neg, label %trap, label %ok
trap:
  call void @tsp_trap(ptr @.tsp_trap_negative_limit_str)
  unreachable
ok:
  %w = call i64 @tsp_iterator_helper_alloc(i64 4)
  %p = inttoptr i64 %w to ptr
  %f3 = getelementptr inbounds i64, ptr %p, i64 3
  store i64 %upstream, ptr %f3
  %f4 = getelementptr inbounds i64, ptr %p, i64 4
  store i64 %limit, ptr %f4
  ret i64 %w
}

; ===== terminal operations =====
define internal i64 @tsp_iterator_helper_for_each(i64 %self_word, i64 %cb) {
entry:
  %argv = alloca [2 x i64]
  br label %loop
loop:
  %idx = phi i64 [ 0, %entry ], [ %nidx, %body ]
  %step = call i64 @tsp_iterator_next_virtual(i64 %self_word, i64 0)
  %sp = inttoptr i64 %step to ptr
  %tag = load i64, ptr %sp
  %isdone = icmp ne i64 %tag, 0
  br i1 %isdone, label %done, label %body
done:
  ret i64 0
body:
  %vp = getelementptr inbounds i64, ptr %sp, i64 1
  %val = load i64, ptr %vp
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %val, ptr %a0
  store i64 %idx, ptr %a1
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %r = call i64 @tsp_call_handler(i64 %cb, i64 2, ptr %ap)
  %nidx = add i64 %idx, 1
  br label %loop
}

define internal i64 @tsp_iterator_helper_reduce(i64 %self_word, i64 %cb, i64 %initial, i64 %has_init) {
entry:
  %argv = alloca [3 x i64]
  br label %loop
loop:
  %acc = phi i64 [ %initial, %entry ], [ %acc2, %next_acc ], [ %val, %first ]
  %has_acc = phi i64 [ %has_init, %entry ], [ 1, %next_acc ], [ 1, %first ]
  %idx = phi i64 [ 0, %entry ], [ %nidx, %next_acc ], [ 1, %first ]
  %step = call i64 @tsp_iterator_next_virtual(i64 %self_word, i64 0)
  %sp = inttoptr i64 %step to ptr
  %tag = load i64, ptr %sp
  %isdone = icmp ne i64 %tag, 0
  br i1 %isdone, label %done, label %body
done:
  %have = icmp ne i64 %has_acc, 0
  br i1 %have, label %ret_acc, label %trap
ret_acc:
  ret i64 %acc
trap:
  call void @tsp_trap(ptr @.tsp_trap_empty_reduce_str)
  unreachable
body:
  %vp = getelementptr inbounds i64, ptr %sp, i64 1
  %val = load i64, ptr %vp
  %noacc = icmp eq i64 %has_acc, 0
  br i1 %noacc, label %first, label %next_acc
first:
  br label %loop
next_acc:
  %a0 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 1
  %a2 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 2
  store i64 %acc, ptr %a0
  store i64 %val, ptr %a1
  store i64 %idx, ptr %a2
  %ap = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %acc2 = call i64 @tsp_call_handler(i64 %cb, i64 3, ptr %ap)
  %nidx = add i64 %idx, 1
  br label %loop
}

define internal i64 @tsp_iterator_helper_to_array(i64 %self_word) {
entry:
  %out = call ptr @tsp_array_empty()
  %arrslot = alloca ptr
  store ptr %out, ptr %arrslot
  br label %loop
loop:
  %step = call i64 @tsp_iterator_next_virtual(i64 %self_word, i64 0)
  %sp = inttoptr i64 %step to ptr
  %tag = load i64, ptr %sp
  %isdone = icmp ne i64 %tag, 0
  br i1 %isdone, label %done, label %body
body:
  %vp = getelementptr inbounds i64, ptr %sp, i64 1
  %val = load i64, ptr %vp
  %cur = load ptr, ptr %arrslot
  %next = call ptr @tsp_array_push(ptr %cur, i64 %val)
  store ptr %next, ptr %arrslot
  br label %loop
done:
  %res = load ptr, ptr %arrslot
  %w = ptrtoint ptr %res to i64
  ret i64 %w
}

define internal i64 @tsp_iterator_helper_every(i64 %self_word, i64 %cb) {
entry:
  %argv = alloca [2 x i64]
  br label %loop
loop:
  %idx = phi i64 [ 0, %entry ], [ %nidx, %cont ]
  %step = call i64 @tsp_iterator_next_virtual(i64 %self_word, i64 0)
  %sp = inttoptr i64 %step to ptr
  %tag = load i64, ptr %sp
  %isdone = icmp ne i64 %tag, 0
  br i1 %isdone, label %all_true, label %body
all_true:
  ret i64 1
body:
  %vp = getelementptr inbounds i64, ptr %sp, i64 1
  %val = load i64, ptr %vp
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %val, ptr %a0
  store i64 %idx, ptr %a1
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %ok = call i64 @tsp_call_handler(i64 %cb, i64 2, ptr %ap)
  %truthy = icmp ne i64 %ok, 0
  br i1 %truthy, label %cont, label %fail
cont:
  %nidx = add i64 %idx, 1
  br label %loop
fail:
  %d = call i64 @tsp_iterator_dispose_virtual(i64 %self_word, i64 2)
  ret i64 0
}

define internal i64 @tsp_iterator_helper_some(i64 %self_word, i64 %cb) {
entry:
  %argv = alloca [2 x i64]
  br label %loop
loop:
  %idx = phi i64 [ 0, %entry ], [ %nidx, %cont ]
  %step = call i64 @tsp_iterator_next_virtual(i64 %self_word, i64 0)
  %sp = inttoptr i64 %step to ptr
  %tag = load i64, ptr %sp
  %isdone = icmp ne i64 %tag, 0
  br i1 %isdone, label %none, label %body
none:
  ret i64 0
body:
  %vp = getelementptr inbounds i64, ptr %sp, i64 1
  %val = load i64, ptr %vp
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %val, ptr %a0
  store i64 %idx, ptr %a1
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %ok = call i64 @tsp_call_handler(i64 %cb, i64 2, ptr %ap)
  %hit = icmp ne i64 %ok, 0
  br i1 %hit, label %found, label %cont
cont:
  %nidx = add i64 %idx, 1
  br label %loop
found:
  %d = call i64 @tsp_iterator_dispose_virtual(i64 %self_word, i64 2)
  ret i64 1
}

define internal i64 @tsp_iterator_helper_find(i64 %self_word, i64 %cb) {
entry:
  %argv = alloca [2 x i64]
  br label %loop
loop:
  %idx = phi i64 [ 0, %entry ], [ %nidx, %cont ]
  %step = call i64 @tsp_iterator_next_virtual(i64 %self_word, i64 0)
  %sp = inttoptr i64 %step to ptr
  %tag = load i64, ptr %sp
  %isdone = icmp ne i64 %tag, 0
  br i1 %isdone, label %none, label %body
none:
  ret i64 0
body:
  %vp = getelementptr inbounds i64, ptr %sp, i64 1
  %val = load i64, ptr %vp
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %val, ptr %a0
  store i64 %idx, ptr %a1
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %ok = call i64 @tsp_call_handler(i64 %cb, i64 2, ptr %ap)
  %hit = icmp ne i64 %ok, 0
  br i1 %hit, label %found, label %cont
cont:
  %nidx = add i64 %idx, 1
  br label %loop
found:
  %d = call i64 @tsp_iterator_dispose_virtual(i64 %self_word, i64 2)
  ret i64 %val
}
"#;
