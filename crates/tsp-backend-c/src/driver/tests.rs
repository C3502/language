use super::*;

#[test]
fn split_command_spec_handles_multiple_words_and_quotes() {
    assert_eq!(split_command_spec("ccache clang"), ["ccache", "clang"]);
    assert_eq!(
        split_command_spec("  ccache   /usr/bin/clang  "),
        ["ccache", "/usr/bin/clang"]
    );
    assert_eq!(
        split_command_spec("\"/opt/My Tools/clang\" -target x86_64"),
        ["/opt/My Tools/clang", "-target", "x86_64"]
    );
    assert_eq!(
        split_command_spec("'ccache' \"clang -wrapper\""),
        ["ccache", "clang -wrapper"]
    );
    assert!(split_command_spec("   ").is_empty());
    assert_eq!(Compiler::from_spec("   "), None);
    let compiler = Compiler::from_spec("ccache clang").expect("compiler spec");
    assert_eq!(compiler.program, "ccache");
    assert_eq!(compiler.leading_args, ["clang"]);
    assert_eq!(compiler.display(), "ccache clang");
}

#[test]
fn runtime_cache_key_covers_compiler_and_build_flags() {
    let compiler: &'static Compiler = Box::leak(Box::new(Compiler {
        program: "ccache".to_string(),
        leading_args: vec!["clang".to_string()],
    }));
    let toolchain = Toolchain {
        compiler,
        use_boehm: false,
        boehm_flags: BoehmFlags::default(),
    };
    let options = NativeOptions {
        opt_level: 0,
        sanitize: false,
        use_boehm_gc: Some(false),
    };
    let key = runtime_cache_key(&toolchain, &options);
    assert_eq!(key.len(), 16);
    assert_eq!(key, runtime_cache_key(&toolchain, &options));

    let optimized = NativeOptions {
        opt_level: 2,
        ..options.clone()
    };
    let sanitized = NativeOptions {
        sanitize: true,
        ..options.clone()
    };
    assert_ne!(key, runtime_cache_key(&toolchain, &optimized));
    assert_ne!(key, runtime_cache_key(&toolchain, &sanitized));

    let with_gc = Toolchain {
        compiler,
        use_boehm: true,
        boehm_flags: BoehmFlags {
            compile: vec!["-I/gc".to_string()],
            ..BoehmFlags::default()
        },
    };
    assert_ne!(key, runtime_cache_key(&with_gc, &options));

    let other_compiler: &'static Compiler = Box::leak(Box::new(Compiler {
        program: "clang".to_string(),
        leading_args: Vec::new(),
    }));
    let other_toolchain = Toolchain {
        compiler: other_compiler,
        use_boehm: false,
        boehm_flags: BoehmFlags::default(),
    };
    assert_ne!(key, runtime_cache_key(&other_toolchain, &options));
}
