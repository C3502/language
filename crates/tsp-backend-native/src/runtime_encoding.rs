//! Runtime helpers for `std/encoding` (v1.15.10): `Base64` and `TextEncoding`.
//!
//! Strings use the runtime's NUL-terminated UTF-8 ABI; `Array<Int.UInt8>`
//! values are `[len, elem0, ...]` arrays of `i64` words.

pub(crate) fn stdlib_encoding_runtime_ir() -> &'static str {
    STD_ENCODING_IR
}

const STD_ENCODING_IR: &str = r#"
; ===== std/encoding (v1.15.10): Base64 + TextEncoding =====

@.tsp_b64_std_table = private unnamed_addr constant [65 x i8] c"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/\00"
@.tsp_b64_url_table = private unnamed_addr constant [65 x i8] c"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_\00"
@.tsp_b64_trap_byte = private unnamed_addr constant [41 x i8] c"Trap: Base64 byte is outside UInt8 range\00"
@.tsp_b64_err_length = private unnamed_addr constant [22 x i8] c"invalid Base64 length\00"
@.tsp_b64_err_padding = private unnamed_addr constant [23 x i8] c"invalid Base64 padding\00"
@.tsp_b64_err_char = private unnamed_addr constant [25 x i8] c"invalid Base64 character\00"
@.tsp_b64_err_bits = private unnamed_addr constant [28 x i8] c"invalid Base64 padding bits\00"
@.tsp_enc_trap_unknown = private unnamed_addr constant [28 x i8] c"Trap: unknown text encoding\00"
@.tsp_enc_err_unknown = private unnamed_addr constant [22 x i8] c"unknown text encoding\00"
@.tsp_enc_err_range = private unnamed_addr constant [28 x i8] c"byte is outside UInt8 range\00"
@.tsp_enc_err_utf8 = private unnamed_addr constant [14 x i8] c"invalid UTF-8\00"

define internal i64 @tsp_u8_at(ptr %arr, i64 %idx) {
entry:
  %off = add i64 %idx, 1
  %slot = getelementptr inbounds i64, ptr %arr, i64 %off
  %v = load i64, ptr %slot
  ret i64 %v
}

define internal i64 @tsp_u8_in_range(i64 %v) {
entry:
  %ge = icmp sge i64 %v, 0
  %le = icmp sle i64 %v, 255
  %ok = and i1 %ge, %le
  %r = zext i1 %ok to i64
  ret i64 %r
}

define internal i64 @tsp_u8_array_range_ok(ptr %arr, i64 %len) {
entry:
  %i_slot = alloca i64
  store i64 0, ptr %i_slot
  br label %loop
loop:
  %i = load i64, ptr %i_slot
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %ok
body:
  %v = call i64 @tsp_u8_at(ptr %arr, i64 %i)
  %in = call i64 @tsp_u8_in_range(i64 %v)
  %bad = icmp eq i64 %in, 0
  br i1 %bad, label %fail, label %next
next:
  %i1 = add i64 %i, 1
  store i64 %i1, ptr %i_slot
  br label %loop
ok:
  ret i64 1
fail:
  ret i64 0
}

define internal i64 @tsp_b64_reject(ptr %msg) {
entry:
  %len = call i64 @strlen(ptr %msg)
  %copy = call ptr @tsp_string_new_len(ptr %msg, i64 %len)
  %err = call i64 @tsp_error_new(ptr %copy, i64 0)
  %rej = call i64 @tsp_promise_reject(i64 %err)
  ret i64 %rej
}

define internal i64 @tsp_text_reject(ptr %msg) {
entry:
  %len = call i64 @strlen(ptr %msg)
  %copy = call ptr @tsp_string_new_len(ptr %msg, i64 %len)
  %err = call i64 @tsp_error_new(ptr %copy, i64 0)
  %rej = call i64 @tsp_promise_reject(i64 %err)
  ret i64 %rej
}

define internal ptr @tsp_base64_encode(ptr %arr, i64 %alphabet) {
entry:
  %is_null = icmp eq ptr %arr, null
  br i1 %is_null, label %empty, label %have
empty:
  ret ptr @.tsp_empty_str
have:
  %is_url = icmp eq i64 %alphabet, 1
  %table = select i1 %is_url, ptr @.tsp_b64_url_table, ptr @.tsp_b64_std_table
  %len = load i64, ptr %arr
  %len2 = add i64 %len, 2
  %groups = sdiv i64 %len2, 3
  %out_len = mul i64 %groups, 4
  %bytes = add i64 %out_len, 1
  %out = call ptr @tsp_alloc(i64 %bytes)
  %inp = alloca i64
  %outp = alloca i64
  store i64 0, ptr %inp
  store i64 0, ptr %outp
  br label %loop
loop:
  %i = load i64, ptr %inp
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %finish
body:
  %b0 = call i64 @tsp_u8_at(ptr %arr, i64 %i)
  %b0_ok = call i64 @tsp_u8_in_range(i64 %b0)
  %b0_bad = icmp eq i64 %b0_ok, 0
  br i1 %b0_bad, label %trap_byte, label %b1_check
b1_check:
  %i1 = add i64 %i, 1
  %has1 = icmp slt i64 %i1, %len
  br i1 %has1, label %load1, label %no1
load1:
  %b1v = call i64 @tsp_u8_at(ptr %arr, i64 %i1)
  %b1_ok = call i64 @tsp_u8_in_range(i64 %b1v)
  %b1_bad = icmp eq i64 %b1_ok, 0
  br i1 %b1_bad, label %trap_byte, label %b2_check
no1:
  br label %b2_check
b2_check:
  %b1 = phi i64 [ %b1v, %load1 ], [ 0, %no1 ]
  %i2 = add i64 %i, 2
  %has2 = icmp slt i64 %i2, %len
  br i1 %has2, label %load2, label %no2
load2:
  %b2v = call i64 @tsp_u8_at(ptr %arr, i64 %i2)
  %b2_ok = call i64 @tsp_u8_in_range(i64 %b2v)
  %b2_bad = icmp eq i64 %b2_ok, 0
  br i1 %b2_bad, label %trap_byte, label %emit_chars
no2:
  br label %emit_chars
emit_chars:
  %b2 = phi i64 [ %b2v, %load2 ], [ 0, %no2 ]
  %s0 = lshr i64 %b0, 2
  %t0p = getelementptr inbounds i8, ptr %table, i64 %s0
  %c0 = load i8, ptr %t0p
  %m0 = and i64 %b0, 3
  %sh0 = shl i64 %m0, 4
  %s1 = lshr i64 %b1, 4
  %idx1 = or i64 %sh0, %s1
  %t1p = getelementptr inbounds i8, ptr %table, i64 %idx1
  %c1 = load i8, ptr %t1p
  %has1b = icmp slt i64 %i1, %len
  br i1 %has1b, label %c2_real, label %c2_pad
c2_real:
  %m1 = and i64 %b1, 15
  %sh1 = shl i64 %m1, 2
  %s2 = lshr i64 %b2, 6
  %idx2 = or i64 %sh1, %s2
  %t2p = getelementptr inbounds i8, ptr %table, i64 %idx2
  %c2r = load i8, ptr %t2p
  br label %c3_check
c2_pad:
  br label %c3_check
c3_check:
  %c2 = phi i8 [ %c2r, %c2_real ], [ 61, %c2_pad ]
  %has2b = icmp slt i64 %i2, %len
  br i1 %has2b, label %c3_real, label %c3_pad
c3_real:
  %m2 = and i64 %b2, 63
  %t3p = getelementptr inbounds i8, ptr %table, i64 %m2
  %c3r = load i8, ptr %t3p
  br label %write
c3_pad:
  br label %write
write:
  %c3 = phi i8 [ %c3r, %c3_real ], [ 61, %c3_pad ]
  %o = load i64, ptr %outp
  %w0p = getelementptr inbounds i8, ptr %out, i64 %o
  store i8 %c0, ptr %w0p
  %o1 = add i64 %o, 1
  %w1p = getelementptr inbounds i8, ptr %out, i64 %o1
  store i8 %c1, ptr %w1p
  %o2 = add i64 %o, 2
  %w2p = getelementptr inbounds i8, ptr %out, i64 %o2
  store i8 %c2, ptr %w2p
  %o3 = add i64 %o, 3
  %w3p = getelementptr inbounds i8, ptr %out, i64 %o3
  store i8 %c3, ptr %w3p
  %o4 = add i64 %o, 4
  store i64 %o4, ptr %outp
  %inext = add i64 %i, 3
  store i64 %inext, ptr %inp
  br label %loop
finish:
  %of = load i64, ptr %outp
  %endp = getelementptr inbounds i8, ptr %out, i64 %of
  store i8 0, ptr %endp
  ret ptr %out
trap_byte:
  call void @tsp_trap(ptr @.tsp_b64_trap_byte)
  unreachable
}

define internal i64 @tsp_b64_table_value(ptr %table, i8 %ch) {
entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next, %nextb ]
  %done = icmp sge i64 %i, 64
  br i1 %done, label %missing, label %check
check:
  %p = getelementptr inbounds i8, ptr %table, i64 %i
  %c = load i8, ptr %p
  %eq = icmp eq i8 %c, %ch
  br i1 %eq, label %found, label %nextb
nextb:
  %next = add i64 %i, 1
  br label %loop
found:
  ret i64 %i
missing:
  ret i64 -1
}

