//! ArrayBuffer, TypedArray, DataView and JSON runtime helper IR.

pub(crate) fn stdlib_binary_runtime_ir() -> String {
    let mut out = String::from(STD_BINARY_STATIC);
    let kinds = [
        ("i8", 1, false, false),
        ("u8", 1, false, false),
        ("i16", 2, true, false),
        ("u16", 2, true, false),
        ("i32", 4, true, false),
        ("u32", 4, true, false),
        ("f32", 4, true, true),
        ("f64", 8, true, true),
    ];
    for (name, size, multi, _is_float) in kinds {
        let signed = name.starts_with('i');
        let mut g = String::new();
        g.push_str(&format!("define internal i64 @tsp_dv_get_{name}(i64 %dvw, i64 %off, i64 %le) {{\nentry:\n  call void @tsp_dv_bounds(i64 %dvw, i64 %off, i64 {size})\n  %d = inttoptr i64 %dvw to ptr\n  %doslot = getelementptr inbounds i64, ptr %d, i64 1\n  %doff = load i64, ptr %doslot\n  %total = add i64 %doff, %off\n  %bp = call ptr @tsp_dv_bytes(i64 %dvw)\n  %addr = getelementptr inbounds i8, ptr %bp, i64 %total\n"));
        if !multi {
            if signed {
                g.push_str(
                    "  %b = load i8, ptr %addr\n  %v = sext i8 %b to i64\n  ret i64 %v\n}\n",
                );
            } else {
                g.push_str(
                    "  %b = load i8, ptr %addr\n  %v = zext i8 %b to i64\n  ret i64 %v\n}\n",
                );
            }
        } else {
            g.push_str("  %lei = trunc i64 %le to i1\n");
            if size == 2 {
                g.push_str("  %b0p = getelementptr i8, ptr %addr, i64 0\n  %b0 = load i8, ptr %b0p\n  %b1p = getelementptr i8, ptr %addr, i64 1\n  %b1 = load i8, ptr %b1p\n  %x0 = zext i8 %b0 to i32\n  %x1 = zext i8 %b1 to i32\n  %sh1 = shl i32 %x1, 8\n  %sh0 = shl i32 %x0, 8\n  %bebits = or i32 %sh0, %x1\n  %lebits = or i32 %sh1, %x0\n  %bits = select i1 %lei, i32 %lebits, i32 %bebits\n  %s = trunc i32 %bits to i16\n");
                if signed {
                    g.push_str("  %v = sext i16 %s to i64\n  ret i64 %v\n}\n");
                } else {
                    g.push_str("  %v = zext i16 %s to i64\n  ret i64 %v\n}\n");
                }
            } else if size == 4 {
                g.push_str("  %b0p = getelementptr i8, ptr %addr, i64 0\n  %b0 = load i8, ptr %b0p\n  %b1p = getelementptr i8, ptr %addr, i64 1\n  %b1 = load i8, ptr %b1p\n  %b2p = getelementptr i8, ptr %addr, i64 2\n  %b2 = load i8, ptr %b2p\n  %b3p = getelementptr i8, ptr %addr, i64 3\n  %b3 = load i8, ptr %b3p\n  %x0 = zext i8 %b0 to i32\n  %x1 = zext i8 %b1 to i32\n  %x2 = zext i8 %b2 to i32\n  %x3 = zext i8 %b3 to i32\n  %be1 = shl i32 %x0, 24\n  %be2 = shl i32 %x1, 16\n  %be3 = shl i32 %x2, 8\n  %be01 = or i32 %be1, %be2\n  %be23 = or i32 %be3, %x3\n  %bebits = or i32 %be01, %be23\n  %le1 = shl i32 %x3, 24\n  %le2 = shl i32 %x2, 16\n  %le3 = shl i32 %x1, 8\n  %le01 = or i32 %le1, %le2\n  %le23 = or i32 %le3, %x0\n  %lebits = or i32 %le01, %le23\n  %bits = select i1 %lei, i32 %lebits, i32 %bebits\n");
                if name == "f32" {
                    g.push_str("  %f = bitcast i32 %bits to float\n  %dd = fpext float %f to double\n  %outv = bitcast double %dd to i64\n  ret i64 %outv\n}\n");
                } else if signed {
                    g.push_str("  %v = sext i32 %bits to i64\n  ret i64 %v\n}\n");
                } else {
                    g.push_str("  %v = zext i32 %bits to i64\n  ret i64 %v\n}\n");
                }
            } else {
                g.push_str("  %b0 = load i8, ptr %addr\n  %b1p = getelementptr i8, ptr %addr, i64 1\n  %b1 = load i8, ptr %b1p\n  %b2p = getelementptr i8, ptr %addr, i64 2\n  %b2 = load i8, ptr %b2p\n  %b3p = getelementptr i8, ptr %addr, i64 3\n  %b3 = load i8, ptr %b3p\n  %b4p = getelementptr i8, ptr %addr, i64 4\n  %b4 = load i8, ptr %b4p\n  %b5p = getelementptr i8, ptr %addr, i64 5\n  %b5 = load i8, ptr %b5p\n  %b6p = getelementptr i8, ptr %addr, i64 6\n  %b6 = load i8, ptr %b6p\n  %b7p = getelementptr i8, ptr %addr, i64 7\n  %b7 = load i8, ptr %b7p\n  %x0 = zext i8 %b0 to i64\n  %x1 = zext i8 %b1 to i64\n  %x2 = zext i8 %b2 to i64\n  %x3 = zext i8 %b3 to i64\n  %x4 = zext i8 %b4 to i64\n  %x5 = zext i8 %b5 to i64\n  %x6 = zext i8 %b6 to i64\n  %x7 = zext i8 %b7 to i64\n  %be1 = shl i64 %x0, 56\n  %be2 = shl i64 %x1, 48\n  %be3 = shl i64 %x2, 40\n  %be4 = shl i64 %x3, 32\n  %be5 = shl i64 %x4, 24\n  %be6 = shl i64 %x5, 16\n  %be7 = shl i64 %x6, 8\n  %be01 = or i64 %be1, %be2\n  %be23 = or i64 %be3, %be4\n  %be45 = or i64 %be5, %be6\n  %be67 = or i64 %be7, %x7\n  %bea = or i64 %be01, %be23\n  %beb = or i64 %be45, %be67\n  %bebits = or i64 %bea, %beb\n  %le1 = shl i64 %x7, 56\n  %le2 = shl i64 %x6, 48\n  %le3 = shl i64 %x5, 40\n  %le4 = shl i64 %x4, 32\n  %le5 = shl i64 %x3, 24\n  %le6 = shl i64 %x2, 16\n  %le7 = shl i64 %x1, 8\n  %le01 = or i64 %le1, %le2\n  %le23 = or i64 %le3, %le4\n  %le45 = or i64 %le5, %le6\n  %le67 = or i64 %le7, %x0\n  %lea = or i64 %le01, %le23\n  %leb = or i64 %le45, %le67\n  %lebits = or i64 %lea, %leb\n  %bits = select i1 %lei, i64 %lebits, i64 %bebits\n  ret i64 %bits\n}\n");
            }
        }
        out.push_str(&g);
        let mut s = String::new();
        s.push_str(&format!("define internal void @tsp_dv_set_{name}(i64 %dvw, i64 %off, i64 %val, i64 %le) {{\nentry:\n  call void @tsp_dv_bounds(i64 %dvw, i64 %off, i64 {size})\n  %d = inttoptr i64 %dvw to ptr\n  %doslot = getelementptr inbounds i64, ptr %d, i64 1\n  %doff = load i64, ptr %doslot\n  %total = add i64 %doff, %off\n  %bp = call ptr @tsp_dv_bytes(i64 %dvw)\n  %addr = getelementptr inbounds i8, ptr %bp, i64 %total\n"));
        if !multi {
            s.push_str("  %b = trunc i64 %val to i8\n  store i8 %b, ptr %addr\n  ret void\n}\n");
        } else if size == 2 {
            s.push_str("  %lei = trunc i64 %le to i1\n  %raw = trunc i64 %val to i16\n  %be = call i16 @llvm.bswap.i16(i16 %raw)\n  %storev = select i1 %lei, i16 %raw, i16 %be\n  %v0 = trunc i16 %storev to i8\n  store i8 %v0, ptr %addr\n  %shift = lshr i16 %storev, 8\n  %v1 = trunc i16 %shift to i8\n  %p1 = getelementptr i8, ptr %addr, i64 1\n  store i8 %v1, ptr %p1\n  ret void\n}\n");
        } else if size == 4 {
            if name == "f32" {
                s.push_str("  %dval = bitcast i64 %val to double\n  %fval = fptrunc double %dval to float\n  %raw = bitcast float %fval to i32\n");
            } else {
                s.push_str("  %raw = trunc i64 %val to i32\n");
            }
            s.push_str("  %lei = trunc i64 %le to i1\n  %swap = call i32 @llvm.bswap.i32(i32 %raw)\n  %storev = select i1 %lei, i32 %raw, i32 %swap\n  %v0 = trunc i32 %storev to i8\n  store i8 %v0, ptr %addr\n  %s1 = lshr i32 %storev, 8\n  %v1 = trunc i32 %s1 to i8\n  %p1 = getelementptr i8, ptr %addr, i64 1\n  store i8 %v1, ptr %p1\n  %s2 = lshr i32 %storev, 16\n  %v2 = trunc i32 %s2 to i8\n  %p2 = getelementptr i8, ptr %addr, i64 2\n  store i8 %v2, ptr %p2\n  %s3 = lshr i32 %storev, 24\n  %v3 = trunc i32 %s3 to i8\n  %p3 = getelementptr i8, ptr %addr, i64 3\n  store i8 %v3, ptr %p3\n  ret void\n}\n");
        } else {
            s.push_str("  %dval = bitcast i64 %val to double\n  %bits = bitcast double %dval to i64\n  %lei = trunc i64 %le to i1\n  %swap = call i64 @llvm.bswap.i64(i64 %bits)\n  %storev = select i1 %lei, i64 %bits, i64 %swap\n  %v0 = trunc i64 %storev to i8\n  store i8 %v0, ptr %addr\n  %s1 = lshr i64 %storev, 8\n  %v1 = trunc i64 %s1 to i8\n  %p1 = getelementptr i8, ptr %addr, i64 1\n  store i8 %v1, ptr %p1\n  %s2 = lshr i64 %storev, 16\n  %v2 = trunc i64 %s2 to i8\n  %p2 = getelementptr i8, ptr %addr, i64 2\n  store i8 %v2, ptr %p2\n  %s3 = lshr i64 %storev, 24\n  %v3 = trunc i64 %s3 to i8\n  %p3 = getelementptr i8, ptr %addr, i64 3\n  store i8 %v3, ptr %p3\n  %s4 = lshr i64 %storev, 32\n  %v4 = trunc i64 %s4 to i8\n  %p4 = getelementptr i8, ptr %addr, i64 4\n  store i8 %v4, ptr %p4\n  %s5 = lshr i64 %storev, 40\n  %v5 = trunc i64 %s5 to i8\n  %p5 = getelementptr i8, ptr %addr, i64 5\n  store i8 %v5, ptr %p5\n  %s6 = lshr i64 %storev, 48\n  %v6 = trunc i64 %s6 to i8\n  %p6 = getelementptr i8, ptr %addr, i64 6\n  store i8 %v6, ptr %p6\n  %s7 = lshr i64 %storev, 56\n  %v7 = trunc i64 %s7 to i8\n  %p7 = getelementptr i8, ptr %addr, i64 7\n  store i8 %v7, ptr %p7\n  ret void\n}\n");
        }
        out.push_str(&s);
    }
    out.push_str(STD_JSON_IR);
    out
}

