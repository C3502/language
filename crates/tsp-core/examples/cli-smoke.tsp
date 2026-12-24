import { Console, Process } from "std/process"
import { ClassMethodDeclaration, type IntLiteral, useMacroContext, Diagnostic, DiagnosticSeverity } from "std/ast"
import { TextEncoding } from "std/encoding"
import { Date } from 'std/time'

const greeting: String = "hello"

function add(left: Int, right: Int): Int {
  return left + right
}

macro Requires<T extends ClassMethodDeclaration>(target: T, condition: IntLiteral) {
  const context = useMacroContext()
  context.report(
    Diagnostic.create("Requires hello world")
      .setSeverity(DiagnosticSeverity.Warning)
      .setCode("TEST_CODE")
  )

  return quote {
    static methods = "222"
  }
}

export class App {
  @Requires(10)
  public static async method() {
    Console.info(greeting)
  }
}

TextEncoding.decode([0], TextEncoding.Utf8)
