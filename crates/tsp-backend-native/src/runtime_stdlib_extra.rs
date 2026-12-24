//! Map, Set, binary data (ArrayBuffer/TypedArray/DataView) and JSON runtime helpers.

pub(crate) fn stdlib_extra_runtime_ir() -> &'static str {
    STD_EXTRA_IR
}

const STD_EXTRA_IR: &str = r#"
; ===== Map / Set =====
define internal ptr @tsp_map_init() {
entry:
  %m = call ptr @tsp_alloc(i64 40)
  store i64 0, ptr %m
  %cap = getelementptr inbounds i64, ptr %m, i64 1
  store i64 8, ptr %cap
  %keys = call ptr @tsp_alloc(i64 64)
  %vals = call ptr @tsp_alloc(i64 64)
  %kinds = call ptr @tsp_alloc(i64 64)
  %kslot = getelementptr inbounds i64, ptr %m, i64 2
  %vslot = getelementptr inbounds i64, ptr %m, i64 3
  %tslot = getelementptr inbounds i64, ptr %m, i64 4
  %kw = ptrtoint ptr %keys to i64
  %vw = ptrtoint ptr %vals to i64
  %tw = ptrtoint ptr %kinds to i64
  store i64 %kw, ptr %kslot
  store i64 %vw, ptr %vslot
  store i64 %tw, ptr %tslot
  ret ptr %m
}

define internal void @tsp_map_grow(ptr %m) {
entry:
  %len = load i64, ptr %m
  %capp = getelementptr inbounds i64, ptr %m, i64 1
  %cap = load i64, ptr %capp
  %ge = icmp slt i64 %len, %cap
  br i1 %ge, label %done, label %grow
grow:
  %newcap = shl i64 %cap, 1
  %bytes = shl i64 %newcap, 3
  store i64 %newcap, ptr %capp
  %kslot = getelementptr inbounds i64, ptr %m, i64 2
  %vslot = getelementptr inbounds i64, ptr %m, i64 3
  %tslot = getelementptr inbounds i64, ptr %m, i64 4
  %kw = load i64, ptr %kslot
  %vw = load i64, ptr %vslot
  %tw = load i64, ptr %tslot
  %kp = inttoptr i64 %kw to ptr
  %vp = inttoptr i64 %vw to ptr
  %tp = inttoptr i64 %tw to ptr
  %nk = call ptr @tsp_realloc(ptr %kp, i64 %bytes)
  %nv = call ptr @tsp_realloc(ptr %vp, i64 %bytes)
  %nt = call ptr @tsp_realloc(ptr %tp, i64 %bytes)
  %nkw = ptrtoint ptr %nk to i64
  %nvw = ptrtoint ptr %nv to i64
  %ntw = ptrtoint ptr %nt to i64
  store i64 %nkw, ptr %kslot
  store i64 %nvw, ptr %vslot
  store i64 %ntw, ptr %tslot
  br label %done
done:
  ret void
}

