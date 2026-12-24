//! Native codegen: module-level LLVM IR layout, class tables and function setup.

use super::*;

impl<'a> Codegen<'a> {
    pub(in crate::emit) fn new(module: &'a MirModule) -> Self {
        Self {
            module,
            strings: StringTable::default(),
            declared_functions: BTreeSet::new(),
            diagnostics: Vec::new(),
            fn_ctx: FunctionBuilder::default(),
            loop_labels: Vec::new(),
            match_contexts: Vec::new(),
            in_async_fn: false,
            reject_targets: Vec::new(),
            finally_stack: Vec::new(),
        }
    }

    pub(in crate::emit) fn unsupported(&mut self, feature: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error_with_code(
            Span::empty(0),
            "backend-unsupported",
            format!("原生后端暂不支持{}", feature.into()),
        ));
    }

    pub(in crate::emit) fn emit_module(&mut self, out: &mut String) {
        for statement in &self.module.statements {
            if let MirStatement::FunctionDecl(function) = statement {
                self.declared_functions.insert(function.name.clone());
            }
        }

        out.push_str("; ModuleID = 'tsp_module'\n\n");
        out.push_str(&crate::runtime::runtime_helpers());
        out.push('\n');

        if !self.module.globals.is_empty() {
            out.push_str("; Module globals\n");
            for name in &self.module.globals {
                let sym = user_global_symbol(name);
                out.push_str(&format!("{sym} = internal global i64 0\n"));
            }
            out.push('\n');
        }

        self.emit_class_tables(out);

        let mut functions_ir = String::new();
        for statement in &self.module.statements {
            if let MirStatement::FunctionDecl(function) = statement {
                self.emit_function(&mut functions_ir, function);
            }
        }

        self.fn_ctx = FunctionBuilder::new(self.module.top_level_boxed_locals.clone());
        self.loop_labels.clear();
        self.match_contexts.clear();
        self.in_async_fn = false;
        self.reject_targets.clear();
        self.finally_stack.clear();
        let top_reject = self.fn_ctx.fresh_label("top_reject");
        self.reject_targets.push(top_reject.clone());
        self.emit_statements(&self.module.statements);
        if !self.fn_ctx.terminated {
            self.fn_ctx.emit_ret("0");
        }
        self.fn_ctx.emit_label(&top_reject);
        self.fn_ctx
            .push_inst("store i64 0, ptr @.tsp_rejected_flag");
        self.fn_ctx.emit_ret("0");
        self.reject_targets.pop();
        let main_fn = std::mem::take(&mut self.fn_ctx).finish("define i64 @tsp_main()");

        self.strings.emit(out);
        out.push('\n');
        out.push_str(&functions_ir);
        out.push_str(&main_fn);
    }

    pub(in crate::emit) fn emit_class_tables(&self, out: &mut String) {
        out.push_str("; Class vtables, hierarchy, interface table and RTTI descriptors\n");
        let table_len = self.module.classes.len().max(1) + 1;
        let mut parents = vec![0i64; table_len];
        let mut class_vtables = vec!["ptr null".to_owned(); table_len];
        let mut hashable_eq_slots = vec!["i64 -1".to_owned(); table_len];
        let mut hashable_hash_slots = vec!["i64 -1".to_owned(); table_len];
        let mut comparable_cmp_slots = vec!["i64 -1".to_owned(); table_len];
        let mut equatable_eq_slots = vec!["i64 -1".to_owned(); table_len];
        for cls in &self.module.classes {
            if (cls.class_id as usize) < parents.len() {
                parents[cls.class_id as usize] = cls.parent_id;
                class_vtables[cls.class_id as usize] =
                    format!("ptr {}", user_vtable_symbol(&cls.name));
                hashable_eq_slots[cls.class_id as usize] = format!("i64 {}", cls.hashable_eq_slot);
                hashable_hash_slots[cls.class_id as usize] =
                    format!("i64 {}", cls.hashable_hash_slot);
                comparable_cmp_slots[cls.class_id as usize] =
                    format!("i64 {}", cls.comparable_cmp_slot);
                equatable_eq_slots[cls.class_id as usize] =
                    format!("i64 {}", cls.equatable_eq_slot);
            }
            let vtable_sym = user_vtable_symbol(&cls.name);
            if cls.vtable_methods.is_empty() {
                out.push_str(&format!(
                    "{vtable_sym} = private constant [1 x ptr] [ ptr null ]\n"
                ));
            } else {
                let placeholder_prefix = format!("{}$__unused", cls.name);
                let entries = cls
                    .vtable_methods
                    .iter()
                    .map(|fn_name| {
                        if fn_name.starts_with(&placeholder_prefix) {
                            "ptr @tsp_iterator_unused_thunk".to_owned()
                        } else {
                            format!("ptr {}", user_thunk_symbol(fn_name))
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push_str(&format!(
                    "{vtable_sym} = private constant [{} x ptr] [ {entries} ]\n",
                    cls.vtable_methods.len()
                ));
            }
        }
        let parent_entries = parents
            .iter()
            .map(|p| format!("i64 {p}"))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            "@.tsp_class_parents = private constant [{table_len} x i64] [ {parent_entries} ]\n"
        ));
        out.push_str(&format!(
            "@.tsp_class_table_len = private constant i64 {table_len}\n"
        ));
        out.push_str(&format!(
            "@.tsp_class_vtables = private constant [{table_len} x ptr] [ {} ]\n",
            class_vtables.join(", ")
        ));
        out.push_str(&format!(
            "@.tsp_class_hashable_eq_slots = private constant [{table_len} x i64] [ {} ]\n",
            hashable_eq_slots.join(", ")
        ));
        out.push_str(&format!(
            "@.tsp_class_hashable_hash_slots = private constant [{table_len} x i64] [ {} ]\n",
            hashable_hash_slots.join(", ")
        ));
        out.push_str(&format!(
            "@.tsp_class_comparable_cmp_slots = private constant [{table_len} x i64] [ {} ]\n",
            comparable_cmp_slots.join(", ")
        ));
        out.push_str(&format!(
            "@.tsp_class_equatable_eq_slots = private constant [{table_len} x i64] [ {} ]\n",
            equatable_eq_slots.join(", ")
        ));
        let mut vtable_lens = vec![0i64; table_len];
        for cls in &self.module.classes {
            if (cls.class_id as usize) < vtable_lens.len() {
                vtable_lens[cls.class_id as usize] = cls.vtable_methods.len() as i64;
            }
        }
        let vtable_len_entries = vtable_lens
            .iter()
            .map(|len| format!("i64 {len}"))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            "@.tsp_class_vtable_lens = private constant [{table_len} x i64] [ {vtable_len_entries} ]\n"
        ));
        let mut iter_iterator_slots = vec![-1i64; table_len];
        let mut iter_next_slots = vec![-1i64; table_len];
        let mut iter_dispose_slots = vec![-1i64; table_len];
        for cls in &self.module.classes {
            if (cls.class_id as usize) < table_len {
                iter_iterator_slots[cls.class_id as usize] = cls.iter_iterator_slot;
                iter_next_slots[cls.class_id as usize] = cls.iter_next_slot;
                iter_dispose_slots[cls.class_id as usize] = cls.iter_dispose_slot;
            }
        }
        for (symbol, slots) in [
            ("@.tsp_class_iter_iterator_slots", &iter_iterator_slots),
            ("@.tsp_class_iter_next_slots", &iter_next_slots),
            ("@.tsp_class_iter_dispose_slots", &iter_dispose_slots),
        ] {
            let entries = slots
                .iter()
                .map(|slot| format!("i64 {slot}"))
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!(
                "{symbol} = private constant [{table_len} x i64] [ {entries} ]\n"
            ));
        }
        for (prefix, class_name) in [
            ("@.tsp_iter_io", "$IteratorObject"),
            ("@.tsp_iter_array", "$ArrayIterator"),
            ("@.tsp_iter_string", "$StringIterator"),
            ("@.tsp_iter_map", "$MapIterator"),
            ("@.tsp_iter_set", "$SetIterator"),
        ] {
            match self
                .module
                .classes
                .iter()
                .find(|cls| cls.name == class_name)
            {
                Some(cls) => {
                    out.push_str(&format!(
                        "{prefix}_class_id = private constant i64 {}\n",
                        cls.class_id
                    ));
                    out.push_str(&format!(
                        "{prefix}_vtable = private constant ptr {}\n",
                        user_vtable_symbol(&cls.name)
                    ));
                }
                None => {
                    out.push_str(&format!("{prefix}_class_id = private constant i64 0\n"));
                    out.push_str(&format!("{prefix}_vtable = private constant ptr null\n"));
                }
            }
        }
        if self
            .module
            .classes
            .iter()
            .any(|cls| cls.name == "$IteratorObject")
        {
            out.push_str(&format!(
                "@.tsp_iter_helper_map_thunk = private constant ptr {}\n",
                user_thunk_symbol("$IteratorObject$map")
            ));
        } else {
            out.push_str("@.tsp_iter_helper_map_thunk = private constant ptr null\n");
        }
        let mut pairs: Vec<(i64, i64)> = Vec::new();
        for cls in &self.module.classes {
            for &iface in &cls.interfaces {
                if !pairs.contains(&(cls.class_id, iface)) {
                    pairs.push((cls.class_id, iface));
                }
            }
        }
        let pair_count = pairs.len();
        if pairs.is_empty() {
            out.push_str("@.tsp_iface_pairs = private constant [1 x i64] [ i64 0 ]\n");
        } else {
            let entries = pairs
                .iter()
                .flat_map(|(cid, iid)| [format!("i64 {cid}"), format!("i64 {iid}")])
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!(
                "@.tsp_iface_pairs = private constant [{} x i64] [ {entries} ]\n",
                pairs.len() * 2
            ));
        }

        // Static RTTI type descriptor constants.
        for (index, desc) in self.module.type_descs.iter().enumerate() {
            let (kind, id, args): (i64, i64, &[usize]) = match desc {
                mir::MirTypeDesc::Primitive(code) => (0, *code, &[]),
                mir::MirTypeDesc::Class { id, args } => (1, *id, args),
                mir::MirTypeDesc::Interface { id, args } => (2, *id, args),
                mir::MirTypeDesc::Union(args) => (3, 0, args),
                mir::MirTypeDesc::Intersection(args) => (4, 0, args),
                mir::MirTypeDesc::Array(child) => {
                    out.push_str(&format!(
                        "@.tsp_td_{index} = private constant {{ i64, i64, i64, ptr }} {{ i64 5, i64 0, i64 1, ptr @.tsp_td_args_{index} }}\n"
                    ));
                    out.push_str(&format!(
                        "@.tsp_td_args_{index} = private constant [1 x ptr] [ ptr @.tsp_td_{child} ]\n"
                    ));
                    continue;
                }
                mir::MirTypeDesc::Tuple(args) => (6, 0, args),
            };
            if args.is_empty() {
                out.push_str(&format!(
                    "@.tsp_td_{index} = private constant {{ i64, i64, i64, ptr }} {{ i64 {kind}, i64 {id}, i64 0, ptr null }}\n"
                ));
            } else {
                let entries = args
                    .iter()
                    .map(|child| format!("ptr @.tsp_td_{child}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push_str(&format!(
                    "@.tsp_td_args_{index} = private constant [{} x ptr] [ {entries} ]\n",
                    args.len()
                ));
                out.push_str(&format!(
                    "@.tsp_td_{index} = private constant {{ i64, i64, i64, ptr }} {{ i64 {kind}, i64 {id}, i64 {}, ptr @.tsp_td_args_{index} }}\n",
                    args.len()
                ));
            }
        }
        out.push('\n');

        let rtti = r#"
