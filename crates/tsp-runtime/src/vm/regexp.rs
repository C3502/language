//! RegExp builtins for the handle-based VM.
//!
//! This module deliberately calls the Rust regexp engine directly.  The C
//! runtime has a byte-packed ABI for regexp execution, but the safe VM already
//! has access to UTF-16 code units and therefore does not need (or want) that
//! intermediate representation.

use super::abi::VmValue;
use super::array;
use super::collections;
use super::error::{error_pending, trap};
use super::heap::{HeapObject, RootGuard, VmRegExp};
use super::object;
use super::primitive;
use super::{alloc_object, with_heap};
use crate::core::regexp::{self, Flags, Match, Regex};

fn expect_regexp(value: VmValue) -> VmRegExp {
    match object::object_snapshot(value) {
        Some(HeapObject::RegExp(regexp)) => regexp,
        _ => trap("expected a RegExp"),
    }
}

fn expect_string(value: VmValue, message: &str) -> VmValue {
    if primitive::is_string(value) {
        value
    } else {
        trap(message);
    }
}

fn string_units(value: VmValue) -> Vec<u16> {
    let bytes = primitive::as_string_bytes(value).unwrap_or_default();
    regexp::wtf8::to_utf16(&bytes)
}

fn units_to_string(units: &[u16]) -> VmValue {
    primitive::str_from_utf16_units(units)
}

fn regexp_parts(value: VmValue) -> (VmRegExp, Vec<u16>, Vec<u16>, Regex) {
    let regexp = expect_regexp(value);
    let pattern_units = string_units(regexp.pattern);
    let flags_units = string_units(regexp.flags);
    let compiled = Regex::compile_units(&pattern_units, &flags_units)
        .unwrap_or_else(|error| trap(&format!("invalid regular expression: {error}")));
    (regexp, pattern_units, flags_units, compiled)
}

fn regexp_new_values(pattern: VmValue, flags: VmValue) -> VmValue {
    let mut roots = RootGuard::new_many(&[pattern, flags]);
    let pattern_units = string_units(pattern);
    let flags_units = string_units(flags);
    let compiled = Regex::compile_units(&pattern_units, &flags_units)
        .unwrap_or_else(|error| trap(&format!("invalid regular expression: {error}")));
    let source = units_to_string(&regexp::escape_pattern_units(&pattern_units));
    roots.push(source);
    let canonical_flags = primitive::str_from_str(&compiled.flags.text());
    roots.push(canonical_flags);
    let regexp = alloc_regexp(VmRegExp {
        pattern,
        source,
        flags: canonical_flags,
        last_index: 0,
    });
    roots.push(regexp);
    regexp
}

/// Construct a RegExp from Rust strings.
pub fn regexp_literal(pattern: &str, flags: &str) -> VmValue {
    let mut roots = RootGuard::new_many(&[VmValue::undefined(), VmValue::undefined()]);
    let pattern = primitive::str_from_str(pattern);
    roots.set(0, pattern);
    let flags = primitive::str_from_str(flags);
    roots.set(1, flags);
    regexp_new_values(pattern, flags)
}

fn regexp_last_index(value: VmValue) -> i64 {
    expect_regexp(value).last_index
}

fn set_last_index(value: VmValue, last_index: i64) {
    let id = value.as_obj().unwrap_or_else(|| trap("expected a RegExp"));
    let updated = with_heap(|heap| {
        heap.with_object_mut(id, |object| {
            if let HeapObject::RegExp(regexp) = object {
                regexp.last_index = last_index;
                true
            } else {
                false
            }
        })
        .unwrap_or(false)
    });
    if !updated {
        trap("expected a RegExp");
    }
}

fn advance_string_index(regex: &Regex, input: &[u16], index: usize) -> usize {
    regex.advance_string_index(input, index)
}

fn slice_units(input: VmValue, start: usize, end: usize) -> VmValue {
    let start = i64::try_from(start).unwrap_or_else(|_| trap("regexp index overflow"));
    let end = i64::try_from(end).unwrap_or_else(|_| trap("regexp index overflow"));
    primitive::str_slice_units(input, start, end)
}