define internal i64 @tsp_base64_decode(i64 %text_word, i64 %alphabet) {
entry:
  %s = inttoptr i64 %text_word to ptr
  %s_null = icmp eq ptr %s, null
  %s_safe = select i1 %s_null, ptr @.tsp_empty_str, ptr %s
  %is_url = icmp eq i64 %alphabet, 1
  %table = select i1 %is_url, ptr @.tsp_b64_url_table, ptr @.tsp_b64_std_table
  %len = call i64 @strlen(ptr %s_safe)
  %empty = icmp eq i64 %len, 0
  br i1 %empty, label %empty_ok, label %non_empty
empty_ok:
  %arr0 = call ptr @tsp_array_new(i64 0)
  %w0 = ptrtoint ptr %arr0 to i64
  %p0 = call i64 @tsp_promise_resolve(i64 %w0)
  ret i64 %p0
non_empty:
  %rem4 = srem i64 %len, 4
  %bad_len = icmp ne i64 %rem4, 0
  br i1 %bad_len, label %err_len, label %count_pad
count_pad:
  %end_slot = alloca i64
  %pad_slot = alloca i64
  store i64 %len, ptr %end_slot
  store i64 0, ptr %pad_slot
  br label %pad_loop
pad_loop:
  %e = load i64, ptr %end_slot
  %e_pos = icmp sgt i64 %e, 0
  br i1 %e_pos, label %pad_check, label %pad_done
pad_check:
  %e1 = sub i64 %e, 1
  %cp = getelementptr inbounds i8, ptr %s_safe, i64 %e1
  %c = load i8, ptr %cp
  %is_pad = icmp eq i8 %c, 61
  br i1 %is_pad, label %pad_inc, label %pad_done
pad_inc:
  %p = load i64, ptr %pad_slot
  %p1 = add i64 %p, 1
  store i64 %p1, ptr %pad_slot
  store i64 %e1, ptr %end_slot
  br label %pad_loop
pad_done:
  %pad = load i64, ptr %pad_slot
  %endv = load i64, ptr %end_slot
  %too_much_pad = icmp sgt i64 %pad, 2
  br i1 %too_much_pad, label %err_pad, label %scan_pad
scan_pad:
  %scan_i = alloca i64
  store i64 0, ptr %scan_i
  br label %scan_loop
scan_loop:
  %si = load i64, ptr %scan_i
  %smore = icmp slt i64 %si, %endv
  br i1 %smore, label %scan_body, label %pad_ok
scan_body:
  %sp = getelementptr inbounds i8, ptr %s_safe, i64 %si
  %sc = load i8, ptr %sp
  %sc_pad = icmp eq i8 %sc, 61
  br i1 %sc_pad, label %err_pad, label %scan_next
scan_next:
  %si1 = add i64 %si, 1
  store i64 %si1, ptr %scan_i
  br label %scan_loop
pad_ok:
  %pad_zero = icmp eq i64 %pad, 0
  br i1 %pad_zero, label %pad_zero_check, label %pad_nz_check
pad_zero_check:
  %e_rem = srem i64 %endv, 4
  %e_bad = icmp ne i64 %e_rem, 0
  br i1 %e_bad, label %err_pad, label %decode_chars
pad_nz_check:
  %four_minus = sub i64 4, %pad
  %e_rem2 = srem i64 %endv, 4
  %mismatch = icmp ne i64 %e_rem2, %four_minus
  br i1 %mismatch, label %err_pad, label %decode_chars
decode_chars:
  %vbytes = mul i64 %endv, 8
  %vbytes_safe = add i64 %vbytes, 8
  %vals = call ptr @tsp_alloc(i64 %vbytes_safe)
  %di = alloca i64
  store i64 0, ptr %di
  br label %dec_loop
dec_loop:
  %dj = load i64, ptr %di
  %dmore = icmp slt i64 %dj, %endv
  br i1 %dmore, label %dec_body, label %dec_done
dec_body:
  %dcp = getelementptr inbounds i8, ptr %s_safe, i64 %dj
  %dch = load i8, ptr %dcp
  %dval = call i64 @tsp_b64_table_value(ptr %table, i8 %dch)
  %dneg = icmp slt i64 %dval, 0
  br i1 %dneg, label %err_char, label %dec_store
dec_store:
  %dsp = getelementptr inbounds i64, ptr %vals, i64 %dj
  store i64 %dval, ptr %dsp
  %dj1 = add i64 %dj, 1
  store i64 %dj1, ptr %di
  br label %dec_loop
dec_done:
  %last_idx = sub i64 %endv, 1
  %lastp = getelementptr inbounds i64, ptr %vals, i64 %last_idx
  %lastv = load i64, ptr %lastp
  %pad2 = icmp eq i64 %pad, 2
  br i1 %pad2, label %check_pad2, label %check_pad1
check_pad2:
  %bits2 = and i64 %lastv, 15
  %bad2 = icmp ne i64 %bits2, 0
  br i1 %bad2, label %err_bits, label %build_out
check_pad1:
  %pad1 = icmp eq i64 %pad, 1
  br i1 %pad1, label %check_pad1_bits, label %build_out
check_pad1_bits:
  %bits1 = and i64 %lastv, 3
  %bad1 = icmp ne i64 %bits1, 0
  br i1 %bad1, label %err_bits, label %build_out
build_out:
  %num3 = mul i64 %endv, 3
  %outn = sdiv i64 %num3, 4
  %out_arr = call ptr @tsp_array_new(i64 %outn)
  %gi = alloca i64
  store i64 0, ptr %gi
  br label %grp_loop
grp_loop:
  %g = load i64, ptr %gi
  %gmore = icmp slt i64 %g, %endv
  br i1 %gmore, label %grp_body, label %grp_done
grp_body:
  %gp1 = getelementptr inbounds i64, ptr %vals, i64 %g
  %v0 = load i64, ptr %gp1
  %g1 = add i64 %g, 1
  %gp2 = getelementptr inbounds i64, ptr %vals, i64 %g1
  %v1 = load i64, ptr %gp2
  %g2 = add i64 %g, 2
  %hasv2 = icmp slt i64 %g2, %endv
  br i1 %hasv2, label %load_v2, label %nov2
load_v2:
  %gp3 = getelementptr inbounds i64, ptr %vals, i64 %g2
  %v2r = load i64, ptr %gp3
  br label %have_v2
nov2:
  br label %have_v2
have_v2:
  %v2 = phi i64 [ %v2r, %load_v2 ], [ 0, %nov2 ]
  %v0s = shl i64 %v0, 2
  %v1s = lshr i64 %v1, 4
  %byte0 = or i64 %v0s, %v1s
  %o0 = mul i64 %g, 3
  %o0d = sdiv i64 %o0, 4
  %slot0 = add i64 %o0d, 1
  %sp0 = getelementptr inbounds i64, ptr %out_arr, i64 %slot0
  store i64 %byte0, ptr %sp0
  br i1 %hasv2, label %emit_byte1, label %grp_next
emit_byte1:
  %m1 = and i64 %v1, 15
  %m1s = shl i64 %m1, 4
  %v2s = lshr i64 %v2, 2
  %byte1 = or i64 %m1s, %v2s
  %o1d = add i64 %o0d, 1
  %slot1 = add i64 %o1d, 1
  %sp1 = getelementptr inbounds i64, ptr %out_arr, i64 %slot1
  store i64 %byte1, ptr %sp1
  %g3 = add i64 %g, 3
  %hasv3 = icmp slt i64 %g3, %endv
  br i1 %hasv3, label %emit_byte2, label %grp_next
emit_byte2:
  %gp4 = getelementptr inbounds i64, ptr %vals, i64 %g3
  %v3 = load i64, ptr %gp4
  %m2 = and i64 %v2, 3
  %m2s = shl i64 %m2, 6
  %byte2 = or i64 %m2s, %v3
  %o2d = add i64 %o0d, 2
  %slot2 = add i64 %o2d, 1
  %sp2 = getelementptr inbounds i64, ptr %out_arr, i64 %slot2
  store i64 %byte2, ptr %sp2
  br label %grp_next
grp_next:
  %gn = add i64 %g, 4
  store i64 %gn, ptr %gi
  br label %grp_loop
grp_done:
  %out_word = ptrtoint ptr %out_arr to i64
  %pres = call i64 @tsp_promise_resolve(i64 %out_word)
  ret i64 %pres
err_len:
  %r1 = call i64 @tsp_b64_reject(ptr @.tsp_b64_err_length)
  ret i64 %r1
err_pad:
  %r2 = call i64 @tsp_b64_reject(ptr @.tsp_b64_err_padding)
  ret i64 %r2
err_char:
  %r3 = call i64 @tsp_b64_reject(ptr @.tsp_b64_err_char)
  ret i64 %r3
err_bits:
  %r4 = call i64 @tsp_b64_reject(ptr @.tsp_b64_err_bits)
  ret i64 %r4
}

define internal ptr @tsp_text_utf8_encode(ptr %s, i64 %encoding) {
entry:
  %bad_enc = icmp ne i64 %encoding, 0
  br i1 %bad_enc, label %trap_enc, label %go
trap_enc:
  call void @tsp_trap(ptr @.tsp_enc_trap_unknown)
  unreachable
go:
  %is_null = icmp eq ptr %s, null
  %safe = select i1 %is_null, ptr @.tsp_empty_str, ptr %s
  %len = call i64 @strlen(ptr %safe)
  %arr = call ptr @tsp_array_new(i64 %len)
  %i_slot = alloca i64
  store i64 0, ptr %i_slot
  br label %loop
loop:
  %i = load i64, ptr %i_slot
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %p = getelementptr inbounds i8, ptr %safe, i64 %i
  %c = load i8, ptr %p
  %v = zext i8 %c to i64
  %slot_idx = add i64 %i, 1
  %sp = getelementptr inbounds i64, ptr %arr, i64 %slot_idx
  store i64 %v, ptr %sp
  %inext = add i64 %i, 1
  store i64 %inext, ptr %i_slot
  br label %loop
done:
  ret ptr %arr
}

define internal i64 @tsp_utf8_cont(ptr %arr, i64 %base, i64 %len, i64 %offset, i64 %lo, i64 %hi) {
entry:
  %idx = add i64 %base, %offset
  %in = icmp slt i64 %idx, %len
  br i1 %in, label %check, label %no
check:
  %v = call i64 @tsp_u8_at(ptr %arr, i64 %idx)
  %ge = icmp sge i64 %v, %lo
  %le = icmp sle i64 %v, %hi
  %ok = and i1 %ge, %le
  %r = zext i1 %ok to i64
  ret i64 %r
no:
  ret i64 0
}

define internal i64 @tsp_utf8_valid(ptr %arr, i64 %len) {
entry:
  %pos = alloca i64
  store i64 0, ptr %pos
  br label %loop
loop:
  %i = load i64, ptr %pos
  %done = icmp sge i64 %i, %len
  br i1 %done, label %valid, label %body
body:
  %b0 = call i64 @tsp_u8_at(ptr %arr, i64 %i)
  %ascii = icmp slt i64 %b0, 128
  br i1 %ascii, label %adv1, label %multi
adv1:
  %i1 = add i64 %i, 1
  store i64 %i1, ptr %pos
  br label %loop
multi:
  %ge_c2 = icmp sge i64 %b0, 194
  %le_df = icmp sle i64 %b0, 223
  %is2 = and i1 %ge_c2, %le_df
  br i1 %is2, label %case2, label %check3
case2:
  %c2ok = call i64 @tsp_utf8_cont(ptr %arr, i64 %i, i64 %len, i64 1, i64 128, i64 191)
  %c2okb = icmp ne i64 %c2ok, 0
  br i1 %c2okb, label %adv2, label %invalid
adv2:
  %i2 = add i64 %i, 2
  store i64 %i2, ptr %pos
  br label %loop
check3:
  %ge_e0 = icmp sge i64 %b0, 224
  %le_ef = icmp sle i64 %b0, 239
  %is3 = and i1 %ge_e0, %le_ef
  br i1 %is3, label %case3, label %check4
case3:
  %is_e0 = icmp eq i64 %b0, 224
  %is_ed = icmp eq i64 %b0, 237
  %lo3a = select i1 %is_e0, i64 160, i64 128
  %hi3a = select i1 %is_ed, i64 159, i64 191
  %c3a = call i64 @tsp_utf8_cont(ptr %arr, i64 %i, i64 %len, i64 1, i64 %lo3a, i64 %hi3a)
  %c3b = call i64 @tsp_utf8_cont(ptr %arr, i64 %i, i64 %len, i64 2, i64 128, i64 191)
  %c3aok = icmp ne i64 %c3a, 0
  %c3bok = icmp ne i64 %c3b, 0
  %c3ok = and i1 %c3aok, %c3bok
  br i1 %c3ok, label %adv3, label %invalid
adv3:
  %i3 = add i64 %i, 3
  store i64 %i3, ptr %pos
  br label %loop
check4:
  %ge_f0 = icmp sge i64 %b0, 240
  %le_f4 = icmp sle i64 %b0, 244
  %is4 = and i1 %ge_f0, %le_f4
  br i1 %is4, label %case4, label %invalid
case4:
  %is_f0 = icmp eq i64 %b0, 240
  %is_f4 = icmp eq i64 %b0, 244
  %lo4a = select i1 %is_f0, i64 144, i64 128
  %hi4a = select i1 %is_f4, i64 143, i64 191
  %c4a = call i64 @tsp_utf8_cont(ptr %arr, i64 %i, i64 %len, i64 1, i64 %lo4a, i64 %hi4a)
  %c4b = call i64 @tsp_utf8_cont(ptr %arr, i64 %i, i64 %len, i64 2, i64 128, i64 191)
  %c4c = call i64 @tsp_utf8_cont(ptr %arr, i64 %i, i64 %len, i64 3, i64 128, i64 191)
  %c4aok = icmp ne i64 %c4a, 0
  %c4bok = icmp ne i64 %c4b, 0
  %c4cok = icmp ne i64 %c4c, 0
  %c4ab = and i1 %c4aok, %c4bok
  %c4ok = and i1 %c4ab, %c4cok
  br i1 %c4ok, label %adv4, label %invalid
adv4:
  %i4 = add i64 %i, 4
  store i64 %i4, ptr %pos
  br label %loop
valid:
  ret i64 1
invalid:
  ret i64 0
}

