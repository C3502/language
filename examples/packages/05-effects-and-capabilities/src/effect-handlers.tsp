import { Console } from "std/process"
import { Inject } from "std"

// ============================================================
// Handler 复用：@Inject 函数签名接口 + injects(arg) \ injects(param) 效应减法
// ============================================================

export effect AskConfirm {
  confirm(prompt: String): Boolean
}

export effect State<T> {
  get(): T
  put(value: T): void
}

// 函数签名 interface：在声明头标注需要被 handler 消解的效应
@Inject(AskConfirm)
export interface ConfirmAction<T> {
  (): T
}

// `withAutoConfirm` 自己处理 AskConfirm 需求，调用点只透传剩余效应
export function withAutoConfirm<T>(fn: ConfirmAction<T>): T {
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
    return withAutoConfirm(() => confirmAndRead())
  } catch (State<Int>.get(), ctx) {
    ctx.resume(42)
  }
}

Console.info(`auto confirm: ${autoConfirmDemo()}`)