fn set_array_metadata(
    value: VmValue,
    regexp_index: i64,
    input: VmValue,
    groups: VmValue,
    indices: VmValue,
) {
    let id = value.as_obj().unwrap_or_else(|| trap("expected an Array"));
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Array(array) = object {
                array.regexp_match = true;
                array.regexp_index = regexp_index;
                array.regexp_input = input;
                array.regexp_groups = groups;
                array.regexp_indices = indices;
            }
        });
    });
}

fn named_group_map(
    regex: &Regex,
    input: VmValue,
    matched: &Match,
    indices: bool,
    roots: &mut RootGuard,
) -> VmValue {
    let groups = collections::map_new(&[]);
    roots.push(groups);

    let mut names = Vec::<String>::new();
    for (name, _) in regex.named_groups() {
        if !names.iter().any(|existing| existing == name) {
            names.push(name.clone());
        }
    }
    for name in names {
        let key = primitive::str_from_str(&name);
        roots.push(key);
        let range = regex
            .named_groups()
            .iter()
            .filter(|(group_name, _)| group_name == &name)
            .find_map(|(_, capture)| matched.groups.get(*capture).copied().flatten());
        let value = match range {
            Some((start, end)) if indices => {
                let range = array::array_new(&[
                    VmValue::int(
                        i64::try_from(start).unwrap_or_else(|_| trap("regexp index overflow")),
                    ),
                    VmValue::int(
                        i64::try_from(end).unwrap_or_else(|_| trap("regexp index overflow")),
                    ),
                ]);
                roots.push(range);
                range
            }
            Some((start, end)) => {
                let value = slice_units(input, start, end);
                roots.push(value);
                value
            }
            None => VmValue::undefined(),
        };
        roots.push(value);
        let _ = collections::map_method(groups, "set", &[key, value]);
    }
    groups
}

fn exec_at(
    regexp_value: VmValue,
    input: VmValue,
    advance_empty: bool,
    force_sticky: bool,
) -> VmValue {
    let _base_roots = RootGuard::new_many(&[regexp_value, input]);
    let (regexp, _pattern_units, _flags_units, mut regex) = regexp_parts(regexp_value);
    let input_units = string_units(input);
    let original_stateful = regex.flags.global || regex.flags.sticky;
    let stateful = original_stateful || force_sticky;

    if stateful && regexp.last_index > 0 && (regexp.last_index as u128) > input_units.len() as u128
    {
        set_last_index(regexp_value, 0);
        return VmValue::undefined();
    }
    if force_sticky {
        regex.flags.sticky = true;
    }
    let start = if stateful && regexp.last_index > 0 {
        regexp.last_index as usize
    } else {
        0
    };
    let Some(matched) = regex.exec_utf16(&input_units, start) else {
        if original_stateful {
            set_last_index(regexp_value, 0);
        }
        return VmValue::undefined();
    };

    let match_value = array::array_new(&[]);
    let mut roots = RootGuard::new_many(&[regexp_value, input, match_value]);
    for range in matched.groups.iter().copied() {
        let value = match range {
            Some((begin, end)) => slice_units(input, begin, end),
            None => VmValue::undefined(),
        };
        roots.push(value);
        array::array_push(match_value, &[value]);
    }

    let mut groups = VmValue::undefined();
    let mut indices_value = VmValue::undefined();
    if regex.flags.has_indices {
        indices_value = array::array_new(&[]);
        roots.push(indices_value);
        set_array_metadata(
            indices_value,
            i64::MIN,
            VmValue::undefined(),
            VmValue::undefined(),
            VmValue::undefined(),
        );
        for range in matched.groups.iter().copied() {
            let value = match range {
                Some((begin, end)) => {
                    let range = array::array_new(&[
                        VmValue::int(
                            i64::try_from(begin).unwrap_or_else(|_| trap("regexp index overflow")),
                        ),
                        VmValue::int(
                            i64::try_from(end).unwrap_or_else(|_| trap("regexp index overflow")),
                        ),
                    ]);
                    roots.push(range);
                    range
                }
                None => VmValue::undefined(),
            };
            roots.push(value);
            array::array_push(indices_value, &[value]);
        }
    }

    if !regex.named_groups().is_empty() {
        groups = named_group_map(&regex, input, &matched, false, &mut roots);
        if collections::map_entries_for_json(groups)
            .iter()
            .filter(|entry| entry.alive)
            .count()
            > 0
            && !indices_value.is_undefined()
        {
            let index_groups = named_group_map(&regex, input, &matched, true, &mut roots);
            set_array_metadata(
                indices_value,
                i64::MIN,
                VmValue::undefined(),
                index_groups,
                VmValue::undefined(),
            );
        }
    }
    set_array_metadata(
        match_value,
        i64::try_from(matched.start).unwrap_or_else(|_| trap("regexp index overflow")),
        input,
        groups,
        indices_value,
    );

    if stateful {
        let next = if advance_empty && matched.start == matched.end {
            matched.next_index
        } else {
            matched.end
        };
        set_last_index(
            regexp_value,
            i64::try_from(next).unwrap_or_else(|_| trap("regexp index overflow")),
        );
    }
    match_value
}