define internal i64 @tsp_text_utf8_decode(i64 %bytes_word, i64 %encoding) {
entry:
  %bad_enc = icmp ne i64 %encoding, 0
  br i1 %bad_enc, label %err_enc, label %check
err_enc:
  %r0 = call i64 @tsp_text_reject(ptr @.tsp_enc_err_unknown)
  ret i64 %r0
check:
  %arr = inttoptr i64 %bytes_word to ptr
  %is_null = icmp eq ptr %arr, null
  br i1 %is_null, label %empty, label %have
empty:
  %ew = ptrtoint ptr @.tsp_empty_str to i64
  %ep = call i64 @tsp_promise_resolve(i64 %ew)
  ret i64 %ep
have:
  %len = load i64, ptr %arr
  %range_ok = call i64 @tsp_u8_array_range_ok(ptr %arr, i64 %len)
  %rok = icmp ne i64 %range_ok, 0
  br i1 %rok, label %validate, label %err_range
err_range:
  %r1 = call i64 @tsp_text_reject(ptr @.tsp_enc_err_range)
  ret i64 %r1
validate:
  %valid = call i64 @tsp_utf8_valid(ptr %arr, i64 %len)
  %vok = icmp ne i64 %valid, 0
  br i1 %vok, label %build, label %err_utf8
err_utf8:
  %r2 = call i64 @tsp_text_reject(ptr @.tsp_enc_err_utf8)
  ret i64 %r2
build:
  %nbytes = add i64 %len, 1
  %buf = call ptr @tsp_alloc(i64 %nbytes)
  %i_slot = alloca i64
  store i64 0, ptr %i_slot
  br label %copy_loop
copy_loop:
  %i = load i64, ptr %i_slot
  %more = icmp slt i64 %i, %len
  br i1 %more, label %copy_body, label %copy_done
copy_body:
  %v = call i64 @tsp_u8_at(ptr %arr, i64 %i)
  %b = trunc i64 %v to i8
  %dp = getelementptr inbounds i8, ptr %buf, i64 %i
  store i8 %b, ptr %dp
  %inext = add i64 %i, 1
  store i64 %inext, ptr %i_slot
  br label %copy_loop
copy_done:
  %endp = getelementptr inbounds i8, ptr %buf, i64 %len
  store i8 0, ptr %endp
  %res = ptrtoint ptr %buf to i64
  %p = call i64 @tsp_promise_resolve(i64 %res)
  ret i64 %p
}
"#;

pub(crate) fn stdlib_json_runtime_ir() -> &'static str {
    STD_JSON_RUNTIME_IR
}

const STD_JSON_RUNTIME_IR: &str = r#"
; ===== std/encoding (v1.15.10): JsonValue + Json =====

@.tsp_json_err_invalid = private unnamed_addr constant [13 x i8] c"invalid JSON\00"
@.tsp_json_err_expected = private unnamed_addr constant [21 x i8] c"expected a JsonValue\00"
@.tsp_json_err_nonfinite = private unnamed_addr constant [41 x i8] c"JSON cannot serialize non-finite numbers\00"
@.tsp_json_err_cyclic = private unnamed_addr constant [38 x i8] c"cyclic JsonValue cannot be serialized\00"
@.tsp_json_err_key = private unnamed_addr constant [33 x i8] c"JSON object keys must be Strings\00"
@.tsp_json_null = private unnamed_addr constant [5 x i8] c"null\00"
@.tsp_json_true = private unnamed_addr constant [5 x i8] c"true\00"
@.tsp_json_false = private unnamed_addr constant [6 x i8] c"false\00"
@.tsp_json_empty_array = private unnamed_addr constant [3 x i8] c"[]\00"
@.tsp_json_empty_object = private unnamed_addr constant [3 x i8] c"{}\00"
@.tsp_json_zero_str = private unnamed_addr constant [2 x i8] c"0\00"
@.tsp_json_fmt_pe = private unnamed_addr constant [5 x i8] c"%.*e\00"

define internal i64 @tsp_json_reject_msg(ptr %msg) {
entry:
  %len = call i64 @strlen(ptr %msg)
  %copy = call ptr @tsp_string_new_len(ptr %msg, i64 %len)
  %err = call i64 @tsp_error_new(ptr %copy, i64 0)
  %rej = call i64 @tsp_promise_reject(i64 %err)
  ret i64 %rej
}

define internal i64 @tsp_json_make_value(i64 %tag, i64 %payload) {
entry:
  %p = call ptr @tsp_alloc(i64 16)
  store i64 %tag, ptr %p
  %ps = getelementptr inbounds i64, ptr %p, i64 1
  store i64 %payload, ptr %ps
  %w = ptrtoint ptr %p to i64
  ret i64 %w
}

define internal i8 @tsp_json_hex_digit(i8 %v) {
entry:
  %lt = icmp ult i8 %v, 10
  %c0 = add i8 %v, 48
  %c1 = add i8 %v, 87
  %r = select i1 %lt, i8 %c0, i8 %c1
  ret i8 %r
}

define internal i64 @tsp_json_hex_val(i8 %c) {
entry:
  %d0 = icmp uge i8 %c, 48
  %d1 = icmp ule i8 %c, 57
  %d = and i1 %d0, %d1
  br i1 %d, label %digit, label %alpha_chk
digit:
  %dv = zext i8 %c to i64
  %dr = sub i64 %dv, 48
  ret i64 %dr
alpha_chk:
  %a0 = icmp uge i8 %c, 97
  %a1 = icmp ule i8 %c, 102
  %a = and i1 %a0, %a1
  br i1 %a, label %lower, label %upper_chk
lower:
  %lv = zext i8 %c to i64
  %lr = sub i64 %lv, 87
  ret i64 %lr
upper_chk:
  %u0 = icmp uge i8 %c, 65
  %u1 = icmp ule i8 %c, 70
  %u = and i1 %u0, %u1
  br i1 %u, label %upper, label %invalid
upper:
  %uv = zext i8 %c to i64
  %ur = sub i64 %uv, 55
  ret i64 %ur
invalid:
  ret i64 -1
}

; ----- JSON number -> ECMAScript decimal string -----

