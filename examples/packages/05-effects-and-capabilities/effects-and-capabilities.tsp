import { Console } from "std/process"
import { Promise, Timer } from "std/async"
import { Error, Throws, Inject, Provide } from "std"

// ============================================================
// 1. 定义领域错误与能力接口
// ============================================================

export class ParseError extends Error {
  constructor(message: String) {
    super(message)
  }
}

export class DbError extends Error {
  constructor(message: String) {
    super(message)
  }
}

export interface Clock {
  now(): Int
}

export interface Logger {
  info(message: String): void
}

export interface Database {
  query(sql: String): Promise<String, DbError>
  dispose(): Promise<void>
}

// ============================================================
// 2. 同步可失败函数：@Throws + throw（零 async 染色）
// ============================================================

@Throws(ParseError)
export function parsePort(raw: String): Int {
  let port: Int = 0
  try {
    port = Int.parse(raw)
  } catch (e) {
    throw new ParseError(`invalid port: ${raw} (${e.message})`)
  }
  if (port <= 0 || port > 65535) {
    throw new ParseError(`port out of range: ${port}`)
  }
  return port
}

// 高阶数组回调自动透传 @Throws(ParseError)，返回类型仍是纯净的 Int[]
@Throws(ParseError)
export function parseAllPorts(raws: String[]): Int[] {
  return raws.map(parsePort)
}

// ============================================================
// 3. @Inject 自动聚合（.tsp 声明头可省略，.d.tsp 自动合成）+ 多实例 Tag
// ============================================================

function formatLine(message: String): String {
  @Inject const clock: Clock
  return `[t=${clock.now()}] ${message}`
}

export async function saveEndpoint(rawPort: String): Promise<String, ParseError | DbError> {
  @Inject const logger: Logger
  @Inject("primary") const db: Database

  // 同步 @Throws 在 async 中失败会自动触发同层 catch 或 reject Promise
  const port = parsePort(rawPort)
  logger.info(formatLine(`saving port ${port}`))

  await Timer.sleep(15)
  return await db.query(`INSERT port=${port}`)
}

// ============================================================
// 4. 类字段 @Inject（归入构造器能力需求）+ 异步生成器 @Inject
// ============================================================

export class AuditService {
  @Inject readonly logger: Logger

  record(event: String): void {
    this.logger.info(`[audit] ${event}`)
  }
}

export async function* streamSnapshots(count: Int) {
  @Inject("replica") const replica: Database
  for (let i = 1; i <= count; i++) {
    await Timer.sleep(10)
    yield await replica.query(`SELECT snapshot_${i}`)
  }
}

// ============================================================
// 5. 具体实现（生产 / Mock）
// ============================================================

class FixedClock implements Clock {
  tick: Int
  constructor(tick: Int) {
    this.tick = tick
  }
  now(): Int {
    return this.tick
  }
}

class ConsoleLogger implements Logger {
  prefix: String
  constructor(prefix: String) {
    this.prefix = prefix
  }
  info(message: String): void {
    Console.info(`${this.prefix}${message}`)
  }
}

class MockDatabase implements Database {
  label: String
  constructor(label: String) {
    this.label = label
  }
  query(sql: String): Promise<String, DbError> {
    if (sql == "FAIL") {
      return Promise.reject(new DbError(`${this.label}: forced failure`))
    }
    return Promise.resolve(`${this.label}(${sql})`)
  }
  dispose(): Promise<void> {
    Console.info(`[dispose] ${this.label} closed`)
    return Promise.resolve()
  }
}

// ============================================================
// 5.5 代数效应：effect + try ... catch (Eff.op(...), ctx)
// ============================================================

export effect Policy {
  allow(action: String): Boolean
}

export function guardedScore(action: String): Int {
  @Inject const policy: Policy
  if (!policy.allow(action)) {
    return 0
  }
  if (action == "bb") {
    return 2
  }
  return 1
}

