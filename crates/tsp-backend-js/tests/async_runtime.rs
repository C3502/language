use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tsp_backend_js::emit_module;

fn run_node(javascript: &str) -> Option<std::process::Output> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!(
        "tsp-backend-js-async-{}-{unique}-{sequence}.mjs",
        std::process::id(),
    ));
    std::fs::write(&file, javascript).expect("should write the generated module");
    let output = Command::new("node").arg(&file).output();
    let _ = std::fs::remove_file(&file);

    let output = match output {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if std::env::var_os("TSP_REQUIRE_NODE").is_some() {
                panic!("node was not found, but TSP_REQUIRE_NODE is set");
            }
            eprintln!("skipping node integration assertion: node was not found");
            return None;
        }
        Err(error) => panic!("failed to run node: {error}"),
    };

    Some(output)
}

fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn emit(source: &str) -> String {
    emit_module(source, std::path::Path::new("test.tsp")).unwrap_or_else(|diagnostics| {
        panic!("emission failed for source:\n{source}\ndiagnostics: {diagnostics:#?}")
    })
}

fn run_tsh(source: &str) -> String {
    emit(&format!(
        "import {{ Console }} from \"std/process\"\n\n{source}"
    ))
}

fn assert_run(source: &str, expected: &str) {
    let javascript = run_tsh(source);
    let Some(output) = run_node(&javascript) else {
        return;
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "node exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}\njavascript:\n{javascript}",
        output.status,
    );
    assert_eq!(normalize(&stdout), normalize(expected));
}

fn assert_trap(source: &str, expected: &str) {
    let javascript = run_tsh(source);
    let Some(output) = run_node(&javascript) else {
        return;
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "expected node to trap\nstdout:\n{stdout}\nstderr:\n{stderr}\njavascript:\n{javascript}",
    );
    assert!(
        stderr.contains(expected),
        "expected stderr to contain {expected:?}, got:\n{stderr}",
    );
    assert!(
        !stdout.contains("unreachable"),
        "trap must prevent subsequent statements from running:\n{stdout}",
    );
}

#[test]
fn promise_self_resolution_triggers_trap() {
    assert_trap(
        r#"
import { Promise } from "std/async"

const pending = Promise.withResolvers<Int>()
pending.resolve(pending.promise)
Console.info("unreachable")
"#,
        "a promise cannot resolve to itself",
    );

    assert_trap(
        r#"
import { Promise, Timer } from "std/async"

let self: Promise<Int, never> = Promise.resolve(0)
self = new Promise<Int>((resolve) => {
  Timer.timeout(1, () => { resolve(self) })
})
await self
Console.info("unreachable")
"#,
        "a promise cannot resolve to itself",
    );
}

#[test]
fn promise_all_fail_fast_and_empty_inputs() {
    assert_run(
        r#"
import { Promise, SettleMode } from "std/async"
import { Error } from "std"
import type { Array } from "std/collections"

async function main(): Promise<void, Error> {
  const empty: Array<Promise<Int, never>> = []
  const emptyValues = await Promise.all(empty)
  const emptySettled = await Promise.all(empty, SettleMode.AllSettled)
  Console.info(emptyValues.length.toString() + ":" + emptySettled.length.toString())

  const values = await Promise.all([3, Promise.resolve(2), 1])
  Console.info(values.join(","))

  let message = ""
  try {
    await Promise.all([Promise.reject(new Error("first")), Promise.resolve(2)])
  } catch (error: Error) {
    message = error.message
  }
  Console.info(message)

  let explicitMessage = ""
  try {
    await Promise.all([Promise.reject(new Error("explicit"))], SettleMode.FailFast)
  } catch (error: Error) {
    explicitMessage = error.message
  }
  Console.info(explicitMessage)
}

await main()
"#,
        "0:0\n3,2,1\nfirst\nexplicit\n",
    );
}

#[test]
fn promise_all_settled_collects_every_outcome() {
    assert_run(
        r#"
import { Promise, SettleMode } from "std/async"
import { Error } from "std"
import type { Array } from "std/collections"

function describe(result: Promise.SettledResult<Int, Error>): String {
  return match (result) {
    Promise.SettledResult.Fulfilled(value) => "F:" + value.toString(),
    Promise.SettledResult.Rejected(reason) => "R:" + reason.message,
  }
}

async function main(): Promise<void, Error> {
  const outcomes = await Promise.all(
    [Promise.resolve(1), Promise.reject(new Error("boom")), Promise.resolve(3)],
    SettleMode.AllSettled,
  )
  const parts: Array<String> = []
  for (const outcome of outcomes) {
    parts.push(describe(outcome))
  }
  Console.info(parts.join("|"))

  const fulfilled = await Promise.all([1, Promise.resolve(2)], SettleMode.AllSettled)
  Console.info(fulfilled.map((outcome) => describe(outcome)).join(","))
}

await main()
"#,
        "F:1|R:boom|F:3\nF:1,F:2\n",
    );
}

