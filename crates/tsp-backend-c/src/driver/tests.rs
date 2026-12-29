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