define internal ptr @tsp_json_num_to_string(i64 %bits) {
entry:
  %digits = alloca [32 x i8]
  %ip = alloca i64
  %kslot = alloca i64
  %nslot = alloca i64
  %negflag = alloca i64
  %outp = alloca i64
  %d = bitcast i64 %bits to double
  %iszero = fcmp oeq double %d, 0.0
  br i1 %iszero, label %zero, label %nonzero
zero:
  ret ptr @.tsp_json_zero_str
nonzero:
  %neg = fcmp olt double %d, 0.0
  %negi = zext i1 %neg to i64
  store i64 %negi, ptr %negflag
  %abs = call double @fabs(double %d)
  %ab = bitcast double %abs to i64
  %buf = call ptr @tsp_alloc(i64 64)
  store i64 1, ptr %ip
  br label %prec_loop
prec_loop:
  %pv = load i64, ptr %ip
  %over = icmp sgt i64 %pv, 17
  br i1 %over, label %prec_done, label %prec_try
prec_try:
  %pv32 = trunc i64 %pv to i32
  %prec = sub i32 %pv32, 1
  %nres = call i32 (ptr, i64, ptr, ...) @snprintf(ptr %buf, i64 64, ptr @.tsp_json_fmt_pe, i32 %prec, double %abs)
  %parsed = call double @strtod(ptr %buf, ptr null)
  %pb = bitcast double %parsed to i64
  %eq = icmp eq i64 %pb, %ab
  br i1 %eq, label %prec_done, label %prec_next
prec_next:
  %pv1 = add i64 %pv, 1
  store i64 %pv1, ptr %ip
  br label %prec_loop
prec_done:
  %c0p = getelementptr inbounds i8, ptr %buf, i64 0
  %c0 = load i8, ptr %c0p
  %d0p = getelementptr inbounds [32 x i8], ptr %digits, i64 0, i64 0
  store i8 %c0, ptr %d0p
  store i64 1, ptr %kslot
  store i64 1, ptr %nslot
  %c1p = getelementptr inbounds i8, ptr %buf, i64 1
  %c1 = load i8, ptr %c1p
  %hasdot = icmp eq i8 %c1, 46
  %startoff0 = select i1 %hasdot, i64 2, i64 1
  store i64 %startoff0, ptr %ip
  br label %scan_loop
scan_loop:
  %si = load i64, ptr %ip
  %scp = getelementptr inbounds i8, ptr %buf, i64 %si
  %sc = load i8, ptr %scp
  %sg = icmp uge i8 %sc, 48
  %sl = icmp ule i8 %sc, 57
  %sdig = and i1 %sg, %sl
  br i1 %sdig, label %scan_digit, label %scan_done
scan_digit:
  %kv = load i64, ptr %kslot
  %dp = getelementptr inbounds [32 x i8], ptr %digits, i64 0, i64 %kv
  store i8 %sc, ptr %dp
  %kv1 = add i64 %kv, 1
  store i64 %kv1, ptr %kslot
  %si1 = add i64 %si, 1
  store i64 %si1, ptr %ip
  br label %scan_loop
scan_done:
  %si2 = load i64, ptr %ip
  %ecp = getelementptr inbounds i8, ptr %buf, i64 %si2
  %ec = load i8, ptr %ecp
  %is_e = icmp eq i8 %ec, 101
  %is_E = icmp eq i8 %ec, 69
  %is_exp = or i1 %is_e, %is_E
  br i1 %is_exp, label %exp_parse, label %strip
exp_parse:
  %ei0 = add i64 %si2, 1
  %ec1p = getelementptr inbounds i8, ptr %buf, i64 %ei0
  %ec1 = load i8, ptr %ec1p
  %isneg_exp = icmp eq i8 %ec1, 45
  %isplus_exp = icmp eq i8 %ec1, 43
  %hasexp_sign = or i1 %isneg_exp, %isplus_exp
  %ei1 = add i64 %ei0, 1
  %ei2 = select i1 %hasexp_sign, i64 %ei1, i64 %ei0
  store i64 %ei2, ptr %ip
  store i64 0, ptr %nslot
  br label %exp_loop
exp_loop:
  %ei = load i64, ptr %ip
  %eip = getelementptr inbounds i8, ptr %buf, i64 %ei
  %eic = load i8, ptr %eip
  %eg = icmp uge i8 %eic, 48
  %el = icmp ule i8 %eic, 57
  %edig = and i1 %eg, %el
  br i1 %edig, label %exp_digit, label %exp_done
exp_digit:
  %nv = load i64, ptr %nslot
  %nv10 = mul i64 %nv, 10
  %edv = zext i8 %eic to i64
  %edv2 = sub i64 %edv, 48
  %nv2 = add i64 %nv10, %edv2
  store i64 %nv2, ptr %nslot
  %ei3 = add i64 %ei, 1
  store i64 %ei3, ptr %ip
  br label %exp_loop
exp_done:
  %nvf = load i64, ptr %nslot
  %nvneg = sub i64 0, %nvf
  %nfinal = select i1 %isneg_exp, i64 %nvneg, i64 %nvf
  %nplus1 = add i64 %nfinal, 1
  store i64 %nplus1, ptr %nslot
  br label %strip
strip:
  %ks = load i64, ptr %kslot
  %kgt1 = icmp sgt i64 %ks, 1
  br i1 %kgt1, label %strip_chk, label %format
strip_chk:
  %ks1 = sub i64 %ks, 1
  %zsp = getelementptr inbounds [32 x i8], ptr %digits, i64 0, i64 %ks1
  %zc = load i8, ptr %zsp
  %iszero_char = icmp eq i8 %zc, 48
  br i1 %iszero_char, label %strip_pop, label %format
strip_pop:
  store i64 %ks1, ptr %kslot
  br label %strip
format:
  %out = call ptr @tsp_alloc(i64 64)
  store i64 0, ptr %outp
  %negv = load i64, ptr %negflag
  %isnegv = icmp ne i64 %negv, 0
  br i1 %isnegv, label %put_sign, label %fmt_case
put_sign:
  %o0 = load i64, ptr %outp
  %sp = getelementptr inbounds i8, ptr %out, i64 %o0
  store i8 45, ptr %sp
  %o1 = add i64 %o0, 1
  store i64 %o1, ptr %outp
  br label %fmt_case
fmt_case:
  %kk = load i64, ptr %kslot
  %nn = load i64, ptr %nslot
  %a1 = icmp sle i64 %kk, %nn
  %a2 = icmp sle i64 %nn, 21
  %caseA = and i1 %a1, %a2
  br i1 %caseA, label %case_a, label %check_b
case_a:
  store i64 0, ptr %ip
  br label %ca_loop
ca_loop:
  %ai = load i64, ptr %ip
  %amore = icmp slt i64 %ai, %kk
  br i1 %amore, label %ca_copy, label %ca_zeros
ca_copy:
  %adp = getelementptr inbounds [32 x i8], ptr %digits, i64 0, i64 %ai
  %adc = load i8, ptr %adp
  %ao = load i64, ptr %outp
  %aop = getelementptr inbounds i8, ptr %out, i64 %ao
  store i8 %adc, ptr %aop
  %ao1 = add i64 %ao, 1
  store i64 %ao1, ptr %outp
  %ai1 = add i64 %ai, 1
  store i64 %ai1, ptr %ip
  br label %ca_loop
ca_zeros:
  %az = sub i64 %nn, %kk
  store i64 0, ptr %ip
  br label %caz_loop
caz_loop:
  %zi = load i64, ptr %ip
  %zmore = icmp slt i64 %zi, %az
  br i1 %zmore, label %caz_put, label %finish
caz_put:
  %zo = load i64, ptr %outp
  %zop = getelementptr inbounds i8, ptr %out, i64 %zo
  store i8 48, ptr %zop
  %zo1 = add i64 %zo, 1
  store i64 %zo1, ptr %outp
  %zi1 = add i64 %zi, 1
  store i64 %zi1, ptr %ip
  br label %caz_loop
check_b:
  %b1 = icmp sgt i64 %nn, 0
  %b2 = icmp sle i64 %nn, 21
  %caseB = and i1 %b1, %b2
  br i1 %caseB, label %case_b, label %check_c
case_b:
  store i64 0, ptr %ip
  br label %cb_loop1
cb_loop1:
  %bi = load i64, ptr %ip
  %bmore = icmp slt i64 %bi, %nn
  br i1 %bmore, label %cb_put, label %cb_dot
cb_put:
  %bdp = getelementptr inbounds [32 x i8], ptr %digits, i64 0, i64 %bi
  %bdc = load i8, ptr %bdp
  %bo = load i64, ptr %outp
  %bop = getelementptr inbounds i8, ptr %out, i64 %bo
  store i8 %bdc, ptr %bop
  %bo1 = add i64 %bo, 1
  store i64 %bo1, ptr %outp
  %bi1 = add i64 %bi, 1
  store i64 %bi1, ptr %ip
  br label %cb_loop1
cb_dot:
  %bdo = load i64, ptr %outp
  %bdop = getelementptr inbounds i8, ptr %out, i64 %bdo
  store i8 46, ptr %bdop
  %bdo1 = add i64 %bdo, 1
  store i64 %bdo1, ptr %outp
  store i64 %nn, ptr %ip
  br label %cb_loop2
cb_loop2:
  %ci = load i64, ptr %ip
  %cmore = icmp slt i64 %ci, %kk
  br i1 %cmore, label %cb_put2, label %finish
cb_put2:
  %cdp = getelementptr inbounds [32 x i8], ptr %digits, i64 0, i64 %ci
  %cdc = load i8, ptr %cdp
  %co = load i64, ptr %outp
  %cop = getelementptr inbounds i8, ptr %out, i64 %co
  store i8 %cdc, ptr %cop
  %co1 = add i64 %co, 1
  store i64 %co1, ptr %outp
  %ci1 = add i64 %ci, 1
  store i64 %ci1, ptr %ip
  br label %cb_loop2
check_c:
  %cc1 = icmp sgt i64 %nn, -6
  %cc2 = icmp sle i64 %nn, 0
  %caseC = and i1 %cc1, %cc2
  br i1 %caseC, label %case_c, label %case_d
case_c:
  %co0 = load i64, ptr %outp
  %cop0 = getelementptr inbounds i8, ptr %out, i64 %co0
  store i8 48, ptr %cop0
  %co1b = add i64 %co0, 1
  store i64 %co1b, ptr %outp
  %co2p = getelementptr inbounds i8, ptr %out, i64 %co1b
  store i8 46, ptr %co2p
  %co2 = add i64 %co1b, 1
  store i64 %co2, ptr %outp
  %zcount = sub i64 0, %nn
  store i64 0, ptr %ip
  br label %cc_zeros
cc_zeros:
  %czi = load i64, ptr %ip
  %czmore = icmp slt i64 %czi, %zcount
  br i1 %czmore, label %cc_zero_put, label %cc_digits
cc_zero_put:
  %czo = load i64, ptr %outp
  %czop = getelementptr inbounds i8, ptr %out, i64 %czo
  store i8 48, ptr %czop
  %czo1 = add i64 %czo, 1
  store i64 %czo1, ptr %outp
  %czi1 = add i64 %czi, 1
  store i64 %czi1, ptr %ip
  br label %cc_zeros
cc_digits:
  store i64 0, ptr %ip
  br label %cc_dloop
cc_dloop:
  %cdi = load i64, ptr %ip
  %cdmore = icmp slt i64 %cdi, %kk
  br i1 %cdmore, label %cc_dput, label %finish
cc_dput:
  %cddp = getelementptr inbounds [32 x i8], ptr %digits, i64 0, i64 %cdi
  %cddc = load i8, ptr %cddp
  %cddo = load i64, ptr %outp
  %cddop = getelementptr inbounds i8, ptr %out, i64 %cddo
  store i8 %cddc, ptr %cddop
  %cddo1 = add i64 %cddo, 1
  store i64 %cddo1, ptr %outp
  %cddi1 = add i64 %cdi, 1
  store i64 %cddi1, ptr %ip
  br label %cc_dloop
case_d:
  %d0dp = getelementptr inbounds [32 x i8], ptr %digits, i64 0, i64 0
  %d0dc = load i8, ptr %d0dp
  %d0o = load i64, ptr %outp
  %d0op = getelementptr inbounds i8, ptr %out, i64 %d0o
  store i8 %d0dc, ptr %d0op
  %d0o1 = add i64 %d0o, 1
  store i64 %d0o1, ptr %outp
  %more1 = icmp sgt i64 %kk, 1
  br i1 %more1, label %cd_dot, label %cd_exp
cd_dot:
  %ddo = load i64, ptr %outp
  %ddop = getelementptr inbounds i8, ptr %out, i64 %ddo
  store i8 46, ptr %ddop
  %ddo1 = add i64 %ddo, 1
  store i64 %ddo1, ptr %outp
  store i64 1, ptr %ip
  br label %cd_dloop
cd_dloop:
  %ddi = load i64, ptr %ip
  %ddmore = icmp slt i64 %ddi, %kk
  br i1 %ddmore, label %cd_dput, label %cd_exp
cd_dput:
  %ddp = getelementptr inbounds [32 x i8], ptr %digits, i64 0, i64 %ddi
  %ddc = load i8, ptr %ddp
  %ddoo = load i64, ptr %outp
  %ddoop = getelementptr inbounds i8, ptr %out, i64 %ddoo
  store i8 %ddc, ptr %ddoop
  %ddoo1 = add i64 %ddoo, 1
  store i64 %ddoo1, ptr %outp
  %ddi1 = add i64 %ddi, 1
  store i64 %ddi1, ptr %ip
  br label %cd_dloop
cd_exp:
  %eo = load i64, ptr %outp
  %eop = getelementptr inbounds i8, ptr %out, i64 %eo
  store i8 101, ptr %eop
  %eo1 = add i64 %eo, 1
  store i64 %eo1, ptr %outp
  %expv = sub i64 %nn, 1
  %isneg_exp2 = icmp slt i64 %expv, 0
  %abs_exp = sub i64 0, %expv
  %exp_final = select i1 %isneg_exp2, i64 %abs_exp, i64 %expv
  %sign_char = select i1 %isneg_exp2, i8 45, i8 43
  %so = load i64, ptr %outp
  %sop = getelementptr inbounds i8, ptr %out, i64 %so
  store i8 %sign_char, ptr %sop
  %so1 = add i64 %so, 1
  store i64 %so1, ptr %outp
  %estr = call ptr @tsp_int_to_string_heap(i64 %exp_final)
  %elen = call i64 @strlen(ptr %estr)
  store i64 0, ptr %ip
  br label %cd_eloop
cd_eloop:
  %eli = load i64, ptr %ip
  %elmore = icmp slt i64 %eli, %elen
  br i1 %elmore, label %cd_eput, label %finish
cd_eput:
  %elp = getelementptr inbounds i8, ptr %estr, i64 %eli
  %elc = load i8, ptr %elp
  %elo = load i64, ptr %outp
  %elop = getelementptr inbounds i8, ptr %out, i64 %elo
  store i8 %elc, ptr %elop
  %elo1 = add i64 %elo, 1
  store i64 %elo1, ptr %outp
  %eli1 = add i64 %eli, 1
  store i64 %eli1, ptr %ip
  br label %cd_eloop
finish:
  %fo = load i64, ptr %outp
  %fop = getelementptr inbounds i8, ptr %out, i64 %fo
  store i8 0, ptr %fop
  ret ptr %out
}

; ----- Output buffer helpers -----

define internal void @tsp_json_out_reserve(ptr %out, i64 %extra) {
entry:
  %lenp = getelementptr inbounds i64, ptr %out, i64 1
  %capp = getelementptr inbounds i64, ptr %out, i64 2
  %len = load i64, ptr %lenp
  %need = add i64 %len, %extra
  %need1 = add i64 %need, 1
  %cap = load i64, ptr %capp
  %ok = icmp sle i64 %need1, %cap
  br i1 %ok, label %done, label %grow
grow:
  %cap2 = mul i64 %cap, 2
  %big = icmp slt i64 %cap2, %need1
  %newcap0 = select i1 %big, i64 %need1, i64 %cap2
  %newcap = add i64 %newcap0, 16
  %bw = load i64, ptr %out
  %bp = inttoptr i64 %bw to ptr
  %np = call ptr @tsp_realloc(ptr %bp, i64 %newcap)
  %npw = ptrtoint ptr %np to i64
  store i64 %npw, ptr %out
  store i64 %newcap, ptr %capp
  br label %done
done:
  ret void
}

define internal void @tsp_json_out_byte(ptr %out, i8 %b) {
entry:
  call void @tsp_json_out_reserve(ptr %out, i64 1)
  %bw = load i64, ptr %out
  %lenp = getelementptr inbounds i64, ptr %out, i64 1
  %len = load i64, ptr %lenp
  %buf = inttoptr i64 %bw to ptr
  %p = getelementptr inbounds i8, ptr %buf, i64 %len
  store i8 %b, ptr %p
  %len1 = add i64 %len, 1
  store i64 %len1, ptr %lenp
  ret void
}

define internal void @tsp_json_out_bytes(ptr %out, ptr %src, i64 %n) {
entry:
  %pos = icmp sle i64 %n, 0
  br i1 %pos, label %done, label %copy
copy:
  call void @tsp_json_out_reserve(ptr %out, i64 %n)
  %bw = load i64, ptr %out
  %lenp = getelementptr inbounds i64, ptr %out, i64 1
  %len = load i64, ptr %lenp
  %buf = inttoptr i64 %bw to ptr
  %dst = getelementptr inbounds i8, ptr %buf, i64 %len
  call void @llvm.memcpy.p0.p0.i64(ptr %dst, ptr %src, i64 %n, i1 false)
  %len1 = add i64 %len, %n
  store i64 %len1, ptr %lenp
  br label %done
done:
  ret void
}

define internal void @tsp_json_out_cstr(ptr %out, ptr %s) {
entry:
  %n = call i64 @strlen(ptr %s)
  call void @tsp_json_out_bytes(ptr %out, ptr %s, i64 %n)
  ret void
}

define internal void @tsp_json_out_spaces(ptr %out, i64 %n) {
entry:
  %pos = icmp sle i64 %n, 0
  br i1 %pos, label %done, label %fill
fill:
  call void @tsp_json_out_reserve(ptr %out, i64 %n)
  %bw = load i64, ptr %out
  %lenp = getelementptr inbounds i64, ptr %out, i64 1
  %len = load i64, ptr %lenp
  %buf = inttoptr i64 %bw to ptr
  %dst = getelementptr inbounds i8, ptr %buf, i64 %len
  call void @llvm.memset.p0.i64(ptr %dst, i8 32, i64 %n, i1 false)
  %len1 = add i64 %len, %n
  store i64 %len1, ptr %lenp
  br label %done
done:
  ret void
}

