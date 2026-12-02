use tsp::parse;

fn assert_parses(source: &str) {
    parse(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected source to parse:\n{source}\ndiagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    });
}

fn assert_rejected(source: &str) {
    assert!(
        parse(source).is_err(),
        "expected source to be rejected:\n{source}"
    );
}

#[test]
fn parses_all_confirmed_variable_and_pattern_forms() {
    for source in [
        "let count = 0",
        "const name: String = \"Hello\"",
        "let [first, , second = 2, ...rest] = values",
        "let [first, [nested, ...nestedRest], ...rest] = values",
        "let [value]",
        "function f([first, ...rest]: [Number, ...String[]]): void {}",
        "const arrow = ([first, , ...rest]: Number[]) => first",
        "const matched = match (value) { ([first, , second, ...rest]) => first, _ => 0 }",
    ] {
        assert_parses(source);
    }

    for source in ["const { name } = value", "var value = 1"] {
        assert_rejected(source);
    }
}

#[test]
fn parses_all_confirmed_type_forms() {
    for source in [
        "const value: Number = input",
        "const value: String = input",
        "const value: Boolean = input",
        "const value: BigInt = 1n",
        "const value: unknown = input",
        "const value: never = input",
        "const value: void = input",
        "const value: null = null",
        "const value: undefined = undefined",
        "const value: \"literal\" = \"literal\"",
        "const value: 42 = 42",
        "const value: -42 = -42",
        "const value: 42n = 42n",
        "const value: -42n = -42n",
        "const value: true = true",
        "const value: Namespace.Type = input",
        "const value: Box<Number, String> = input",
        "const value: Number[] = input",
        "const value: readonly Number[] = input",
        "const value: readonly [first: Number, second?: String, ...rest: Boolean[]] = input",
        "const value: [Number, String?] = input",
        "const value: (Number) = input",
        "const value: (value: Number, optional?: String, ...rest: Boolean[]) => Number = input",
        "const value: <T extends Number = Number>(value: T) => T = input",
        "interface BoxConstructor { new <T extends Number = Number>(value: T): Box<T> }\nconst value: BoxConstructor = input",
        "const value: typeof Namespace.Type = input",
        "const value: typeof import(\"./types\") = input",
        "const value: T extends U ? X : Y = input",
        "const value: { readonly name?: String; method<T>(value: T): T; (value: Number): String; get current(): Number; set current(value: Number) } = input",
        "type FactoryLabel = { new: String }",
        "type OptionalMethod = { new?<T>(value: T): T }",
        r#"type QuotedMethod = { "new"(value: Number): Number }"#,
        "const value: { readonly [K in Keys]?: Box<K> } = input",
        "const value: { -readonly [K in Keys]-?: Box<K> } = input",
        "const value: `item-${Number}-${Namespace.Type}` = input",
        "const value: match (T) { Array<infer V> => V, _ => never } = input",
    ] {
        assert_parses(source);
    }

    for source in [
        "const value: any = input",
        "const value: keyof Type = input",
        "const value: A | B = input",
        "const value: A & B = input",
        "const value: new <T extends Number = Number>(value: T) => Box<T> = input",
        "const value: { new <T>(value: T): Box<T> } = input",
        "interface Alias = Number",
        "interface Alias = Number",
    ] {
        assert_rejected(source);
    }
}