const STD_BINARY_STATIC: &str = r#"
declare void @llvm.memmove.p0.p0.i64(ptr, ptr, i64, i1)

define internal ptr @tsp_ab_bytes(i64 %abw) {
entry:
  %ab = inttoptr i64 %abw to ptr
  %slot = getelementptr inbounds i64, ptr %ab, i64 1
  %bw = load i64, ptr %slot
  %bp = inttoptr i64 %bw to ptr
  ret ptr %bp
}

define internal i64 @tsp_ab_len(i64 %abw) {
entry:
  %ab = inttoptr i64 %abw to ptr
  %len = load i64, ptr %ab
  ret i64 %len
}

define internal i64 @tsp_ab_new(i64 %len) {
entry:
  %l = icmp slt i64 %len, 0
  %l2 = select i1 %l, i64 0, i64 %len
  %ab = call ptr @tsp_alloc(i64 16)
  store i64 %l2, ptr %ab
  %bytes = call ptr @tsp_alloc(i64 %l2)
  %has = icmp sgt i64 %l2, 0
  br i1 %has, label %zero, label %st
zero:
  call void @llvm.memset.p0.i64(ptr %bytes, i8 0, i64 %l2, i1 false)
  br label %st
st:
  %slot = getelementptr inbounds i64, ptr %ab, i64 1
  store ptr %bytes, ptr %slot
  %w = ptrtoint ptr %ab to i64
  ret i64 %w
}