define internal void @tsp_json_escape(ptr %out, ptr %s) {
entry:
  %ip = alloca i64
  %isn = icmp eq ptr %s, null
  %safe = select i1 %isn, ptr @.tsp_empty_str, ptr %s
  %len = call i64 @strlen(ptr %safe)
  call void @tsp_json_out_byte(ptr %out, i8 34)
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %body, label %finish
body:
  %p = getelementptr inbounds i8, ptr %safe, i64 %i
  %c = load i8, ptr %p
  switch i8 %c, label %check_ctrl [
    i8 34, label %esc_quote
    i8 92, label %esc_bs
    i8 8, label %esc_b
    i8 12, label %esc_f
    i8 10, label %esc_n
    i8 13, label %esc_r
    i8 9, label %esc_t
  ]
esc_quote:
  call void @tsp_json_out_byte(ptr %out, i8 92)
  call void @tsp_json_out_byte(ptr %out, i8 34)
  br label %next
esc_bs:
  call void @tsp_json_out_byte(ptr %out, i8 92)
  call void @tsp_json_out_byte(ptr %out, i8 92)
  br label %next
esc_b:
  call void @tsp_json_out_byte(ptr %out, i8 92)
  call void @tsp_json_out_byte(ptr %out, i8 98)
  br label %next
esc_f:
  call void @tsp_json_out_byte(ptr %out, i8 92)
  call void @tsp_json_out_byte(ptr %out, i8 102)
  br label %next
esc_n:
  call void @tsp_json_out_byte(ptr %out, i8 92)
  call void @tsp_json_out_byte(ptr %out, i8 110)
  br label %next
esc_r:
  call void @tsp_json_out_byte(ptr %out, i8 92)
  call void @tsp_json_out_byte(ptr %out, i8 114)
  br label %next
esc_t:
  call void @tsp_json_out_byte(ptr %out, i8 92)
  call void @tsp_json_out_byte(ptr %out, i8 116)
  br label %next
check_ctrl:
  %lt = icmp ult i8 %c, 32
  br i1 %lt, label %esc_u, label %plain
esc_u:
  call void @tsp_json_out_byte(ptr %out, i8 92)
  call void @tsp_json_out_byte(ptr %out, i8 117)
  call void @tsp_json_out_byte(ptr %out, i8 48)
  call void @tsp_json_out_byte(ptr %out, i8 48)
  %hi0 = lshr i8 %c, 4
  %hi = call i8 @tsp_json_hex_digit(i8 %hi0)
  call void @tsp_json_out_byte(ptr %out, i8 %hi)
  %lo0 = and i8 %c, 15
  %lo = call i8 @tsp_json_hex_digit(i8 %lo0)
  call void @tsp_json_out_byte(ptr %out, i8 %lo)
  br label %next
plain:
  call void @tsp_json_out_byte(ptr %out, i8 %c)
  br label %next
next:
  %i1 = add i64 %i, 1
  store i64 %i1, ptr %ip
  br label %loop
finish:
  call void @tsp_json_out_byte(ptr %out, i8 34)
  ret void
}

; ----- Serialization recursion-stack helpers -----

define internal i64 @tsp_json_stack_contains(ptr %ctx, i64 %w) {
entry:
  %ip = alloca i64
  %cntp = getelementptr inbounds i64, ptr %ctx, i64 1
  %cnt = load i64, ptr %cntp
  %swp = getelementptr inbounds i64, ptr %ctx, i64 3
  %sw = load i64, ptr %swp
  %stack = inttoptr i64 %sw to ptr
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %cnt
  br i1 %more, label %body, label %no
body:
  %slot = getelementptr inbounds i64, ptr %stack, i64 %i
  %v = load i64, ptr %slot
  %eq = icmp eq i64 %v, %w
  br i1 %eq, label %yes, label %next
next:
  %i1 = add i64 %i, 1
  store i64 %i1, ptr %ip
  br label %loop
yes:
  ret i64 1
no:
  ret i64 0
}

define internal void @tsp_json_stack_push(ptr %ctx, i64 %w) {
entry:
  %cntp = getelementptr inbounds i64, ptr %ctx, i64 1
  %capp = getelementptr inbounds i64, ptr %ctx, i64 2
  %swp = getelementptr inbounds i64, ptr %ctx, i64 3
  %cnt = load i64, ptr %cntp
  %cap = load i64, ptr %capp
  %need = icmp sge i64 %cnt, %cap
  br i1 %need, label %grow, label %store
grow:
  %newcap = mul i64 %cap, 2
  %sw = load i64, ptr %swp
  %sp = inttoptr i64 %sw to ptr
  %bytes = mul i64 %newcap, 8
  %np = call ptr @tsp_realloc(ptr %sp, i64 %bytes)
  %npw = ptrtoint ptr %np to i64
  store i64 %npw, ptr %swp
  store i64 %newcap, ptr %capp
  br label %store
store:
  %sw2 = load i64, ptr %swp
  %sp2 = inttoptr i64 %sw2 to ptr
  %slot = getelementptr inbounds i64, ptr %sp2, i64 %cnt
  store i64 %w, ptr %slot
  %cnt1 = add i64 %cnt, 1
  store i64 %cnt1, ptr %cntp
  ret void
}

define internal void @tsp_json_stack_pop(ptr %ctx) {
entry:
  %cntp = getelementptr inbounds i64, ptr %ctx, i64 1
  %cnt = load i64, ptr %cntp
  %cnt1 = sub i64 %cnt, 1
  store i64 %cnt1, ptr %cntp
  ret void
}

; ----- Serialize a JsonValue word into the output builder -----

define internal void @tsp_json_str_value(ptr %ctx, ptr %out, i64 %value_word, i64 %depth) {
entry:
  %ip = alloca i64
  %isnull = icmp eq i64 %value_word, 0
  br i1 %isnull, label %err_expected, label %dispatch
err_expected:
  %e1p = getelementptr inbounds i64, ptr %ctx, i64 4
  store i64 1, ptr %e1p
  ret void
dispatch:
  %obj = inttoptr i64 %value_word to ptr
  %tag = load i64, ptr %obj
  %is0 = icmp eq i64 %tag, 0
  br i1 %is0, label %v_null, label %chk1
chk1:
  %is1 = icmp eq i64 %tag, 1
  br i1 %is1, label %v_bool, label %chk2
chk2:
  %is2 = icmp eq i64 %tag, 2
  br i1 %is2, label %v_num, label %chk3
chk3:
  %is3 = icmp eq i64 %tag, 3
  br i1 %is3, label %v_str, label %chk4
chk4:
  %is4 = icmp eq i64 %tag, 4
  br i1 %is4, label %v_arr, label %chk5
chk5:
  %is5 = icmp eq i64 %tag, 5
  br i1 %is5, label %v_obj, label %err_expected
v_null:
  call void @tsp_json_out_cstr(ptr %out, ptr @.tsp_json_null)
  ret void
v_bool:
  %bslot = getelementptr inbounds i64, ptr %obj, i64 1
  %bval = load i64, ptr %bslot
  %btrue = icmp ne i64 %bval, 0
  %bstr = select i1 %btrue, ptr @.tsp_json_true, ptr @.tsp_json_false
  call void @tsp_json_out_cstr(ptr %out, ptr %bstr)
  ret void
v_num:
  %nslot = getelementptr inbounds i64, ptr %obj, i64 1
  %bits = load i64, ptr %nslot
  %exp = lshr i64 %bits, 52
  %exp2 = and i64 %exp, 2047
  %nonfinite = icmp eq i64 %exp2, 2047
  br i1 %nonfinite, label %err_nonfinite, label %num_ok
err_nonfinite:
  %enfp = getelementptr inbounds i64, ptr %ctx, i64 4
  store i64 2, ptr %enfp
  ret void
num_ok:
  %nstr = call ptr @tsp_json_num_to_string(i64 %bits)
  call void @tsp_json_out_cstr(ptr %out, ptr %nstr)
  ret void
v_str:
  %sslot = getelementptr inbounds i64, ptr %obj, i64 1
  %sw = load i64, ptr %sslot
  %snull = icmp eq i64 %sw, 0
  br i1 %snull, label %err_expected, label %str_ok
str_ok:
  %sptr = inttoptr i64 %sw to ptr
  call void @tsp_json_escape(ptr %out, ptr %sptr)
  ret void
v_arr:
  %aslot = getelementptr inbounds i64, ptr %obj, i64 1
  %items_w = load i64, ptr %aslot
  %items_null = icmp eq i64 %items_w, 0
  br i1 %items_null, label %err_expected, label %arr_chk
arr_chk:
  %contains = call i64 @tsp_json_stack_contains(ptr %ctx, i64 %items_w)
  %cyc = icmp ne i64 %contains, 0
  br i1 %cyc, label %err_cyclic, label %arr_go
err_cyclic:
  %ecp = getelementptr inbounds i64, ptr %ctx, i64 4
  store i64 3, ptr %ecp
  ret void
arr_go:
  %arr = inttoptr i64 %items_w to ptr
  %len = load i64, ptr %arr
  %empty = icmp eq i64 %len, 0
  br i1 %empty, label %arr_empty, label %arr_nonempty
arr_empty:
  call void @tsp_json_out_cstr(ptr %out, ptr @.tsp_json_empty_array)
  ret void
arr_nonempty:
  call void @tsp_json_stack_push(ptr %ctx, i64 %items_w)
  call void @tsp_json_out_byte(ptr %out, i8 91)
  %widthp = getelementptr inbounds i64, ptr %ctx, i64 0
  %width = load i64, ptr %widthp
  %pretty = icmp sgt i64 %width, 0
  br i1 %pretty, label %arr_open_pretty, label %arr_items_init
arr_open_pretty:
  call void @tsp_json_out_byte(ptr %out, i8 10)
  %dchild = add i64 %depth, 1
  %ind = mul i64 %width, %dchild
  call void @tsp_json_out_spaces(ptr %out, i64 %ind)
  br label %arr_items_init
arr_items_init:
  store i64 0, ptr %ip
  br label %arr_loop
arr_loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %len
  br i1 %more, label %arr_body, label %arr_close
arr_body:
  %first = icmp eq i64 %i, 0
  br i1 %first, label %arr_item, label %arr_sep
arr_sep:
  call void @tsp_json_out_byte(ptr %out, i8 44)
  br i1 %pretty, label %arr_sep_pretty, label %arr_item
arr_sep_pretty:
  call void @tsp_json_out_byte(ptr %out, i8 10)
  %dchild2 = add i64 %depth, 1
  %ind2 = mul i64 %width, %dchild2
  call void @tsp_json_out_spaces(ptr %out, i64 %ind2)
  br label %arr_item
arr_item:
  %idx = add i64 %i, 1
  %slotp = getelementptr inbounds i64, ptr %arr, i64 %idx
  %item = load i64, ptr %slotp
  %dnext = add i64 %depth, 1
  call void @tsp_json_str_value(ptr %ctx, ptr %out, i64 %item, i64 %dnext)
  %errp = getelementptr inbounds i64, ptr %ctx, i64 4
  %e = load i64, ptr %errp
  %failed = icmp ne i64 %e, 0
  br i1 %failed, label %arr_abort, label %arr_next
arr_abort:
  call void @tsp_json_stack_pop(ptr %ctx)
  ret void
arr_next:
  %i1 = add i64 %i, 1
  store i64 %i1, ptr %ip
  br label %arr_loop
arr_close:
  br i1 %pretty, label %arr_close_pretty, label %arr_close_brack
arr_close_pretty:
  call void @tsp_json_out_byte(ptr %out, i8 10)
  %ind_close = mul i64 %width, %depth
  call void @tsp_json_out_spaces(ptr %out, i64 %ind_close)
  br label %arr_close_brack
arr_close_brack:
  call void @tsp_json_out_byte(ptr %out, i8 93)
  call void @tsp_json_stack_pop(ptr %ctx)
  ret void
v_obj:
  %eslot = getelementptr inbounds i64, ptr %obj, i64 1
  %entries_w = load i64, ptr %eslot
  %entries_null = icmp eq i64 %entries_w, 0
  br i1 %entries_null, label %err_expected, label %obj_chk
obj_chk:
  %contains2 = call i64 @tsp_json_stack_contains(ptr %ctx, i64 %entries_w)
  %cyc2 = icmp ne i64 %contains2, 0
  br i1 %cyc2, label %err_cyclic2, label %obj_go
err_cyclic2:
  %ecp2 = getelementptr inbounds i64, ptr %ctx, i64 4
  store i64 3, ptr %ecp2
  ret void
obj_go:
  %map = inttoptr i64 %entries_w to ptr
  %mlen = load i64, ptr %map
  %mempty = icmp eq i64 %mlen, 0
  br i1 %mempty, label %obj_empty, label %obj_nonempty
obj_empty:
  call void @tsp_json_out_cstr(ptr %out, ptr @.tsp_json_empty_object)
  ret void
obj_nonempty:
  call void @tsp_json_stack_push(ptr %ctx, i64 %entries_w)
  %kwp = getelementptr inbounds i64, ptr %map, i64 2
  %kw = load i64, ptr %kwp
  %keys = inttoptr i64 %kw to ptr
  %vwp = getelementptr inbounds i64, ptr %map, i64 3
  %vw = load i64, ptr %vwp
  %vals = inttoptr i64 %vw to ptr
  %twp = getelementptr inbounds i64, ptr %map, i64 4
  %tw = load i64, ptr %twp
  %kinds = inttoptr i64 %tw to ptr
  call void @tsp_json_out_byte(ptr %out, i8 123)
  %owidthp = getelementptr inbounds i64, ptr %ctx, i64 0
  %owidth = load i64, ptr %owidthp
  %opretty = icmp sgt i64 %owidth, 0
  br i1 %opretty, label %obj_open_pretty, label %obj_items_init
obj_open_pretty:
  call void @tsp_json_out_byte(ptr %out, i8 10)
  %odchild = add i64 %depth, 1
  %oind = mul i64 %owidth, %odchild
  call void @tsp_json_out_spaces(ptr %out, i64 %oind)
  br label %obj_items_init
obj_items_init:
  store i64 0, ptr %ip
  br label %obj_loop
obj_loop:
  %oi = load i64, ptr %ip
  %omore = icmp slt i64 %oi, %mlen
  br i1 %omore, label %obj_body, label %obj_close
obj_body:
  %ofirst = icmp eq i64 %oi, 0
  br i1 %ofirst, label %obj_key, label %obj_sep
obj_sep:
  call void @tsp_json_out_byte(ptr %out, i8 44)
  br i1 %opretty, label %obj_sep_pretty, label %obj_key
obj_sep_pretty:
  call void @tsp_json_out_byte(ptr %out, i8 10)
  %odchild2 = add i64 %depth, 1
  %oind2 = mul i64 %owidth, %odchild2
  call void @tsp_json_out_spaces(ptr %out, i64 %oind2)
  br label %obj_key
obj_key:
  %kindp = getelementptr inbounds i64, ptr %kinds, i64 %oi
  %kind = load i64, ptr %kindp
  %isstr = icmp eq i64 %kind, 2
  br i1 %isstr, label %obj_key_ok, label %err_key
err_key:
  %ekp = getelementptr inbounds i64, ptr %ctx, i64 4
  store i64 4, ptr %ekp
  call void @tsp_json_stack_pop(ptr %ctx)
  ret void
obj_key_ok:
  %kp = getelementptr inbounds i64, ptr %keys, i64 %oi
  %kword = load i64, ptr %kp
  %kptr = inttoptr i64 %kword to ptr
  call void @tsp_json_escape(ptr %out, ptr %kptr)
  br i1 %opretty, label %obj_colon_pretty, label %obj_colon
obj_colon_pretty:
  call void @tsp_json_out_byte(ptr %out, i8 58)
  call void @tsp_json_out_byte(ptr %out, i8 32)
  br label %obj_val
obj_colon:
  call void @tsp_json_out_byte(ptr %out, i8 58)
  br label %obj_val
obj_val:
  %vp = getelementptr inbounds i64, ptr %vals, i64 %oi
  %vword = load i64, ptr %vp
  %odnext = add i64 %depth, 1
  call void @tsp_json_str_value(ptr %ctx, ptr %out, i64 %vword, i64 %odnext)
  %oerrp = getelementptr inbounds i64, ptr %ctx, i64 4
  %oe = load i64, ptr %oerrp
  %ofailed = icmp ne i64 %oe, 0
  br i1 %ofailed, label %obj_abort, label %obj_next
obj_abort:
  call void @tsp_json_stack_pop(ptr %ctx)
  ret void
obj_next:
  %oi1 = add i64 %oi, 1
  store i64 %oi1, ptr %ip
  br label %obj_loop
obj_close:
  br i1 %opretty, label %obj_close_pretty, label %obj_close_brace
obj_close_pretty:
  call void @tsp_json_out_byte(ptr %out, i8 10)
  %oind_close = mul i64 %owidth, %depth
  call void @tsp_json_out_spaces(ptr %out, i64 %oind_close)
  br label %obj_close_brace
obj_close_brace:
  call void @tsp_json_out_byte(ptr %out, i8 125)
  call void @tsp_json_stack_pop(ptr %ctx)
  ret void
}

