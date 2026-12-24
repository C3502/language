//! Compile-time macro execution support for `std/time`, `std/encoding` and
//! `std/async` (including `async macro` / `await`).

use tsp::ast::*;

fn messages(diagnostics: &[tsp::Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

fn expand_ok(source: &str) -> SourceFile {
    tsp::expand(source).unwrap_or_else(|diagnostics| panic!("{}", messages(&diagnostics)))
}

fn expand_err(source: &str) -> String {
    match tsp::expand(source) {
        Ok(_) => panic!("expected macro expansion to fail"),
        Err(diagnostics) => messages(&diagnostics),
    }
}

fn class_names(file: &SourceFile) -> Vec<&str> {
    file.statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Class(class) => Some(class.name.name.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn time_named_imports_parse_create_and_derive_dates() {
    let expanded = expand_ok(
        r##"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { Error } from "std"
import { Ordering } from "std/operator"
import { Promise } from "std/async"
import { Date, Month, Weekday } from "std/time"

async macro Check(node: ClassDeclaration): Promise<ClassDeclaration, Error> {
  const parsed = await Date.parse("2024-02-29T12:34:56.789Z")
  const created = await Date.create(2024, Month.February, 29, 12, 34, 56, 789, 0)
  const epoch = Date.fromTimestamp(0)
  const nextMillisecond = Date.fromTimestamp(1)
  const withYear = await parsed.withYear(2028)
  const withMonth = await parsed.withMonth(Month.March)
  const withDay = await parsed.withDay(1)
  const withHour = await parsed.withHour(1)
  const withMinute = await parsed.withMinute(2)
  const withSecond = await parsed.withSecond(3)
  const withMillisecond = await parsed.withMillisecond(123)
  const added = parsed.addMilliseconds(1000)
  const utc = parsed.toUtc()
  const local = parsed.toLocal()
  const hash = parsed.hashCode()

  let leapMessage = ""
  try {
    await parsed.withYear(2025)
  } catch (error) {
    leapMessage = error.message
  }
  let createMessage = ""
  try {
    await Date.create(2023, Month.February, 29)
  } catch (error) {
    createMessage = error.message
  }
  let monthMessage = ""
  try {
    await Date.create(2024, 13, 1)
  } catch (error) {
    monthMessage = error.message
  }
  let hourMessage = ""
  try {
    await Date.create(2024, 1, 1, 24, 0, 0)
  } catch (error) {
    hourMessage = error.message
  }
  let offsetMessage = ""
  try {
    await Date.create(2024, 1, 1, 0, 0, 0, 0, 900)
  } catch (error) {
    offsetMessage = error.message
  }
  let calendarMessage = ""
  try {
    await Date.parse("2024-02-30T00:00:00Z")
  } catch (error) {
    calendarMessage = error.message
  }
  let garbageMessage = ""
  try {
    await Date.parse("not-a-date")
  } catch (error) {
    garbageMessage = error.message
  }

  const checks: Array<Boolean> = [
    parsed.getTimestamp() === 1709210096789,
    created.getTimestamp() === 1709210096789,
    parsed.equals(created),
    parsed.toIsoString() === "2024-02-29T12:34:56.789Z",
    created.toIsoString() === "2024-02-29T12:34:56.789Z",
    parsed.getYear() === 2024,
    parsed.getMonth() === Month.February,
    parsed.getDay() === 29,
    parsed.getWeekday() === Weekday.Thursday,
    parsed.getHour() === 12,
    parsed.getMinute() === 34,
    parsed.getSecond() === 56,
    parsed.getMillisecond() === 789,
    parsed.getTimezoneOffsetMinutes() === 0,
    withYear.toIsoString() === "2028-02-29T12:34:56.789Z",
    withMonth.toIsoString() === "2024-03-29T12:34:56.789Z",
    withDay.toIsoString() === "2024-02-01T12:34:56.789Z",
    withHour.toIsoString() === "2024-02-29T01:34:56.789Z",
    withMinute.toIsoString() === "2024-02-29T12:02:56.789Z",
    withSecond.toIsoString() === "2024-02-29T12:34:03.789Z",
    withMillisecond.toIsoString() === "2024-02-29T12:34:56.123Z",
    added.getTimestamp() === 1709210097789,
    utc.toIsoString() === "2024-02-29T12:34:56.789Z",
    local.getTimestamp() === parsed.getTimestamp(),
    local.toUtc().equals(parsed),
    hash === created.hashCode(),
    parsed.compareTo(created) === Ordering.Equal,
    epoch.compareTo(nextMillisecond) === Ordering.Less,
    nextMillisecond.compareTo(epoch) === Ordering.Greater,
    epoch < nextMillisecond,
    epoch <= nextMillisecond,
    nextMillisecond > epoch,
    nextMillisecond >= epoch,
    epoch != nextMillisecond,
    !epoch.equals(nextMillisecond),
    epoch.toIsoString() === "1970-01-01T00:00:00.000Z",
    parsed.toString().length > 0,
    Date.timestamp() > 0,
    Date.now().getTimestamp() > 0,
    Date.utc().getTimestamp() > 0,
    Date.utc().getTimezoneOffsetMinutes() === 0,
    leapMessage === "day is outside the selected month",
    createMessage === "day is outside the selected month",
    monthMessage === "month must be between 1 and 12",
    hourMessage === "hour must be between 0 and 23",
    offsetMessage === "offsetMinutes is outside the legal range",
    calendarMessage === "day is outside the selected month",
    garbageMessage === "invalid ISO 8601 date-time"
  ]
  const ok = checks.every((value: Boolean) => value)
  return ClassDeclaration.create(Identifier.create(ok ? "TimeVerified" : "TimeBroken"), [])
}

@Check
class Subject {}
"##,
    );
    assert_eq!(class_names(&expanded), ["TimeVerified"]);
}

#[test]
fn time_namespace_import_resolves_classes_and_enums() {
    let expanded = expand_ok(
        r##"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { Error } from "std"
import { Promise } from "std/async"
import * as time from "std/time"

async macro Check(node: ClassDeclaration): Promise<ClassDeclaration, Error> {
  const parsed = await time.Date.parse("2024-02-29T12:34:56.789Z")
  const created = await time.Date.create(2024, time.Month.February, 29, 12, 34, 56, 789, 0)
  const shifted = parsed.addMilliseconds(1000)

  const checks: Array<Boolean> = [
    parsed.equals(created),
    parsed.getWeekday() === time.Weekday.Thursday,
    parsed.getMonth() === time.Month.February,
    parsed.getMonth() === 2,
    time.Month.December === 12,
    time.Weekday.Sunday === 7,
    time.Month.January === 1,
    time.Weekday.Monday === 1,
    shifted.getTimestamp() === parsed.getTimestamp() + 1000,
    time.Date.fromTimestamp(0).toIsoString() === "1970-01-01T00:00:00.000Z",
    time.Date.timestamp() > 0,
    time.Date.now().getTimestamp() > 0,
    time.Date.utc().getTimestamp() > 0,
    time.Date.utc().getTimezoneOffsetMinutes() === 0
  ]
  const ok = checks.every((value: Boolean) => value)
  return ClassDeclaration.create(Identifier.create(ok ? "TimeNamespaceVerified" : "TimeNamespaceBroken"), [])
}

@Check
class Subject {}
"##,
    );
    assert_eq!(class_names(&expanded), ["TimeNamespaceVerified"]);
}

#[test]
fn encoding_json_parse_match_stringify_and_rejections() {
    let expanded = expand_ok(
        r##"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { Error } from "std"
import { Promise } from "std/async"
import { Map } from "std/collections"
import { Json, JsonValue } from "std/encoding"

function jsonString(value: JsonValue): String {
  return match (value) {
    JsonValue.String(text) => text,
    _ => ""
  }
}

function jsonNumber(value: JsonValue): Float {
  return match (value) {
    JsonValue.Number(number) => number,
    _ => -1.0
  }
}

function jsonBoolean(value: JsonValue): Boolean {
  return match (value) {
    JsonValue.Boolean(flag) => flag,
    _ => false
  }
}

function jsonIsNull(value: JsonValue): Boolean {
  return match (value) {
    JsonValue.Null => true,
    _ => false
  }
}

function jsonArray(value: JsonValue): Array<JsonValue> {
  return match (value) {
    JsonValue.Array(items) => items,
    _ => []
  }
}

function jsonObject(value: JsonValue): Map<String, JsonValue> {
  return match (value) {
    JsonValue.Object(entries) => entries,
    _ => new Map<String, JsonValue>()
  }
}

async macro Check(node: ClassDeclaration): Promise<ClassDeclaration, Error> {
  const parsed = await Json.parse("{\"name\":\"tsp\",\"count\":2,\"ok\":true,\"items\":[1,null,false],\"none\":null}")
  const entries = jsonObject(parsed)
  const title = jsonString(entries.get("name") ?? JsonValue.Null())
  const count = jsonNumber(entries.get("count") ?? JsonValue.Null())
  const okFlag = jsonBoolean(entries.get("ok") ?? JsonValue.Null())
  const items = jsonArray(entries.get("items") ?? JsonValue.Null())
  const empty = jsonIsNull(entries.get("none") ?? JsonValue.Null())
  const nestedNull = jsonIsNull(items[1])
  const itemFlag = jsonBoolean(items[2])
  const itemCount = jsonNumber(items[0])

  const compact = await Json.stringify(parsed)
  const pretty = await Json.stringify(parsed, 2)
  const expectedCompact = "{\"name\":\"tsp\",\"count\":2,\"ok\":true,\"items\":[1,null,false],\"none\":null}"
  const expectedPretty = "{\n  \"name\": \"tsp\",\n  \"count\": 2,\n  \"ok\": true,\n  \"items\": [\n    1,\n    null,\n    false\n  ],\n  \"none\": null\n}"

  const constructedEntries = new Map<String, JsonValue>()
  constructedEntries.set("a", JsonValue.Number(1.5))
  const constructed = JsonValue.Object(constructedEntries)
  const constructedText = await Json.stringify(constructed)
  const nullText = await Json.stringify(JsonValue.Null())
  const negativeIndent = await Json.stringify(JsonValue.Array([JsonValue.Number(2.0)]), -4)
  const booleanText = await Json.stringify(JsonValue.Boolean(false))
  const stringText = await Json.stringify(JsonValue.String("a\"b"))

  let invalidRejected = false
  let invalidMessage = ""
  try {
    await Json.parse("{\"broken\":}")
  } catch (error) {
    invalidRejected = true
    invalidMessage = error.message
  }
  let trailingMessage = ""
  try {
    await Json.parse("{} trailing")
  } catch (error) {
    trailingMessage = error.message
  }
  let nanRejected = false
  let nanMessage = ""
  try {
    await Json.stringify(JsonValue.Number(Float.getNaN()))
  } catch (error) {
    nanRejected = true
    nanMessage = error.message
  }
  let infinityRejected = false
  try {
    await Json.stringify(JsonValue.Array([JsonValue.Number(Float.getPositiveInfinity())]))
  } catch (error) {
    infinityRejected = error.message === "JSON cannot serialize non-finite numbers"
  }
  const cyclicEntries = new Map<String, JsonValue>()
  const cyclic = JsonValue.Object(cyclicEntries)
  cyclicEntries.set("self", cyclic)
  let cyclicRejected = false
  let cyclicMessage = ""
  try {
    await Json.stringify(cyclic)
  } catch (error) {
    cyclicRejected = true
    cyclicMessage = error.message
  }

  const checks: Array<Boolean> = [
    title === "tsp",
    count === 2.0,
    okFlag === true,
    items.length === 3,
    empty === true,
    nestedNull === true,
    itemFlag === false,
    itemCount === 1.0,
    compact === expectedCompact,
    pretty === expectedPretty,
    constructedText === "{\"a\":1.5}",
    nullText === "null",
    negativeIndent === "[2]",
    booleanText === "false",
    stringText === "\"a\\\"b\"",
    invalidRejected,
    invalidMessage === "invalid JSON",
    trailingMessage === "invalid JSON",
    nanRejected,
    nanMessage === "JSON cannot serialize non-finite numbers",
    infinityRejected,
    cyclicRejected,
    cyclicMessage === "cyclic JsonValue cannot be serialized"
  ]
  const passing = checks.every((value: Boolean) => value)
  return ClassDeclaration.create(Identifier.create(passing ? "JsonVerified" : "JsonBroken"), [])
}

@Check
class Subject {}
"##,
    );
    assert_eq!(class_names(&expanded), ["JsonVerified"]);
}

#[test]
fn encoding_base64_and_text_encoding_round_trip() {
    let expanded = expand_ok(
        r##"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { Error } from "std"
import { Promise } from "std/async"
import { Base64, TextEncoding } from "std/encoding"

async macro Check(node: ClassDeclaration): Promise<ClassDeclaration, Error> {
  const standardText = Base64.encode([104, 105])
  const standardBytes = await Base64.decode("aGk=")
  const standardRare = Base64.encode([251, 255])
  const urlText = Base64.encode([251, 255], Base64.Alphabet.UrlSafe)
  const urlBytes = await Base64.decode("-_8=", Base64.Alphabet.UrlSafe)
  const emptyBytes = await Base64.decode("")
  const utf8Bytes = TextEncoding.encode("hi")
  const utf8Accent = TextEncoding.encode("hé")
  const decodedUtf8 = await TextEncoding.decode(utf8Accent)
  const explicitEncoding = TextEncoding.encode("hi", TextEncoding.Utf8)
  const decodedExplicit = await TextEncoding.decode([104, 105], TextEncoding.Utf8)

  let wrongAlphabetMessage = ""
  try {
    await Base64.decode("-_8=")
  } catch (error) {
    wrongAlphabetMessage = error.message
  }
  let lengthMessage = ""
  try {
    await Base64.decode("aGk")
  } catch (error) {
    lengthMessage = error.message
  }
  let paddingMessage = ""
  try {
    await Base64.decode("a===")
  } catch (error) {
    paddingMessage = error.message
  }
  let nonStringMessage = ""
  try {
    await Base64.decode(123)
  } catch (error) {
    nonStringMessage = error.message
  }
  let utf8Message = ""
  try {
    await TextEncoding.decode([255])
  } catch (error) {
    utf8Message = error.message
  }
  let byteMessage = ""
  try {
    await TextEncoding.decode([300])
  } catch (error) {
    byteMessage = error.message
  }

  const checks: Array<Boolean> = [
    standardText === "aGk=",
    standardBytes.length === 2,
    standardBytes[0] === 104,
    standardBytes[1] === 105,
    standardRare === "+/8=",
    urlText === "-_8=",
    urlBytes.length === 2,
    urlBytes[0] === 251,
    urlBytes[1] === 255,
    emptyBytes.length === 0,
    Base64.Alphabet.Standard === 0,
    Base64.Alphabet.UrlSafe === 1,
    utf8Bytes.length === 2,
    utf8Bytes[0] === 104,
    utf8Bytes[1] === 105,
    utf8Accent.length === 3,
    utf8Accent[0] === 104,
    utf8Accent[1] === 195,
    utf8Accent[2] === 169,
    decodedUtf8 === "hé",
    explicitEncoding[1] === 105,
    decodedExplicit === "hi",
    TextEncoding.Utf8 === 0,
    wrongAlphabetMessage === "invalid Base64 character",
    lengthMessage === "invalid Base64 length",
    paddingMessage === "invalid Base64 padding",
    nonStringMessage === "Base64.decode requires a String",
    utf8Message === "invalid UTF-8",
    byteMessage === "byte is outside UInt8 range"
  ]
  const ok = checks.every((value: Boolean) => value)
  return ClassDeclaration.create(Identifier.create(ok ? "EncodingVerified" : "EncodingBroken"), [])
}

@Check
class Subject {}
"##,
    );
    assert_eq!(class_names(&expanded), ["EncodingVerified"]);
}

#[test]
fn async_promise_combinators_methods_and_resolvers() {
    let expanded = expand_ok(
        r##"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { Error } from "std"
import { Promise, SettleMode } from "std/async"

async macro Check(node: ClassDeclaration): Promise<ClassDeclaration, Error> {
  const resolvedValue = await Promise.resolve(42)
  const adoptedValue = await Promise.resolve(Promise.resolve(11))
  const emptyValue = await Promise.resolve()
  const thenValue = await Promise.resolve(2).then((value: Int) => value + 1)
  const chainedValue = await Promise.resolve(3).then((value: Int) => Promise.resolve(value * 10))
  const recoveredValue = await Promise.reject(new Error("boom")).catch((reason: Error) => reason.message + "!")
  let finallyRan = false
  const finalizedValue = await Promise.resolve(5).finally(() => {
    finallyRan = true
  })
  const executorValue = await new Promise<Int>((resolve, reject) => {
    resolve(7)
  })
  let executorMessage = ""
  try {
    await new Promise<Int>((resolve, reject) => {
      reject(new Error("executor-bad"))
    })
  } catch (error) {
    executorMessage = error.message
  }

  const allValues = await Promise.all([Promise.resolve(1), Promise.resolve(2), 3])
  let failFastMessage = ""
  try {
    await Promise.all([Promise.resolve(1), Promise.reject(new Error("first")), Promise.resolve(3)])
  } catch (error) {
    failFastMessage = error.message
  }
  const settled = await Promise.all([Promise.resolve(10), Promise.reject(new Error("nope"))], SettleMode.AllSettled)
  const settledFirst = match (settled[0]) {
    Promise.SettledResult.Fulfilled(value) => value === 10,
    Promise.SettledResult.Rejected(_reason) => false
  }
  const settledSecond = match (settled[1]) {
    Promise.SettledResult.Fulfilled(_value) => false,
    Promise.SettledResult.Rejected(reason) => reason.message === "nope"
  }
  const allSettledOk = settled.length === 2 && settledFirst && settledSecond

  const anyValue = await Promise.any([Promise.reject(new Error("a")), Promise.resolve(9), Promise.resolve(10)])
  let anyMessage = ""
  try {
    await Promise.any([Promise.reject(new Error("a")), Promise.reject(new Error("b"))])
  } catch (error) {
    anyMessage = error.message
  }
  const raceValue = await Promise.race([Promise.resolve(5), Promise.resolve(6)])
  const pendingForRace = Promise.withResolvers<Int>()
  const raceWithPending = await Promise.race([pendingForRace.promise, Promise.resolve(8)])

  const box = Promise.withResolvers<Int>()
  box.resolve(21)
  const boxValue = await box.promise
  const rejectedBox = Promise.withResolvers<Int>()
  rejectedBox.reject(new Error("box-bad"))
  let boxMessage = ""
  try {
    await rejectedBox.promise
  } catch (error) {
    boxMessage = error.message
  }

  const checks: Array<Boolean> = [
    resolvedValue === 42,
    adoptedValue === 11,
    emptyValue === undefined,
    thenValue === 3,
    chainedValue === 30,
    recoveredValue === "boom!",
    finalizedValue === 5,
    finallyRan === true,
    executorValue === 7,
    executorMessage === "executor-bad",
    allValues.length === 3,
    allValues[0] === 1,
    allValues[1] === 2,
    allValues[2] === 3,
    failFastMessage === "first",
    allSettledOk,
    SettleMode.FailFast === 0,
    SettleMode.AllSettled === 1,
    anyValue === 9,
    anyMessage === "All promises were rejected",
    raceValue === 5,
    raceWithPending === 8,
    boxValue === 21,
    boxMessage === "box-bad"
  ]
  const ok = checks.every((value: Boolean) => value)
  return ClassDeclaration.create(Identifier.create(ok ? "AsyncVerified" : "AsyncBroken"), [])
}

@Check
class Subject {}
"##,
    );
    assert_eq!(class_names(&expanded), ["AsyncVerified"]);
}

#[test]
fn async_abort_signals_and_timers() {
    let expanded = expand_ok(
        r##"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { Error } from "std"
import { Promise, AbortController, AbortSignal, Timer } from "std/async"

async macro Check(node: ClassDeclaration): Promise<ClassDeclaration, Error> {
  const controller = new AbortController()
  const signal = controller.signal
  const signalInitiallyOpen = signal.aborted === false && signal.reason === undefined
  let observed = false
  let observedMessage = ""
  const registration = signal.onAbort((reason: Error) => {
    observed = true
    observedMessage = reason.message
  })
  const waiting = signal.waitAborted()
  controller.abort(new Error("cancelled"))
  const waitReason = await waiting
  controller.abort(new Error("again"))
  const abortOk = signalInitiallyOpen
    && signal.aborted === true
    && signal.reason.message === "cancelled"
    && observed === true
    && observedMessage === "cancelled"
    && waitReason.message === "cancelled"

  const disposedController = new AbortController()
  let disposedObserved = false
  const disposable = disposedController.signal.onAbort((reason: Error) => {
    disposedObserved = true
  })
  disposable.dispose()
  disposedController.abort(new Error("ignored"))
  const disposeOk = disposedObserved === false && disposedController.signal.aborted === true
  disposedController.dispose()
  registration.dispose()

  const alreadyAborted = AbortSignal.abort(new Error("already"))
  let immediate = false
  let immediateMessage = ""
  alreadyAborted.onAbort((reason: Error) => {
    immediate = true
    immediateMessage = reason.message
  })
  const silentSignal = AbortSignal.abort()
  const staticAbortOk = alreadyAborted.aborted === true
    && alreadyAborted.reason.message === "already"
    && immediate === true
    && immediateMessage === "already"
    && silentSignal.aborted === true
    && silentSignal.reason === undefined

  const firstController = new AbortController()
  const secondController = new AbortController()
  const combined = AbortSignal.any([firstController.signal, secondController.signal])
  const combinedInitiallyOpen = combined.aborted === false
  secondController.abort(new Error("second"))
  const combinedOk = combinedInitiallyOpen
    && combined.aborted === true
    && combined.reason.message === "second"
  const combinedFromAborted = AbortSignal.any([combined])
  const combinedAlreadyAbortedOk = combinedFromAborted.aborted === true
    && combinedFromAborted.reason.message === "second"

  const timeoutSignal = AbortSignal.timeout(10)
  const timeoutInitiallyOpen = timeoutSignal.aborted === false
  const timeoutWait = timeoutSignal.waitAborted()
  const timeoutReason = await timeoutWait
  const timeoutOk = timeoutInitiallyOpen
    && timeoutSignal.aborted === true
    && timeoutReason.message === "The operation was aborted due to timeout"

  const zeroSleep = await Timer.sleep(0)
  const zeroSleepOk = zeroSleep === undefined

  let fired = false
  const timer = Timer.timeout(10, () => {
    fired = true
  })
  const timerWasActive = timer.active === true
  await Timer.sleep(10)
  const timeoutFireOk = timerWasActive && fired === true && timer.active === false

  let cancelledFired = false
  const cancellable = Timer.timeout(50, () => {
    cancelledFired = true
  })
  cancellable.dispose()
  const cancelledInactive = cancellable.active === false
  await Timer.sleep(100)
  const disposeTimerOk = cancelledInactive && cancelledFired === false

  let resetFired = false
  const resettable = Timer.timeout(100, () => {
    resetFired = true
  })
  resettable.reset(5)
  await Timer.sleep(10)
  const resetTimerOk = resetFired === true && resettable.active === false

  const timedValue = await Timer.timeout(100, Promise.resolve(3))
  const pendingTask = Promise.withResolvers<Int>()
  let timedOutMessage = ""
  try {
    await Timer.timeout(5, pendingTask.promise)
  } catch (error) {
    timedOutMessage = error.message
  }
  const timedTaskOk = timedValue === 3 && timedOutMessage === "Operation timed out"

  const sleeper = new AbortController()
  sleeper.abort(new Error("stop-sleep"))
  let sleepMessage = ""
  try {
    await Timer.sleep(5, sleeper.signal)
  } catch (error) {
    sleepMessage = error.message
  }
  const abortedSleepOk = sleepMessage === "stop-sleep"

  const interval = Timer.interval(5)
  const firstTick = await interval.next()
  const secondTick = await interval.next()
  interval.dispose()
  const doneTick = await interval.next()
  const firstTickOk = match (firstTick) {
    IteratorResult.Yield(value) => value === 0,
    _ => false
  }
  const secondTickOk = match (secondTick) {
    IteratorResult.Yield(value) => value === 1,
    _ => false
  }
  const doneTickOk = match (doneTick) {
    IteratorResult.Done => true,
    _ => false
  }

  const intervalController = new AbortController()
  const partialInterval = Timer.interval(5, intervalController.signal)
  const partialTick = await partialInterval.next()
  intervalController.abort(new Error("stop-interval"))
  let intervalMessage = ""
  try {
    await partialInterval.next()
  } catch (error) {
    intervalMessage = error.message
  }
  const partialTickOk = match (partialTick) {
    IteratorResult.Yield(value) => value === 0,
    _ => false
  }

  const checks: Array<Boolean> = [
    abortOk,
    disposeOk,
    staticAbortOk,
    combinedOk,
    combinedAlreadyAbortedOk,
    timeoutOk,
    zeroSleepOk,
    timeoutFireOk,
    disposeTimerOk,
    resetTimerOk,
    timedTaskOk,
    abortedSleepOk,
    firstTickOk,
    secondTickOk,
    doneTickOk,
    partialTickOk,
    intervalMessage === "stop-interval"
  ]
  const ok = checks.every((value: Boolean) => value)
  return ClassDeclaration.create(Identifier.create(ok ? "AsyncTimerVerified" : "AsyncTimerBroken"), [])
}

@Check
class Subject {}
"##,
    );
    assert_eq!(class_names(&expanded), ["AsyncTimerVerified"]);
}

#[test]
fn async_negative_delays_trap() {
    for (label, expression) in [
        ("sleep", "await Timer.sleep(-1)"),
        ("timeout", "Timer.timeout(-1, () => {})"),
        ("interval", "Timer.interval(-1)"),
        ("signal", "AbortSignal.timeout(-1)"),
    ] {
        let source = format!(
            r#"
import type {{ ClassDeclaration }} from "std/ast"
import {{ ClassDeclaration, Identifier }} from "std/ast"
import {{ Error }} from "std"
import {{ Promise, AbortSignal, Timer }} from "std/async"

async macro Check(node: ClassDeclaration): Promise<ClassDeclaration, Error> {{
  const ignored = {expression}
  return ClassDeclaration.create(Identifier.create("Broken"), [])
}}

@Check
class Subject {{}}
"#
        );
        let message = expand_err(&source);
        assert!(
            message.contains("milliseconds must be nonnegative"),
            "{label}: {message}"
        );
    }
}

#[test]
fn promise_self_resolution_traps() {
    let message = expand_err(
        r##"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { Error } from "std"
import { Promise } from "std/async"

async macro Check(node: ClassDeclaration): Promise<ClassDeclaration, Error> {
  const box = Promise.withResolvers<Int>()
  box.resolve(box.promise)
  return ClassDeclaration.create(Identifier.create("Broken"), [])
}

@Check
class Subject {}
"##,
    );
    assert!(
        message.contains("a promise cannot resolve to itself"),
        "{message}"
    );
}
