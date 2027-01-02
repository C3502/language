import { Console } from "std/process"
import { Inject } from "std"

// ============================================================
// 代数效应：effect + try ... catch (Eff.op(...), ctx)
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

// `ctx.resume(...)` 会恢复挂起的 try 块并拿回其最终返回值，
// 因此 handler 可以包装结果；Array.map 等高阶回调也会自动透传效应。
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

Console.info(`effect total: ${effectDemo()}`)