define internal i64 @tsp_json_stringify(i64 %value_word, i64 %indent_word) {
entry:
  %ctx = call ptr @tsp_alloc(i64 48)
  %pos = icmp sgt i64 %indent_word, 0
  %width = select i1 %pos, i64 %indent_word, i64 0
  store i64 %width, ptr %ctx
  %cntp = getelementptr inbounds i64, ptr %ctx, i64 1
  store i64 0, ptr %cntp
  %capp = getelementptr inbounds i64, ptr %ctx, i64 2
  store i64 8, ptr %capp
  %swp = getelementptr inbounds i64, ptr %ctx, i64 3
  %stack = call ptr @tsp_alloc(i64 64)
  %sw = ptrtoint ptr %stack to i64
  store i64 %sw, ptr %swp
  %errp = getelementptr inbounds i64, ptr %ctx, i64 4
  store i64 0, ptr %errp
  %out = call ptr @tsp_alloc(i64 24)
  %buf = call ptr @tsp_alloc(i64 64)
  %bw = ptrtoint ptr %buf to i64
  store i64 %bw, ptr %out
  %lenp = getelementptr inbounds i64, ptr %out, i64 1
  store i64 0, ptr %lenp
  %ocap = getelementptr inbounds i64, ptr %out, i64 2
  store i64 64, ptr %ocap
  call void @tsp_json_str_value(ptr %ctx, ptr %out, i64 %value_word, i64 0)
  %e = load i64, ptr %errp
  %failed = icmp ne i64 %e, 0
  br i1 %failed, label %reject, label %resolve
reject:
  %is1 = icmp eq i64 %e, 1
  br i1 %is1, label %rej1, label %rejchk2
rej1:
  %r1 = call i64 @tsp_json_reject_msg(ptr @.tsp_json_err_expected)
  ret i64 %r1
rejchk2:
  %is2 = icmp eq i64 %e, 2
  br i1 %is2, label %rej2, label %rejchk3
rej2:
  %r2 = call i64 @tsp_json_reject_msg(ptr @.tsp_json_err_nonfinite)
  ret i64 %r2
rejchk3:
  %is3 = icmp eq i64 %e, 3
  br i1 %is3, label %rej3, label %rejchk4
rej3:
  %r3 = call i64 @tsp_json_reject_msg(ptr @.tsp_json_err_cyclic)
  ret i64 %r3
rejchk4:
  %is4 = icmp eq i64 %e, 4
  br i1 %is4, label %rej4, label %rej1
rej4:
  %r4 = call i64 @tsp_json_reject_msg(ptr @.tsp_json_err_key)
  ret i64 %r4
resolve:
  %bw2 = load i64, ptr %out
  %len2 = load i64, ptr %lenp
  %bp = inttoptr i64 %bw2 to ptr
  %endp = getelementptr inbounds i8, ptr %bp, i64 %len2
  store i8 0, ptr %endp
  %word = ptrtoint ptr %bp to i64
  %pr = call i64 @tsp_promise_resolve(i64 %word)
  ret i64 %pr
}

; ----- JSON parser -----

define internal void @tsp_json_p_skip_ws(ptr %st) {
entry:
  br label %loop
loop:
  %cw = load i64, ptr %st
  %cp = inttoptr i64 %cw to ptr
  %c = load i8, ptr %cp
  %sp = icmp eq i8 %c, 32
  %nl = icmp eq i8 %c, 10
  %cr = icmp eq i8 %c, 13
  %tab = icmp eq i8 %c, 9
  %a = or i1 %sp, %nl
  %b = or i1 %cr, %tab
  %ws = or i1 %a, %b
  br i1 %ws, label %adv, label %done
adv:
  %nw = add i64 %cw, 1
  store i64 %nw, ptr %st
  br label %loop
done:
  ret void
}

define internal i64 @tsp_json_p_match_lit(ptr %st, ptr %lit, i64 %n) {
entry:
  %ip = alloca i64
  %cw = load i64, ptr %st
  %cp = inttoptr i64 %cw to ptr
  store i64 0, ptr %ip
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, %n
  br i1 %more, label %body, label %ok
body:
  %lp = getelementptr inbounds i8, ptr %lit, i64 %i
  %lc = load i8, ptr %lp
  %sp = getelementptr inbounds i8, ptr %cp, i64 %i
  %sc = load i8, ptr %sp
  %eq = icmp eq i8 %lc, %sc
  br i1 %eq, label %next, label %no
next:
  %i1 = add i64 %i, 1
  store i64 %i1, ptr %ip
  br label %loop
ok:
  %nw = add i64 %cw, %n
  store i64 %nw, ptr %st
  ret i64 1
no:
  ret i64 0
}

define internal i64 @tsp_json_p_hex4(ptr %st) {
entry:
  %ip = alloca i64
  %valp = alloca i64
  store i64 0, ptr %ip
  store i64 0, ptr %valp
  br label %loop
loop:
  %i = load i64, ptr %ip
  %more = icmp slt i64 %i, 4
  br i1 %more, label %body, label %ok
body:
  %cur = load i64, ptr %st
  %cp = inttoptr i64 %cur to ptr
  %c = load i8, ptr %cp
  %v = call i64 @tsp_json_hex_val(i8 %c)
  %bad = icmp slt i64 %v, 0
  br i1 %bad, label %fail, label %next
next:
  %acc = load i64, ptr %valp
  %acc4 = shl i64 %acc, 4
  %acc2 = or i64 %acc4, %v
  store i64 %acc2, ptr %valp
  %cur1 = add i64 %cur, 1
  store i64 %cur1, ptr %st
  %i1 = add i64 %i, 1
  store i64 %i1, ptr %ip
  br label %loop
ok:
  %r = load i64, ptr %valp
  ret i64 %r
fail:
  ret i64 -1
}

define internal i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 %b) {
entry:
  %len = load i64, ptr %lenp
  %cap = load i64, ptr %capp
  %len2 = add i64 %len, 2
  %need = icmp sge i64 %len2, %cap
  br i1 %need, label %grow, label %store
grow:
  %cap2 = mul i64 %cap, 2
  %buf = load ptr, ptr %outp
  %np = call ptr @tsp_realloc(ptr %buf, i64 %cap2)
  store ptr %np, ptr %outp
  store i64 %cap2, ptr %capp
  br label %store
store:
  %buf2 = load ptr, ptr %outp
  %p = getelementptr inbounds i8, ptr %buf2, i64 %len
  store i8 %b, ptr %p
  %len1 = add i64 %len, 1
  store i64 %len1, ptr %lenp
  ret i64 0
}