define internal i64 @tsp_is_heap_ptr(i64 %w) {
entry:
  %zero = icmp eq i64 %w, 0
  br i1 %zero, label %no, label %scan_init
scan_init:
  %cnt = load i64, ptr @.tsp_alloc_count
  %tab = load ptr, ptr @.tsp_alloc_table
  br label %loop
loop:
  %i = phi i64 [ 0, %scan_init ], [ %ni, %next ]
  %done = icmp sge i64 %i, %cnt
  br i1 %done, label %no, label %body
body:
  %slot = getelementptr inbounds ptr, ptr %tab, i64 %i
  %p = load ptr, ptr %slot
  %pw = ptrtoint ptr %p to i64
  %eq = icmp eq i64 %pw, %w
  br i1 %eq, label %yes, label %next
next:
  %ni = add i64 %i, 1
  br label %loop
yes:
  ret i64 1
no:
  ret i64 0
}

define internal i64 @tsp_instanceof(i64 %obj_word, i64 %target_id) {
entry:
  %is_null = icmp eq i64 %obj_word, 0
  br i1 %is_null, label %ret_false, label %check_ptr
check_ptr:
  %is_heap = call i64 @tsp_is_heap_ptr(i64 %obj_word)
  %not_heap = icmp eq i64 %is_heap, 0
  br i1 %not_heap, label %ret_false, label %read_cid
read_cid:
  %obj_ptr = inttoptr i64 %obj_word to ptr
  %init_cid = load i64, ptr %obj_ptr
  br label %loop
loop:
  %cid = phi i64 [ %init_cid, %read_cid ], [ %parent_cid, %next ]
  %valid = icmp sgt i64 %cid, 0
  %in_bounds = icmp slt i64 %cid, @@CLASS_LEN@@
  %ok = and i1 %valid, %in_bounds
  br i1 %ok, label %check, label %ret_false
check:
  %eq = icmp eq i64 %cid, %target_id
  br i1 %eq, label %ret_true, label %next
next:
  %p_slot = getelementptr inbounds i64, ptr @.tsp_class_parents, i64 %cid
  %parent_cid = load i64, ptr %p_slot
  br label %loop
ret_true:
  ret i64 1
ret_false:
  ret i64 0
}