// `ctx.resume(...)` re-enters the suspended try body and returns its result, so the
// handler can wrap it; Array.map eagerly runs the effectful callback.
export function effectDemo(): Int {
  const single = try {
    `[${guardedScore("save") + 1}]`
  } catch (Policy.allow(action), ctx) {
    `[${ctx.resume(true)}audited:${action}]`
  }
  Console.info(`effect try: ${single}`)

  const mapped = try {
    ["a", "bb", "ccc"].map(item => guardedScore(item))
  } catch (Policy.allow(action), ctx) {
    Console.info(`effect map: ${action}`)
    ctx.resume(true)
  }
  Console.info(`effect map result: ${mapped.join(",")}`)
  return mapped[0] + mapped[1] + mapped[2]
}

// ============================================================
// 5.6 Handler 复用：injects(arg) \ injects(param_type) 效应减法
// ============================================================

export effect AskConfirm {
  confirm(prompt: String): Boolean
}

export effect State<T> {
  get(): T
  put(value: T): void
}

// `withAutoConfirm` 自己处理 AskConfirm 需求，因此从回调参数的类型中减掉。
function withAutoConfirm<T>(fn: @Inject(AskConfirm) () => T): T {
  return try {
    fn()
  } catch (AskConfirm.confirm(_), ctx) {
    ctx.resume(true)
  }
}

function confirmAndRead(): Int {
  @Inject const ui: AskConfirm
  @Inject const state: State<Int>
  ui.confirm("continue?")
  return state.get()
}

// 调用点只透传 { AskConfirm, State<Int> } \ { AskConfirm } = { State<Int> }
export function autoConfirmDemo(): Int {
  return try {
    withAutoConfirm(() => confirmAndRead())
  } catch (State<Int>.get(), ctx) {
    ctx.resume(42)
  }
}

// ============================================================
// 6. 全流程主入口：同步 try/catch + 并发 @Provide + await using
// ============================================================

export async function main() {
  // (1) 纯同步 @Throws + 高阶 Array.map 透传
  try {
    const ports = parseAllPorts(["80", "443", "8080"])
    Console.info(`parsed ports: ${ports.length}`)
    parsePort("bad")
  } catch (e) {
    Console.info(`caught sync error: ${e.message}`)
  }

  // (2) @Provide + @Provide await using（多实例 Tag + 自动释放）
  {
    @Provide const clock: Clock = new FixedClock(100)
    @Provide const logger: Logger = new ConsoleLogger("[app] ")
    @Provide(Database, "primary") await using primaryDb = new MockDatabase("primary-db")
    @Provide(Database, "replica") await using replicaDb = new MockDatabase("replica-db")

    // 类字段 @Inject
    const audit = new AuditService()
    audit.record("boot")

    // 真正并发 Promise.all（共享外层 primaryDb，同时发起两个异步请求）
    const results = await Promise.all([saveEndpoint("8080"), saveEndpoint("443")])
    Console.info(`concurrent results: ${results[0]} | ${results[1]}`)

    // 内层块局部遮蔽 @Provide const clock（t=200），离开块后自动恢复外层 t=100
    {
      @Provide const clock: Clock = new FixedClock(200)
      const shadowed = await saveEndpoint("80")
      Console.info(`shadowed clock result: ${shadowed}`)
    }

    // 异步生成器 + for await ... of + @Inject("replica")
    for await (const row of streamSnapshots(2)) {
      Console.info(`stream: ${row}`)
    }
  } // 👈 离开作用域自动按 LIFO 顺序 await dispose() replica-db 和 primary-db

  // (4) 代数效应：同步 ctx.resume、Array.map 的效应回调
  Console.info(`effect total: ${effectDemo()}`)

  // (5) Handler 复用 + 效应减法
  Console.info(`auto confirm: ${autoConfirmDemo()}`)

  Console.info("done")
}

await main()
