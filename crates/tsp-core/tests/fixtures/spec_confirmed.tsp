// spec-block: 001 (1.2)
let count = 0
const name = "Hello"

// spec-block: 002 (1.3)
let age: Number = 18
let name: String = "Zero"
let enabled: Boolean = true

const convertedAge = Number("18")
const convertedName = String(123)
const convertedEnabled = Boolean(1)

// spec-block: 003 (1.3.1)
enum Value { Number, String, Boolean }
enum Result<T, E> { Ok(value: T), Err(error: E) }
enum Direction { Up = 0, Down = 1 }

// spec-block: 004 (1.3.2)
interface Callback {
  (a: Number): String
}

interface Identity<T> {
  return T
}

interface Awaited<T> {
  return match (T) {
    Promise<infer V, infer E> => Awaited<V>,
    _ => T,
  }
}

// spec-block: 005 (1.3.2)
interface Callable<P, R> {
  (...args: P): R
}

interface ReturnType<F> {
  return match (F) {
    Callable<infer P, infer R> => R,
    _ => never,
  }
}

// spec-block: 006 (1.4; normative lowercase aliases normalized to uppercase)
interface Equatable<Operand> {
  equals(operand: Operand): Boolean

  notEquals(operand: Operand): Boolean {
    return !this.equals(operand)
  }
}

class User implements Equatable<User> {
  constructor(public id: Number) {}

  equals(operand: User): Boolean {
    return this.id === operand.id
  }
}

// spec-block: 007 (1.4.1)
import { Transparent } from "std"

export enum Union<A, B> { A, B }

@Transparent
export interface Intersection<A, B> extends A, B {}

// spec-block: 008 (1.5)
class Counter {
  count = 0

  increment(): void {
    this.count++
  }
}

const counter = new Counter()
const a = counter.increment
const b = counter.increment

a()
console.log(counter.count) // 1
console.log(a === b)       // true

// spec-block: 009 (1.7)
function sum(...values: Number[]): Number {
  return values.reduce((a, b) => a + b, 0)
}

const callback = () => doSomething()

// spec-block: 010 (1.7.1)
function convert(value: String): Number {
  return Number(value)
}
function convert(value: Number): String {
  return String(value)
}

// spec-block: 011 (1.7.2)
function createCounter(): () => Number {
  let count = 0
  return () => ++count
}

function greet(name: String = "World"): String {
  return `Hello ${name}`
}

// spec-block: 012 (1.7.3)
export enum IteratorResult<T, R = void> {
  Yield(value: T),
  Done(value: R),
}
export interface Iterator<T, R = void,
  Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>> {
  next(): Output
}
export interface Iterable<T, R = void,
  Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>> {
  iterator(): Iterator<T, R, Output>
}
// Generator 的完整异常泛型签名待定；同步与异步共用 Generator。

// spec-block: 013 (1.7.4)
export interface Disposable<R extends Awaitable<void, Error> = Awaitable<void, Error>> {
  dispose(): R
}
// 可恢复错误通过 Promise<T, E> 的拒绝通道传播。

// spec-block: 014 (1.7.5)
export enum Awaitable<T, E extends Error = never> {
  T,
  Promise<T, E>,
}
// Promise<T, E extends Error = never> 为全局标准库类。

// spec-block: 015 (1.7.6)
try {
  execute()
} catch (e: IOError) {
  handleIOError(e)
} catch (e: ParseError) {
  handleParseError(e)
} catch {
  cleanupError()
}

// spec-block: 016 (1.7.7)
interface Constructor<T, P extends unknown[] = []> {
  new (...args: P): T
}
interface BoxConstructor {
  new <T>(value: T): Box<T>
}
function create<T, P extends unknown[]>(ctor: Constructor<T, P>, ...args: P): T {
  return ctor(...args)
}

// spec-block: 017 (1.7.8)
Column {
  Text("Hello")
  Button("Continue").onClick { navigate() }.width(200)
}
  .padding(24)
execute(async () => { await sleep(1000) })

// spec-block: 018 (1.9)
export interface Additive {
  associativity: "left"
}

export interface Multiplicative {
  associativity: "left"
  higherThan: [Additive]
}

export interface Multiplication<Operand = this, Output = this> {
  multiply(operand: Operand): Output
}

// spec-inline: 1.12.5
declare global {
  interface Number {
    isEven(): Boolean {
      return this % 2 == 0
    }
  }
}

// spec-block: 019 (1.12.6)
export namespace Geometry {
  export class Circle {
    constructor(public radius: Number) {}
  }
}

class HttpClient {
  constructor(config: HttpClient.Config) {}
}
namespace HttpClient {
  export class Config {
    timeout: Number = 5000
  }
}
const client = HttpClient(HttpClient.Config())

// spec-block: 020 (1.13.2)
enum AnnotationTarget {
  ClassDeclaration,
  ClassMethodDeclaration,
  ClassMethodParameterDeclaration,
  ClassGetterDeclaration,
  ClassSetterDeclaration,
  ClassFieldDeclaration,
  InterfaceDeclaration,
  InterfaceMethodDeclaration,
  InterfaceMethodParameterDeclaration,
  InterfaceGetterDeclaration,
  InterfaceSetterDeclaration,
  InterfaceFieldDeclaration,
  EnumDeclaration,
  FunctionDeclaration,
  FunctionParameterDeclaration
}

// spec-block: 021 (1.13.2)
import { AnnotationTarget as StdAnnotationTarget, Target } from "std"

@Target(StdAnnotationTarget.ClassDeclaration)
@Target(StdAnnotationTarget.ClassMethodDeclaration)
annotation Route {
  constructor(public path: String) {}
}

@Target(StdAnnotationTarget.FunctionParameterDeclaration)
annotation Inject {}

// spec-block: 022 (1.13.4)
import { ClassDeclaration } from "std/ast"

export macro Serializable(declaration: ClassDeclaration): ClassDeclaration {
  return declaration
}

// spec-block: 023 (1.13.7)
enum EvaluationTarget { CompileTime = "compile-time", Runtime = "runtime" }
enum PlatformTarget {
  Windows = "windows", MacOS = "macos", Linux = "linux", Android = "android",
  IOS = "ios", HarmonyOS = "harmonyos", OpenHarmony = "openharmony", FreeBSD = "freebsd"
}
enum ArchitectureTarget {
  X64 = "x64", ARM64 = "arm64", X86 = "x86", ARM = "arm",
  RISCV64 = "riscv64", WASM32 = "wasm32", WASM64 = "wasm64"
}

// spec-block: 024 (1.13.7)
import { Architecture, Evaluation, Platform } from "std"
import {
  ArchitectureTarget as StdArchitectureTarget,
  EvaluationTarget as StdEvaluationTarget,
  PlatformTarget as StdPlatformTarget,
} from "std"

@Evaluation(StdEvaluationTarget.CompileTime)
@Platform(StdPlatformTarget.Windows)
@Architecture(StdArchitectureTarget.X64)
function calculate(): Number { return 100 }

@Platform(StdPlatformTarget.Windows)
import { openFile } from "./native/windows"

// spec-block: 025 (1.13.8)
export interface ClassDeclaration extends Declaration {
  // 具体字段待定
}

// 工厂签名示意，具体参数待定
export function createClassDeclaration(...args): ClassDeclaration { /* 内部实现 */ }

const type: TypeNode = quote {
  Array<String>
}

const name = createIdentifier("User")
const declaration: ClassDeclaration = quote {
  class ${name} {}
}