fn match_value(input: VmValue, regexp: VmValue) -> VmValue {
    let _roots = RootGuard::new_many(&[input, regexp]);
    let (_, _, _, regex) = regexp_parts(regexp);
    if !regex.flags.global {
        return exec_at(regexp, input, false, false);
    }

    set_last_index(regexp, 0);
    let result = array::array_new(&[]);
    let mut roots = RootGuard::new_many(&[input, regexp, result]);
    loop {
        let matched = exec_at(regexp, input, true, true);
        if matched.is_undefined() {
            break;
        }
        roots.push(matched);
        let whole = array::item(matched, 0);
        roots.push(whole);
        array::array_push(result, &[whole]);
    }
    set_last_index(regexp, 0);
    if array::length(result) == 0 {
        VmValue::undefined()
    } else {
        result
    }
}

fn search_value(input: VmValue, regexp: VmValue) -> VmValue {
    let _roots = RootGuard::new_many(&[input, regexp]);
    let previous = regexp_last_index(regexp);
    set_last_index(regexp, 0);
    let matched = exec_at(regexp, input, false, false);
    let _match_root = RootGuard::new(matched);
    let index = if matched.is_undefined() {
        -1
    } else {
        object::member_get(matched, "index").as_int().unwrap_or(-1)
    };
    set_last_index(regexp, previous);
    VmValue::int(index)
}

fn split_value(input: VmValue, regexp: VmValue, limit: i64) -> VmValue {
    if limit == 0 {
        return array::array_new(&[]);
    }
    let max = if limit < 0 || limit > i64::from(i32::MAX) {
        u64::from(u32::MAX)
    } else {
        limit as u64
    };
    let _roots = RootGuard::new_many(&[input, regexp]);
    let (_, _, _, regex) = regexp_parts(regexp);
    let saved = regexp_last_index(regexp);
    let result = array::array_new(&[]);
    let mut roots = RootGuard::new_many(&[input, regexp, result]);
    set_last_index(regexp, 0);
    let input_units = string_units(input);
    let input_len = input_units.len();
    let mut p = 0usize;
    let mut cursor = 0usize;
    let mut matched_any = false;
    let mut last_match_empty = false;

    loop {
        set_last_index(
            regexp,
            i64::try_from(cursor).unwrap_or_else(|_| trap("regexp index overflow")),
        );
        let matched = exec_at(regexp, input, true, true);
        if matched.is_undefined() {
            if cursor >= input_len {
                break;
            }
            cursor = advance_string_index(&regex, &input_units, cursor);
            continue;
        }

        matched_any = true;
        roots.push(matched);
        let q = object::member_get(matched, "index")
            .as_int()
            .unwrap_or_else(|| trap("invalid regexp match index")) as usize;
        let whole = array::item(matched, 0);
        let e = q.saturating_add(primitive::str_utf16_len(whole));
        last_match_empty = e == q;
        if e != p {
            let part = slice_units(input, p, q);
            roots.push(part);
            array::array_push(result, &[part]);
            if array::length(result) as u64 >= max {
                break;
            }
        }
        let match_items = array::items_snapshot(matched);
        for item in match_items.into_iter().skip(1) {
            array::array_push(result, &[item]);
            if array::length(result) as u64 >= max {
                break;
            }
        }
        if array::length(result) as u64 >= max {
            break;
        }
        if e != p {
            p = e;
        }
        let next = regexp_last_index(regexp);
        cursor = if next > cursor as i64 {
            next as usize
        } else {
            advance_string_index(&regex, &input_units, cursor)
        };
        if cursor > input_len {
            break;
        }
    }

    if input_len == 0 && matched_any {
        let id = result.as_obj().unwrap();
        with_heap(|heap| {
            let _ = heap.with_object_mut(id, |object| {
                if let HeapObject::Array(array) = object {
                    array.items.clear();
                }
            });
        });
    } else if !matched_any && input_len == 0 {
        array::array_push(result, &[input]);
    } else if (array::length(result) as u64) < max && (p < input_len || !last_match_empty) {
        let part = slice_units(input, p, input_len);
        roots.push(part);
        array::array_push(result, &[part]);
    }
    set_last_index(regexp, saved);
    result
}