define internal i64 @tsp_ab_slice(i64 %abw, i64 %start, i64 %end) {
entry:
  %len = call i64 @tsp_ab_len(i64 %abw)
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
  %cnt0 = sub i64 %e5, %s5
  %cnt = select i1 %less, i64 0, i64 %cnt0
  %outw = call i64 @tsp_ab_new(i64 %cnt)
  %outp = call ptr @tsp_ab_bytes(i64 %outw)
  %srcp = call ptr @tsp_ab_bytes(i64 %abw)
  %saddr = getelementptr inbounds i8, ptr %srcp, i64 %s5
  %has = icmp sgt i64 %cnt, 0
  br i1 %has, label %copy, label %done
copy:
  call void @llvm.memcpy.p0.p0.i64(ptr %outp, ptr %saddr, i64 %cnt, i1 false)
  br label %done
done:
  ret i64 %outw
}

define internal i64 @tsp_ta_esize(i64 %kind) {
entry:
  %lt3 = icmp slt i64 %kind, 3
  br i1 %lt3, label %one, label %chk2
one:
  ret i64 1
chk2:
  %lt5 = icmp slt i64 %kind, 5
  br i1 %lt5, label %two, label %chk4
two:
  ret i64 2
chk4:
  %lt7 = icmp slt i64 %kind, 7
  br i1 %lt7, label %four, label %eight
four:
  ret i64 4
eight:
  ret i64 8
}