#[test]
fn parses_all_confirmed_class_and_interface_forms() {
    for source in [
        "class C<T extends Base = Base> extends Parent<T> implements A<T>, B {}",
        "abstract class C { abstract field: Number; abstract method(value: Number): String; abstract get current(): Number; abstract set current(value: Number) }",
        "class C { public static readonly value?: Number = 0; protected field: String; private hidden(): void {} }",
        "class C { \"quoted\"(): void {}; 0 = 1; [computed]: Number; [computed](): void {} }",
        "class C { constructor<T>(public readonly value: T) {}; public constructor() {} }",
        "class C { async *values(): Generator<Number> { yield 1 } }",
        "class C { get value(): Number { return 1 }; set value(value: Number) {} }",
        "class C { static value = 1 }",
        "const C = class Named<T> extends Base<T> implements A<T> {}",
        "const C = abstract class { abstract run(): void }",
        "interface I<T extends Base = Base> extends A<T>, B {}",
        "interface I { readonly value?: Number; method<T extends Number = Number>(value: T): T; optional?(): void; get current(): Number; set current(value: Number) }",
        "interface I { method(value: Number): Number { return value } }",
        "interface I { (value: Number): String; <T>(value: T): T }",
        "interface I { new <T>(value: T): Box<T>; readonly prototype: Box<unknown>; create(): Box<Number>; get current(): Number; set current(value: Number) }",
        "import { Transparent } from \"std\"\n@Transparent interface I<A, B> extends A, B {}",
        "interface I<T> { return match (T) { Array<infer V> => { yield V }, (Other) if (Other == T) => Other, _ => never } }",
    ] {
        assert_parses(source);
    }

    for source in [
        "const value = {}",
        "const { value } = input",
        "interface I { value: () => void }",
        "interface I { new (); (value: Number): String }",
        "interface I { (value: Number): String; value: Number }",
        "interface I { return Number; value: Number }",
        "import { Transparent } from \"std\"\n@Transparent interface I { value: Number }",
        "class C { #value = 1 }",
        "class C { readonly constructor() {} }",
    ] {
        assert_rejected(source);
    }
}

#[test]
fn parses_all_confirmed_function_and_control_flow_forms() {
    for source in [
        "function convert(value: String): Number { return Number(value) } function convert(value: Number): String { return String(value) }",
        "function* values<T>(...items: T[]): Generator<T> { yield* items }",
        "async function* values(): Generator<Number> { yield await load() }",
        "const identity = value => value",
        "const identity = (value: Number): Number => value",
        "const identity = <T extends unknown = unknown>(value: T): T => value",
        "const identity = async <T>(value: T): Promise<T> => value",
        "const generator = function* () { yield* values() }",
        "function f(value: Number = 1, optional?: Number, ...rest: Number[]): void {}",
        "if (ready) run(); else if (fallback) recover(); else stop()",
        "while (ready) { break } do { continue } while (ready)",
        "for (let i = 0; i < 10; i++) {} for (;;) {}",
        "for (const [first, second] of values()) {} for (key in object) {} for await (const value of values()) {}",
        "try { execute() } catch (e: IOError) { handle(e) } catch ((e: A) || (e: B)) if (recoverable) { handle(e) } catch (e) { handle(e) } catch { cleanup() } finally { finalize() }",
        "using first = open(), second: Disposable<Promise<void>> = openAsync()",
        "await using first = open(), second = openAsync()",
        "return",
        "function f(): void { return; }",
    ] {
        assert_parses(source);
    }

    for source in [
        "const f = function () {}",
        "const f = function named() {}",
        "const f = function* named() {}",
        "const f = async function () {}",
        "const f = async function* named() {}",
        "delete value",
        "void value",
        "typeof value",
        "function f() { const { value } = input }",
        "using [value] = source",
        "switch (value) {}",
        "with (value) {}",
        "throw Error(\"failure\")",
        "const found = \"value\" in object",
        "const value = maybe!",
        "const value = input as const",
    ] {
        assert_rejected(source);
    }
}

#[test]
fn parses_all_confirmed_expression_and_operator_forms() {
    for source in [
        "const value = [1, 2, ...items]",
        "const value = `Hello ${name}`",
        "const value = Namespace.call<Number>(argument)",
        "const value = object?.property",
        "const value = object?.[key]",
        "const value = callable?.(argument)",
        "const value = new Box<Number>(value)",
        "const value = new Box<Number>",
        "const value = Box<Number>(value)",
        "const value = new Namespace.Box(value)",
        "const value = value as Box<Number>",
        "const value = input instanceof Box<Number>",
        "const value = await load()",
        "const value = condition ? first : second",
        "let value = 1; value = 2; value += 3; value -= 4; value *= 5; value /= 6; value %= 7; value **= 8; value <<= 1; value >>= 1; value >>>= 1; value &= 1; value |= 1; value ^= 1; value &&= 2; value ||= 3; value ??= 4",
        "value++; ++value; value--; --value",
        "const value = a == b || a === b || a != b || a !== b",
        "const value = match (input) { 0 => \"zero\", -1 => \"negative\", 1n => \"bigint\", \"text\" => \"string\", true => \"boolean\", null => null, undefined => undefined, NaN => NaN, Infinity => Infinity, -Infinity => -Infinity, (n: Number) if (n > 0) => n, ((n: Number) || (n: String)) => n, [first, , ...rest] => first, Result.Ok(value) => value, Result.None() => 0, binding => { yield fallback } }",
        "Column { Text(\"Hello\"); Button(\"Continue\").onClick { navigate() }.width(200) }.padding(24)",
        "execute(async () => { await sleep(1000) })",
    ] {
        assert_parses(source);
    }

    for source in [
        "const value = { name: \"value\" }",
        "const value = value as? Number",
        "const value = value is Number",
        "const value = value instanceof getType()",
        "const value = execute { await work() }",
        "const value = execute async { work() }",
    ] {
        assert_rejected(source);
    }
}

