//! Portable process helpers shared by native hosts.

use std::env;
use std::io::{self, Write};
use std::path::PathBuf;

pub fn environment(name: &str) -> Option<String> {
    // `var` drops variables whose value is not valid UTF-8.  The native
    // Process API must distinguish those present values from a missing
    // variable, so obtain the platform string first and only then decode it
    // lossily.
    env::var_os(name).map(|value| value.to_string_lossy().into_owned())
}
pub fn current_dir() -> io::Result<PathBuf> {
    env::current_dir()
}
pub fn exit(code: i32) -> ! {
    std::process::exit(code)
}
pub fn flush_stdout() -> io::Result<()> {
    io::stdout().flush()
}
pub fn flush_stderr() -> io::Result<()> {
    io::stderr().flush()
}

#[cfg(test)]
mod tests {
    use super::environment;
    use std::env;

    #[test]
    fn environment_preserves_missing_and_empty_values() {
        let name = format!("TSP_RUNTIME_PROCESS_TEST_{}_EMPTY", std::process::id());
        env::remove_var(&name);
        assert_eq!(environment(&name), None);

        env::set_var(&name, "");
        assert_eq!(environment(&name), Some(String::new()));
        env::remove_var(name);
    }

    #[cfg(unix)]
    #[test]
    fn environment_lossily_decodes_invalid_unix_bytes() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let name = format!("TSP_RUNTIME_PROCESS_TEST_{}_INVALID", std::process::id());
        env::set_var(&name, OsString::from_vec(vec![b'a', 0xff, b'b']));
        assert_eq!(environment(&name), Some("a\u{fffd}b".to_owned()));
        env::remove_var(name);
    }
}
