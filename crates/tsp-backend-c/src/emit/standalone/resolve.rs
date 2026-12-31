//! Fixpoint resolution for member, index, array, and method constraints.

use tsp_ir::{ClassId, CoreProgram};
use tsp_sema::ty::TypeId;

use super::constraints::Constraints;
use super::types::{array_elem_kind, return_key, scalar_to_array_elem, ArrElem, Owners, ValueKind};

impl Constraints {
    pub(crate) fn resolve(&mut self, program: &CoreProgram, owners: &Owners) -> Result<(), ()> {
        loop {
            let mut changed = false;
            for index in 0..self.member_reads.len() {
                if self.member_reads[index].resolved {
                    continue;
                }
                let object_ty = self.member_reads[index].object_ty;
                let member = self.member_reads[index].member.clone();
                let result_ty = self.member_reads[index].result_ty;
                let Some(kind) = self.kind(object_ty) else {
                    continue;
                };
                match kind {
                    ValueKind::Class(class) => {
                        let field = field_type(program, class, &member).ok_or(())?;
                        changed |= self.unify(field, result_ty)?;
                    }
                    ValueKind::Array(_) if member == "length" => {
                        changed |= self.fix(result_ty, ValueKind::Int)?;
                    }
                    _ => return Err(()),
                }
                self.member_reads[index].resolved = true;
            }
            for index in 0..self.member_writes.len() {
                if self.member_writes[index].resolved {
                    continue;
                }
                let object_ty = self.member_writes[index].object_ty;
                let member = self.member_writes[index].member.clone();
                let value_ty = self.member_writes[index].value_ty;
                let Some(kind) = self.kind(object_ty) else {
                    continue;
                };
                let ValueKind::Class(class) = kind else {
                    return Err(());
                };
                let field = field_type(program, class, &member).ok_or(())?;
                changed |= self.unify(field, value_ty)?;
                self.member_writes[index].resolved = true;
            }
            for index in 0..self.index_reads.len() {
                if self.index_reads[index].resolved {
                    continue;
                }
                let object_ty = self.index_reads[index].object_ty;
                let index_ty = self.index_reads[index].index_ty;
                let result_ty = self.index_reads[index].result_ty;
                let Some(ValueKind::Array(elem)) = self.kind(object_ty) else {
                    if self.kind(object_ty).is_some() {
                        return Err(());
                    }
                    continue;
                };
                changed |= self.fix(index_ty, ValueKind::Int)?;
                let element_kind = array_elem_kind(elem);
                if self.kind(result_ty).is_none() {
                    changed |= self.fix(result_ty, element_kind)?;
                } else if self.kind(result_ty) != Some(element_kind) {
                    return Err(());
                }
                self.index_reads[index].resolved = true;
            }
            for index in 0..self.index_writes.len() {
                if self.index_writes[index].resolved {
                    continue;
                }
                let object_ty = self.index_writes[index].object_ty;
                let index_ty = self.index_writes[index].index_ty;
                let value_ty = self.index_writes[index].value_ty;
                let Some(ValueKind::Array(elem)) = self.kind(object_ty) else {
                    if self.kind(object_ty).is_some() {
                        return Err(());
                    }
                    continue;
                };
                changed |= self.fix(index_ty, ValueKind::Int)?;
                if self.kind(value_ty).is_none() {
                    changed |= self.fix(value_ty, array_elem_kind(elem))?;
                } else if self.kind(value_ty) != Some(array_elem_kind(elem)) {
                    return Err(());
                }
                self.index_writes[index].resolved = true;
            }
            for index in 0..self.make_arrays.len() {
                if self.make_arrays[index].resolved {
                    continue;
                }
                let result_ty = self.make_arrays[index].result_ty;
                let elem = if let Some(element_ty) = self.make_arrays[index].element_ty {
                    let Some(element_kind) = self.kind(element_ty) else {
                        continue;
                    };
                    scalar_to_array_elem(element_kind).ok_or(())?
                } else if let Some(kind) = self.kind(result_ty) {
                    match kind {
                        ValueKind::Array(elem) => elem,
                        _ => return Err(()),
                    }
                } else {
                    let root = self.find(result_ty);
                    let inferred = self.infer_empty_array_elem(root)?;
                    let Some(elem) = inferred else {
                        continue;
                    };
                    elem
                };
                changed |= self.fix(result_ty, ValueKind::Array(elem))?;
                self.make_arrays[index].resolved = true;
            }
            for index in 0..self.method_calls.len() {
                if self.method_calls[index].resolved {
                    continue;
                }
                let object_ty = self.method_calls[index].object_ty;
                let method = self.method_calls[index].method.clone();
                let arg_tys = self.method_calls[index].arg_tys.clone();
                let result_ty = self.method_calls[index].result_ty;
                let Some(kind) = self.kind(object_ty) else {
                    continue;
                };
                match kind {
                    ValueKind::Array(elem) => match method.as_str() {
                        "push" => {
                            if arg_tys.len() != 1 {
                                return Err(());
                            }
                            let element_kind = array_elem_kind(elem);
                            if self.kind(arg_tys[0]).is_none() {
                                changed |= self.fix(arg_tys[0], element_kind)?;
                            } else if self.kind(arg_tys[0]) != Some(element_kind) {
                                return Err(());
                            }
                            changed |= self.fix(result_ty, ValueKind::Int)?;
                        }
                        "pop" => {
                            if !arg_tys.is_empty() {
                                return Err(());
                            }
                        }
                        _ => return Err(()),
                    },
                    ValueKind::Class(class) => {
                        let function_id = *owners.class_methods.get(&(class, method)).ok_or(())?;
                        let function = program.function(function_id).ok_or(())?;
                        if function.params.len() != arg_tys.len() {
                            return Err(());
                        }
                        for (arg_ty, param) in arg_tys.iter().zip(&function.params) {
                            changed |= self.unify(*arg_ty, param.ty)?;
                        }
                        changed |= self.unify(result_ty, return_key(function, owners))?;
                    }
                    _ => return Err(()),
                }
                self.method_calls[index].resolved = true;
            }
            if !changed {
                break;
            }
        }
        let unresolved = self.member_reads.iter().any(|item| !item.resolved)
            || self.member_writes.iter().any(|item| !item.resolved)
            || self.index_reads.iter().any(|item| !item.resolved)
            || self.index_writes.iter().any(|item| !item.resolved)
            || self.make_arrays.iter().any(|item| !item.resolved)
            || self.method_calls.iter().any(|item| !item.resolved);
        if unresolved {
            return Err(());
        }
        Ok(())
    }

