import { Console } from "std/process"
import { Error } from "std"

// ============================================================
// 同步可失败函数：@Throws + throw（零 async 染色）
// ============================================================

export class ParseError extends Error {
  constructor(message: String) {
    super(message)
  }
}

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
export function parseAllPorts(raws: String[]): Int[] {
  return raws.map(parsePort)
}

export function main(): void {
  try {
    const ports = parseAllPorts(["80", "443", "8080"])
    Console.info(`parsed ports: ${ports.length}`)
    parsePort("bad")
  } catch (e) {
    Console.info(`caught sync error: ${e}`)
  }
}

main()