define internal i64 @tsp_ta_new(i64 %kind, i64 %len) {
entry:
  %l = icmp slt i64 %len, 0
  %l2 = select i1 %l, i64 0, i64 %len
  %esize = call i64 @tsp_ta_esize(i64 %kind)
  %bytes = mul i64 %l2, %esize
  %buf = call i64 @tsp_ab_new(i64 %bytes)
  %bp = call ptr @tsp_ab_bytes(i64 %buf)
  %ta = call ptr @tsp_alloc(i64 48)
  store i64 %kind, ptr %ta
  %ls = getelementptr inbounds i64, ptr %ta, i64 1
  store i64 %l2, ptr %ls
  %os = getelementptr inbounds i64, ptr %ta, i64 2
  store i64 0, ptr %os
  %bs = getelementptr inbounds i64, ptr %ta, i64 3
  store i64 %buf, ptr %bs
  %ds = getelementptr inbounds i64, ptr %ta, i64 4
  %dw = ptrtoint ptr %bp to i64
  store i64 %dw, ptr %ds
  %w = ptrtoint ptr %ta to i64
  ret i64 %w
}

define internal i64 @tsp_ta_from_buffer(i64 %kind, i64 %bufw, i64 %offset, i64 %length) {
entry:
  %blen = call i64 @tsp_ab_len(i64 %bufw)
  %esize = call i64 @tsp_ta_esize(i64 %kind)
  %neg = icmp slt i64 %length, 0
  br i1 %neg, label %calc, label %have
calc:
  %rem = sub i64 %blen, %offset
  %lc = sdiv i64 %rem, %esize
  br label %have
have:
  %len = phi i64 [ %length, %entry ], [ %lc, %calc ]
  %bp = call ptr @tsp_ab_bytes(i64 %bufw)
  %data = getelementptr inbounds i8, ptr %bp, i64 %offset
  %ta = call ptr @tsp_alloc(i64 48)
  store i64 %kind, ptr %ta
  %ls = getelementptr inbounds i64, ptr %ta, i64 1
  store i64 %len, ptr %ls
  %os = getelementptr inbounds i64, ptr %ta, i64 2
  store i64 %offset, ptr %os
  %bs = getelementptr inbounds i64, ptr %ta, i64 3
  store i64 %bufw, ptr %bs
  %ds = getelementptr inbounds i64, ptr %ta, i64 4
  %dw = ptrtoint ptr %data to i64
  store i64 %dw, ptr %ds
  %w = ptrtoint ptr %ta to i64
  ret i64 %w
}

define internal i64 @tsp_ta_length(i64 %taw) {
entry:
  %ta = inttoptr i64 %taw to ptr
  %ls = getelementptr inbounds i64, ptr %ta, i64 1
  %v = load i64, ptr %ls
  ret i64 %v
}

define internal i64 @tsp_ta_byte_length(i64 %taw) {
entry:
  %ta = inttoptr i64 %taw to ptr
  %k = load i64, ptr %ta
  %esize = call i64 @tsp_ta_esize(i64 %k)
  %ls = getelementptr inbounds i64, ptr %ta, i64 1
  %len = load i64, ptr %ls
  %r = mul i64 %len, %esize
  ret i64 %r
}

define internal i64 @tsp_ta_byte_offset(i64 %taw) {
entry:
  %ta = inttoptr i64 %taw to ptr
  %os = getelementptr inbounds i64, ptr %ta, i64 2
  %v = load i64, ptr %os
  ret i64 %v
}

define internal i64 @tsp_ta_buffer(i64 %taw) {
entry:
  %ta = inttoptr i64 %taw to ptr
  %bs = getelementptr inbounds i64, ptr %ta, i64 3
  %v = load i64, ptr %bs
  ret i64 %v
}