    pub(crate) fn infer_empty_array_elem(&mut self, root: TypeId) -> Result<Option<ArrElem>, ()> {
        let mut result = None;
        let index_reads = self
            .index_reads
            .iter()
            .map(|item| (item.object_ty, item.result_ty))
            .collect::<Vec<_>>();
        for (object_ty, result_ty) in index_reads {
            if self.find(object_ty) != root {
                continue;
            }
            let Some(kind) = self.kind(result_ty) else {
                continue;
            };
            let elem = scalar_to_array_elem(kind).ok_or(())?;
            if result
                .replace(elem)
                .is_some_and(|previous| previous != elem)
            {
                return Err(());
            }
        }
        let index_writes = self
            .index_writes
            .iter()
            .map(|item| (item.object_ty, item.value_ty))
            .collect::<Vec<_>>();
        for (object_ty, value_ty) in index_writes {
            if self.find(object_ty) != root {
                continue;
            }
            let Some(kind) = self.kind(value_ty) else {
                continue;
            };
            let elem = scalar_to_array_elem(kind).ok_or(())?;
            if result
                .replace(elem)
                .is_some_and(|previous| previous != elem)
            {
                return Err(());
            }
        }
        let pushes = self
            .method_calls
            .iter()
            .filter(|item| item.method == "push" && item.arg_tys.len() == 1)
            .map(|item| (item.object_ty, item.arg_tys[0]))
            .collect::<Vec<_>>();
        for (object_ty, arg_ty) in pushes {
            if self.find(object_ty) != root {
                continue;
            }
            let Some(kind) = self.kind(arg_ty) else {
                continue;
            };
            let elem = scalar_to_array_elem(kind).ok_or(())?;
            if result
                .replace(elem)
                .is_some_and(|previous| previous != elem)
            {
                return Err(());
            }
        }
        Ok(result)
    }
}

pub(crate) fn field_type(program: &CoreProgram, class: ClassId, member: &str) -> Option<TypeId> {
    program
        .class(class)?
        .fields
        .iter()
        .find(|field| field.name == member)
        .map(|field| field.ty)
}