#[test]
fn parses_all_confirmed_module_annotation_and_namespace_forms() {
    for source in [
        "import Default from \"./default\"",
        "import { A, type B, \"content-type\" as contentType } from \"./named\"",
        "import * as Namespace from \"./namespace\"",
        "import Default, { Named } from \"./mixed\"",
        "import Default, * as Namespace from \"./mixed\"",
        "import type { TypeOnly } from \"./types\"",
        "import type DefaultType from \"./types\"",
        "import type { NamedType } from \"./types\"",
        "import type * as Types from \"./types\"",
        "import \"./side-effect\"",
        "export { A, type B, \"content-type\" as contentType, x as default } from \"./source\"",
        "export * from \"./source\"",
        "export * as Namespace from \"./source\"",
        "export * as default from \"./source\"",
        "export * as \"content-type\" from \"./source\"",
        "export type * from \"./types\"",
        "export type * as Types from \"./types\"",
        "export type * as \"types\" from \"./types\"",
        "export type { A } from \"./types\"",
        "export { type default, type \"content-type\" as contentType } from \"./types\"",
        "export { type as as as } from \"./types\"",
        "import { type default as DefaultType, type as as as, type \"content-type\" as contentType } from \"./types\"",
        "export default function () {}",
        "export default async function* () {}",
        "export default class {}",
        "export default abstract class {}",
        "export default 1 + 2",
        "namespace A.B.C { export const value = 1 }",
        "namespace A { export namespace B { export interface C {} } }",
        "declare global { interface Number { isEven(): Boolean { return this % 2 == 0 } } }",
        "import { AnnotationTarget, Inherited, Repeatable, Retention, RetentionPolicy, Target } from \"std\"\n@Target(AnnotationTarget.ClassDeclaration) @Target(AnnotationTarget.ClassMethodDeclaration) @Retention(RetentionPolicy.Runtime) @Repeatable @Inherited annotation Route { constructor(public readonly path: String = \"/\", ...rest: String[]) {} }",
        r#"enum Result { Ok = 0 }
annotation Header { constructor(value: String) {} }
annotation Route { constructor(path?: String, values?: Number[], result?: Result, header?: Header) {} }
@Route("/users", [1, 2], Result.Ok, @Header("content-type")) class User { @Route method(): void {} }"#,
        "async function risky<E extends Error>(): Promise<void, E> { await work() }",
        "import { Architecture, Platform, ArchitectureTarget, PlatformTarget } from \"std\"\n@Platform(PlatformTarget.Windows) @Architecture(ArchitectureTarget.X64) import { open } from \"./native/windows\"",
        "export macro Serializable<T extends Declaration>(declaration: T): ClassDeclaration { return declaration }",
        "const type: TypeNode = quote { Array<String> }",
        "const declaration: ClassDeclaration = quote { class ${name} { ${...members} } }",
    ] {
        assert_parses(source);
    }

    for source in [
        "declare module \"missing\" {}",
        "import this from \"./invalid\"",
        "import { value as static } from \"./invalid\"",
        "import { default } from \"./invalid\"",
        "import type DefaultType, { NamedType } from \"./types\"",
        "public class C {}",
        "private function f(): void {}",
        "enum E { case A }",
        "enum E { @Marker A = 0, B }",
        "const value = quote<TypeNode> { Array<String> }",
        "const value = import(path)",
        "const value = import(`./${name}`)",
        "annotation A { value: Number }",
        "annotation A { constructor() { return } }",
        "try {} catch () {}",
        "try {} catch (_) {}",
        "@Throws(E) function risky(): void {}",
        "@Operator(\"+\") interface Addition {}",
    ] {
        assert_rejected(source);
    }
}