define internal i64 @tsp_ta_check(i64 %taw, i64 %idx) {
entry:
  %ta = inttoptr i64 %taw to ptr
  %k = load i64, ptr %ta
  %esize = call i64 @tsp_ta_esize(i64 %k)
  %ls = getelementptr inbounds i64, ptr %ta, i64 1
  %len = load i64, ptr %ls
  %neg = icmp slt i64 %idx, 0
  %ge = icmp sge i64 %idx, %len
  %bad = or i1 %neg, %ge
  br i1 %bad, label %trap, label %ok
ok:
  %ds = getelementptr inbounds i64, ptr %ta, i64 4
  %dw = load i64, ptr %ds
  %base = inttoptr i64 %dw to ptr
  %off = mul i64 %idx, %esize
  %addr = getelementptr inbounds i8, ptr %base, i64 %off
  %aw = ptrtoint ptr %addr to i64
  ret i64 %aw
trap:
  call void @tsp_trap(ptr @.tsp_trap_ta_oob)
  unreachable
}

define internal i64 @tsp_ta_get(i64 %taw, i64 %idx) {
entry:
  %aw = call i64 @tsp_ta_check(i64 %taw, i64 %idx)
  %addr = inttoptr i64 %aw to ptr
  %ta = inttoptr i64 %taw to ptr
  %k = load i64, ptr %ta
  %k0 = icmp eq i64 %k, 0
  br i1 %k0, label %g_i8, label %t1
g_i8:
  %p0 = load i8, ptr %addr
  %v0 = sext i8 %p0 to i64
  ret i64 %v0
t1:
  %k1 = icmp eq i64 %k, 1
  %k2 = icmp eq i64 %k, 2
  %is12 = or i1 %k1, %k2
  br i1 %is12, label %g_u8, label %t3
g_u8:
  %p1 = load i8, ptr %addr
  %v1 = zext i8 %p1 to i64
  ret i64 %v1
t3:
  %k3 = icmp eq i64 %k, 3
  br i1 %k3, label %g_i16, label %t4
g_i16:
  %p3 = load i16, ptr %addr
  %v3 = sext i16 %p3 to i64
  ret i64 %v3
t4:
  %k4 = icmp eq i64 %k, 4
  br i1 %k4, label %g_u16, label %t5
g_u16:
  %p4 = load i16, ptr %addr
  %v4 = zext i16 %p4 to i64
  ret i64 %v4
t5:
  %k5 = icmp eq i64 %k, 5
  br i1 %k5, label %g_i32, label %t6
g_i32:
  %p5 = load i32, ptr %addr
  %v5 = sext i32 %p5 to i64
  ret i64 %v5
t6:
  %k6 = icmp eq i64 %k, 6
  br i1 %k6, label %g_u32, label %t7
g_u32:
  %p6 = load i32, ptr %addr
  %v6 = zext i32 %p6 to i64
  ret i64 %v6
t7:
  %k7 = icmp eq i64 %k, 7
  br i1 %k7, label %g_f32, label %g_f64
g_f32:
  %p7 = load float, ptr %addr
  %d7 = fpext float %p7 to double
  %b7 = bitcast double %d7 to i64
  ret i64 %b7
g_f64:
  %p8 = load i64, ptr %addr
  ret i64 %p8
}

define internal void @tsp_ta_set(i64 %taw, i64 %idx, i64 %val) {
entry:
  %aw = call i64 @tsp_ta_check(i64 %taw, i64 %idx)
  %addr = inttoptr i64 %aw to ptr
  %ta = inttoptr i64 %taw to ptr
  %k = load i64, ptr %ta
  %k0 = icmp eq i64 %k, 0
  br i1 %k0, label %s_i8, label %t1
s_i8:
  %v0 = trunc i64 %val to i8
  store i8 %v0, ptr %addr
  ret void
t1:
  %k1 = icmp eq i64 %k, 1
  br i1 %k1, label %s_u8, label %t2
s_u8:
  %v1 = trunc i64 %val to i8
  store i8 %v1, ptr %addr
  ret void
t2:
  %k2 = icmp eq i64 %k, 2
  br i1 %k2, label %s_clamp, label %t3
s_clamp:
  %cl = call i64 @tsp_int_clamp_u8(i64 %val)
  %v2 = trunc i64 %cl to i8
  store i8 %v2, ptr %addr
  ret void
t3:
  %k3 = icmp eq i64 %k, 3
  %k4 = icmp eq i64 %k, 4
  %is34 = or i1 %k3, %k4
  br i1 %is34, label %s_16, label %t5
s_16:
  %v34 = trunc i64 %val to i16
  store i16 %v34, ptr %addr
  ret void
t5:
  %k5 = icmp eq i64 %k, 5
  br i1 %k5, label %s_i32, label %t6
s_i32:
  %v5 = trunc i64 %val to i32
  store i32 %v5, ptr %addr
  ret void
t6:
  %k6 = icmp eq i64 %k, 6
  br i1 %k6, label %s_u32, label %t7
s_u32:
  %v6 = trunc i64 %val to i32
  store i32 %v6, ptr %addr
  ret void
t7:
  %k7 = icmp eq i64 %k, 7
  br i1 %k7, label %s_f32, label %s_f64
s_f32:
  %d7 = bitcast i64 %val to double
  %f7 = fptrunc double %d7 to float
  store float %f7, ptr %addr
  ret void
s_f64:
  store i64 %val, ptr %addr
  ret void
}