define internal i64 @tsp_map_find(ptr %m, i64 %key, i64 %kind) {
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
  %use_kind = select i1 true, i64 %kvkind, i64 %kind
  %eq = call i64 @tsp_val_eq(i64 %kv, i64 %key, i64 %use_kind)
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

define internal i64 @tsp_map_set(ptr %m, i64 %key, i64 %val, i64 %kind) {
entry:
  %idx = call i64 @tsp_map_find(ptr %m, i64 %key, i64 %kind)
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

define internal i64 @tsp_map_get(ptr %m, i64 %key, i64 %kind) {
entry:
  %idx = call i64 @tsp_map_find(ptr %m, i64 %key, i64 %kind)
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

define internal i64 @tsp_map_has(ptr %m, i64 %key, i64 %kind) {
entry:
  %idx = call i64 @tsp_map_find(ptr %m, i64 %key, i64 %kind)
  %found = icmp sge i64 %idx, 0
  %r = zext i1 %found to i64
  ret i64 %r
}

define internal i64 @tsp_map_delete(ptr %m, i64 %key, i64 %kind) {
entry:
  %idx = call i64 @tsp_map_find(ptr %m, i64 %key, i64 %kind)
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
  %kdst = getelementptr inbounds i64, ptr %keys, i64 %idx
  %ksrc = getelementptr inbounds i64, ptr %keys, i64 %len
  %real_src = getelementptr inbounds i64, ptr %keys, i64 %len
  %src_idx = add i64 %idx, 1
  %ksrc2 = getelementptr inbounds i64, ptr %keys, i64 %src_idx
  %vdst = getelementptr inbounds i64, ptr %vals, i64 %idx
  %vsrc = getelementptr inbounds i64, ptr %vals, i64 %src_idx
  %tdst = getelementptr inbounds i64, ptr %kinds, i64 %idx
  %tsrc = getelementptr inbounds i64, ptr %kinds, i64 %src_idx
  call void @llvm.memmove.p0.p0.i64(ptr %kdst, ptr %ksrc2, i64 %bytes, i1 false)
  call void @llvm.memmove.p0.p0.i64(ptr %vdst, ptr %vsrc, i64 %bytes, i1 false)
  call void @llvm.memmove.p0.p0.i64(ptr %tdst, ptr %tsrc, i64 %bytes, i1 false)
  br label %setlen
setlen:
  store i64 %nl, ptr %m
  ret i64 1
no:
  ret i64 0
}

define internal void @tsp_map_clear(ptr %m) {
entry:
  store i64 0, ptr %m
  ret void
}

define internal i64 @tsp_map_size(ptr %m) {
entry:
  %len = load i64, ptr %m
  ret i64 %len
}

define internal ptr @tsp_map_keys(ptr %m) {
entry:
  %out = call ptr @tsp_array_empty()
  %len = load i64, ptr %m
  %kslot = getelementptr inbounds i64, ptr %m, i64 2
  %kw = load i64, ptr %kslot
  %keys = inttoptr i64 %kw to ptr
  %outp = alloca ptr
  store ptr %out, ptr %outp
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
  %cur = load ptr, ptr %outp
  %pushed = call ptr @tsp_array_push(ptr %cur, i64 %k)
  store ptr %pushed, ptr %outp
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  %r = load ptr, ptr %outp
  ret ptr %r
}

define internal ptr @tsp_map_values(ptr %m) {
entry:
  %out = call ptr @tsp_array_empty()
  %len = load i64, ptr %m
  %vslot = getelementptr inbounds i64, ptr %m, i64 3
  %vw = load i64, ptr %vslot
  %vals = inttoptr i64 %vw to ptr
  %outp = alloca ptr
  store ptr %out, ptr %outp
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
  %cur = load ptr, ptr %outp
  %pushed = call ptr @tsp_array_push(ptr %cur, i64 %v)
  store ptr %pushed, ptr %outp
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  %r = load ptr, ptr %outp
  ret ptr %r
}

define internal ptr @tsp_map_entries(ptr %m) {
entry:
  %out = call ptr @tsp_array_empty()
  %len = load i64, ptr %m
  %kslot = getelementptr inbounds i64, ptr %m, i64 2
  %vslot = getelementptr inbounds i64, ptr %m, i64 3
  %kw = load i64, ptr %kslot
  %vw = load i64, ptr %vslot
  %keys = inttoptr i64 %kw to ptr
  %vals = inttoptr i64 %vw to ptr
  %outp = alloca ptr
  store ptr %out, ptr %outp
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %kp = getelementptr inbounds i64, ptr %keys, i64 %i
  %vp = getelementptr inbounds i64, ptr %vals, i64 %i
  %k = load i64, ptr %kp
  %v = load i64, ptr %vp
  %pair = call ptr @tsp_array_empty()
  %p1 = call ptr @tsp_array_push(ptr %pair, i64 %k)
  %p2 = call ptr @tsp_array_push(ptr %p1, i64 %v)
  %pw = ptrtoint ptr %p2 to i64
  %cur = load ptr, ptr %outp
  %pushed = call ptr @tsp_array_push(ptr %cur, i64 %pw)
  store ptr %pushed, ptr %outp
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  %r = load ptr, ptr %outp
  ret ptr %r
}

define internal void @tsp_map_foreach(ptr %m, i64 %clos) {
entry:
  %len = load i64, ptr %m
  %kslot = getelementptr inbounds i64, ptr %m, i64 2
  %vslot = getelementptr inbounds i64, ptr %m, i64 3
  %kw = load i64, ptr %kslot
  %vw = load i64, ptr %vslot
  %keys = inttoptr i64 %kw to ptr
  %vals = inttoptr i64 %vw to ptr
  %argv = alloca [3 x i64]
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %kp = getelementptr inbounds i64, ptr %keys, i64 %i
  %vp = getelementptr inbounds i64, ptr %vals, i64 %i
  %k = load i64, ptr %kp
  %v = load i64, ptr %vp
  %a0 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 1
  %a2 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 2
  store i64 %v, ptr %a0
  store i64 %k, ptr %a1
  %mw = ptrtoint ptr %m to i64
  store i64 %mw, ptr %a2
  %ap = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %res = call i64 @tsp_call_handler(i64 %clos, i64 3, ptr %ap)
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret void
}

define internal ptr @tsp_set_init() {
entry:
  %s = call ptr @tsp_alloc(i64 32)
  store i64 0, ptr %s
  %cap = getelementptr inbounds i64, ptr %s, i64 1
  store i64 8, ptr %cap
  %vals = call ptr @tsp_alloc(i64 64)
  %kinds = call ptr @tsp_alloc(i64 64)
  %vslot = getelementptr inbounds i64, ptr %s, i64 2
  %tslot = getelementptr inbounds i64, ptr %s, i64 3
  %vw = ptrtoint ptr %vals to i64
  %tw = ptrtoint ptr %kinds to i64
  store i64 %vw, ptr %vslot
  store i64 %tw, ptr %tslot
  ret ptr %s
}

define internal void @tsp_set_grow(ptr %s) {
entry:
  %len = load i64, ptr %s
  %capp = getelementptr inbounds i64, ptr %s, i64 1
  %cap = load i64, ptr %capp
  %ge = icmp slt i64 %len, %cap
  br i1 %ge, label %done, label %grow
grow:
  %newcap = shl i64 %cap, 1
  %bytes = shl i64 %newcap, 3
  store i64 %newcap, ptr %capp
  %vslot = getelementptr inbounds i64, ptr %s, i64 2
  %tslot = getelementptr inbounds i64, ptr %s, i64 3
  %vw = load i64, ptr %vslot
  %tw = load i64, ptr %tslot
  %vp = inttoptr i64 %vw to ptr
  %tp = inttoptr i64 %tw to ptr
  %nv = call ptr @tsp_realloc(ptr %vp, i64 %bytes)
  %nt = call ptr @tsp_realloc(ptr %tp, i64 %bytes)
  %nvw = ptrtoint ptr %nv to i64
  %ntw = ptrtoint ptr %nt to i64
  store i64 %nvw, ptr %vslot
  store i64 %ntw, ptr %tslot
  br label %done
done:
  ret void
}

define internal i64 @tsp_set_find(ptr %s, i64 %val, i64 %kind) {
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
  %eq = call i64 @tsp_val_eq(i64 %vv, i64 %val, i64 %vk)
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

define internal i64 @tsp_set_add(ptr %s, i64 %val, i64 %kind) {
entry:
  %idx = call i64 @tsp_set_find(ptr %s, i64 %val, i64 %kind)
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

define internal i64 @tsp_set_has(ptr %s, i64 %val, i64 %kind) {
entry:
  %idx = call i64 @tsp_set_find(ptr %s, i64 %val, i64 %kind)
  %found = icmp sge i64 %idx, 0
  %r = zext i1 %found to i64
  ret i64 %r
}

define internal i64 @tsp_set_delete(ptr %s, i64 %val, i64 %kind) {
entry:
  %idx = call i64 @tsp_set_find(ptr %s, i64 %val, i64 %kind)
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

define internal void @tsp_set_clear(ptr %s) {
entry:
  store i64 0, ptr %s
  ret void
}

define internal i64 @tsp_set_size(ptr %s) {
entry:
  %len = load i64, ptr %s
  ret i64 %len
}

define internal ptr @tsp_set_values(ptr %s) {
entry:
  %out = call ptr @tsp_array_empty()
  %len = load i64, ptr %s
  %vslot = getelementptr inbounds i64, ptr %s, i64 2
  %vw = load i64, ptr %vslot
  %vals = inttoptr i64 %vw to ptr
  %outp = alloca ptr
  store ptr %out, ptr %outp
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
  %cur = load ptr, ptr %outp
  %pushed = call ptr @tsp_array_push(ptr %cur, i64 %v)
  store ptr %pushed, ptr %outp
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  %r = load ptr, ptr %outp
  ret ptr %r
}

define internal void @tsp_set_foreach(ptr %s, i64 %clos) {
entry:
  %len = load i64, ptr %s
  %vslot = getelementptr inbounds i64, ptr %s, i64 2
  %vw = load i64, ptr %vslot
  %vals = inttoptr i64 %vw to ptr
  %argv = alloca [3 x i64]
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
  %a0 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 1
  %a2 = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 2
  store i64 %v, ptr %a0
  store i64 %v, ptr %a1
  %sw = ptrtoint ptr %s to i64
  store i64 %sw, ptr %a2
  %ap = getelementptr inbounds [3 x i64], ptr %argv, i64 0, i64 0
  %res = call i64 @tsp_call_handler(i64 %clos, i64 3, ptr %ap)
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret void
}

; ===== Collection iterator objects (Array / Map / Set) =====
@.tsp_collection_iterator_done = private constant [2 x i64] [i64 1, i64 0]

define internal i64 @tsp_collection_iterator_init(ptr %source, i64 %class_id, ptr %vtable, i64 %mode) {
entry:
  %it = call ptr @tsp_alloc(i64 48)
  store i64 %class_id, ptr %it
  %vt = getelementptr inbounds i64, ptr %it, i64 1
  store ptr %vtable, ptr %vt
  %src = getelementptr inbounds i64, ptr %it, i64 2
  store ptr %source, ptr %src
  %idx = getelementptr inbounds i64, ptr %it, i64 3
  store i64 0, ptr %idx
  %md = getelementptr inbounds i64, ptr %it, i64 4
  store i64 %mode, ptr %md
  %dn = getelementptr inbounds i64, ptr %it, i64 5
  store i64 0, ptr %dn
  %word = ptrtoint ptr %it to i64
  ret i64 %word
}

define internal i64 @tsp_collection_iterator_dispose(i64 %word) {
entry:
  %it = inttoptr i64 %word to ptr
  %dn = getelementptr inbounds i64, ptr %it, i64 5
  store i64 1, ptr %dn
  ret i64 0
}

define internal i64 @tsp_array_iterator_next(i64 %word) {
entry:
  %it = inttoptr i64 %word to ptr
  %dnp = getelementptr inbounds i64, ptr %it, i64 5
  %done = load i64, ptr %dnp
  %isdone = icmp ne i64 %done, 0
  br i1 %isdone, label %done_bb, label %check
check:
  %srcp = getelementptr inbounds i64, ptr %it, i64 2
  %arr = load ptr, ptr %srcp
  %isnull = icmp eq ptr %arr, null
  br i1 %isnull, label %mark_done, label %read_len
read_len:
  %idxp = getelementptr inbounds i64, ptr %it, i64 3
  %i = load i64, ptr %idxp
  %len = load i64, ptr %arr
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %mark_done
mark_done:
  store i64 1, ptr %dnp
  br label %done_bb
done_bb:
  ret i64 ptrtoint (ptr @.tsp_collection_iterator_done to i64)
body:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %idxp
  %modep = getelementptr inbounds i64, ptr %it, i64 4
  %mode = load i64, ptr %modep
  %iskeys = icmp eq i64 %mode, 0
  br i1 %iskeys, label %yield_index, label %read_value
yield_index:
  %rk = call ptr @tsp_alloc(i64 16)
  store i64 0, ptr %rk
  %kp = getelementptr inbounds i64, ptr %rk, i64 1
  store i64 %i, ptr %kp
  %rkw = ptrtoint ptr %rk to i64
  ret i64 %rkw
read_value:
  %off = add i64 %i, 1
  %ep = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %ep
  %isvalues = icmp eq i64 %mode, 1
  br i1 %isvalues, label %yield_plain, label %make_pair
make_pair:
  %pair = call ptr @tsp_array_empty()
  %p1 = call ptr @tsp_array_push(ptr %pair, i64 %i)
  %p2 = call ptr @tsp_array_push(ptr %p1, i64 %v)
  %pw = ptrtoint ptr %p2 to i64
  br label %yield_value
yield_plain:
  br label %yield_value
yield_value:
  %out = phi i64 [ %pw, %make_pair ], [ %v, %yield_plain ]
  %res = call ptr @tsp_alloc(i64 16)
  store i64 0, ptr %res
  %vp = getelementptr inbounds i64, ptr %res, i64 1
  store i64 %out, ptr %vp
  %rw = ptrtoint ptr %res to i64
  ret i64 %rw
}

define internal i64 @tsp_map_iterator_next(i64 %word) {
entry:
  %it = inttoptr i64 %word to ptr
  %dnp = getelementptr inbounds i64, ptr %it, i64 5
  %done = load i64, ptr %dnp
  %isdone = icmp ne i64 %done, 0
  br i1 %isdone, label %done_bb, label %check
check:
  %srcp = getelementptr inbounds i64, ptr %it, i64 2
  %m = load ptr, ptr %srcp
  %isnull = icmp eq ptr %m, null
  br i1 %isnull, label %mark_done, label %read_len
read_len:
  %idxp = getelementptr inbounds i64, ptr %it, i64 3
  %i = load i64, ptr %idxp
  %len = load i64, ptr %m
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %mark_done
mark_done:
  store i64 1, ptr %dnp
  br label %done_bb
done_bb:
  ret i64 ptrtoint (ptr @.tsp_collection_iterator_done to i64)
body:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %idxp
  %kslot = getelementptr inbounds i64, ptr %m, i64 2
  %kw = load i64, ptr %kslot
  %keys = inttoptr i64 %kw to ptr
  %kp = getelementptr inbounds i64, ptr %keys, i64 %i
  %key = load i64, ptr %kp
  %modep = getelementptr inbounds i64, ptr %it, i64 4
  %mode = load i64, ptr %modep
  %iskeys = icmp eq i64 %mode, 0
  br i1 %iskeys, label %yield_key, label %read_value
read_value:
  %vslot = getelementptr inbounds i64, ptr %m, i64 3
  %vw = load i64, ptr %vslot
  %vals = inttoptr i64 %vw to ptr
  %vp = getelementptr inbounds i64, ptr %vals, i64 %i
  %v = load i64, ptr %vp
  %isvalues = icmp eq i64 %mode, 1
  br i1 %isvalues, label %yield_val, label %make_pair
make_pair:
  %pair = call ptr @tsp_array_empty()
  %p1 = call ptr @tsp_array_push(ptr %pair, i64 %key)
  %p2 = call ptr @tsp_array_push(ptr %p1, i64 %v)
  %pw = ptrtoint ptr %p2 to i64
  br label %yield_value
yield_key:
  br label %yield_value
yield_val:
  br label %yield_value
yield_value:
  %out = phi i64 [ %pw, %make_pair ], [ %key, %yield_key ], [ %v, %yield_val ]
  %res = call ptr @tsp_alloc(i64 16)
  store i64 0, ptr %res
  %rp = getelementptr inbounds i64, ptr %res, i64 1
  store i64 %out, ptr %rp
  %rw = ptrtoint ptr %res to i64
  ret i64 %rw
}

define internal i64 @tsp_set_iterator_next(i64 %word) {
entry:
  %it = inttoptr i64 %word to ptr
  %dnp = getelementptr inbounds i64, ptr %it, i64 5
  %done = load i64, ptr %dnp
  %isdone = icmp ne i64 %done, 0
  br i1 %isdone, label %done_bb, label %check
check:
  %srcp = getelementptr inbounds i64, ptr %it, i64 2
  %s = load ptr, ptr %srcp
  %isnull = icmp eq ptr %s, null
  br i1 %isnull, label %mark_done, label %read_len
read_len:
  %idxp = getelementptr inbounds i64, ptr %it, i64 3
  %i = load i64, ptr %idxp
  %len = load i64, ptr %s
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %mark_done
mark_done:
  store i64 1, ptr %dnp
  br label %done_bb
done_bb:
  ret i64 ptrtoint (ptr @.tsp_collection_iterator_done to i64)
body:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %idxp
  %vslot = getelementptr inbounds i64, ptr %s, i64 2
  %vw = load i64, ptr %vslot
  %vals = inttoptr i64 %vw to ptr
  %vp = getelementptr inbounds i64, ptr %vals, i64 %i
  %v = load i64, ptr %vp
  %modep = getelementptr inbounds i64, ptr %it, i64 4
  %mode = load i64, ptr %modep
  %isentries = icmp eq i64 %mode, 2
  br i1 %isentries, label %make_pair, label %yield_plain
make_pair:
  %pair = call ptr @tsp_array_empty()
  %p1 = call ptr @tsp_array_push(ptr %pair, i64 %v)
  %p2 = call ptr @tsp_array_push(ptr %p1, i64 %v)
  %pw = ptrtoint ptr %p2 to i64
  br label %yield_value
yield_plain:
  br label %yield_value
yield_value:
  %out = phi i64 [ %pw, %make_pair ], [ %v, %yield_plain ]
  %res = call ptr @tsp_alloc(i64 16)
  store i64 0, ptr %res
  %rp = getelementptr inbounds i64, ptr %res, i64 1
  store i64 %out, ptr %rp
  %rw = ptrtoint ptr %res to i64
  ret i64 %rw
}

; ===== Map.insert-or-update helpers =====
define internal i64 @tsp_map_get_or_insert_h(ptr %m, i64 %key, i64 %val, i64 %kind) {
entry:
  %idx = call i64 @tsp_map_find_h(ptr %m, i64 %key, i64 %kind)
  %found = icmp sge i64 %idx, 0
  br i1 %found, label %hit, label %miss
hit:
  %vslot = getelementptr inbounds i64, ptr %m, i64 3
  %vw = load i64, ptr %vslot
  %vals = inttoptr i64 %vw to ptr
  %vp = getelementptr inbounds i64, ptr %vals, i64 %idx
  %existing = load i64, ptr %vp
  ret i64 %existing
miss:
  %setres = call i64 @tsp_map_set_h(ptr %m, i64 %key, i64 %val, i64 %kind)
  ret i64 %val
}

define internal i64 @tsp_map_get_or_insert_computed_h(ptr %m, i64 %key, i64 %kind, i64 %clos) {
entry:
  %idx = call i64 @tsp_map_find_h(ptr %m, i64 %key, i64 %kind)
  %found = icmp sge i64 %idx, 0
  br i1 %found, label %hit, label %miss
hit:
  %vslot = getelementptr inbounds i64, ptr %m, i64 3
  %vw = load i64, ptr %vslot
  %vals = inttoptr i64 %vw to ptr
  %vp = getelementptr inbounds i64, ptr %vals, i64 %idx
  %existing = load i64, ptr %vp
  ret i64 %existing
miss:
  %isfloat = icmp eq i64 %kind, 3
  %isnegzero = icmp eq i64 %key, -9223372036854775808
  %tonorm = and i1 %isfloat, %isnegzero
  %nkey = select i1 %tonorm, i64 0, i64 %key
  %argv = alloca i64
  store i64 %nkey, ptr %argv
  %computed = call i64 @tsp_call_handler(i64 %clos, i64 1, ptr %argv)
  %setres = call i64 @tsp_map_set_h(ptr %m, i64 %nkey, i64 %computed, i64 %kind)
  ret i64 %computed
}

define internal i64 @tsp_map_group_add(ptr %m, i64 %key, i64 %val, i64 %kind) {
entry:
  %idx = call i64 @tsp_map_find_h(ptr %m, i64 %key, i64 %kind)
  %found = icmp sge i64 %idx, 0
  br i1 %found, label %existing, label %fresh
existing:
  %vslot = getelementptr inbounds i64, ptr %m, i64 3
  %vw = load i64, ptr %vslot
  %vals = inttoptr i64 %vw to ptr
  %vp = getelementptr inbounds i64, ptr %vals, i64 %idx
  %oldw = load i64, ptr %vp
  %grp = inttoptr i64 %oldw to ptr
  %pushed = call ptr @tsp_array_push(ptr %grp, i64 %val)
  %pw = ptrtoint ptr %pushed to i64
  store i64 %pw, ptr %vp
  ret i64 %pw
fresh:
  %newarr = call ptr @tsp_array_empty()
  %first = call ptr @tsp_array_push(ptr %newarr, i64 %val)
  %neww = ptrtoint ptr %first to i64
  %setres = call i64 @tsp_map_set_h(ptr %m, i64 %key, i64 %neww, i64 %kind)
  ret i64 %neww
}

; ===== Set algebra over arrays and flat read-only set-like views =====
define internal i64 @tsp_set_val_at(ptr %s, i64 %i) {
entry:
  %vslot = getelementptr inbounds i64, ptr %s, i64 2
  %vw = load i64, ptr %vslot
  %vals = inttoptr i64 %vw to ptr
  %vp = getelementptr inbounds i64, ptr %vals, i64 %i
  %v = load i64, ptr %vp
  ret i64 %v
}

define internal i64 @tsp_set_kind_at(ptr %s, i64 %i) {
entry:
  %kslot = getelementptr inbounds i64, ptr %s, i64 3
  %kw = load i64, ptr %kslot
  %kinds = inttoptr i64 %kw to ptr
  %kp = getelementptr inbounds i64, ptr %kinds, i64 %i
  %k = load i64, ptr %kp
  ret i64 %k
}

define internal i64 @tsp_other_kind_at(ptr %okinds, i64 %okind, i64 %i) {
entry:
  %has = icmp ne ptr %okinds, null
  br i1 %has, label %from_arr, label %fallback
from_arr:
  %p = getelementptr inbounds i64, ptr %okinds, i64 %i
  %k = load i64, ptr %p
  ret i64 %k
fallback:
  ret i64 %okind
}

define internal i64 @tsp_other_has(ptr %ovals, i64 %ocount, i64 %val, i64 %kind, i64 %other_word, i64 %has_slot) {
entry:
  %use_vcall = icmp sge i64 %has_slot, 0
  br i1 %use_vcall, label %vcall, label %scan_entry
vcall:
  %obj = inttoptr i64 %other_word to ptr
  %vtf = getelementptr inbounds i64, ptr %obj, i64 1
  %vt = load ptr, ptr %vtf
  %fslot = getelementptr inbounds ptr, ptr %vt, i64 %has_slot
  %fn = load ptr, ptr %fslot
  %argv = alloca [2 x i64]
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %other_word, ptr %a0
  store i64 %val, ptr %a1
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %res = call i64 %fn(ptr null, i64 2, ptr %ap)
  %truthy = icmp ne i64 %res, 0
  %rv = zext i1 %truthy to i64
  ret i64 %rv
scan_entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %scan_entry ], [ %ni, %next ]
  %done = icmp sge i64 %i, %ocount
  br i1 %done, label %no, label %check
check:
  %p = getelementptr inbounds i64, ptr %ovals, i64 %i
  %ov = load i64, ptr %p
  %eq = call i64 @tsp_key_eq(i64 %ov, i64 %val, i64 %kind)
  %yes = icmp ne i64 %eq, 0
  br i1 %yes, label %found, label %next
found:
  ret i64 1
next:
  %ni = add i64 %i, 1
  br label %loop
no:
  ret i64 0
}

define internal i64 @tsp_set_difference_op(ptr %s, ptr %ovals, i64 %ocount, i64 %osize, i64 %other_word, i64 %has_slot) {
entry:
  %res = call ptr @tsp_set_init()
  %scount = load i64, ptr %s
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %ni, %cont ]
  %more = icmp slt i64 %i, %scount
  br i1 %more, label %body, label %done
body:
  %v = call i64 @tsp_set_val_at(ptr %s, i64 %i)
  %k = call i64 @tsp_set_kind_at(ptr %s, i64 %i)
  %has = call i64 @tsp_other_has(ptr %ovals, i64 %ocount, i64 %v, i64 %k, i64 %other_word, i64 %has_slot)
  %in = icmp ne i64 %has, 0
  br i1 %in, label %cont, label %add
add:
  %ar = call i64 @tsp_set_add_h(ptr %res, i64 %v, i64 %k)
  br label %cont
cont:
  %ni = add i64 %i, 1
  br label %loop
done:
  %w = ptrtoint ptr %res to i64
  ret i64 %w
}

define internal i64 @tsp_set_intersection_op(ptr %s, ptr %ovals, ptr %okinds, i64 %ocount, i64 %okind, i64 %osize, i64 %other_word, i64 %has_slot) {
entry:
  %res = call ptr @tsp_set_init()
  %scount = load i64, ptr %s
  %sle = icmp sle i64 %scount, %osize
  br i1 %sle, label %loop1_head, label %loop2_head
loop1_head:
  br label %loop1
loop1:
  %i = phi i64 [ 0, %loop1_head ], [ %ni, %cont1 ]
  %more1 = icmp slt i64 %i, %scount
  br i1 %more1, label %body1, label %done
body1:
  %v = call i64 @tsp_set_val_at(ptr %s, i64 %i)
  %k = call i64 @tsp_set_kind_at(ptr %s, i64 %i)
  %has1 = call i64 @tsp_other_has(ptr %ovals, i64 %ocount, i64 %v, i64 %k, i64 %other_word, i64 %has_slot)
  %in1 = icmp ne i64 %has1, 0
  br i1 %in1, label %add1, label %cont1
add1:
  %ar1 = call i64 @tsp_set_add_h(ptr %res, i64 %v, i64 %k)
  br label %cont1
cont1:
  %ni = add i64 %i, 1
  br label %loop1
loop2_head:
  br label %loop2
loop2:
  %j = phi i64 [ 0, %loop2_head ], [ %nj, %cont2 ]
  %more2 = icmp slt i64 %j, %ocount
  br i1 %more2, label %body2, label %done
body2:
  %op = getelementptr inbounds i64, ptr %ovals, i64 %j
  %ov = load i64, ptr %op
  %ok = call i64 @tsp_other_kind_at(ptr %okinds, i64 %okind, i64 %j)
  %idx = call i64 @tsp_set_find_h(ptr %s, i64 %ov, i64 %ok)
  %found = icmp sge i64 %idx, 0
  br i1 %found, label %add2, label %cont2
add2:
  %ar2 = call i64 @tsp_set_add_h(ptr %res, i64 %ov, i64 %ok)
  br label %cont2
cont2:
  %nj = add i64 %j, 1
  br label %loop2
done:
  %w = ptrtoint ptr %res to i64
  ret i64 %w
}

define internal i64 @tsp_set_symmetric_difference_op(ptr %s, ptr %ovals, ptr %okinds, i64 %ocount, i64 %okind, i64 %osize, i64 %other_word, i64 %has_slot) {
entry:
  %res = call ptr @tsp_set_init()
  %scount = load i64, ptr %s
  br label %loop1
loop1:
  %i = phi i64 [ 0, %entry ], [ %ni, %cont1 ]
  %more1 = icmp slt i64 %i, %scount
  br i1 %more1, label %body1, label %loop2_head
body1:
  %v = call i64 @tsp_set_val_at(ptr %s, i64 %i)
  %k = call i64 @tsp_set_kind_at(ptr %s, i64 %i)
  %has1 = call i64 @tsp_other_has(ptr %ovals, i64 %ocount, i64 %v, i64 %k, i64 %other_word, i64 %has_slot)
  %in1 = icmp ne i64 %has1, 0
  br i1 %in1, label %cont1, label %add1
add1:
  %ar1 = call i64 @tsp_set_add_h(ptr %res, i64 %v, i64 %k)
  br label %cont1
cont1:
  %ni = add i64 %i, 1
  br label %loop1
loop2_head:
  br label %loop2
loop2:
  %j = phi i64 [ 0, %loop2_head ], [ %nj, %cont2 ]
  %more2 = icmp slt i64 %j, %ocount
  br i1 %more2, label %body2, label %done
body2:
  %op = getelementptr inbounds i64, ptr %ovals, i64 %j
  %ov = load i64, ptr %op
  %ok = call i64 @tsp_other_kind_at(ptr %okinds, i64 %okind, i64 %j)
  %idx = call i64 @tsp_set_find_h(ptr %s, i64 %ov, i64 %ok)
  %found = icmp sge i64 %idx, 0
  br i1 %found, label %cont2, label %add2
add2:
  %ar2 = call i64 @tsp_set_add_h(ptr %res, i64 %ov, i64 %ok)
  br label %cont2
cont2:
  %nj = add i64 %j, 1
  br label %loop2
done:
  %w = ptrtoint ptr %res to i64
  ret i64 %w
}

define internal i64 @tsp_set_union_op(ptr %s, ptr %ovals, ptr %okinds, i64 %ocount, i64 %okind, i64 %osize, i64 %other_word, i64 %has_slot) {
entry:
  %res = call ptr @tsp_set_init()
  %scount = load i64, ptr %s
  br label %loop1
loop1:
  %i = phi i64 [ 0, %entry ], [ %ni, %cont1 ]
  %more1 = icmp slt i64 %i, %scount
  br i1 %more1, label %body1, label %loop2_head
body1:
  %v = call i64 @tsp_set_val_at(ptr %s, i64 %i)
  %k = call i64 @tsp_set_kind_at(ptr %s, i64 %i)
  %ar1 = call i64 @tsp_set_add_h(ptr %res, i64 %v, i64 %k)
  br label %cont1
cont1:
  %ni = add i64 %i, 1
  br label %loop1
loop2_head:
  br label %loop2
loop2:
  %j = phi i64 [ 0, %loop2_head ], [ %nj, %cont2 ]
  %more2 = icmp slt i64 %j, %ocount
  br i1 %more2, label %body2, label %done
body2:
  %op = getelementptr inbounds i64, ptr %ovals, i64 %j
  %ov = load i64, ptr %op
  %ok = call i64 @tsp_other_kind_at(ptr %okinds, i64 %okind, i64 %j)
  %idx = call i64 @tsp_set_find_h(ptr %res, i64 %ov, i64 %ok)
  %found = icmp sge i64 %idx, 0
  br i1 %found, label %cont2, label %add2
add2:
  %ar2 = call i64 @tsp_set_add_h(ptr %res, i64 %ov, i64 %ok)
  br label %cont2
cont2:
  %nj = add i64 %j, 1
  br label %loop2
done:
  %w = ptrtoint ptr %res to i64
  ret i64 %w
}

define internal i64 @tsp_set_is_subset_op(ptr %s, ptr %ovals, i64 %ocount, i64 %osize, i64 %other_word, i64 %has_slot) {
entry:
  %scount = load i64, ptr %s
  %too_big = icmp sgt i64 %scount, %osize
  br i1 %too_big, label %ret_no, label %loop_head
loop_head:
  br label %loop
loop:
  %i = phi i64 [ 0, %loop_head ], [ %ni, %cont ]
  %more = icmp slt i64 %i, %scount
  br i1 %more, label %body, label %ret_yes
body:
  %v = call i64 @tsp_set_val_at(ptr %s, i64 %i)
  %k = call i64 @tsp_set_kind_at(ptr %s, i64 %i)
  %has = call i64 @tsp_other_has(ptr %ovals, i64 %ocount, i64 %v, i64 %k, i64 %other_word, i64 %has_slot)
  %in = icmp ne i64 %has, 0
  br i1 %in, label %cont, label %ret_no
cont:
  %ni = add i64 %i, 1
  br label %loop
ret_yes:
  ret i64 1
ret_no:
  ret i64 0
}

define internal i64 @tsp_set_is_superset_op(ptr %s, ptr %ovals, ptr %okinds, i64 %ocount, i64 %okind, i64 %osize, i64 %other_word, i64 %has_slot) {
entry:
  %scount = load i64, ptr %s
  %too_small = icmp slt i64 %scount, %osize
  br i1 %too_small, label %ret_no, label %loop_head
loop_head:
  br label %loop
loop:
  %j = phi i64 [ 0, %loop_head ], [ %nj, %cont ]
  %more = icmp slt i64 %j, %ocount
  br i1 %more, label %body, label %ret_yes
body:
  %op = getelementptr inbounds i64, ptr %ovals, i64 %j
  %ov = load i64, ptr %op
  %ok = call i64 @tsp_other_kind_at(ptr %okinds, i64 %okind, i64 %j)
  %idx = call i64 @tsp_set_find_h(ptr %s, i64 %ov, i64 %ok)
  %found = icmp sge i64 %idx, 0
  br i1 %found, label %cont, label %ret_no
cont:
  %nj = add i64 %j, 1
  br label %loop
ret_yes:
  ret i64 1
ret_no:
  ret i64 0
}

define internal i64 @tsp_set_is_disjoint_op(ptr %s, ptr %ovals, ptr %okinds, i64 %ocount, i64 %okind, i64 %osize, i64 %other_word, i64 %has_slot) {
entry:
  %scount = load i64, ptr %s
  %sle = icmp sle i64 %scount, %osize
  br i1 %sle, label %loop1_head, label %loop2_head
loop1_head:
  br label %loop1
loop1:
  %i = phi i64 [ 0, %loop1_head ], [ %ni, %cont1 ]
  %more1 = icmp slt i64 %i, %scount
  br i1 %more1, label %body1, label %ret_yes
body1:
  %v = call i64 @tsp_set_val_at(ptr %s, i64 %i)
  %k = call i64 @tsp_set_kind_at(ptr %s, i64 %i)
  %has1 = call i64 @tsp_other_has(ptr %ovals, i64 %ocount, i64 %v, i64 %k, i64 %other_word, i64 %has_slot)
  %in1 = icmp ne i64 %has1, 0
  br i1 %in1, label %ret_no, label %cont1
cont1:
  %ni = add i64 %i, 1
  br label %loop1
loop2_head:
  br label %loop2
loop2:
  %j = phi i64 [ 0, %loop2_head ], [ %nj, %cont2 ]
  %more2 = icmp slt i64 %j, %ocount
  br i1 %more2, label %body2, label %ret_yes
body2:
  %op = getelementptr inbounds i64, ptr %ovals, i64 %j
  %ov = load i64, ptr %op
  %ok = call i64 @tsp_other_kind_at(ptr %okinds, i64 %okind, i64 %j)
  %idx = call i64 @tsp_set_find_h(ptr %s, i64 %ov, i64 %ok)
  %found = icmp sge i64 %idx, 0
  br i1 %found, label %ret_no, label %cont2
cont2:
  %nj = add i64 %j, 1
  br label %loop2
ret_yes:
  ret i64 1
ret_no:
  ret i64 0
}

; ===== Map / Set constructors =====
define internal void @tsp_map_ctor_from_array(ptr %m, ptr %arr, i64 %keykind) {
entry:
  %len = load i64, ptr %arr
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %off = add i64 %i, 1
  %ep = getelementptr inbounds i64, ptr %arr, i64 %off
  %pairw = load i64, ptr %ep
  %pair = inttoptr i64 %pairw to ptr
  %k0p = getelementptr inbounds i64, ptr %pair, i64 1
  %k = load i64, ptr %k0p
  %v1p = getelementptr inbounds i64, ptr %pair, i64 2
  %v = load i64, ptr %v1p
  %r = call i64 @tsp_map_set_h(ptr %m, i64 %k, i64 %v, i64 %keykind)
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret void
}

define internal void @tsp_set_ctor_from_array(ptr %s, ptr %arr, i64 %elemkind) {
entry:
  %len = load i64, ptr %arr
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %off = add i64 %i, 1
  %ep = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %ep
  %r = call i64 @tsp_set_add_h(ptr %s, i64 %v, i64 %elemkind)
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret void
}

define internal void @tsp_set_ctor_from_string(ptr %s, ptr %text) {
entry:
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %bp = getelementptr inbounds i8, ptr %text, i64 %i
  %c = load i8, ptr %bp
  %end = icmp eq i8 %c, 0
  br i1 %end, label %done, label %body
body:
  %w = call i64 @tsp_utf8_width(ptr %text, i64 %i)
  %cp = call i64 @tsp_utf8_code_point(ptr %text, i64 %i)
  %sp = call ptr @tsp_string_from_code_point(i64 %cp)
  %sw = ptrtoint ptr %sp to i64
  %r = call i64 @tsp_set_add_h(ptr %s, i64 %sw, i64 2)
  %ni = add i64 %i, %w
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret void
}

define internal void @tsp_map_ctor_copy(ptr %m, ptr %src) {
entry:
  %len = load i64, ptr %src
  %kslot = getelementptr inbounds i64, ptr %src, i64 2
  %vslot = getelementptr inbounds i64, ptr %src, i64 3
  %tslot = getelementptr inbounds i64, ptr %src, i64 4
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
  %r = call i64 @tsp_map_set_h(ptr %m, i64 %k, i64 %v, i64 %kd)
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret void
}

define internal void @tsp_set_ctor_copy(ptr %s, ptr %src) {
entry:
  %len = load i64, ptr %src
  %vslot = getelementptr inbounds i64, ptr %src, i64 2
  %tslot = getelementptr inbounds i64, ptr %src, i64 3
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
  %r = call i64 @tsp_set_add_h(ptr %s, i64 %v, i64 %kd)
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret void
}

define internal void @tsp_set_ctor_from_map(ptr %s, ptr %src) {
entry:
  %len = load i64, ptr %src
  %kslot = getelementptr inbounds i64, ptr %src, i64 2
  %vslot = getelementptr inbounds i64, ptr %src, i64 3
  %kw = load i64, ptr %kslot
  %vw = load i64, ptr %vslot
  %keys = inttoptr i64 %kw to ptr
  %vals = inttoptr i64 %vw to ptr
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
  %pair = call ptr @tsp_array_empty()
  %p1 = call ptr @tsp_array_push(ptr %pair, i64 %k)
  %p2 = call ptr @tsp_array_push(ptr %p1, i64 %v)
  %pw = ptrtoint ptr %p2 to i64
  %r = call i64 @tsp_set_add_h(ptr %s, i64 %pw, i64 1)
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret void
}

define internal void @tsp_map_ctor_from_set(ptr %m, ptr %src) {
entry:
  %len = load i64, ptr %src
  %vslot = getelementptr inbounds i64, ptr %src, i64 2
  %vw = load i64, ptr %vslot
  %vals = inttoptr i64 %vw to ptr
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %vp = getelementptr inbounds i64, ptr %vals, i64 %i
  %pairw = load i64, ptr %vp
  %pair = inttoptr i64 %pairw to ptr
  %k0p = getelementptr inbounds i64, ptr %pair, i64 1
  %k = load i64, ptr %k0p
  %v1p = getelementptr inbounds i64, ptr %pair, i64 2
  %v = load i64, ptr %v1p
  %r = call i64 @tsp_map_set_h(ptr %m, i64 %k, i64 %v, i64 1)
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret void
}

; ===== Map.groupBy over a collected array =====
define internal i64 @tsp_map_group_by_array(ptr %arr, i64 %clos, i64 %keykind) {
entry:
  %m = call ptr @tsp_map_init()
  %len = load i64, ptr %arr
  %argv = alloca [2 x i64]
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %off = add i64 %i, 1
  %ep = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %ep
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %v, ptr %a0
  store i64 %i, ptr %a1
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %key = call i64 @tsp_call_handler(i64 %clos, i64 2, ptr %ap)
  %r = call i64 @tsp_map_group_add(ptr %m, i64 %key, i64 %v, i64 %keykind)
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  %w = ptrtoint ptr %m to i64
  ret i64 %w
}

; ===== Array.from helpers =====
define internal i64 @tsp_iterator_next_virtual(i64 %iter_word, i64 %slot) {
entry:
  %obj = inttoptr i64 %iter_word to ptr
  %vtf = getelementptr inbounds i64, ptr %obj, i64 1
  %vt = load ptr, ptr %vtf
  %fslot = getelementptr inbounds ptr, ptr %vt, i64 %slot
  %fn = load ptr, ptr %fslot
  %argv = alloca i64
  store i64 %iter_word, ptr %argv
  %res = call i64 %fn(ptr null, i64 1, ptr %argv)
  ret i64 %res
}

; Synchronous array-like source (array, string, map entries, set values).
; Without a mapper the source is copied synchronously without awaiting the
; elements. With a mapper, each result is awaited sequentially only when the
; mapper actually returns a Promise. The result is a Promise when at least one
; mapper result was promised or the static async hint is set.
define internal i64 @tsp_array_from_sync_array(ptr %arr, i64 %clos, i64 %has_mapper, i64 %async_hint) {
entry:
  %has = icmp ne i64 %has_mapper, 0
  br i1 %has, label %map, label %copy
copy:
  %c = call ptr @tsp_array_copy(ptr %arr)
  %cw = ptrtoint ptr %c to i64
  %hint = icmp ne i64 %async_hint, 0
  br i1 %hint, label %copy_wrap, label %copy_plain
copy_wrap:
  %cp = call i64 @tsp_promise_resolve(i64 %cw)
  ret i64 %cp
copy_plain:
  ret i64 %cw
map:
  %out0 = call ptr @tsp_array_empty()
  %out_slot = alloca ptr
  store ptr %out0, ptr %out_slot
  %ip = alloca i64
  store i64 0, ptr %ip
  %saw_slot = alloca i64
  store i64 0, ptr %saw_slot
  %argv = alloca [2 x i64]
  br label %loop
loop:
  %i = load i64, ptr %ip
  %len = load i64, ptr %arr
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %finish
body:
  %off = add i64 %i, 1
  %ep = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %ep
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %v, ptr %a0
  store i64 %i, ptr %a1
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %res = call i64 @tsp_call_handler(i64 %clos, i64 2, ptr %ap)
  %isp = call i64 @tsp_is_promise(i64 %res)
  %is_prom = icmp ne i64 %isp, 0
  br i1 %is_prom, label %await_mapped, label %push_raw
await_mapped:
  store i64 1, ptr %saw_slot
  %unwrapped = call i64 @tsp_await_unwrap(i64 %res)
  %flag = load i64, ptr @.tsp_rejected_flag
  %rej = icmp ne i64 %flag, 0
  br i1 %rej, label %reject, label %push_awaited
push_awaited:
  %cur1 = load ptr, ptr %out_slot
  %n1 = call ptr @tsp_array_push(ptr %cur1, i64 %unwrapped)
  store ptr %n1, ptr %out_slot
  br label %next
push_raw:
  %cur2 = load ptr, ptr %out_slot
  %n2 = call ptr @tsp_array_push(ptr %cur2, i64 %res)
  store ptr %n2, ptr %out_slot
  br label %next
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
finish:
  %out_w = load ptr, ptr %out_slot
  %out_word = ptrtoint ptr %out_w to i64
  %saw = load i64, ptr %saw_slot
  %saw_b = icmp ne i64 %saw, 0
  %hint2 = icmp ne i64 %async_hint, 0
  %wrap = or i1 %saw_b, %hint2
  br i1 %wrap, label %wrap_promise, label %plain
wrap_promise:
  %prom = call i64 @tsp_promise_resolve(i64 %out_word)
  ret i64 %prom
plain:
  ret i64 %out_word
reject:
  store i64 0, ptr @.tsp_rejected_flag
  %err = load i64, ptr @.tsp_rejected_val
  %rp = call i64 @tsp_promise_reject(i64 %err)
  ret i64 %rp
}

; Iterable source. Synchronous iterators stay synchronous unless a step itself
; is promised; promised steps switch the collection to sequential awaiting of
; every step, element, and mapper result. Mapper results are awaited in either
; mode.
define internal i64 @tsp_array_from_iter(i64 %iter_word, i64 %next_slot, i64 %clos, i64 %has_mapper, i64 %async_hint) {
entry:
  %out0 = call ptr @tsp_array_empty()
  %out_slot = alloca ptr
  store ptr %out0, ptr %out_slot
  %ip = alloca i64
  store i64 0, ptr %ip
  ; pending_kind: 0 = none, 1 = pending step promise, 2 = pending mapped promise
  %pending_kind_slot = alloca i64
  store i64 0, ptr %pending_kind_slot
  %pending_val_slot = alloca i64
  store i64 0, ptr %pending_val_slot
  %source_async_slot = alloca i64
  store i64 0, ptr %source_async_slot
  %step_slot = alloca i64
  %val_slot = alloca i64
  %argv = alloca [2 x i64]
  br label %sync_loop

sync_loop:
  %raw = call i64 @tsp_iterator_next_virtual(i64 %iter_word, i64 %next_slot)
  %raw_p = call i64 @tsp_is_promise(i64 %raw)
  %raw_is_p = icmp ne i64 %raw_p, 0
  br i1 %raw_is_p, label %enter_async_step, label %sync_check

sync_check:
  %sp = inttoptr i64 %raw to ptr
  %tagv = load i64, ptr %sp
  %is_done = icmp ne i64 %tagv, 0
  br i1 %is_done, label %sync_done, label %sync_body

sync_body:
  %valp = getelementptr inbounds i64, ptr %sp, i64 1
  %val = load i64, ptr %valp
  %hasm = icmp ne i64 %has_mapper, 0
  br i1 %hasm, label %sync_map, label %sync_push_plain

sync_map:
  %i = load i64, ptr %ip
  %a0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %a1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %val, ptr %a0
  store i64 %i, ptr %a1
  %ap = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %mapped = call i64 @tsp_call_handler(i64 %clos, i64 2, ptr %ap)
  %mapped_p = call i64 @tsp_is_promise(i64 %mapped)
  %mapped_is_p = icmp ne i64 %mapped_p, 0
  br i1 %mapped_is_p, label %enter_async_mapped, label %sync_push_mapped

sync_push_mapped:
  %cur_m = load ptr, ptr %out_slot
  %n_m = call ptr @tsp_array_push(ptr %cur_m, i64 %mapped)
  store ptr %n_m, ptr %out_slot
  br label %sync_next

sync_push_plain:
  %cur_s = load ptr, ptr %out_slot
  %n_s = call ptr @tsp_array_push(ptr %cur_s, i64 %val)
  store ptr %n_s, ptr %out_slot
  br label %sync_next

sync_next:
  %ni = load i64, ptr %ip
  %ni1 = add i64 %ni, 1
  store i64 %ni1, ptr %ip
  br label %sync_loop

sync_done:
  %out_d = load ptr, ptr %out_slot
  %out_dw = ptrtoint ptr %out_d to i64
  %hint = icmp ne i64 %async_hint, 0
  br i1 %hint, label %sync_done_wrap, label %sync_done_plain
sync_done_wrap:
  %resolved = call i64 @tsp_promise_resolve(i64 %out_dw)
  ret i64 %resolved
sync_done_plain:
  ret i64 %out_dw

enter_async_step:
  store i64 1, ptr %pending_kind_slot
  store i64 %raw, ptr %pending_val_slot
  store i64 1, ptr %source_async_slot
  br label %async_loop

enter_async_mapped:
  store i64 2, ptr %pending_kind_slot
  store i64 %mapped, ptr %pending_val_slot
  br label %async_loop

async_loop:
  %pk = load i64, ptr %pending_kind_slot
  %is_mapped_pending = icmp eq i64 %pk, 2
  br i1 %is_mapped_pending, label %async_await_mapped, label %async_check_step_pending

async_await_mapped:
  %mp = load i64, ptr %pending_val_slot
  store i64 0, ptr %pending_kind_slot
  %mval = call i64 @tsp_await_unwrap(i64 %mp)
  %mflag = load i64, ptr @.tsp_rejected_flag
  %mrej = icmp ne i64 %mflag, 0
  br i1 %mrej, label %async_reject, label %async_store_mapped
async_store_mapped:
  %cur_am = load ptr, ptr %out_slot
  %n_am = call ptr @tsp_array_push(ptr %cur_am, i64 %mval)
  store ptr %n_am, ptr %out_slot
  %ami = load i64, ptr %ip
  %ami1 = add i64 %ami, 1
  store i64 %ami1, ptr %ip
  br label %async_loop

async_check_step_pending:
  %is_step_pending = icmp eq i64 %pk, 1
  br i1 %is_step_pending, label %async_await_step, label %async_next_raw

async_next_raw:
  %raw2 = call i64 @tsp_iterator_next_virtual(i64 %iter_word, i64 %next_slot)
  %src_async = load i64, ptr %source_async_slot
  %src_is_async = icmp ne i64 %src_async, 0
  br i1 %src_is_async, label %async_await_raw, label %async_check_raw_promise

async_check_raw_promise:
  %raw2_p = call i64 @tsp_is_promise(i64 %raw2)
  %raw2_is_p = icmp ne i64 %raw2_p, 0
  br i1 %raw2_is_p, label %async_mark_source_async, label %async_raw_plain

async_raw_plain:
  store i64 %raw2, ptr %step_slot
  br label %async_process_step

async_mark_source_async:
  store i64 1, ptr %source_async_slot
  br label %async_await_raw

async_await_raw:
  %step_a = call i64 @tsp_await_unwrap(i64 %raw2)
  %sflag = load i64, ptr @.tsp_rejected_flag
  %srej = icmp ne i64 %sflag, 0
  br i1 %srej, label %async_reject, label %async_raw_awaited
async_raw_awaited:
  store i64 %step_a, ptr %step_slot
  br label %async_process_step

async_await_step:
  %stepp = load i64, ptr %pending_val_slot
  store i64 0, ptr %pending_kind_slot
  %step_b = call i64 @tsp_await_unwrap(i64 %stepp)
  %stflag = load i64, ptr @.tsp_rejected_flag
  %strej = icmp ne i64 %stflag, 0
  br i1 %strej, label %async_reject, label %async_step_awaited
async_step_awaited:
  store i64 %step_b, ptr %step_slot
  br label %async_process_step

async_process_step:
  %step = load i64, ptr %step_slot
  %sp2 = inttoptr i64 %step to ptr
  %tag2 = load i64, ptr %sp2
  %done2 = icmp ne i64 %tag2, 0
  br i1 %done2, label %async_finish, label %async_step_body

async_step_body:
  %valp2 = getelementptr inbounds i64, ptr %sp2, i64 1
  %val2 = load i64, ptr %valp2
  store i64 %val2, ptr %val_slot
  %src_async2 = load i64, ptr %source_async_slot
  %src_is_async2 = icmp ne i64 %src_async2, 0
  br i1 %src_is_async2, label %async_check_value_promise, label %async_maybe_map

async_check_value_promise:
  %val2_p = call i64 @tsp_is_promise(i64 %val2)
  %val2_is_p = icmp ne i64 %val2_p, 0
  br i1 %val2_is_p, label %async_await_value, label %async_maybe_map

async_await_value:
  %val2_awaited = call i64 @tsp_await_unwrap(i64 %val2)
  %vflag = load i64, ptr @.tsp_rejected_flag
  %vrej = icmp ne i64 %vflag, 0
  br i1 %vrej, label %async_reject, label %async_store_value
async_store_value:
  store i64 %val2_awaited, ptr %val_slot
  br label %async_maybe_map

async_maybe_map:
  %hasm2 = icmp ne i64 %has_mapper, 0
  br i1 %hasm2, label %async_map, label %async_push_plain

async_map:
  %vcur = load i64, ptr %val_slot
  %i2 = load i64, ptr %ip
  %b0 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %b1 = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 1
  store i64 %vcur, ptr %b0
  store i64 %i2, ptr %b1
  %bp = getelementptr inbounds [2 x i64], ptr %argv, i64 0, i64 0
  %mres = call i64 @tsp_call_handler(i64 %clos, i64 2, ptr %bp)
  %mres_p = call i64 @tsp_is_promise(i64 %mres)
  %mres_is_p = icmp ne i64 %mres_p, 0
  br i1 %mres_is_p, label %async_await_map_res, label %async_push_mapped

async_await_map_res:
  %mres_val = call i64 @tsp_await_unwrap(i64 %mres)
  %mrflag = load i64, ptr @.tsp_rejected_flag
  %mrrej = icmp ne i64 %mrflag, 0
  br i1 %mrrej, label %async_reject, label %async_push_map_awaited
async_push_map_awaited:
  %cur_mr = load ptr, ptr %out_slot
  %n_mr = call ptr @tsp_array_push(ptr %cur_mr, i64 %mres_val)
  store ptr %n_mr, ptr %out_slot
  br label %async_next

async_push_mapped:
  %cur_mp = load ptr, ptr %out_slot
  %n_mp = call ptr @tsp_array_push(ptr %cur_mp, i64 %mres)
  store ptr %n_mp, ptr %out_slot
  br label %async_next

async_push_plain:
  %vplain = load i64, ptr %val_slot
  %cur_pl = load ptr, ptr %out_slot
  %n_pl = call ptr @tsp_array_push(ptr %cur_pl, i64 %vplain)
  store ptr %n_pl, ptr %out_slot
  br label %async_next

async_next:
  %cni = load i64, ptr %ip
  %cni1 = add i64 %cni, 1
  store i64 %cni1, ptr %ip
  br label %async_loop

async_finish:
  %out_f = load ptr, ptr %out_slot
  %out_fw = ptrtoint ptr %out_f to i64
  %fr = call i64 @tsp_promise_resolve(i64 %out_fw)
  ret i64 %fr

async_reject:
  store i64 0, ptr @.tsp_rejected_flag
  %err2 = load i64, ptr @.tsp_rejected_val
  %rr = call i64 @tsp_promise_reject(i64 %err2)
  ret i64 %rr
}

; IndexedSource class source (Array.IndexedSource). `mode` selects how the
; length is read: 2 = getter thunk, 3 = field at word offset `length_off`.
define internal i64 @tsp_array_from_indexed(ptr %src, i64 %mode, ptr %length_thunk, i64 %length_off, ptr %get_thunk, i64 %clos, i64 %has_mapper, i64 %async_hint) {
entry:
  %len = alloca i64
  %srcw = ptrtoint ptr %src to i64
  %is_field = icmp eq i64 %mode, 3
  br i1 %is_field, label %len_field, label %len_getter
len_field:
  %offp = getelementptr inbounds i64, ptr %src, i64 %length_off
  %fv = load i64, ptr %offp
  store i64 %fv, ptr %len
  br label %len_done
len_getter:
  %largv = alloca [1 x i64]
  %l0 = getelementptr inbounds [1 x i64], ptr %largv, i64 0, i64 0
  store i64 %srcw, ptr %l0
  %lp = getelementptr inbounds [1 x i64], ptr %largv, i64 0, i64 0
  %gv = call i64 %length_thunk(ptr null, i64 1, ptr %lp)
  store i64 %gv, ptr %len
  br label %len_done
len_done:
  %out0 = call ptr @tsp_array_empty()
  %out_slot = alloca ptr
  store ptr %out0, ptr %out_slot
  %ip = alloca i64
  store i64 0, ptr %ip
  %saw_slot = alloca i64
  store i64 0, ptr %saw_slot
  %gargv = alloca [2 x i64]
  %cargv = alloca [2 x i64]
  br label %loop
loop:
  %i = load i64, ptr %ip
  %total = load i64, ptr %len
  %more = icmp slt i64 %i, %total
  br i1 %more, label %body, label %finish
body:
  %g0 = getelementptr inbounds [2 x i64], ptr %gargv, i64 0, i64 0
  %g1 = getelementptr inbounds [2 x i64], ptr %gargv, i64 0, i64 1
  store i64 %srcw, ptr %g0
  store i64 %i, ptr %g1
  %gp = getelementptr inbounds [2 x i64], ptr %gargv, i64 0, i64 0
  %v = call i64 %get_thunk(ptr null, i64 2, ptr %gp)
  %hasm = icmp ne i64 %has_mapper, 0
  br i1 %hasm, label %map, label %push_plain
map:
  %c0 = getelementptr inbounds [2 x i64], ptr %cargv, i64 0, i64 0
  %c1 = getelementptr inbounds [2 x i64], ptr %cargv, i64 0, i64 1
  store i64 %v, ptr %c0
  store i64 %i, ptr %c1
  %cp = getelementptr inbounds [2 x i64], ptr %cargv, i64 0, i64 0
  %res = call i64 @tsp_call_handler(i64 %clos, i64 2, ptr %cp)
  %isp = call i64 @tsp_is_promise(i64 %res)
  %is_prom = icmp ne i64 %isp, 0
  br i1 %is_prom, label %await_mapped, label %push_mapped
await_mapped:
  store i64 1, ptr %saw_slot
  %unwrapped = call i64 @tsp_await_unwrap(i64 %res)
  %flag = load i64, ptr @.tsp_rejected_flag
  %rej = icmp ne i64 %flag, 0
  br i1 %rej, label %reject, label %push_awaited
push_awaited:
  %cur1 = load ptr, ptr %out_slot
  %n1 = call ptr @tsp_array_push(ptr %cur1, i64 %unwrapped)
  store ptr %n1, ptr %out_slot
  br label %next
push_mapped:
  %cur2 = load ptr, ptr %out_slot
  %n2 = call ptr @tsp_array_push(ptr %cur2, i64 %res)
  store ptr %n2, ptr %out_slot
  br label %next
push_plain:
  %cur3 = load ptr, ptr %out_slot
  %n3 = call ptr @tsp_array_push(ptr %cur3, i64 %v)
  store ptr %n3, ptr %out_slot
  br label %next
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
finish:
  %out_w = load ptr, ptr %out_slot
  %out_word = ptrtoint ptr %out_w to i64
  %saw = load i64, ptr %saw_slot
  %saw_b = icmp ne i64 %saw, 0
  %hint = icmp ne i64 %async_hint, 0
  %wrap = or i1 %saw_b, %hint
  br i1 %wrap, label %wrap_promise, label %plain
wrap_promise:
  %prom = call i64 @tsp_promise_resolve(i64 %out_word)
  ret i64 %prom
plain:
  ret i64 %out_word
reject:
  store i64 0, ptr @.tsp_rejected_flag
  %err = load i64, ptr @.tsp_rejected_val
  %rp = call i64 @tsp_promise_reject(i64 %err)
  ret i64 %rp
}
"#;