define internal i64 @tsp_class_implements(i64 %cid, i64 %iface) {
entry:
  br label %outer
outer:
  %cur = phi i64 [ %cid, %entry ], [ %parent, %next_parent ]
  %valid = icmp sgt i64 %cur, 0
  %inb = icmp slt i64 %cur, @@CLASS_LEN@@
  %ok = and i1 %valid, %inb
  br i1 %ok, label %scan_start, label %ret_false
scan_start:
  br label %scan
scan:
  %i = phi i64 [ 0, %scan_start ], [ %inext, %scan_next ]
  %done = icmp sge i64 %i, @@PAIR_COUNT@@
  br i1 %done, label %next_parent, label %check
check:
  %even = mul i64 %i, 2
  %cslot = getelementptr inbounds i64, ptr @.tsp_iface_pairs, i64 %even
  %ccid = load i64, ptr %cslot
  %eqc = icmp eq i64 %ccid, %cur
  br i1 %eqc, label %check_iface, label %scan_next
check_iface:
  %ispan = add i64 %even, 1
  %islot = getelementptr inbounds i64, ptr @.tsp_iface_pairs, i64 %ispan
  %iid = load i64, ptr %islot
  %eqi = icmp eq i64 %iid, %iface
  br i1 %eqi, label %ret_true, label %scan_next
scan_next:
  %inext = add i64 %i, 1
  br label %scan
next_parent:
  %pslot = getelementptr inbounds i64, ptr @.tsp_class_parents, i64 %cur
  %parent = load i64, ptr %pslot
  br label %outer
ret_true:
  ret i64 1
ret_false:
  ret i64 0
}