fn replacement_units(value: VmValue) -> Vec<u16> {
    string_units(value)
}

fn append_replacement_value(output: &mut Vec<u16>, value: VmValue) {
    if !value.is_undefined() {
        output.extend(replacement_units(value));
    }
}

fn substitution(
    input: VmValue,
    matched: VmValue,
    replacement: VmValue,
    begin: usize,
    end: usize,
) -> VmValue {
    let mut roots = RootGuard::new_many(&[input, matched, replacement]);
    let replacement_units = replacement_units(replacement);
    if !replacement_units.contains(&(b'$' as u16)) {
        return replacement;
    }
    let match_items = array::items_snapshot(matched);
    let groups = object::member_get(matched, "groups");
    roots.push(groups);
    let input_len = primitive::str_utf16_len(input);
    let whole = match_items
        .first()
        .copied()
        .unwrap_or_else(VmValue::undefined);
    let mut output = Vec::new();
    let mut literal_start = 0usize;
    let mut index = 0usize;
    while index + 1 < replacement_units.len() {
        if replacement_units[index] != b'$' as u16 {
            index += 1;
            continue;
        }
        let token = replacement_units[index + 1];
        let mut token_end = index + 2;
        let mut value = VmValue::undefined();
        let mut valid = true;
        match token {
            x if x == b'$' as u16 => value = primitive::str_from_str("$"),
            x if x == b'&' as u16 => value = whole,
            x if x == b'`' as u16 => value = slice_units(input, 0, begin),
            x if x == b'\'' as u16 => value = slice_units(input, end, input_len),
            x if x == b'<' as u16 => {
                if groups.is_undefined() {
                    valid = false;
                } else if let Some(close) = replacement_units[index + 2..]
                    .iter()
                    .position(|unit| *unit == b'>' as u16)
                {
                    let close = index + 2 + close;
                    let name = units_to_string(&replacement_units[index + 2..close]);
                    roots.push(name);
                    value = collections::map_method(groups, "get", &[name]);
                    token_end = close + 1;
                } else {
                    valid = false;
                }
            }
            x if (b'0' as u16..=b'9' as u16).contains(&x) => {
                let mut group = usize::from(token - b'0' as u16);
                if token_end < replacement_units.len()
                    && (b'0' as u16..=b'9' as u16).contains(&replacement_units[token_end])
                {
                    let two = group * 10 + usize::from(replacement_units[token_end] - b'0' as u16);
                    if two > 0 && two < match_items.len() {
                        group = two;
                        token_end += 1;
                    }
                }
                if group == 0 || group >= match_items.len() {
                    valid = false;
                } else {
                    value = match_items[group];
                }
            }
            _ => valid = false,
        }
        if valid {
            output.extend_from_slice(&replacement_units[literal_start..index]);
            append_replacement_value(&mut output, value);
            literal_start = token_end;
            index = token_end;
        } else {
            index += 1;
        }
    }
    output.extend_from_slice(&replacement_units[literal_start..]);
    units_to_string(&output)
}

