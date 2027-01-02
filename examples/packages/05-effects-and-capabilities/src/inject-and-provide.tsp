import { Console } from "std/process"
import { Promise, Timer } from "std/async"
import { Error, Throws, Inject, Provide } from "std"

// ============================================================
// 静态能力注入：@Inject / @Provide / 多实例 Tag / await using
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

@Throws(ParseError)
function parsePort(raw: String): Int {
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

// .tsp 声明头可省略 @Inject，编译器会自动聚合，.d.tsp 自动合成
function formatLine(message: String): String {
  @Inject const clock: Clock
  return `[t=${clock.now()}] ${message}`
}

export async function saveEndpoint(rawPort: String): Promise<String, ParseError | DbError> {
  @Inject const logger: Logger
  @Inject("primary") const db: Database

  const port = parsePort(rawPort)
  logger.info(formatLine(`saving port ${port}`))

  await Timer.sleep(15)
  return await db.query(`INSERT port=${port}`)
}

// 类字段 @Inject：自动归入构造器能力需求
export class AuditService {
  @Inject readonly logger: Logger

  record(event: String): void {
    this.logger.info(`[audit] ${event}`)
  }
}

// 异步生成器 @Inject
export async function* streamSnapshots(count: Int) {
  @Inject("replica") const replica: Database
  for (let i = 1; i <= count; i++) {
    await Timer.sleep(10)
    yield await replica.query(`SELECT snapshot_${i}`)
  }
}

// 具体实现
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

export async function main() {
  {
    @Provide const clock: Clock = new FixedClock(100)
    @Provide const logger: Logger = new ConsoleLogger("[app] ")
    @Provide(Database, "primary") await using primaryDb = new MockDatabase("primary-db")
    @Provide(Database, "replica") await using replicaDb = new MockDatabase("replica-db")

    // 1. 类字段 @Inject
    const audit = new AuditService()
    audit.record("boot")

    // 2. 并发 Promise.all 共享外层能力
    const results = await Promise.all([saveEndpoint("8080"), saveEndpoint("443")])
    Console.info(`concurrent results: ${results[0]} | ${results[1]}`)

    // 3. 内层块局部遮蔽 @Provide const clock（t=200），离开块后自动恢复外层 t=100
    {
      @Provide const clock: Clock = new FixedClock(200)
      const shadowed = await saveEndpoint("80")
      Console.info(`shadowed clock result: ${shadowed}`)
    }

    // 4. 异步生成器 + for await ... of + @Inject("replica")
    for await (const row of streamSnapshots(2)) {
      Console.info(`stream: ${row}`)
    }
  } // 离开作用域自动按 LIFO 顺序 await dispose() replica-db 和 primary-db

  Console.info("done")
}

await main()
