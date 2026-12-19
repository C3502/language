import { StringLiteral, useMacroContext, CallExpression, type ExpressionStatement, Identifier } from "std/ast"
import type { FunctionDeclaration, Node } from "std/ast"
import { Console } from "std/process"

export async macro Test(node: FunctionDeclaration) {
  const id = Identifier.create('t', true)
  const consoleLogCallExpressionStatements: ExpressionStatement[] = []

  for (let i = 0; i < 10; i++) {
    const indexText = StringLiteral.create(i.toString())
    const expressionStatement: ExpressionStatement = quote {
      Console.log("Hello, this is a " + ${id} + " " + ${indexText})
    }
    consoleLogCallExpressionStatements.push(expressionStatement)
  }
  
  return quote {
    export function test(text: String) {
      const ${id} = '11'
      ${...consoleLogCallExpressionStatements}
    }
  }
}

@Test
export function test(text: String) {
  Console.log(text + "Hello")
}