fn call_replacer(callback: VmValue, input: VmValue, matched: VmValue) -> VmValue {
    let mut roots = RootGuard::new_many(&[callback, input, matched]);
    let items = array::items_snapshot(matched);
    let groups = object::member_get(matched, "groups");
    roots.push(groups);
    let mut args = items;
    args.push(VmValue::int(
        object::member_get(matched, "index")
            .as_int()
            .unwrap_or_else(|| trap("invalid regexp match index")),
    ));
    args.push(input);
    if !groups.is_undefined() {
        args.push(groups);
    }
    let _roots = RootGuard::new_many(&[callback, input, matched, groups]);
    let _args_roots = RootGuard::new_many(&args);
    let result = object::call_value(callback, &args);
    if error_pending() {
        return VmValue::undefined();
    }
    let _result_root = RootGuard::new(result);
    let result = primitive::to_string(result);
    if error_pending() {
        return VmValue::undefined();
    }
    result
}

fn replace_value(input: VmValue, regexp: VmValue, replacement: VmValue, all: bool) -> VmValue {
    let _base_roots = RootGuard::new_many(&[input, regexp, replacement]);
    let (_, _, _, regex) = regexp_parts(regexp);
    let input_units = string_units(input);
    if all && !regex.flags.global {
        trap("String.replaceAll expects a global RegExp");
    }
    let repeat = all || regex.flags.global;
    if regex.flags.global {
        set_last_index(regexp, 0);
    }

    let matches = array::array_new(&[]);
    let mut roots = RootGuard::new_many(&[
        input,
        regexp,
        replacement,
        matches,
        VmValue::undefined(), // output
        VmValue::undefined(), // replacement value
        VmValue::undefined(), // prefix
        VmValue::undefined(), // suffix
        VmValue::undefined(), // current match
    ]);
    loop {
        let matched = exec_at(regexp, input, repeat, false);
        if matched.is_undefined() {
            break;
        }
        roots.set(8, matched);
        array::array_push(matches, &[matched]);
        if !repeat {
            break;
        }
    }
    if array::length(matches) == 0 {
        if regex.flags.global {
            set_last_index(regexp, 0);
        }
        return input;
    }
    let all_empty = array::items_snapshot(matches)
        .iter()
        .all(|matched| primitive::str_utf16_len(array::item(*matched, 0)) == 0);
    if all_empty {
        let mut output = primitive::str_from_str("");
        roots.set(4, output);
        let mut cursor = 0usize;
        for matched in array::items_snapshot(matches) {
            roots.set(8, matched);
            let begin = object::member_get(matched, "index")
                .as_int()
                .unwrap_or_else(|| trap("invalid regexp match index"))
                as usize;
            let prefix = slice_units(input, cursor, begin);
            output = primitive::str_concat(output, prefix);
            let replacement_value = if primitive::is_string(replacement) {
                substitution(input, matched, replacement, 0, 0)
            } else {
                call_replacer(replacement, input, matched)
            };
            roots.set(5, replacement_value);
            if error_pending() {
                set_last_index(regexp, 0);
                return VmValue::undefined();
            }
            output = primitive::str_concat(output, replacement_value);
            if all || regex.flags.global {
                let next = advance_string_index(&regex, &input_units, begin);
                let between = slice_units(input, begin, next);
                output = primitive::str_concat(output, between);
                cursor = next;
            } else {
                cursor = begin;
            }
            roots.set(4, output);
        }
        let suffix = slice_units(input, cursor, input_units.len());
        output = primitive::str_concat(output, suffix);
        if regex.flags.global {
            set_last_index(regexp, 0);
        }
        return output;
    }

    let output = primitive::str_from_str("");
    roots.set(4, output);
    let mut cursor = 0usize;
    for matched in array::items_snapshot(matches) {
        roots.set(8, matched);
        let begin = object::member_get(matched, "index")
            .as_int()
            .unwrap_or_else(|| trap("invalid regexp match index")) as usize;
        let whole = array::item(matched, 0);
        let end = begin.saturating_add(primitive::str_utf16_len(whole));
        let replacement_value = if primitive::is_string(replacement) {
            substitution(input, matched, replacement, begin, end)
        } else {
            call_replacer(replacement, input, matched)
        };
        roots.set(5, replacement_value);
        if error_pending() {
            if regex.flags.global {
                set_last_index(regexp, 0);
            }
            return VmValue::undefined();
        }
        let prefix = slice_units(input, cursor, begin);
        roots.set(6, prefix);
        let output = primitive::str_concat(roots.get(4).unwrap(), prefix);
        roots.set(4, output);
        let output = primitive::str_concat(roots.get(4).unwrap(), replacement_value);
        roots.set(4, output);
        // The empty-match replacement form advances through the input for
        // each match.  Without this, the prefix between adjacent empty
        // matches is copied into the result (`|0a|1b|2` for `"ab"`), whereas
        // the JS/native contract for this VM is `|0|1|2`.
        cursor = if end == begin {
            advance_string_index(&regex, &input_units, begin)
        } else {
            end
        };
    }
    if regex.flags.global {
        set_last_index(regexp, 0);
    }
    if error_pending() {
        return VmValue::undefined();
    }
    let suffix = slice_units(input, cursor, primitive::str_utf16_len(input));
    roots.set(7, suffix);
    primitive::str_concat(roots.get(4).unwrap(), suffix)
}