define internal i64 @tsp_ta_from_array_float(i64 %kind, i64 %arrw) {
entry:
  %arr = inttoptr i64 %arrw to ptr
  %len = call i64 @tsp_array_length(ptr %arr)
  %taw = call i64 @tsp_ta_new(i64 %kind, i64 %len)
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %bits = call i64 @tsp_array_get_or_zero(ptr %arr, i64 %i)
  call void @tsp_ta_set(i64 %taw, i64 %i, i64 %bits)
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret i64 %taw
}

define internal i64 @tsp_ta_from_array(i64 %kind, i64 %arrw) {
entry:
  %arr = inttoptr i64 %arrw to ptr
  %len = call i64 @tsp_array_length(ptr %arr)
  %taw = call i64 @tsp_ta_new(i64 %kind, i64 %len)
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %v = call i64 @tsp_array_get_or_zero(ptr %arr, i64 %i)
  %isfloatk = icmp sge i64 %kind, 7
  br i1 %isfloatk, label %tofloat, label %storeint
tofloat:
  %d = sitofp i64 %v to double
  %bits = bitcast double %d to i64
  call void @tsp_ta_set(i64 %taw, i64 %i, i64 %bits)
  br label %next
storeint:
  call void @tsp_ta_set(i64 %taw, i64 %i, i64 %v)
  br label %next
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
done:
  ret i64 %taw
}

define internal i64 @tsp_dv_new(i64 %bufw, i64 %offset, i64 %length) {
entry:
  %blen = call i64 @tsp_ab_len(i64 %bufw)
  %neg = icmp slt i64 %length, 0
  br i1 %neg, label %calc, label %have
calc:
  %rem = sub i64 %blen, %offset
  br label %have
have:
  %len = phi i64 [ %length, %entry ], [ %rem, %calc ]
  %dv = call ptr @tsp_alloc(i64 24)
  store i64 %bufw, ptr %dv
  %os = getelementptr inbounds i64, ptr %dv, i64 1
  store i64 %offset, ptr %os
  %ls = getelementptr inbounds i64, ptr %dv, i64 2
  store i64 %len, ptr %ls
  %w = ptrtoint ptr %dv to i64
  ret i64 %w
}

define internal ptr @tsp_dv_bytes(i64 %dvw) {
entry:
  %d = inttoptr i64 %dvw to ptr
  %bwslot = getelementptr inbounds i64, ptr %d, i64 0
  %bw = load i64, ptr %bwslot
  %bp = call ptr @tsp_ab_bytes(i64 %bw)
  ret ptr %bp
}

define internal void @tsp_dv_bounds(i64 %dvw, i64 %off, i64 %size) {
entry:
  %d = inttoptr i64 %dvw to ptr
  %ls = getelementptr inbounds i64, ptr %d, i64 2
  %len = load i64, ptr %ls
  %neg = icmp slt i64 %off, 0
  %sum = add i64 %off, %size
  %over = icmp sgt i64 %sum, %len
  %bad = or i1 %neg, %over
  br i1 %bad, label %trap, label %ok
trap:
  call void @tsp_trap(ptr @.tsp_trap_ta_oob)
  unreachable
ok:
  ret void
}
"#;