define internal ptr @tsp_json_p_string(ptr %st) {
entry:
  %outp = alloca ptr
  %lenp = alloca i64
  %capp = alloca i64
  %cpv = alloca i64
  %buf0 = call ptr @tsp_alloc(i64 64)
  store ptr %buf0, ptr %outp
  store i64 0, ptr %lenp
  store i64 64, ptr %capp
  %cw0 = load i64, ptr %st
  %cw1 = add i64 %cw0, 1
  store i64 %cw1, ptr %st
  br label %loop
loop:
  %cur = load i64, ptr %st
  %cp0 = inttoptr i64 %cur to ptr
  %c = load i8, ptr %cp0
  %is_end = icmp eq i8 %c, 0
  br i1 %is_end, label %fail, label %chk_quote
chk_quote:
  %is_q = icmp eq i8 %c, 34
  br i1 %is_q, label %finish, label %chk_esc
chk_esc:
  %is_esc = icmp eq i8 %c, 92
  br i1 %is_esc, label %escape, label %chk_ctrl
chk_ctrl:
  %is_ctrl = icmp ult i8 %c, 32
  br i1 %is_ctrl, label %fail, label %plain
plain:
  %r0 = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 %c)
  %cur1 = add i64 %cur, 1
  store i64 %cur1, ptr %st
  br label %loop
escape:
  %cur2 = add i64 %cur, 1
  %ep = inttoptr i64 %cur2 to ptr
  %e = load i8, ptr %ep
  switch i8 %e, label %fail [
    i8 34, label %esc_q
    i8 92, label %esc_bs
    i8 47, label %esc_sl
    i8 98, label %esc_b
    i8 102, label %esc_f
    i8 110, label %esc_n
    i8 114, label %esc_r
    i8 116, label %esc_t
    i8 117, label %esc_u
  ]
esc_q:
  %rq = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 34)
  %cq = add i64 %cur2, 1
  store i64 %cq, ptr %st
  br label %loop
esc_bs:
  %rbs = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 92)
  %cbs = add i64 %cur2, 1
  store i64 %cbs, ptr %st
  br label %loop
esc_sl:
  %rsl = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 47)
  %csl = add i64 %cur2, 1
  store i64 %csl, ptr %st
  br label %loop
esc_b:
  %rb = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 8)
  %cb = add i64 %cur2, 1
  store i64 %cb, ptr %st
  br label %loop
esc_f:
  %rf = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 12)
  %cf = add i64 %cur2, 1
  store i64 %cf, ptr %st
  br label %loop
esc_n:
  %rn = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 10)
  %cn = add i64 %cur2, 1
  store i64 %cn, ptr %st
  br label %loop
esc_r:
  %rr = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 13)
  %cr = add i64 %cur2, 1
  store i64 %cr, ptr %st
  br label %loop
esc_t:
  %rt = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 9)
  %ct = add i64 %cur2, 1
  store i64 %ct, ptr %st
  br label %loop
esc_u:
  %hcur = add i64 %cur2, 1
  store i64 %hcur, ptr %st
  %u1 = call i64 @tsp_json_p_hex4(ptr %st)
  %bad1 = icmp slt i64 %u1, 0
  br i1 %bad1, label %fail, label %chk_surr
chk_surr:
  %hi0 = icmp sge i64 %u1, 55296
  %hi1 = icmp sle i64 %u1, 56319
  %is_high = and i1 %hi0, %hi1
  br i1 %is_high, label %high, label %chk_low
chk_low:
  %lo0 = icmp sge i64 %u1, 56320
  %lo1 = icmp sle i64 %u1, 57343
  %is_low = and i1 %lo0, %lo1
  br i1 %is_low, label %fail, label %emit_cp
high:
  %hc = load i64, ptr %st
  %hcp = inttoptr i64 %hc to ptr
  %hb0 = load i8, ptr %hcp
  %isbs = icmp eq i8 %hb0, 92
  br i1 %isbs, label %high2, label %fail
high2:
  %hc1 = add i64 %hc, 1
  %hcp1 = inttoptr i64 %hc1 to ptr
  %hb1 = load i8, ptr %hcp1
  %isu = icmp eq i8 %hb1, 117
  br i1 %isu, label %high3, label %fail
high3:
  %hc2 = add i64 %hc1, 1
  store i64 %hc2, ptr %st
  %u2 = call i64 @tsp_json_p_hex4(ptr %st)
  %bad2 = icmp slt i64 %u2, 0
  br i1 %bad2, label %fail, label %high4
high4:
  %l0 = icmp sge i64 %u2, 56320
  %l1 = icmp sle i64 %u2, 57343
  %is_low2 = and i1 %l0, %l1
  br i1 %is_low2, label %combine, label %fail
combine:
  %a = sub i64 %u1, 55296
  %a10 = shl i64 %a, 10
  %b = sub i64 %u2, 56320
  %cpv0 = add i64 %a10, %b
  %cpv1 = add i64 %cpv0, 65536
  store i64 %cpv1, ptr %cpv
  br label %encode
emit_cp:
  store i64 %u1, ptr %cpv
  br label %encode
encode:
  %cp = load i64, ptr %cpv
  %lt80 = icmp ult i64 %cp, 128
  br i1 %lt80, label %enc1, label %enc_chk2
enc1:
  %eb1 = trunc i64 %cp to i8
  %er1 = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 %eb1)
  br label %loop
enc_chk2:
  %lt800 = icmp ult i64 %cp, 2048
  br i1 %lt800, label %enc2, label %enc_chk3
enc2:
  %v1 = lshr i64 %cp, 6
  %b1i = or i64 %v1, 192
  %b1 = trunc i64 %b1i to i8
  %v2 = and i64 %cp, 63
  %b2i = or i64 %v2, 128
  %b2 = trunc i64 %b2i to i8
  %er2 = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 %b1)
  %er3 = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 %b2)
  br label %loop
enc_chk3:
  %lt10000 = icmp ult i64 %cp, 65536
  br i1 %lt10000, label %enc3, label %enc4
enc3:
  %v3a = lshr i64 %cp, 12
  %b3a = or i64 %v3a, 224
  %b3 = trunc i64 %b3a to i8
  %v3b = lshr i64 %cp, 6
  %v3b2 = and i64 %v3b, 63
  %b3b = or i64 %v3b2, 128
  %b3bt = trunc i64 %b3b to i8
  %v3c = and i64 %cp, 63
  %b3c = or i64 %v3c, 128
  %b3ct = trunc i64 %b3c to i8
  %er4 = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 %b3)
  %er5 = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 %b3bt)
  %er6 = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 %b3ct)
  br label %loop
enc4:
  %v4a = lshr i64 %cp, 18
  %b4a = or i64 %v4a, 240
  %b4 = trunc i64 %b4a to i8
  %v4b = lshr i64 %cp, 12
  %v4b2 = and i64 %v4b, 63
  %b4b = or i64 %v4b2, 128
  %b4bt = trunc i64 %b4b to i8
  %v4c = lshr i64 %cp, 6
  %v4c2 = and i64 %v4c, 63
  %b4c = or i64 %v4c2, 128
  %b4ct = trunc i64 %b4c to i8
  %v4d = and i64 %cp, 63
  %b4d = or i64 %v4d, 128
  %b4dt = trunc i64 %b4d to i8
  %er7 = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 %b4)
  %er8 = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 %b4bt)
  %er9 = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 %b4ct)
  %er10 = call i64 @tsp_json_p_append(ptr %outp, ptr %lenp, ptr %capp, i8 %b4dt)
  br label %loop
finish:
  %fc = load i64, ptr %st
  %fc1 = add i64 %fc, 1
  store i64 %fc1, ptr %st
  %flen = load i64, ptr %lenp
  %fbuf = load ptr, ptr %outp
  %fend = getelementptr inbounds i8, ptr %fbuf, i64 %flen
  store i8 0, ptr %fend
  ret ptr %fbuf
fail:
  %epf = getelementptr inbounds i64, ptr %st, i64 1
  store i64 1, ptr %epf
  ret ptr null
}

define internal i64 @tsp_json_p_number(ptr %st) {
entry:
  %startp = alloca i64
  %cur0 = load i64, ptr %st
  store i64 %cur0, ptr %startp
  %cp0 = inttoptr i64 %cur0 to ptr
  %c0 = load i8, ptr %cp0
  %neg = icmp eq i8 %c0, 45
  br i1 %neg, label %after_minus, label %int_start
after_minus:
  %curm = add i64 %cur0, 1
  store i64 %curm, ptr %st
  br label %int_start
int_start:
  %cur1 = load i64, ptr %st
  %cp1 = inttoptr i64 %cur1 to ptr
  %c1 = load i8, ptr %cp1
  %is_zero = icmp eq i8 %c1, 48
  br i1 %is_zero, label %zero_case, label %nonzero_check
zero_case:
  %curz = add i64 %cur1, 1
  store i64 %curz, ptr %st
  %cpz = inttoptr i64 %curz to ptr
  %cz = load i8, ptr %cpz
  %zd0 = icmp uge i8 %cz, 48
  %zd1 = icmp ule i8 %cz, 57
  %zd = and i1 %zd0, %zd1
  br i1 %zd, label %fail, label %frac_check
nonzero_check:
  %nz0 = icmp uge i8 %c1, 49
  %nz1 = icmp ule i8 %c1, 57
  %nz = and i1 %nz0, %nz1
  br i1 %nz, label %int_digits, label %fail
int_digits:
  br label %int_loop
int_loop:
  %ci = load i64, ptr %st
  %cip = inttoptr i64 %ci to ptr
  %cd = load i8, ptr %cip
  %d0 = icmp uge i8 %cd, 48
  %d1 = icmp ule i8 %cd, 57
  %dig = and i1 %d0, %d1
  br i1 %dig, label %int_next, label %frac_check
int_next:
  %ci1 = add i64 %ci, 1
  store i64 %ci1, ptr %st
  br label %int_loop
frac_check:
  %cf = load i64, ptr %st
  %cfp = inttoptr i64 %cf to ptr
  %cfc = load i8, ptr %cfp
  %is_dot = icmp eq i8 %cfc, 46
  br i1 %is_dot, label %frac, label %exp_check
frac:
  %cf1 = add i64 %cf, 1
  store i64 %cf1, ptr %st
  %cfp1 = inttoptr i64 %cf1 to ptr
  %cfd = load i8, ptr %cfp1
  %fd0 = icmp uge i8 %cfd, 48
  %fd1 = icmp ule i8 %cfd, 57
  %fd = and i1 %fd0, %fd1
  br i1 %fd, label %frac_loop, label %fail
frac_loop:
  %cfi = load i64, ptr %st
  %cfip = inttoptr i64 %cfi to ptr
  %cfid = load i8, ptr %cfip
  %fdd0 = icmp uge i8 %cfid, 48
  %fdd1 = icmp ule i8 %cfid, 57
  %fdd = and i1 %fdd0, %fdd1
  br i1 %fdd, label %frac_next, label %exp_check
frac_next:
  %cfi1 = add i64 %cfi, 1
  store i64 %cfi1, ptr %st
  br label %frac_loop
exp_check:
  %ce = load i64, ptr %st
  %cep = inttoptr i64 %ce to ptr
  %cec = load i8, ptr %cep
  %is_e = icmp eq i8 %cec, 101
  %is_E = icmp eq i8 %cec, 69
  %is_exp = or i1 %is_e, %is_E
  br i1 %is_exp, label %exp, label %convert
exp:
  %ce1 = add i64 %ce, 1
  store i64 %ce1, ptr %st
  %cep1 = inttoptr i64 %ce1 to ptr
  %ce1c = load i8, ptr %cep1
  %is_plus = icmp eq i8 %ce1c, 43
  %is_minus = icmp eq i8 %ce1c, 45
  %has_sign = or i1 %is_plus, %is_minus
  br i1 %has_sign, label %exp_sign, label %exp_digits_start
exp_sign:
  %ce2 = add i64 %ce1, 1
  store i64 %ce2, ptr %st
  br label %exp_digits_start
exp_digits_start:
  %ce3 = load i64, ptr %st
  %cep3 = inttoptr i64 %ce3 to ptr
  %ce3c = load i8, ptr %cep3
  %ed0 = icmp uge i8 %ce3c, 48
  %ed1 = icmp ule i8 %ce3c, 57
  %ed = and i1 %ed0, %ed1
  br i1 %ed, label %exp_loop, label %fail
exp_loop:
  %cei = load i64, ptr %st
  %ceip = inttoptr i64 %cei to ptr
  %ceid = load i8, ptr %ceip
  %edd0 = icmp uge i8 %ceid, 48
  %edd1 = icmp ule i8 %ceid, 57
  %edd = and i1 %edd0, %edd1
  br i1 %edd, label %exp_next, label %convert
exp_next:
  %cei1 = add i64 %cei, 1
  store i64 %cei1, ptr %st
  br label %exp_loop
convert:
  %start = load i64, ptr %startp
  %end = load i64, ptr %st
  %n = sub i64 %end, %start
  %n1 = add i64 %n, 1
  %nbuf = call ptr @tsp_alloc(i64 %n1)
  %sp = inttoptr i64 %start to ptr
  call void @llvm.memcpy.p0.p0.i64(ptr %nbuf, ptr %sp, i64 %n, i1 false)
  %nend = getelementptr inbounds i8, ptr %nbuf, i64 %n
  store i8 0, ptr %nend
  %d = call double @strtod(ptr %nbuf, ptr null)
  %bits = bitcast double %d to i64
  ret i64 %bits
fail:
  %epf = getelementptr inbounds i64, ptr %st, i64 1
  store i64 1, ptr %epf
  ret i64 0
}