fn clone_regexp(value: VmValue) -> VmValue {
    let regexp = expect_regexp(value);
    let _roots = RootGuard::new_many(&[value, regexp.pattern, regexp.source, regexp.flags]);
    alloc_regexp(regexp)
}

fn alloc_regexp(regexp: VmRegExp) -> VmValue {
    object::install_regexp_hooks(
        regexp_member_get,
        regexp_member_set,
        regexp_call_method,
        match_all_next,
    );
    alloc_object(HeapObject::RegExp(regexp))
}

pub(crate) fn match_all_next(input: VmValue, regexp: VmValue) -> VmValue {
    exec_at(regexp, input, true, false)
}

/// Read a RegExp property.  `object::member_get` delegates RegExp objects here
/// so the property table stays in one place.
pub fn regexp_member_get(receiver: VmValue, name: &str) -> VmValue {
    let regexp = expect_regexp(receiver);
    let flags = Flags::parse_units(&string_units(regexp.flags)).unwrap_or_default();
    match name {
        "source" => regexp.source,
        "flags" => regexp.flags,
        "lastIndex" => VmValue::int(regexp.last_index),
        "global" => VmValue::bool(flags.global),
        "ignoreCase" => VmValue::bool(flags.ignore_case),
        "multiline" => VmValue::bool(flags.multiline),
        "dotAll" => VmValue::bool(flags.dot_all),
        "unicode" => VmValue::bool(flags.unicode),
        "sticky" => VmValue::bool(flags.sticky),
        "hasIndices" => VmValue::bool(flags.has_indices),
        "unicodeSets" => VmValue::bool(flags.unicode_sets),
        _ => object::bound_method(receiver, name),
    }
}

pub fn regexp_member_set(receiver: VmValue, name: &str, value: VmValue) {
    if !matches!(
        object::object_snapshot(receiver),
        Some(HeapObject::RegExp(_))
    ) {
        trap("expected a RegExp");
    }
    if name == "lastIndex" && value.is_int() {
        set_last_index(
            receiver,
            value.as_int().unwrap_or_else(|| trap("invalid lastIndex")),
        );
        return;
    }
    trap("member is not writable");
}