const STD_JSON_IR: &str = r#"
define internal ptr @tsp_json_quote(ptr %s) {
entry:
  %sn = icmp eq ptr %s, null
  br i1 %sn, label %emptyq, label %go
emptyq:
  %e = call ptr @tsp_alloc(i64 3)
  store i8 34, ptr %e
  %e1 = getelementptr i8, ptr %e, i64 1
  store i8 34, ptr %e1
  %e2 = getelementptr i8, ptr %e, i64 2
  store i8 0, ptr %e2
  ret ptr %e
go:
  %len = call i64 @strlen(ptr %s)
  %cap = mul i64 %len, 2
  %cap2 = add i64 %cap, 3
  %out = call ptr @tsp_alloc(i64 %cap2)
  %wp = alloca i64
  store i64 0, ptr %wp
  %o0 = load i64, ptr %wp
  %q0p = getelementptr i8, ptr %out, i64 %o0
  store i8 34, ptr %q0p
  store i64 1, ptr %wp
  %ip = alloca i64
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %close
body:
  %sp = getelementptr i8, ptr %s, i64 %i
  %c = load i8, ptr %sp
  %isq = icmp eq i8 %c, 34
  %isb = icmp eq i8 %c, 92
  %esc = or i1 %isq, %isb
  br i1 %esc, label %putesc, label %putplain
putesc:
  %w0 = load i64, ptr %wp
  %ep = getelementptr i8, ptr %out, i64 %w0
  store i8 92, ptr %ep
  %w1 = add i64 %w0, 1
  %ep2 = getelementptr i8, ptr %out, i64 %w1
  store i8 %c, ptr %ep2
  %w2 = add i64 %w1, 1
  store i64 %w2, ptr %wp
  br label %next
putplain:
  %w3 = load i64, ptr %wp
  %pp = getelementptr i8, ptr %out, i64 %w3
  store i8 %c, ptr %pp
  %w4 = add i64 %w3, 1
  store i64 %w4, ptr %wp
  br label %next
next:
  %ni = add i64 %i, 1
  store i64 %ni, ptr %ip
  br label %loop
close:
  %wf = load i64, ptr %wp
  %qp = getelementptr i8, ptr %out, i64 %wf
  store i8 34, ptr %qp
  %wf1 = add i64 %wf, 1
  %np = getelementptr i8, ptr %out, i64 %wf1
  store i8 0, ptr %np
  ret ptr %out
}

define internal ptr @tsp_json_skip_ws(ptr %p) {
entry:
  br label %loop
loop:
  %p0 = phi ptr [ %p, %entry ], [ %pn, %cont ]
  %c = load i8, ptr %p0
  %sp = icmp eq i8 %c, 32
  %nl = icmp eq i8 %c, 10
  %cr = icmp eq i8 %c, 13
  %tab = icmp eq i8 %c, 9
  %a = or i1 %sp, %nl
  %b = or i1 %cr, %tab
  %ws = or i1 %a, %b
  br i1 %ws, label %cont, label %done
cont:
  %pn = getelementptr i8, ptr %p0, i64 1
  br label %loop
done:
  ret ptr %p0
}

