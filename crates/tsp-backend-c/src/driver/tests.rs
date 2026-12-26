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
    assert_eq!(
        split_command_spec(r#"ccache clang\ wrapper"#),
        ["ccache", "clang wrapper"]
    );
    assert_eq!(
        split_command_spec(r#""clang \"wrapped\"""#),
        [r#"clang "wrapped""#]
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
        target: "x86_64-unknown-linux-gnu",
        linker: LinkerFlavor::Elf,
        use_boehm: false,
        boehm_flags: BoehmFlags::default(),
    };
    let options = NativeOptions {
        opt_level: 0,
        sanitize: false,
        use_boehm_gc: Some(false),
        interrupt: None,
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
        target: toolchain.target,
        linker: toolchain.linker,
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
        target: toolchain.target,
        linker: toolchain.linker,
        use_boehm: false,
        boehm_flags: BoehmFlags::default(),
    };
    assert_ne!(key, runtime_cache_key(&other_toolchain, &options));

    let other_target = Toolchain {
        target: "x86_64-pc-windows-msvc",
        linker: LinkerFlavor::WindowsMsvc,
        ..toolchain
    };
    assert_ne!(key, runtime_cache_key(&other_target, &options));
}

#[test]
fn windows_link_flags_follow_the_compiler_target() {
    let link = |triple, sanitize| {
        let mut command = Command::new("clang");
        LinkerFlavor::from_target(triple).link_system_libraries(
            &mut command,
            &NativeOptions {
                opt_level: 2,
                sanitize,
                ..NativeOptions::default()
            },
        );
        command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    let msvc = link("x86_64-pc-windows-msvc", false);
    let mingw = link("x86_64-w64-mingw32", false);
    let gnu = link("x86_64-w64-windows-gnu", false);
    assert_eq!(mingw, gnu);
    for flags in [&msvc, &gnu] {
        for library in ["-lws2_32", "-luserenv", "-lbcrypt", "-lntdll", "-ladvapi32"] {
            assert!(flags.iter().any(|arg| arg == library));
        }
        assert!(!flags.iter().any(|arg| arg.ends_with(".lib")));
    }
    assert!(msvc.ends_with(&["-Wl,/OPT:REF".into(), "-Wl,/OPT:ICF".into()]));
    assert!(gnu.ends_with(&["-Wl,--gc-sections".into(), "-Wl,-s".into()]));
    assert!(link("x86_64-w64-windows-gnu", true).ends_with(&["-Wl,--gc-sections".into()]));
    assert_eq!(
        LinkerFlavor::WindowsGnu.rust_target("x86_64-w64-mingw32"),
        Some("x86_64-pc-windows-gnu".to_owned())
    );
    assert_eq!(
        LinkerFlavor::Elf.rust_target("aarch64-linux-gnu"),
        Some("aarch64-unknown-linux-gnu".to_owned())
    );
    assert_eq!(
        LinkerFlavor::Darwin.rust_target("x86_64-apple-darwin"),
        Some("x86_64-apple-darwin".to_owned())
    );
}

#[test]
fn archivers_use_native_output_syntax() {
    let archive = Path::new("some directory/tsp.lib");
    let command = archiver_command(Path::new("llvm-ar"), archive, false);
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        ["rcs", "some directory/tsp.lib"]
    );
    let command = archiver_command(Path::new("lib.exe"), archive, true);
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        ["/NOLOGO", "/OUT:some directory/tsp.lib"]
    );
}

#[cfg(unix)]
#[test]
fn interrupt_does_not_wait_for_inherited_pipe_handles() {
    use std::sync::atomic::AtomicBool;
    use std::thread;
    use std::time::Duration;

    let interrupted = std::sync::Arc::new(AtomicBool::new(false));
    let flag = interrupted.clone();
    let worker = thread::spawn(move || {
        let mut command = Command::new("sh");
        // Keep a descendant holding the inherited pipes after the shell's
        // process group is killed.  `setsid` is not present on every Unix
        // host, so gracefully fall back to an ordinary child there.
        command.args([
            "-c",
            "if command -v setsid >/dev/null 2>&1; then setsid sh -c 'sleep 30' & else sleep 30 & fi; wait",
        ]);
        run_command_interruptible(&mut command, Some(&flag), "pipe-test")
    });
    thread::sleep(Duration::from_millis(100));
    interrupted.store(true, std::sync::atomic::Ordering::SeqCst);
    let started = std::time::Instant::now();
    let result = worker.join().expect("driver thread");
    assert_eq!(result, Err(INTERRUPTED_MESSAGE.to_owned()));
    assert!(started.elapsed() < Duration::from_secs(2));
}
