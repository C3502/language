use crate::vm::abi::VmValue;

thread_local! {
    static PROGRAM_ARGS: std::cell::RefCell<Vec<VmValue>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

pub fn set_program_args(args: &[String]) {
    PROGRAM_ARGS.with(|values| {
        *values.borrow_mut() = args
            .iter()
            .map(|value| crate::vm::primitive::str_from_str(value))
            .collect();
    });
}

pub fn get_program_args() -> VmValue {
    PROGRAM_ARGS.with(|values| crate::vm::array::array_new(&values.borrow()))
}