#[test]
fn promise_any_race_and_with_resolvers() {
    assert_run(
        r#"
import { Promise, Timer } from "std/async"
import { Error } from "std"
import type { Array } from "std/collections"

async function main(): Promise<void, Error> {
  const anyValue = await Promise.any([
    Promise.reject<Int, Error>(new Error("a")),
    Promise.resolve(5),
  ])
  Console.info("any:" + anyValue.toString())

  const empty: Array<Promise<Int, Error>> = []
  let emptyAny = ""
  try {
    await Promise.any(empty)
  } catch (error: Error) {
    emptyAny = error.name + ":" + error.message
  }
  Console.info("anyEmpty:" + emptyAny)

  let allRejected = ""
  try {
    await Promise.any([
      Promise.reject<Int, Error>(new Error("a")),
      Promise.reject<Int, Error>(new Error("b")),
    ])
  } catch (error: Error) {
    allRejected = error.name
  }
  Console.info("anyRejected:" + allRejected)

  const raced = await Promise.race([Timer.sleep(50).then(() => 1), Promise.resolve(2)])
  Console.info("race:" + raced.toString())

  const emptyRace = Promise.race(empty)
  const winner = await Promise.race([
    emptyRace.then(() => "raced"),
    Timer.sleep(2).then(() => "pending"),
  ])
  Console.info("raceEmpty:" + winner)

  const pending = Promise.withResolvers<Int, Error>()
  pending.resolve(7)
  Console.info("resolved:" + (await pending.promise).toString())

  const failing = Promise.withResolvers<Int, Error>()
  failing.reject(new Error("rejected"))
  let failingMessage = ""
  try {
    await failing.promise
  } catch (error: Error) {
    failingMessage = error.message
  }
  Console.info("rejected:" + failingMessage)
}

await main()
"#,
        "any:5\nanyEmpty:Error:All promises were rejected\nanyRejected:Error\nrace:2\nraceEmpty:pending\nresolved:7\nrejected:rejected\n",
    );
}

#[test]
fn abort_controller_and_signal_semantics() {
    assert_run(
        r#"
import { AbortController, AbortSignal, Promise } from "std/async"
import { Error } from "std"
import type { Array } from "std/collections"
import type { Optional } from "std/types"

function reasonText(reason: Optional<Error>): String {
  if (reason === undefined) return "none"
  return reason.message
}

async function main(): Promise<void, Error> {
  const controller = new AbortController()
  const calls: Array<String> = []
  const first = controller.signal.onAbort((reason) => {
    calls.push("first:" + reasonText(reason))
  })
  const second = controller.signal.onAbort(() => {
    calls.push("second")
  })
  const third = controller.signal.onAbort(() => {
    calls.push("third")
  })
  first.dispose()
  first.dispose()
  controller.abort(new Error("stop"))
  controller.abort(new Error("again"))
  controller.dispose()
  second.dispose()
  third.dispose()
  Console.info(calls.join(","))
  Console.info(
    controller.signal.aborted.toString() + ":" + reasonText(controller.signal.reason),
  )

  let late = ""
  const lateRegistration = controller.signal.onAbort((reason) => {
    late = "late:" + reasonText(reason)
  })
  lateRegistration.dispose()
  Console.info(late)

  const waited = await controller.signal.waitAborted()
  Console.info("wait:" + reasonText(waited))

  const disposed = new AbortController()
  disposed.dispose()
  Console.info(
    "dispose:" + disposed.signal.aborted.toString() + ":" + reasonText(disposed.signal.reason),
  )

  const withReason = AbortSignal.abort(new Error("already"))
  const withoutReason = AbortSignal.abort()
  Console.info(
    "static:" + withReason.aborted.toString() + ":" + reasonText(withReason.reason) +
    ":" + withoutReason.aborted.toString() + ":" + reasonText(withoutReason.reason),
  )
  const waitedWithoutReason = await withoutReason.waitAborted()
  Console.info("staticWait:" + reasonText(waitedWithoutReason))

  const waiting = new AbortController()
  const waitingPromise = waiting.signal.waitAborted()
  let notified = ""
  waiting.signal.onAbort((reason) => {
    notified = reasonText(reason)
  })
  waiting.abort(new Error("later"))
  Console.info("liveWait:" + reasonText(await waitingPromise) + ":" + notified)
}

await main()
"#,
        "second,third\ntrue:stop\nlate:stop\nwait:stop\ndispose:true:none\nstatic:true:already:true:none\nstaticWait:none\nliveWait:later:later\n",
    );
}

