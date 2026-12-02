export const keywordDocs = new Map(Object.entries({
  abstract: '声明抽象类或抽象成员，由具体子类提供实现。',
  annotation: '声明可用 `@` 应用到声明上的注解。',
  as: '在导入和导出中指定别名，也用于受检查的类型转换。',
  async: '声明异步函数，在函数体中可使用 `await`。',
  await: '等待异步结果，取得成功值或传播拒绝。',
  break: '退出当前循环。',
  catch: '匹配并处理 `try` 块中的异步拒绝。',
  class: '声明具有构造器、字段和方法的类。',
  const: '声明绑定后不可重新赋值的变量。',
  constructor: '声明实例构造器及其参数。',
  continue: '结束当前迭代并继续下一轮循环。',
  default: '指定模块的默认导出。',
  declare: '提供已有实体的声明，例如 `.d.tsp` 中的函数签名。',
  do: '先执行循环体，再用 `while` 检查继续条件。',
  else: '在 `if` 条件为假时选择另一分支。',
  enum: '声明枚举。`enum Fruit { Apple, Orange }` 的常量值依次为 0 和 1。',
  export: '将声明或已有绑定公开给其他模块。',
  extends: '声明继承关系、约束类型参数，或在条件类型中测试类型关系。',
  false: '布尔字面量，表示假。',
  finally: '在离开 `try` 或 `catch` 时执行清理代码。',
  for: '开始计数循环、属性遍历或可迭代值遍历。',
  from: '指定导入或重新导出的来源模块。',
  function: '声明函数，可指定类型参数、参数和返回类型。',
  get: '声明读取属性时执行的访问器。',
  global: '在 `declare global` 中声明全局可见的名称。',
  if: '根据条件选择执行分支。',
  implements: '列出类承诺实现的接口契约。',
  import: '引入模块的绑定。`import type` 只引入类型。',
  in: '在 `for...in` 循环中遍历键。',
  infer: '在类型模式中绑定从匹配结果推导出的类型。',
  instanceof: '测试值的运行时类型，可用于类型收窄。',
  interface: '声明对象、调用或构造签名等类型契约。',
  let: '声明可重新赋值的块级绑定。',
  macro: '声明编译期宏，通过语法树读取或生成代码。',
  match: '按模式选择分支，并检查分支覆盖情况。',
  namespace: '将一组声明组织到同一限定名称下。',
  never: '表示没有可能值的类型。',
  new: '调用构造器并创建实例。',
  null: '表示空值的字面量，也可出现在类型位置。',
  of: '在 `for...of` 中依次读取可迭代对象的元素。',
  override: '标记覆盖继承成员的声明。',
  private: '将成员的访问限制在声明类内。',
  protected: '允许声明类和子类访问成员。',
  public: '允许外部代码访问成员。',
  quote: '构造语法树片段，支持将已有语法节点插入引用的代码中。',
  readonly: '将字段、索引签名或集合类型标记为只读。',
  return: '结束当前函数并返回结果，也用于类型计算。',
  set: '声明给属性赋值时执行的访问器。',
  static: '声明属于类本身的成员或初始化块。',
  super: '引用基类构造器或继承的成员。',
  this: '引用当前接收者，在类型位置可表示接收者的类型。',
  true: '布尔字面量，表示真。',
  try: '开始由 `catch` 或 `finally` 处理的代码块。',
  type: '声明类型别名，或标记仅涉及类型的导入与导出。',
  typeof: '在类型位置取得值的静态类型。',
  undefined: '表示未定义的值，也可出现在类型位置。',
  unknown: '接受任意值，使用前需将类型收窄。',
  using: '绑定资源，并在离开作用域时释放它。',
  void: '表示调用者不使用返回值。',
  while: '当条件成立时反复执行循环体。',
  yield: '从生成器产出一个值。`yield*` 将迭代委托给另一生成源。',
}))

export const reservedDocs = new Map(Object.entries({
  case: '保留字。分支匹配使用 `match`。',
  debugger: '保留字，当前语法没有调试器语句。',
  delete: '保留字，当前语法没有删除属性的运算符。',
  switch: '保留字。多分支匹配使用 `match`。',
  throw: '保留字。可恢复错误通过异步拒绝传播。',
  var: '保留字。变量声明使用 `let` 或 `const`。',
  with: '保留字，当前语法没有 `with` 语句。',
}))

export function declarationMarkdown(source: string, start: number): string | undefined {
  const prefix = source.slice(0, start)
  const close = prefix.lastIndexOf('*/')
  if (close < 0 || !/^(?:\s|(?:export|default|declare|abstract|static|public|private|protected|readonly|override|async|class|interface|enum|type|function|let|const|macro|annotation|namespace|get|set)\b|@[\w.$]+(?:\([^()\r\n]*\))?)*$/.test(prefix.slice(close + 2))) {
    return undefined
  }
  const open = prefix.lastIndexOf('/*', close)
  if (open < 0 || !prefix.startsWith('/**', open)) {
    return undefined
  }
  return prefix.slice(open + 3, close).split(/\r?\n/).map(line => line.replace(/^[ \t]*\* ?/, '')).join('\n').trim() || undefined
}