@.tsp_obj_types = internal global ptr null
@.tsp_obj_types_count = internal global i64 0
@.tsp_obj_types_cap = internal global i64 0

define internal void @tsp_set_type_desc(i64 %obj, ptr %desc) {
entry:
  %cnt = load i64, ptr @.tsp_obj_types_count
  %tab = load ptr, ptr @.tsp_obj_types
  br label %scan
scan:
  %i = phi i64 [ 0, %entry ], [ %inext, %next ]
  %done = icmp sge i64 %i, %cnt
  br i1 %done, label %append, label %check
check:
  %off = mul i64 %i, 2
  %oslot = getelementptr inbounds i64, ptr %tab, i64 %off
  %oval = load i64, ptr %oslot
  %eq = icmp eq i64 %oval, %obj
  br i1 %eq, label %update, label %next
update:
  %doff = add i64 %off, 1
  %dslot = getelementptr inbounds i64, ptr %tab, i64 %doff
  store ptr %desc, ptr %dslot
  ret void
next:
  %inext = add i64 %i, 1
  br label %scan
append:
  %cap = load i64, ptr @.tsp_obj_types_cap
  %grow = icmp sge i64 %cnt, %cap
  br i1 %grow, label %growbb, label %store
growbb:
  %cap2 = mul i64 %cap, 2
  %newcap = add i64 %cap2, 32
  %oldtab = load ptr, ptr @.tsp_obj_types
  %bytes = mul i64 %newcap, 16
  %newtab = call ptr @tsp_realloc(ptr %oldtab, i64 %bytes)
  store ptr %newtab, ptr @.tsp_obj_types
  store i64 %newcap, ptr @.tsp_obj_types_cap
  br label %store
store:
  %tab2 = load ptr, ptr @.tsp_obj_types
  %off2 = mul i64 %cnt, 2
  %oslot2 = getelementptr inbounds i64, ptr %tab2, i64 %off2
  store i64 %obj, ptr %oslot2
  %doff2 = add i64 %off2, 1
  %dslot2 = getelementptr inbounds i64, ptr %tab2, i64 %doff2
  store ptr %desc, ptr %dslot2
  %ncount = add i64 %cnt, 1
  store i64 %ncount, ptr @.tsp_obj_types_count
  ret void
}