#[test]
fn abort_signal_timeout_and_any() {
    assert_run(
        r#"
import { AbortController, AbortSignal, Promise, Timer } from "std/async"
import { Error } from "std"
import type { Array } from "std/collections"
import type { Optional } from "std/types"

function reasonText(reason: Optional<Error>): String {
  if (reason === undefined) return "none"
  return reason.message
}

async function main(): Promise<void, Error> {
  const timed = AbortSignal.timeout(5)
  Console.info("initial:" + timed.aborted.toString())
  const reason = await timed.waitAborted()
  Console.info("timed:" + timed.aborted.toString() + ":" + reasonText(reason))

  const first = new AbortController()
  const second = new AbortController()
  const combined = AbortSignal.any([first.signal, second.signal])
  Console.info("initial:" + combined.aborted.toString())
  second.abort(new Error("second"))
  first.abort(new Error("first"))
  Console.info(
    "combined:" + combined.aborted.toString() + ":" + reasonText(combined.reason),
  )

  const pre = AbortSignal.any([AbortSignal.abort(new Error("pre")), first.signal])
  Console.info("pre:" + pre.aborted.toString() + ":" + reasonText(pre.reason))

  const empty: Array<AbortSignal> = []
  const none = AbortSignal.any(empty)
  const winner = await Promise.race([
    none.waitAborted().then(() => "aborted"),
    Timer.sleep(2).then(() => "pending"),
  ])
  Console.info("empty:" + none.aborted.toString() + ":" + winner)
}

await main()
"#,
        "initial:false\ntimed:true:The operation was aborted due to timeout\ninitial:false\ncombined:true:second\npre:true:pre\nempty:false:pending\n",
    );
}

#[test]
fn timer_sleep_and_signal_cancellation() {
    assert_run(
        r#"
import { AbortController, AbortSignal, Promise, Timer } from "std/async"
import { Error } from "std"

async function main(): Promise<void, Error> {
  await Timer.sleep(1)
  Console.info("slept")

  const controller = new AbortController()
  const waiting = Timer.sleep(50, controller.signal)
  controller.abort(new Error("cancel sleep"))
  let message = ""
  try {
    await waiting
  } catch (error: Error) {
    message = error.message
  }
  Console.info("cancel:" + message)

  const withoutReason = new AbortController()
  const second = Timer.sleep(50, withoutReason.signal)
  withoutReason.abort()
  let fallback = ""
  try {
    await second
  } catch (error: Error) {
    fallback = error.message
  }
  Console.info("fallback:" + fallback)

  let preAborted = ""
  try {
    await Timer.sleep(50, AbortSignal.abort(new Error("pre")))
  } catch (error: Error) {
    preAborted = error.message
  }
  Console.info("pre:" + preAborted)
}

await main()
"#,
        "slept\ncancel:cancel sleep\nfallback:Aborted\npre:pre\n",
    );
}

#[test]
fn timer_timeout_callback_using_reset_and_active() {
    assert_run(
        r#"
import { Promise, Timer } from "std/async"
import { Error } from "std"

async function main(): Promise<void, Error> {
  let fired = 0
  const timer = Timer.timeout(2, () => { fired += 1 })
  Console.info("active:" + timer.active.toString())
  await Timer.sleep(30)
  Console.info("fired:" + fired.toString() + ":" + timer.active.toString())

  timer.reset(2)
  Console.info("resetActive:" + timer.active.toString())
  await Timer.sleep(30)
  Console.info("resetFired:" + fired.toString() + ":" + timer.active.toString())

  timer.reset()
  Console.info("reuseDelay:" + timer.active.toString())
  timer.dispose()
  timer.dispose()
  Console.info("disposed:" + timer.active.toString())

  timer.reset(2)
  Console.info("reactivated:" + timer.active.toString())
  await Timer.sleep(30)
  Console.info("reactivatedFired:" + fired.toString() + ":" + timer.active.toString())

  let scopedFired = false
  {
    using scoped = Timer.timeout(2, () => { scopedFired = true })
    Console.info("scopedActive:" + scoped.active.toString())
  }
  await Timer.sleep(30)
  Console.info("scopedFired:" + scopedFired.toString())
}

await main()
"#,
        "active:true\nfired:1:false\nresetActive:true\nresetFired:2:false\nreuseDelay:true\ndisposed:false\nreactivated:true\nreactivatedFired:3:false\nscopedActive:true\nscopedFired:false\n",
    );
}