pub fn regexp_call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    let mut rooted = Vec::with_capacity(args.len() + 1);
    rooted.push(receiver);
    rooted.extend_from_slice(args);
    let _roots = RootGuard::new_many(&rooted);
    match name {
        "toString" => {
            let regexp = expect_regexp(receiver);
            let slash = primitive::str_from_str("/");
            let mut roots = RootGuard::new_many(&[receiver, regexp.source, regexp.flags, slash]);
            let with_source = primitive::str_concat(roots.get(3).unwrap(), regexp.source);
            roots.push(with_source);
            let with_slash = primitive::str_concat(roots.get(4).unwrap(), roots.get(3).unwrap());
            roots.push(with_slash);
            primitive::str_concat(roots.get(5).unwrap(), regexp.flags)
        }
        "exec" | "test" => {
            let input = expect_string(
                args.first().copied().unwrap_or_else(VmValue::undefined),
                "RegExp method expects a String",
            );
            let matched = exec_at(receiver, input, false, false);
            if name == "test" {
                VmValue::bool(!matched.is_undefined())
            } else {
                matched
            }
        }
        "match" | "__tsp_match" => {
            let input = expect_string(
                args.first().copied().unwrap_or_else(VmValue::undefined),
                "RegExp method expects a String",
            );
            match_value(input, receiver)
        }
        "search" | "__tsp_search" => {
            let input = expect_string(
                args.first().copied().unwrap_or_else(VmValue::undefined),
                "RegExp method expects a String",
            );
            search_value(input, receiver)
        }
        "split" | "__tsp_split" => {
            let input = expect_string(
                args.first().copied().unwrap_or_else(VmValue::undefined),
                "RegExp method expects a String",
            );
            let limit = args.get(1).and_then(|value| value.as_int()).unwrap_or(-1);
            split_value(input, receiver, limit)
        }
        "matchAll" | "__tsp_match_all" => {
            let input = expect_string(
                args.first().copied().unwrap_or_else(VmValue::undefined),
                "RegExp method expects a String",
            );
            let regexp = expect_regexp(receiver);
            let flags = Flags::parse_units(&string_units(regexp.flags))
                .unwrap_or_else(|_| trap("invalid regular expression"));
            if !flags.global {
                trap("String.matchAll expects a global RegExp");
            }
            let clone = clone_regexp(receiver);
            let _clone_root = RootGuard::new(clone);
            collections::match_all_iterator(input, clone)
        }
        "replace" => {
            let input = expect_string(
                args.first().copied().unwrap_or_else(VmValue::undefined),
                "RegExp method expects a String",
            );
            let replacement = args.get(1).copied().unwrap_or_else(VmValue::undefined);
            replace_value(input, receiver, replacement, false)
        }
        "replaceAll" => {
            let input = expect_string(
                args.first().copied().unwrap_or_else(VmValue::undefined),
                "RegExp method expects a String",
            );
            let replacement = args.get(1).copied().unwrap_or_else(VmValue::undefined);
            replace_value(input, receiver, replacement, true)
        }
        "__tsp_replace" => {
            if args.len() < 3 || !args[0].is_obj() || !primitive::is_string(args[0]) {
                trap("RegExp replacement expects a String");
            }
            let input = args[0];
            let replacement = args.get(1).copied().unwrap_or_else(VmValue::undefined);
            let all = args.get(2).and_then(|value| value.as_int()).unwrap_or(0) != 0;
            replace_value(input, receiver, replacement, all)
        }
        _ => trap(&format!("RegExp method not found: {name}")),
    }
}

pub fn call_regexp_builtin(name: &str, args: &[VmValue]) -> VmValue {
    if matches!(
        name,
        "RegExp" | "RegExp.constructor" | "RegExp.parse" | "RegExp.literal"
    ) {
        let mut roots = RootGuard::new_many(args);
        let pattern = args
            .first()
            .copied()
            .map(primitive::to_string)
            .unwrap_or_else(|| primitive::str_from_str(""));
        roots.push(pattern);
        let flags = if args.get(1).is_some_and(|value| !value.is_undefined()) {
            primitive::to_string(args[1])
        } else {
            primitive::str_from_str("")
        };
        roots.push(flags);
        if name == "RegExp.parse" {
            let pattern_units = string_units(pattern);
            let flags_units = string_units(flags);
            if let Err(error) = Regex::compile_units(&pattern_units, &flags_units) {
                return super::async_rt::promise_rejected(super::error::std_error_new(
                    "Error",
                    &error.to_string(),
                ));
            }
        }
        let regexp = regexp_new_values(pattern, flags);
        return regexp;
    }
    if name == "RegExp.escape" {
        let value = args.first().copied().unwrap_or_else(VmValue::undefined);
        if args.is_empty() {
            return primitive::str_from_str("");
        }
        let _root = RootGuard::new(value);
        let value = primitive::to_string(value);
        let _value_root = RootGuard::new(value);
        let escaped = regexp::escape_units(&string_units(value));
        return units_to_string(&escaped);
    }
    trap(&format!("unknown RegExp builtin: {name}"))
}