define internal i64 @tsp_json_parse_value(ptr %p, ptr %endp) {
entry:
  %p0 = call ptr @tsp_json_skip_ws(ptr %p)
  %c = load i8, ptr %p0
  %isq = icmp eq i8 %c, 34
  br i1 %isq, label %parse_str, label %not_str
parse_str:
  %sp1 = getelementptr i8, ptr %p0, i64 1
  br label %scan
scan:
  %cur = phi ptr [ %sp1, %parse_str ], [ %next, %step ]
  %ch = load i8, ptr %cur
  %chq = icmp eq i8 %ch, 34
  %chz = icmp eq i8 %ch, 0
  br i1 %chz, label %malformed, label %scanc
scanc:
  br i1 %chq, label %str_done, label %step
step:
  %next = getelementptr i8, ptr %cur, i64 1
  br label %scan
str_done:
  %sl = ptrtoint ptr %cur to i64
  %st = ptrtoint ptr %sp1 to i64
  %diff = sub i64 %sl, %st
  %sv = call ptr @tsp_string_new_len(ptr %sp1, i64 %diff)
  %after = getelementptr i8, ptr %cur, i64 1
  %sw = ptrtoint ptr %sv to i64
  store i64 %sw, ptr %endp
  %nw = ptrtoint ptr %after to i64
  ret i64 %nw
not_str:
  %is_lb = icmp eq i8 %c, 91
  br i1 %is_lb, label %parse_arr, label %not_arr
parse_arr:
  %arr = call ptr @tsp_array_empty()
  %arrp = alloca ptr
  store ptr %arr, ptr %arrp
  %ap = getelementptr i8, ptr %p0, i64 1
  %ap0 = call ptr @tsp_json_skip_ws(ptr %ap)
  %firstc = load i8, ptr %ap0
  %is_rb = icmp eq i8 %firstc, 93
  br i1 %is_rb, label %arr_empty, label %arr_chk
arr_empty:
  %aw0 = ptrtoint ptr %arr to i64
  store i64 %aw0, ptr %endp
  %an0 = getelementptr i8, ptr %ap0, i64 1
  %anw = ptrtoint ptr %an0 to i64
  ret i64 %anw
arr_chk:
  %curp = alloca i64
  %curp_w = ptrtoint ptr %ap0 to i64
  store i64 %curp_w, ptr %curp
  br label %arr_loop
arr_loop:
  %cp = load i64, ptr %curp
  %cpp = inttoptr i64 %cp to ptr
  %slot = alloca i64
  %np = call i64 @tsp_json_parse_value(ptr %cpp, ptr %slot)
  %val = load i64, ptr %slot
  %curarr = load ptr, ptr %arrp
  %pushed = call ptr @tsp_array_push(ptr %curarr, i64 %val)
  store ptr %pushed, ptr %arrp
  %npp = inttoptr i64 %np to ptr
  %ns = call ptr @tsp_json_skip_ws(ptr %npp)
  %nc = load i8, ptr %ns
  %iscomma = icmp eq i8 %nc, 44
  br i1 %iscomma, label %arr_more, label %arr_end
arr_more:
  %ns1 = getelementptr i8, ptr %ns, i64 1
  %nsw = ptrtoint ptr %ns1 to i64
  store i64 %nsw, ptr %curp
  br label %arr_loop
arr_end:
  %isclose = icmp eq i8 %nc, 93
  br i1 %isclose, label %arr_fin, label %malformed
arr_fin:
  %finarr = load ptr, ptr %arrp
  %finw = ptrtoint ptr %finarr to i64
  store i64 %finw, ptr %endp
  %aft = getelementptr i8, ptr %ns, i64 1
  %aftw = ptrtoint ptr %aft to i64
  ret i64 %aftw
not_arr:
  %is_t = icmp eq i8 %c, 116
  br i1 %is_t, label %parse_true, label %not_true
parse_true:
  %tt = getelementptr i8, ptr %p0, i64 4
  store i64 1, ptr %endp
  %ttw = ptrtoint ptr %tt to i64
  ret i64 %ttw
not_true:
  %is_f = icmp eq i8 %c, 102
  br i1 %is_f, label %parse_false, label %not_false
parse_false:
  %ff = getelementptr i8, ptr %p0, i64 5
  store i64 0, ptr %endp
  %ffw = ptrtoint ptr %ff to i64
  ret i64 %ffw
not_false:
  %is_n = icmp eq i8 %c, 110
  br i1 %is_n, label %parse_null, label %parse_num
parse_null:
  %nn = getelementptr i8, ptr %p0, i64 4
  store i64 0, ptr %endp
  %nnw = ptrtoint ptr %nn to i64
  ret i64 %nnw
parse_num:
  %neg = icmp eq i8 %c, 45
  %digits_start = getelementptr i8, ptr %p0, i64 1
  %ds = select i1 %neg, ptr %digits_start, ptr %p0
  br label %num_loop
num_loop:
  %np2 = phi ptr [ %ds, %parse_num ], [ %npnext, %num_cont ]
  %nd = load i8, ptr %np2
  %isnum = icmp sge i8 %nd, 48
  %isle = icmp sle i8 %nd, 57
  %isdigit = and i1 %isnum, %isle
  %first = icmp eq ptr %np2, %ds
  br i1 %isdigit, label %num_cont, label %num_end
num_cont:
  %npnext = getelementptr i8, ptr %np2, i64 1
  br label %num_loop
num_end:
  %numlen = ptrtoint ptr %np2 to i64
  %numstart = ptrtoint ptr %p0 to i64
  %nulong = add i64 %numlen, 1
  %nbytes = sub i64 %nulong, %numstart
  %nb = call ptr @tsp_alloc(i64 %nbytes)
  call void @llvm.memcpy.p0.p0.i64(ptr %nb, ptr %p0, i64 %nbytes, i1 false)
  %negbyte = sub i64 %nbytes, 1
  %nbend = getelementptr i8, ptr %nb, i64 %negbyte
  store i8 0, ptr %nbend
  %has_dot = icmp eq ptr %np2, %ds
  br i1 %has_dot, label %malformed, label %num_fin
num_fin:
  %numval = call i64 @strtoll(ptr %nb, ptr null, i32 10)
  store i64 %numval, ptr %endp
  %np2w = ptrtoint ptr %np2 to i64
  ret i64 %np2w
malformed:
  call void @tsp_trap(ptr @.tsp_trap_json_str)
  unreachable
}

define internal i64 @tsp_json_parse(ptr %s) {
entry:
  %sn = icmp eq ptr %s, null
  br i1 %sn, label %bad, label %go
bad:
  call void @tsp_trap(ptr @.tsp_trap_json_str)
  unreachable
go:
  %slot = alloca i64
  %np = call i64 @tsp_json_parse_value(ptr %s, ptr %slot)
  %v = load i64, ptr %slot
  ret i64 %v
}
"#;

pub(crate) fn stdlib_binary_json_ir() -> String {
    stdlib_binary_runtime_ir()
}
