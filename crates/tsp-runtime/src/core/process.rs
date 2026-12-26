//! Portable process helpers shared by native hosts.

use std::env;
use std::io::{self, Write};
use std::path::PathBuf;

pub fn environment(name: &str) -> Option<String> {
    env::var(name).ok()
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
