import { Console } from "std/process"
import { Error, Inject, Provide } from "std"

// ============================================================
// 逃逸效应行：<T with E> 与 (): R with E
// 效应 / 错误行作为类型的一部分随值逃逸，并在实例化时传播到调用点。
// ============================================================

export effect Policy {
  allow(action: String): Boolean
}

export class ParseError extends Error {
  constructor(message: String) { super(message) }
}

export class Logger {
  log(message: String): Int {
    Console.info(`[log] ${message}`)
    return 0
  }
}

// 函数签名 interface 也可以携带效果行参数。
export interface Action<T with E> {
  (): T with E
}

export interface Box<T with E> {
  run(): T with E
}

// 实现类在声明头与成员签名中重复同名效果行；方法体里的 `with E`
// 由外层可调用类型的 with_row_vars 满足（`this.fn()` 不需要显式处理）。
export class LazyBox<T with E> implements Box<T with E> {
  private fn: Action<T with E>
  constructor(fn: Action<T with E>) { this.fn = fn }
  run(): T with E { return this.fn() }
}

// 效应行随队列元素逃逸；runAll() 一次性释放整条效果行。
export class TaskQueue<T with E> {
  private tasks: Action<T with E>[]
  constructor() { this.tasks = [] }
  push(task: Action<T with E>): void { this.tasks.push(task) }
  runAll(): T[] with E {
    const results: T[] = []
    for (let i = 0; i < this.tasks.length; i = i + 1) {
      results.push(this.tasks[i]())
    }
    return results
  }
}

// 1. 纯实例化：省略 `with` 的效果行是空行，run() 不需要 try/catch。
export function pureBoxDemo(): Int {
  const pureBox: Box<Int> = new LazyBox(() => 42)
  return pureBox.run()
}

// 2. 单个代数效应：E 在实例化时绑定为 Policy，调用 run() 触发处理器。
export function policyBoxDemo(): String {
  const policyBox: Box<Int with Policy> = new LazyBox(() => {
    @Inject const policy: Policy
    return policy.allow("save") ? 1 : 0
  })
  return try {
    `policy result: ${policyBox.run()}`
  } catch (Policy.allow(action), ctx) {
    Console.info(`handler: Policy.allow("${action}")`)
    ctx.resume(action == "save")
  }
}

// 3. 能力 + 可抛错误合并进同一条效果行：调用点既要处理 Policy，也要捕获 ParseError。
export function guardedBoxDemo(): String {
  const guardedBox: Box<Int with Policy, ParseError> = new LazyBox(() => {
    @Inject const policy: Policy
    if (!policy.allow("save")) {
      throw new ParseError("save denied")
    }
    return 7
  })
  return try {
    `guarded result: ${guardedBox.run()}`
  } catch ((e: ParseError)) {
    `caught ParseError: ${e.message}`
  } catch (Policy.allow(action), ctx) {
    Console.info(`handler: Policy.allow("${action}")`)
    ctx.resume(action != "save")
  }
}

// 4. 普通能力 @Inject Logger 同样可以作为效果行成员，由 @Provide 提供。
export function loggerBoxDemo(): Int {
  @Provide const logger: Logger = new Logger()
  const box: Box<Int with Logger> = new LazyBox(() => {
    @Inject const log: Logger
    log.log("lazy task ran")
    return 5
  })
  return box.run()
}

// 5. 推断：不写显式类型实参时，箭头函数体的 throws / injects 被捕获进 E。
export function inferredBoxDemo(): String {
  const inferred = new LazyBox(() => {
    @Inject const policy: Policy
    return policy.allow("infer") ? 9 : 0
  })
  return try {
    `inferred result: ${inferred.run()}`
  } catch (Policy.allow(action), ctx) {
    Console.info(`handler: Policy.allow("${action}")`)
    ctx.resume(action == "infer")
  }
}

// 6. TaskQueue<T with E>：纯队列、可抛队列、多效果队列共用同一套实现。
export function queueDemo(): String {
  const pureQueue: TaskQueue<Int> = new TaskQueue()
  pureQueue.push(() => 1)
  pureQueue.push(() => 2)
  pureQueue.push(() => 3)
  Console.info(`pure queue: ${pureQueue.runAll().join(",")}`)

  @Provide const logger: Logger = new Logger()
  const mixedQueue: TaskQueue<String with Policy, ParseError, Logger> = new TaskQueue()
  mixedQueue.push(() => {
    @Inject const policy: Policy
    @Inject const log: Logger
    log.log("task one")
    return policy.allow("one") ? "one-ok" : "one-skip"
  })
  mixedQueue.push(() => {
    @Inject const policy: Policy
    throw new ParseError(`task failed: ${policy.allow("two") ? "allowed" : "denied"}`)
  })
  const handled = try {
    mixedQueue.runAll().join(",")
  } catch ((e: ParseError)) {
    `caught ParseError: ${e.message}`
  } catch (Policy.allow(action), ctx) {
    Console.info(`handler: Policy.allow("${action}")`)
    ctx.resume(action == "one")
  }
  Console.info(`mixed queue: ${handled}`)
  return handled
}

Console.info(`pure box: ${pureBoxDemo()}`)
Console.info(policyBoxDemo())
Console.info(guardedBoxDemo())
Console.info(`logger box: ${loggerBoxDemo()}`)
Console.info(inferredBoxDemo())
queueDemo()
