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
"#;