define internal ptr @tsp_get_type_desc(i64 %obj) {
entry:
  %cnt = load i64, ptr @.tsp_obj_types_count
  %tab = load ptr, ptr @.tsp_obj_types
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %inext, %next ]
  %done = icmp sge i64 %i, %cnt
  br i1 %done, label %ret_null, label %check
check:
  %off = mul i64 %i, 2
  %oslot = getelementptr inbounds i64, ptr %tab, i64 %off
  %oval = load i64, ptr %oslot
  %eq = icmp eq i64 %oval, %obj
  br i1 %eq, label %found, label %next
found:
  %doff = add i64 %off, 1
  %dslot = getelementptr inbounds i64, ptr %tab, i64 %doff
  %d = load ptr, ptr %dslot
  ret ptr %d
next:
  %inext = add i64 %i, 1
  br label %loop
ret_null:
  ret ptr null
}

define internal i64 @tsp_get_type_arg(i64 %obj, i64 %index) {
entry:
  %desc = call ptr @tsp_get_type_desc(i64 %obj)
  %is_null = icmp eq ptr %desc, null
  br i1 %is_null, label %ret_zero, label %read
read:
  %cslot = getelementptr inbounds i64, ptr %desc, i64 2
  %cnt = load i64, ptr %cslot
  %neg = icmp slt i64 %index, 0
  %oob = icmp sge i64 %index, %cnt
  %bad = or i1 %neg, %oob
  br i1 %bad, label %ret_zero, label %get
get:
  %aslot = getelementptr inbounds i64, ptr %desc, i64 3
  %args = load ptr, ptr %aslot
  %slot = getelementptr inbounds i64, ptr %args, i64 %index
  %child = load ptr, ptr %slot
  %out = ptrtoint ptr %child to i64
  ret i64 %out
ret_zero:
  ret i64 0
}

define internal ptr @tsp_make_type_desc(i64 %kind, i64 %id, i64 %count, ptr %args_words) {
entry:
  %d = call ptr @tsp_alloc(i64 32)
  store i64 %kind, ptr %d
  %idslot = getelementptr inbounds i64, ptr %d, i64 1
  store i64 %id, ptr %idslot
  %cslot = getelementptr inbounds i64, ptr %d, i64 2
  store i64 %count, ptr %cslot
  %aslot = getelementptr inbounds i64, ptr %d, i64 3
  %has_args = icmp sgt i64 %count, 0
  br i1 %has_args, label %copy, label %empty
copy:
  %bytes = mul i64 %count, 8
  %arr = call ptr @tsp_alloc(i64 %bytes)
  call void @llvm.memcpy.p0.p0.i64(ptr %arr, ptr %args_words, i64 %bytes, i1 false)
  store ptr %arr, ptr %aslot
  ret ptr %d
empty:
  store ptr null, ptr %aslot
  ret ptr %d
}

define internal ptr @tsp_make_class_desc(i64 %id, i64 %count, ptr %args_words) {
entry:
  %d = call ptr @tsp_make_type_desc(i64 1, i64 %id, i64 %count, ptr %args_words)
  ret ptr %d
}