#[test]
fn annotation_targets_repeatability_and_meta_placement_match_the_confirmed_rules() {
    assert_parses(
        r#"
import { AnnotationTarget, Repeatable, Target } from "std"

@Target(AnnotationTarget.ClassDeclaration)
@Target(AnnotationTarget.ClassMethodDeclaration)
@Target(AnnotationTarget.ClassMethodParameterDeclaration)
@Target(AnnotationTarget.ClassGetterDeclaration)
@Target(AnnotationTarget.ClassSetterDeclaration)
@Target(AnnotationTarget.ClassFieldDeclaration)
@Target(AnnotationTarget.InterfaceDeclaration)
@Target(AnnotationTarget.InterfaceMethodDeclaration)
@Target(AnnotationTarget.InterfaceMethodParameterDeclaration)
@Target(AnnotationTarget.InterfaceGetterDeclaration)
@Target(AnnotationTarget.InterfaceSetterDeclaration)
@Target(AnnotationTarget.InterfaceFieldDeclaration)
@Target(AnnotationTarget.EnumDeclaration)
@Target(AnnotationTarget.FunctionDeclaration)
@Target(AnnotationTarget.FunctionParameterDeclaration)
@Repeatable
annotation Marker {}

@Marker
class C {
  @Marker
  field: Number
  @Marker
  method(@Marker value: Number): void {}
  @Marker
  get current(): Number { return this.field }
  @Marker
  set current(value: Number) {}
  constructor(value: Number) {}
}

@Marker
interface I {
  @Marker
  field: Number
  @Marker
  method(@Marker value: Number): void
  @Marker
  get current(): Number
  @Marker
  set current(value: Number)
}

@Marker
enum E { A = 0, B }

@Marker
function f(@Marker value: Number): void {}

@Marker @Marker
class Repeated {}
"#,
    );

    assert_parses(
        r#"
import { AnnotationTarget, Target } from "std"

annotation UnionTarget {}
@Target(AnnotationTarget.ClassDeclaration, AnnotationTarget.FunctionDeclaration)
annotation Multi {}

@Multi class C {}
@Multi function f(): void {}
"#,
    );

    for source in [
        r#"
import { AnnotationTarget, Target } from "std"

@Target(AnnotationTarget.ClassDeclaration)
annotation Marker {}
@Marker
function f(): void {}
"#,
        r#"
import { AnnotationTarget, Target } from "std"

@Target(AnnotationTarget.FunctionDeclaration)
annotation Marker {}
@Marker
class C {}
"#,
        r#"
annotation Marker {}
@Marker @Marker
class C {}
"#,
        r#"
annotation Marker {}
class C { constructor(@Marker value: Number) {} }
"#,
        r#"
annotation Marker {}
const arrow = (@Marker value: Number) => value
"#,
        r#"
annotation Marker {}
@Marker
const value = 1
"#,
        r#"
@Marker
annotation Invalid {}
"#,
        r#"
import { AnnotationTarget, Target } from "std"

@Target(UnknownTarget.ClassDeclaration)
annotation Invalid {}
"#,
        r#"
import { Target } from "std"

@Target()
annotation Invalid {}
"#,
        r#"
import { Retention, RetentionPolicy } from "std"

@Retention(RetentionPolicy.Runtime)
class C {}
"#,
        r#"
import { Repeatable } from "std"

@Repeatable
interface I {}
"#,
        r#"
import { Inherited } from "std"

@Inherited
enum E { A = 0 }
"#,
        r#"
import { AnnotationTarget, Target } from "std"

@Target(AnnotationTarget.ClassDeclaration)
class C {}
"#,
        r#"
annotation Marker {}

enum E { @Marker A = 0 }
"#,
    ] {
        assert_rejected(source);
    }

    assert_parses(
        r#"
annotation Target {}
@Target
class OrdinaryShadowingAnnotation {}
"#,
    );
}
