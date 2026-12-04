//! Process standard library module (`std/process`).
//!
//! Import these declarations explicitly. They describe the host process
//! surface that a compiled program can observe: standard output. The module
//! has no ambient members and does not participate in the Prelude.
//!
//! Only the surface required by a standalone executable is declared here.
//! File, network, and environment access remain deferred.

/**
 * Standard output and diagnostics for a standalone program.
 *
 * A compiled executable writes through this namespace. Without a host
 * process, such as a browser or an embedded runtime instance, the output
 * destination is defined by that host.
 */
export namespace Console {
  /**
   * Writes one line of text to standard output.
   *
   * The message is written as UTF-8 followed by a single line feed. The
   * function does not format or inspect the message, and it never fails: a
   * closed or broken output stream is a host-level fault rather than a
   * recoverable error.
   * @param message The text to write.
   * @example `Console.log("Hello, world!")` prints `Hello, world!`.
   */
  export function log(message: String): void
}