define internal i64 @tsp_type_desc_equal(ptr %a, ptr %b) {
entry:
  %same = icmp eq ptr %a, %b
  br i1 %same, label %ret_true, label %non_null
non_null:
  %an = icmp eq ptr %a, null
  %bn = icmp eq ptr %b, null
  %anyn = or i1 %an, %bn
  br i1 %anyn, label %ret_false, label %compare
compare:
  %ka = load i64, ptr %a
  %kb = load i64, ptr %b
  %keq = icmp eq i64 %ka, %kb
  br i1 %keq, label %cmp_id, label %ret_false
cmp_id:
  %a1 = getelementptr inbounds i64, ptr %a, i64 1
  %b1 = getelementptr inbounds i64, ptr %b, i64 1
  %ia = load i64, ptr %a1
  %ib = load i64, ptr %b1
  %ieq = icmp eq i64 %ia, %ib
  br i1 %ieq, label %cmp_cnt, label %ret_false
cmp_cnt:
  %a2 = getelementptr inbounds i64, ptr %a, i64 2
  %b2 = getelementptr inbounds i64, ptr %b, i64 2
  %ca = load i64, ptr %a2
  %cb = load i64, ptr %b2
  %ceq = icmp eq i64 %ca, %cb
  br i1 %ceq, label %cmp_args, label %ret_false
cmp_args:
  %zero = icmp sle i64 %ca, 0
  br i1 %zero, label %ret_true, label %loop_start
loop_start:
  %a3 = getelementptr inbounds i64, ptr %a, i64 3
  %b3 = getelementptr inbounds i64, ptr %b, i64 3
  %aa = load ptr, ptr %a3
  %ab = load ptr, ptr %b3
  br label %loop
loop:
  %i = phi i64 [ 0, %loop_start ], [ %inext, %next ]
  %done = icmp sge i64 %i, %ca
  br i1 %done, label %ret_true, label %body
body:
  %as = getelementptr inbounds i64, ptr %aa, i64 %i
  %bs = getelementptr inbounds i64, ptr %ab, i64 %i
  %childa = load ptr, ptr %as
  %childb = load ptr, ptr %bs
  %eq = call i64 @tsp_type_desc_equal(ptr %childa, ptr %childb)
  %ok = icmp ne i64 %eq, 0
  br i1 %ok, label %next, label %ret_false
next:
  %inext = add i64 %i, 1
  br label %loop
ret_true:
  ret i64 1
ret_false:
  ret i64 0
}