define internal i64 @tsp_json_p_array(ptr %st) {
entry:
  %arrp = alloca ptr
  %arr0 = call ptr @tsp_array_empty()
  store ptr %arr0, ptr %arrp
  %cur = load i64, ptr %st
  %cur1 = add i64 %cur, 1
  store i64 %cur1, ptr %st
  call void @tsp_json_p_skip_ws(ptr %st)
  %cw = load i64, ptr %st
  %cp = inttoptr i64 %cw to ptr
  %c = load i8, ptr %cp
  %is_close = icmp eq i8 %c, 93
  br i1 %is_close, label %empty, label %loop
empty:
  %cw1 = add i64 %cw, 1
  store i64 %cw1, ptr %st
  %a0 = load ptr, ptr %arrp
  %a0w = ptrtoint ptr %a0 to i64
  ret i64 %a0w
loop:
  %ep = getelementptr inbounds i64, ptr %st, i64 1
  %v = call i64 @tsp_json_p_value(ptr %st)
  %err = load i64, ptr %ep
  %bad = icmp ne i64 %err, 0
  br i1 %bad, label %fail, label %push
push:
  %arr = load ptr, ptr %arrp
  %pushed = call ptr @tsp_array_push(ptr %arr, i64 %v)
  store ptr %pushed, ptr %arrp
  call void @tsp_json_p_skip_ws(ptr %st)
  %cw2 = load i64, ptr %st
  %cp2 = inttoptr i64 %cw2 to ptr
  %c2 = load i8, ptr %cp2
  %is_comma = icmp eq i8 %c2, 44
  br i1 %is_comma, label %comma, label %chk_end
comma:
  %cw3 = add i64 %cw2, 1
  store i64 %cw3, ptr %st
  call void @tsp_json_p_skip_ws(ptr %st)
  br label %loop
chk_end:
  %is_rb = icmp eq i8 %c2, 93
  br i1 %is_rb, label %done, label %fail
done:
  %cw4 = add i64 %cw2, 1
  store i64 %cw4, ptr %st
  %af = load ptr, ptr %arrp
  %afw = ptrtoint ptr %af to i64
  ret i64 %afw
fail:
  store i64 1, ptr %ep
  ret i64 0
}

define internal i64 @tsp_json_p_object(ptr %st) {
entry:
  %mapp = alloca ptr
  %m0 = call ptr @tsp_map_init()
  store ptr %m0, ptr %mapp
  %cur = load i64, ptr %st
  %cur1 = add i64 %cur, 1
  store i64 %cur1, ptr %st
  call void @tsp_json_p_skip_ws(ptr %st)
  %cw = load i64, ptr %st
  %cp = inttoptr i64 %cw to ptr
  %c = load i8, ptr %cp
  %is_close = icmp eq i8 %c, 125
  br i1 %is_close, label %empty, label %loop
empty:
  %cw1 = add i64 %cw, 1
  store i64 %cw1, ptr %st
  %m1 = load ptr, ptr %mapp
  %m1w = ptrtoint ptr %m1 to i64
  ret i64 %m1w
loop:
  %ep = getelementptr inbounds i64, ptr %st, i64 1
  %cw2 = load i64, ptr %st
  %cp2 = inttoptr i64 %cw2 to ptr
  %c2 = load i8, ptr %cp2
  %is_q = icmp eq i8 %c2, 34
  br i1 %is_q, label %key, label %fail
key:
  %k = call ptr @tsp_json_p_string(ptr %st)
  %err1 = load i64, ptr %ep
  %bad1 = icmp ne i64 %err1, 0
  br i1 %bad1, label %fail, label %after_key
after_key:
  call void @tsp_json_p_skip_ws(ptr %st)
  %ck = load i64, ptr %st
  %ckp = inttoptr i64 %ck to ptr
  %ckc = load i8, ptr %ckp
  %is_colon = icmp eq i8 %ckc, 58
  br i1 %is_colon, label %colon, label %fail
colon:
  %ck1 = add i64 %ck, 1
  store i64 %ck1, ptr %st
  %v = call i64 @tsp_json_p_value(ptr %st)
  %err2 = load i64, ptr %ep
  %bad2 = icmp ne i64 %err2, 0
  br i1 %bad2, label %fail, label %store
store:
  %m = load ptr, ptr %mapp
  %kw = ptrtoint ptr %k to i64
  %set = call i64 @tsp_map_set(ptr %m, i64 %kw, i64 %v, i64 2)
  call void @tsp_json_p_skip_ws(ptr %st)
  %ca = load i64, ptr %st
  %cap = inttoptr i64 %ca to ptr
  %cac = load i8, ptr %cap
  %is_comma = icmp eq i8 %cac, 44
  br i1 %is_comma, label %comma, label %chk_end
comma:
  %ca1 = add i64 %ca, 1
  store i64 %ca1, ptr %st
  call void @tsp_json_p_skip_ws(ptr %st)
  br label %loop
chk_end:
  %is_rb = icmp eq i8 %cac, 125
  br i1 %is_rb, label %done, label %fail
done:
  %ca2 = add i64 %ca, 1
  store i64 %ca2, ptr %st
  %mf = load ptr, ptr %mapp
  %mfw = ptrtoint ptr %mf to i64
  ret i64 %mfw
fail:
  store i64 1, ptr %ep
  ret i64 0
}

define internal i64 @tsp_json_p_value(ptr %st) {
entry:
  call void @tsp_json_p_skip_ws(ptr %st)
  %cw = load i64, ptr %st
  %cp = inttoptr i64 %cw to ptr
  %c = load i8, ptr %cp
  %is_n = icmp eq i8 %c, 110
  br i1 %is_n, label %lit_null, label %chk_t
lit_null:
  %okn = call i64 @tsp_json_p_match_lit(ptr %st, ptr @.tsp_json_null, i64 4)
  %oknb = icmp ne i64 %okn, 0
  br i1 %oknb, label %ret_null, label %fail
ret_null:
  %vnull = call i64 @tsp_json_make_value(i64 0, i64 0)
  ret i64 %vnull
chk_t:
  %is_t = icmp eq i8 %c, 116
  br i1 %is_t, label %lit_true, label %chk_f
lit_true:
  %okt = call i64 @tsp_json_p_match_lit(ptr %st, ptr @.tsp_json_true, i64 4)
  %oktb = icmp ne i64 %okt, 0
  br i1 %oktb, label %ret_true, label %fail
ret_true:
  %vtrue = call i64 @tsp_json_make_value(i64 1, i64 1)
  ret i64 %vtrue
chk_f:
  %is_f = icmp eq i8 %c, 102
  br i1 %is_f, label %lit_false, label %chk_str
lit_false:
  %okf = call i64 @tsp_json_p_match_lit(ptr %st, ptr @.tsp_json_false, i64 5)
  %okfb = icmp ne i64 %okf, 0
  br i1 %okfb, label %ret_false, label %fail
ret_false:
  %vfalse = call i64 @tsp_json_make_value(i64 1, i64 0)
  ret i64 %vfalse
chk_str:
  %is_q = icmp eq i8 %c, 34
  br i1 %is_q, label %str, label %chk_arr
str:
  %s = call ptr @tsp_json_p_string(ptr %st)
  %ep1 = getelementptr inbounds i64, ptr %st, i64 1
  %err1 = load i64, ptr %ep1
  %bad1 = icmp ne i64 %err1, 0
  br i1 %bad1, label %fail, label %str_ok
str_ok:
  %sw = ptrtoint ptr %s to i64
  %vs = call i64 @tsp_json_make_value(i64 3, i64 %sw)
  ret i64 %vs
chk_arr:
  %is_lb = icmp eq i8 %c, 91
  br i1 %is_lb, label %arr, label %chk_obj
arr:
  %aw = call i64 @tsp_json_p_array(ptr %st)
  %ep2 = getelementptr inbounds i64, ptr %st, i64 1
  %err2 = load i64, ptr %ep2
  %bad2 = icmp ne i64 %err2, 0
  br i1 %bad2, label %fail, label %arr_ok
arr_ok:
  %va = call i64 @tsp_json_make_value(i64 4, i64 %aw)
  ret i64 %va
chk_obj:
  %is_lc = icmp eq i8 %c, 123
  br i1 %is_lc, label %obj, label %chk_num
obj:
  %ow = call i64 @tsp_json_p_object(ptr %st)
  %ep3 = getelementptr inbounds i64, ptr %st, i64 1
  %err3 = load i64, ptr %ep3
  %bad3 = icmp ne i64 %err3, 0
  br i1 %bad3, label %fail, label %obj_ok
obj_ok:
  %vo = call i64 @tsp_json_make_value(i64 5, i64 %ow)
  ret i64 %vo
chk_num:
  %is_minus = icmp eq i8 %c, 45
  %ge = icmp uge i8 %c, 48
  %le = icmp ule i8 %c, 57
  %digit = and i1 %ge, %le
  %numstart = or i1 %is_minus, %digit
  br i1 %numstart, label %num, label %fail
num:
  %nb = call i64 @tsp_json_p_number(ptr %st)
  %ep4 = getelementptr inbounds i64, ptr %st, i64 1
  %err4 = load i64, ptr %ep4
  %bad4 = icmp ne i64 %err4, 0
  br i1 %bad4, label %fail, label %num_ok
num_ok:
  %vn = call i64 @tsp_json_make_value(i64 2, i64 %nb)
  ret i64 %vn
fail:
  %fep = getelementptr inbounds i64, ptr %st, i64 1
  store i64 1, ptr %fep
  ret i64 0
}

define internal i64 @tsp_json_parse(i64 %text_word) {
entry:
  %isnull = icmp eq i64 %text_word, 0
  br i1 %isnull, label %reject, label %go
reject:
  %r0 = call i64 @tsp_json_reject_msg(ptr @.tsp_json_err_invalid)
  ret i64 %r0
go:
  %st = call ptr @tsp_alloc(i64 24)
  store i64 %text_word, ptr %st
  %ep = getelementptr inbounds i64, ptr %st, i64 1
  store i64 0, ptr %ep
  %v = call i64 @tsp_json_p_value(ptr %st)
  %e1 = load i64, ptr %ep
  %bad = icmp ne i64 %e1, 0
  br i1 %bad, label %reject, label %tail
tail:
  call void @tsp_json_p_skip_ws(ptr %st)
  %cw = load i64, ptr %st
  %cp = inttoptr i64 %cw to ptr
  %c = load i8, ptr %cp
  %eof = icmp eq i8 %c, 0
  br i1 %eof, label %ok, label %reject
ok:
  %p = call i64 @tsp_promise_resolve(i64 %v)
  ret i64 %p
}
"#;