#[test]
fn timer_timeout_attaches_limit_to_promise() {
    assert_run(
        r#"
import { Promise, Timer } from "std/async"
import { Error } from "std"

async function main(): Promise<void, Error> {
  const value = await Timer.timeout(1000, Promise.resolve(7))
  Console.info("value:" + value.toString())

  let taskError = ""
  try {
    await Timer.timeout(1000, Promise.reject(new Error("task")))
  } catch (error: Error) {
    taskError = error.message
  }
  Console.info("taskError:" + taskError)

  const pending = Promise.withResolvers<Int>()
  let timeoutMessage = ""
  try {
    await Timer.timeout(2, pending.promise)
  } catch (error: Error) {
    timeoutMessage = error.message
  }
  Console.info("timeout:" + timeoutMessage)
}

await main()
"#,
        "value:7\ntaskError:task\ntimeout:Operation timed out\n",
    );
}

#[test]
fn timer_interval_yields_ticks_and_stops_on_early_exit() {
    assert_run(
        r#"
import { Promise, Timer } from "std/async"
import { Error } from "std"

async function collect(): Promise<String, Error> {
  let text = ""
  for await (const tick of Timer.interval(1)) {
    text += tick.toString()
    if (tick === 1) return text
  }
  return text
}

async function main(): Promise<void, Error> {
  let ticks = ""
  for await (const tick of Timer.interval(1)) {
    ticks += tick.toString()
    if (tick === 2) break
  }
  Console.info("break:" + ticks)
  Console.info("return:" + (await collect()))
}

await main()
"#,
        "break:012\nreturn:01\n",
    );
}

#[test]
fn timer_interval_signal_cancellation() {
    assert_run(
        r#"
import { AbortController, AbortSignal, Promise, Timer } from "std/async"
import { Error } from "std"

async function main(): Promise<void, Error> {
  const controller = new AbortController()
  let ticks = ""
  let message = ""
  try {
    for await (const tick of Timer.interval(1, controller.signal)) {
      ticks += tick.toString()
      if (tick === 1) controller.abort(new Error("stopped"))
    }
  } catch (error: Error) {
    message = error.message
  }
  Console.info("signal:" + ticks + ":" + message)

  let preMessage = ""
  try {
    for await (const tick of Timer.interval(1, AbortSignal.abort())) {
      preMessage = "yielded"
    }
  } catch (error: Error) {
    preMessage = error.message
  }
  Console.info("pre:" + preMessage)

  const withoutReason = new AbortController()
  let fallback = ""
  try {
    for await (const tick of Timer.interval(1, withoutReason.signal)) {
      withoutReason.abort()
    }
  } catch (error: Error) {
    fallback = error.message
  }
  Console.info("fallback:" + fallback)
}

await main()
"#,
        "signal:01:stopped\npre:Aborted\nfallback:Aborted\n",
    );
}

#[test]
fn negative_milliseconds_trigger_trap() {
    assert_trap(
        r#"
import { Timer } from "std/async"
Timer.sleep(-1)
Console.info("unreachable")
"#,
        "milliseconds must be nonnegative",
    );
    assert_trap(
        r#"
import { Timer } from "std/async"
Timer.timeout(-1, () => {})
Console.info("unreachable")
"#,
        "milliseconds must be nonnegative",
    );
    assert_trap(
        r#"
import { Timer } from "std/async"
Timer.interval(-1)
Console.info("unreachable")
"#,
        "milliseconds must be nonnegative",
    );
    assert_trap(
        r#"
import { Timer } from "std/async"
const timer = Timer.timeout(10, () => {})
timer.reset(-1)
Console.info("unreachable")
"#,
        "milliseconds must be nonnegative",
    );
    assert_trap(
        r#"
import { AbortSignal } from "std/async"
AbortSignal.timeout(-1)
Console.info("unreachable")
"#,
        "milliseconds must be nonnegative",
    );
}