define internal i64 @tsp_instanceof_desc(i64 %val, i64 %val_kind, ptr %desc) {
entry:
  %is_null = icmp eq ptr %desc, null
  br i1 %is_null, label %ret_false, label %dispatch
dispatch:
  %kind = load i64, ptr %desc
  %idslot = getelementptr inbounds i64, ptr %desc, i64 1
  %id = load i64, ptr %idslot
  %cslot = getelementptr inbounds i64, ptr %desc, i64 2
  %cnt = load i64, ptr %cslot
  %aslot = getelementptr inbounds i64, ptr %desc, i64 3
  %args = load ptr, ptr %aslot
  %is_prim = icmp eq i64 %kind, 0
  br i1 %is_prim, label %prim, label %check_class
prim:
  %is_obj = icmp eq i64 %id, 11
  br i1 %is_obj, label %prim_obj, label %prim_cmp
prim_cmp:
  %eq = icmp eq i64 %id, %val_kind
  %r0 = zext i1 %eq to i64
  ret i64 %r0
prim_obj:
  %nonzero = icmp ne i64 %val, 0
  %not_prim = icmp eq i64 %val_kind, 0
  %is_arr = icmp eq i64 %val_kind, 5
  %is_objk = icmp eq i64 %val_kind, 11
  %ok1 = or i1 %not_prim, %is_arr
  %ok2 = or i1 %ok1, %is_objk
  %ok3 = and i1 %nonzero, %ok2
  %r1 = zext i1 %ok3 to i64
  ret i64 %r1
check_class:
  %is_class = icmp eq i64 %kind, 1
  br i1 %is_class, label %class_ent, label %check_iface
class_ent:
  %vk_bad = icmp ne i64 %val_kind, 0
  br i1 %vk_bad, label %ret_false, label %class_zero
class_zero:
  %vz = icmp eq i64 %val, 0
  br i1 %vz, label %ret_false, label %class_match
class_match:
  %ins = call i64 @tsp_instanceof(i64 %val, i64 %id)
  %okc = icmp ne i64 %ins, 0
  br i1 %okc, label %class_args, label %ret_false
class_args:
  %noargs = icmp sle i64 %cnt, 0
  br i1 %noargs, label %ret_true, label %class_desc
class_desc:
  %odesc = call ptr @tsp_get_type_desc(i64 %val)
  %odesc_null = icmp eq ptr %odesc, null
  br i1 %odesc_null, label %ret_false, label %class_cmp
class_cmp:
  %eqd = call i64 @tsp_type_desc_equal(ptr %desc, ptr %odesc)
  ret i64 %eqd
check_iface:
  %is_iface = icmp eq i64 %kind, 2
  br i1 %is_iface, label %iface_ent, label %check_union
iface_ent:
  %ivk_bad = icmp ne i64 %val_kind, 0
  br i1 %ivk_bad, label %ret_false, label %iface_zero
iface_zero:
  %ivz = icmp eq i64 %val, 0
  br i1 %ivz, label %ret_false, label %iface_match
iface_match:
  %ifheap = call i64 @tsp_is_heap_ptr(i64 %val)
  %ifbad = icmp eq i64 %ifheap, 0
  br i1 %ifbad, label %ret_false, label %iface_read
iface_read:
  %iptr = inttoptr i64 %val to ptr
  %cid = load i64, ptr %iptr
  %res = call i64 @tsp_class_implements(i64 %cid, i64 %id)
  ret i64 %res
check_union:
  %is_union = icmp eq i64 %kind, 3
  br i1 %is_union, label %union_ent, label %check_inter
union_ent:
  %uzero = icmp sle i64 %cnt, 0
  br i1 %uzero, label %ret_false, label %union_start
union_start:
  br label %union_loop
union_loop:
  %ui = phi i64 [ 0, %union_start ], [ %uinext, %union_next ]
  %udone = icmp sge i64 %ui, %cnt
  br i1 %udone, label %ret_false, label %union_body
union_body:
  %uslot = getelementptr inbounds i64, ptr %args, i64 %ui
  %uchild = load ptr, ptr %uslot
  %ur = call i64 @tsp_instanceof_desc(i64 %val, i64 %val_kind, ptr %uchild)
  %uok = icmp ne i64 %ur, 0
  br i1 %uok, label %ret_true, label %union_next
union_next:
  %uinext = add i64 %ui, 1
  br label %union_loop
check_inter:
  %is_inter = icmp eq i64 %kind, 4
  br i1 %is_inter, label %inter_ent, label %check_array
inter_ent:
  %izero = icmp sle i64 %cnt, 0
  br i1 %izero, label %ret_true, label %inter_start
inter_start:
  br label %inter_loop
inter_loop:
  %ii = phi i64 [ 0, %inter_start ], [ %iinext, %inter_next ]
  %idone = icmp sge i64 %ii, %cnt
  br i1 %idone, label %ret_true, label %inter_body
inter_body:
  %islot = getelementptr inbounds i64, ptr %args, i64 %ii
  %ichild = load ptr, ptr %islot
  %ir = call i64 @tsp_instanceof_desc(i64 %val, i64 %val_kind, ptr %ichild)
  %iok = icmp ne i64 %ir, 0
  br i1 %iok, label %inter_next, label %ret_false
inter_next:
  %iinext = add i64 %ii, 1
  br label %inter_loop
check_array:
  %is_arrk = icmp eq i64 %kind, 5
  %is_tupk = icmp eq i64 %kind, 6
  %arrlike = or i1 %is_arrk, %is_tupk
  br i1 %arrlike, label %array_ent, label %ret_false
array_ent:
  %vk_arr = icmp eq i64 %val_kind, 5
  %arr_ok = icmp eq i64 %val_kind, 0
  %maybe = or i1 %vk_arr, %arr_ok
  br i1 %maybe, label %array_truecheck, label %ret_false
array_truecheck:
  %nz = icmp ne i64 %val, 0
  %r2 = zext i1 %vk_arr to i64
  %r3 = zext i1 %nz to i64
  %both = and i1 %vk_arr, %nz
  %r4 = zext i1 %both to i64
  ret i64 %r4
ret_true:
  ret i64 1
ret_false:
  ret i64 0
}
"#;
        let rendered = rtti
            .replace("@@CLASS_LEN@@", &table_len.to_string())
            .replace("@@PAIR_COUNT@@", &pair_count.to_string());
        out.push_str(&rendered);
        out.push('\n');
    }

    pub(in crate::emit) fn emit_function(&mut self, out: &mut String, function: &MirFunctionDecl) {
        self.fn_ctx = FunctionBuilder::new(function.boxed_locals.clone());
        self.fn_ctx.gen_fields = self
            .module
            .generator_field_maps
            .get(&function.name)
            .cloned()
            .unwrap_or_default();
        self.loop_labels.clear();
        self.match_contexts.clear();
        self.in_async_fn = function.is_async;
        self.reject_targets.clear();
        self.finally_stack.clear();
        for parameter in &function.parameters {
            self.fn_ctx.declare_param(parameter);
        }
        for type_param in &function.type_parameters {
            self.fn_ctx.declare_param(&format!("$type${type_param}"));
        }
        for capture in &function.captures {
            if !self.fn_ctx.has_local(capture) {
                self.fn_ctx.declare_capture(capture);
            }
        }
        if function.is_async {
            let async_reject = self.fn_ctx.fresh_label("async_reject");
            self.reject_targets.push(async_reject.clone());
            self.emit_statements(&function.body);
            if !self.fn_ctx.terminated {
                let p = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{p} = call i64 @tsp_promise_resolve(i64 0)"));
                self.fn_ctx.emit_ret(&p);
            }
            self.fn_ctx.emit_label(&async_reject);
            self.fn_ctx
                .push_inst("store i64 0, ptr @.tsp_rejected_flag");
            let err = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{err} = load i64, ptr @.tsp_rejected_val"));
            let rej = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{rej} = call i64 @tsp_promise_reject(i64 {err})"));
            self.fn_ctx.emit_ret(&rej);
            self.reject_targets.pop();
        } else {
            self.emit_statements(&function.body);
        }

        let mut param_list = vec!["ptr %env".to_owned()];
        let total_params = function.parameters.len() + function.type_parameters.len();
        for index in 0..total_params {
            param_list.push(format!("i64 %arg{index}"));
        }
        let fn_sym = user_fn_symbol(&function.name);
        let header = format!("define internal i64 {fn_sym}({})", param_list.join(", "));
        let rendered = std::mem::take(&mut self.fn_ctx).finish(&header);
        out.push_str(&rendered);

        // Emit uniform trampoline thunk `i64(ptr %env, i64 %argc, ptr %argv)`.
        let thunk_sym = user_thunk_symbol(&function.name);
        out.push_str(&format!(
            "define internal i64 {thunk_sym}(ptr %env, i64 %argc, ptr %argv) {{\nentry:\n"
        ));
        let mut call_args = vec!["ptr %env".to_owned()];
        let fixed_count = if function.has_rest {
            function.parameters.len().saturating_sub(1)
        } else {
            function.parameters.len()
        };
        for idx in 0..fixed_count {
            out.push_str(&format!(
                "  %a{idx} = call i64 @tsp_argv_get(i64 %argc, ptr %argv, i64 {idx})\n"
            ));
            call_args.push(format!("i64 %a{idx}"));
        }
        if function.has_rest {
            out.push_str(&format!(
                "  %rest_ptr = call ptr @tsp_array_from_argv(i64 %argc, ptr %argv, i64 {fixed_count})\n"
            ));
            out.push_str("  %rest_word = ptrtoint ptr %rest_ptr to i64\n");
            call_args.push("i64 %rest_word".to_owned());
        }
        for _ in 0..function.type_parameters.len() {
            call_args.push("i64 0".to_owned());
        }
        out.push_str(&format!(
            "  %res = call i64 {fn_sym}({})\n  ret i64 %res\n}}\n\n",
            call_args.join(", ")
        ));

        // Zero-capture functions get a constant closure record so passing them
        // as first-class values requires zero heap allocation.
        if function.captures.is_empty() {
            let clos_sym = user_closure_symbol(&function.name);
            out.push_str(&format!(
                "{clos_sym} = private constant {{ ptr, i64 }} {{ ptr {thunk_sym}, i64 0 }}\n\n"
            ));
        }
    }
}
