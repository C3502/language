/**
 * Process and console standard library module (`std/process`).
 *
 * Provides levelled console output and a model of the current host process.
 * Import these declarations explicitly; they are not part of the Prelude.
 * Subprocess spawning and standard-stream piping are deferred to a future
 * system module.
 */

import type { Optional } from "std/types"
import type { ReadonlyArray } from "std/collections"

/**
 * Levelled diagnostic output for a standalone program.
 *
 * A compiled executable writes through this namespace. Without a host
 * process, such as a browser or an embedded runtime instance, the output
 * destination and level filtering are defined by that host. None of the
 * functions format or inspect the message, and none fails: a closed or broken
 * output stream is a host-level fault rather than a recoverable error.
 */
export namespace Console {
  /**
   * Writes one informational line to standard output.
   *
   * The message is written as UTF-8 followed by a single line feed.
   * @param message The text to write.
   * @example `Console.info("Hello, world!")`
   */
  export function info(message: String): void

  /**
   * Writes one warning line to standard error.
   *
   * The message is written as UTF-8 followed by a single line feed.
   * @param message The text to write.
   * @example `Console.warn("Deprecated option")`
   */
  export function warn(message: String): void

  /**
   * Writes one error line to standard error.
   *
   * The message is written as UTF-8 followed by a single line feed.
   * @param message The text to write.
   * @example `Console.error("Unrecoverable state")`
   */
  export function error(message: String): void
}

/**
 * The current host process.
 *
 * A process is modeled as a class rather than a namespace so that future
 * subprocess trees can extend the model. Obtain the current process with
 * `Process.getCurrentProcess()`.
 */
export class Process {
  /**
   * Processes are obtained through `Process.getCurrentProcess()`.
   */
  private constructor()

  /**
   * Returns the current host process.
   * @returns The singleton process instance for this runtime.
   * @example `const process = Process.getCurrentProcess()`
   */
  static getCurrentProcess(): Process

  /**
   * Returns the arguments supplied when the process was started.
   * @returns A read-only snapshot of the argument list.
   */
  getArguments(): ReadonlyArray<String>

  /**
   * Reads an environment variable from the current process.
   * @param name The environment variable name.
   * @returns The variable's value, or `undefined` when it is not set.
   * @example `const home: Optional<String> = process.getEnvironmentVariable("HOME")`
   */
  getEnvironmentVariable(name: String): Optional<String>

  /**
   * Returns the current working directory of the process.
   * @returns The absolute path of the current working directory.
   */
  getCurrentWorkingDirectory(): String

  /**
   * Terminates the process.
   * @param code The exit status code. Defaults to `0`, indicating success.
   * @returns Never returns, because the process terminates.
   * @example `process.exit(1)`
   */
  exit(code?: Int): never
}
