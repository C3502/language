//! Integration tests for Phase 2 Milestone 2B-1: type interning, lowering,
//! compile-time type computation, assignability, and variance.

use tsp_diagnostics::render_all;
use tsp_sema::ty::{build_type_world, is_assignable, TypeEnv, TypeId, TypeWorld};
use tsp_sema::{analyze_file, NameAnalysis, ScopeId};
use tsp_syntax::ast::{ModuleItem, StmtKind, TypeAliasStmt, TypeNode};

fn analyze_clean(source: &str) -> NameAnalysis {
    let analysis = analyze_file("/entry.tsp", source);
    assert!(
        analysis.diagnostics.is_empty(),
        "expected clean name analysis, got:\n{}",
        render_all(&analysis.diagnostics.clone().into_vec(), &analysis.sources)
    );
    analysis
}

fn entry_scope(analysis: &NameAnalysis) -> ScopeId {
    analysis.module_scopes[&analysis.modules.entry]
}

fn find_alias<'a>(analysis: &'a NameAnalysis, name: &str) -> &'a TypeAliasStmt {
    let entry = analysis.modules.entry;
    let module = analysis.modules.module(entry);
    for item in &module.ast.items {
        let ModuleItem::Statement(statement) = item else {
            continue;
        };
        let StmtKind::TypeAlias(alias) = &statement.kind else {
            continue;
        };
        if alias.name.name == name {
            return alias;
        }
    }
    panic!("no type alias named `{name}` in entry module");
}

fn probe_type<'a>(analysis: &'a NameAnalysis, name: &str) -> &'a TypeNode {
    &find_alias(analysis, name).ty
}

fn lower_probe(world: &mut TypeWorld, analysis: &NameAnalysis, name: &str) -> TypeId {
    let node = probe_type(analysis, name);
    let env = TypeEnv::new(entry_scope(analysis));
    world.lower(analysis, node, &env)
}

fn world_diagnostics(world: &TypeWorld, analysis: &NameAnalysis) -> String {
    render_all(&world.diagnostics.clone().into_vec(), &analysis.sources)
}

fn world_has_code(world: &TypeWorld, code: &str) -> bool {
    world
        .diagnostics
        .iter()
        .any(|d| d.code.as_deref() == Some(code))
}

fn assert_same_probe(
    world: &mut TypeWorld,
    analysis: &NameAnalysis,
    left: &str,
    right: &str,
) -> TypeId {
    let a = lower_probe(world, analysis, left);
    let b = lower_probe(world, analysis, right);
    assert_eq!(
        a,
        b,
        "expected `{left}` and `{right}` to intern identically; got `{}` vs `{}`",
        world.arena.display(a, &analysis.symbols),
        world.arena.display(b, &analysis.symbols),
    );
    a
}

#[test]
fn arena_normalizes_unions_and_intersections() {
    let analysis = analyze_clean(
        r#"
type A = Int;
type B = String;
type C = Boolean;
type Commuted = B | A;
type Natural = A | B;
type NeverLeft = A | never;
type NeverRight = never | A;
type UnknownLeft = A | unknown;
type UnknownRight = unknown | A;
type IntersectUnknownLeft = A & unknown;
type IntersectUnknownRight = unknown & A;
type IntersectNeverLeft = A & never;
type IntersectNeverRight = never & A;
type DupUnion = A | A;
type DupIntersection = A & A;
type NestedUnionLeft = (A | B) | C;
type NestedUnionRight = A | (B | C);
type NestedIntersectionLeft = (A & B) & C;
type NestedIntersectionRight = A & (B & C);
type IntersectionCommuted = B & A;
type IntersectionNatural = A & B;
"#,
    );
    let mut world = build_type_world(&analysis);

    assert_same_probe(&mut world, &analysis, "Commuted", "Natural");
    assert_same_probe(&mut world, &analysis, "NeverLeft", "A");
    assert_same_probe(&mut world, &analysis, "NeverRight", "A");
    assert_eq!(
        lower_probe(&mut world, &analysis, "UnknownLeft"),
        TypeId::UNKNOWN
    );
    assert_eq!(
        lower_probe(&mut world, &analysis, "UnknownRight"),
        TypeId::UNKNOWN
    );
    assert_same_probe(&mut world, &analysis, "IntersectUnknownLeft", "A");
    assert_same_probe(&mut world, &analysis, "IntersectUnknownRight", "A");
    assert_eq!(
        lower_probe(&mut world, &analysis, "IntersectNeverLeft"),
        TypeId::NEVER
    );
    assert_eq!(
        lower_probe(&mut world, &analysis, "IntersectNeverRight"),
        TypeId::NEVER
    );
    assert_same_probe(&mut world, &analysis, "DupUnion", "A");
    assert_same_probe(&mut world, &analysis, "DupIntersection", "A");
    assert_same_probe(&mut world, &analysis, "NestedUnionLeft", "NestedUnionRight");
    assert_same_probe(
        &mut world,
        &analysis,
        "NestedIntersectionLeft",
        "NestedIntersectionRight",
    );
    assert_same_probe(
        &mut world,
        &analysis,
        "IntersectionCommuted",
        "IntersectionNatural",
    );

    // The normalized union has exactly the three distinct members.
    let nested = lower_probe(&mut world, &analysis, "NestedUnionLeft");
    match world.arena.get(nested) {
        tsp_sema::ty::Type::Union(members) => assert_eq!(members.len(), 3),
        other => panic!("expected union, got {other:?}"),
    }
    assert!(
        world.diagnostics.is_empty(),
        "{}",
        world_diagnostics(&world, &analysis)
    );
}

#[test]
fn numeric_types_never_convert_implicitly() {
    let analysis = analyze_clean(
        r#"
type IntLit = 42;
type FloatLit = 3.14;
type Int32Alias = Int.Int32;
type UInt8Alias = Int.UInt8;
type Negative = -1;
type IntAlias = Int;
type FloatAlias = Float;
"#,
    );
    let mut world = build_type_world(&analysis);
    let int_lit = lower_probe(&mut world, &analysis, "IntLit");
    let float_lit = lower_probe(&mut world, &analysis, "FloatLit");
    let int32 = lower_probe(&mut world, &analysis, "Int32Alias");
    let uint8 = lower_probe(&mut world, &analysis, "UInt8Alias");
    let negative = lower_probe(&mut world, &analysis, "Negative");
    let int = lower_probe(&mut world, &analysis, "IntAlias");
    let float = lower_probe(&mut world, &analysis, "FloatAlias");

    // Literals widen to their matching numeric family.
    assert!(is_assignable(&world, int_lit, int));
    assert!(is_assignable(&world, float_lit, float));
    assert!(!is_assignable(&world, int_lit, float));
    assert!(!is_assignable(&world, float_lit, int));

    // `Int` and `Float` stay strictly separate in both directions.
    assert!(!is_assignable(&world, int, float));
    assert!(!is_assignable(&world, float, int));

    // Fixed-width integers are not implicitly interchangeable with `Int`.
    assert!(!is_assignable(&world, int32, int));
    assert!(!is_assignable(&world, int, int32));
    assert!(is_assignable(&world, int_lit, int32));
    assert!(!is_assignable(&world, negative, uint8));
    assert!(is_assignable(&world, int_lit, uint8));
}

#[test]
fn nominal_inheritance_and_declared_variance() {
    let analysis = analyze_clean(
        r#"
import type { ReadonlyArray, Array } from "std/collections";
import type { Promise } from "std/async";
import type { Error } from "std";

interface Named { name: String; }
class Animal { name: String = ""; }
class Dog extends Animal implements Named { name: String = ""; }
class SubError extends Error { }

type DogAlias = Dog;
type AnimalAlias = Animal;
type NamedAlias = Named;
type DogToAnimal = Dog;
type DogToNamed = Dog;
type CovariantReadonly = ReadonlyArray<Dog>;
type CovariantReadonlyAnimal = ReadonlyArray<Animal>;
type MutableArrayDog = Array<Dog>;
type MutableArrayAnimal = Array<Animal>;
type PromiseDog = Promise<Dog, SubError>;
type PromiseAnimal = Promise<Animal, Error>;
type MutableTupleDog = [Dog, String];
type MutableTupleAnimal = [Animal, String];
type ReadonlyTupleAnimal = readonly [Animal, String];
"#,
    );
    let mut world = build_type_world(&analysis);
    let dog = lower_probe(&mut world, &analysis, "DogToAnimal");
    let animal = lower_probe(&mut world, &analysis, "AnimalAlias");
    let named = lower_probe(&mut world, &analysis, "NamedAlias");
    assert_eq!(
        dog,
        lower_probe(&mut world, &analysis, "DogAlias"),
        "DogAlias and DogToAnimal should be identical"
    );
    assert!(is_assignable(&world, dog, animal));
    assert!(!is_assignable(&world, animal, dog));
    assert!(is_assignable(&world, dog, named));

    let ro_dog = lower_probe(&mut world, &analysis, "CovariantReadonly");
    let ro_animal = lower_probe(&mut world, &analysis, "CovariantReadonlyAnimal");
    assert!(is_assignable(&world, ro_dog, ro_animal));
    assert!(!is_assignable(&world, ro_animal, ro_dog));

    let mut_dog = lower_probe(&mut world, &analysis, "MutableArrayDog");
    let mut_animal = lower_probe(&mut world, &analysis, "MutableArrayAnimal");
    assert!(!is_assignable(&world, mut_dog, mut_animal));
    assert!(!is_assignable(&world, mut_animal, mut_dog));

    let promise_dog = lower_probe(&mut world, &analysis, "PromiseDog");
    let promise_animal = lower_probe(&mut world, &analysis, "PromiseAnimal");
    assert!(is_assignable(&world, promise_dog, promise_animal));
    assert!(!is_assignable(&world, promise_animal, promise_dog));

    let tuple_dog = lower_probe(&mut world, &analysis, "MutableTupleDog");
    let tuple_animal = lower_probe(&mut world, &analysis, "MutableTupleAnimal");
    let ro_tuple_animal = lower_probe(&mut world, &analysis, "ReadonlyTupleAnimal");
    assert!(is_assignable(&world, tuple_dog, ro_tuple_animal));
    assert!(!is_assignable(&world, tuple_dog, tuple_animal));
}

#[test]
fn std_type_computations_evaluate() {
    let analysis = analyze_clean(
        r#"
import type {
  Optional, Nullable, NonNullable, Exclude, Extract,
  Awaited, ReturnType, Parameters, InstanceType
} from "std/types";
import type { Promise } from "std/async";
import type { Error } from "std";

interface MyCallback { (a: Int): String; }
class MyClass { }

type OptionalProbe = Optional<Int>;
type OptionalExplicit = Int | undefined;
type NullableProbe = Nullable<String>;
type NullableExplicit = String | null;
type NonNullableProbe = NonNullable<Int | null | undefined>;
type ExcludeProbe = Exclude<Int | String | Boolean, String>;
type ExcludeExplicit = Int | Boolean;
type ExtractProbe = Extract<Int | String, String>;
type AwaitedProbe = Awaited<Promise<Promise<Int, Error>, Error>>;
type ReturnTypeProbe = ReturnType<MyCallback>;
type ParametersProbe = Parameters<MyCallback>;
type ParametersExplicit = [Int];
type InstanceTypeProbe = InstanceType<typeof MyClass>;
type IntAlias = Int;
type StringAlias = String;
type MyClassAlias = MyClass;
"#,
    );
    let mut world = build_type_world(&analysis);

    assert_same_probe(&mut world, &analysis, "OptionalProbe", "OptionalExplicit");
    assert_same_probe(&mut world, &analysis, "NullableProbe", "NullableExplicit");
    assert_same_probe(&mut world, &analysis, "NonNullableProbe", "IntAlias");
    assert_same_probe(&mut world, &analysis, "ExcludeProbe", "ExcludeExplicit");
    assert_same_probe(&mut world, &analysis, "ExtractProbe", "StringAlias");
    assert_same_probe(&mut world, &analysis, "AwaitedProbe", "IntAlias");
    assert_same_probe(&mut world, &analysis, "ReturnTypeProbe", "StringAlias");
    assert_same_probe(
        &mut world,
        &analysis,
        "ParametersProbe",
        "ParametersExplicit",
    );
    assert_same_probe(&mut world, &analysis, "InstanceTypeProbe", "MyClassAlias");
    assert!(
        world.diagnostics.is_empty(),
        "{}",
        world_diagnostics(&world, &analysis)
    );
}

#[test]
fn type_block_bound_is_checked() {
    let analysis = analyze_clean(
        r#"
type Small: Int { return 42; }
type Fine = Small;
type SmallLit = 42;
type Wide: Int { return "oops"; }
type Bad = Wide;
type OopsLit = "oops";
"#,
    );
    let mut world = build_type_world(&analysis);
    assert_same_probe(&mut world, &analysis, "Fine", "SmallLit");
    let bad = lower_probe(&mut world, &analysis, "Bad");
    assert_eq!(bad, lower_probe(&mut world, &analysis, "OopsLit"));
    // `Wide` itself was already instantiated by `Bad`; the bound is deferred.
    world.check_pending_bounds(&analysis);
    assert!(
        world_has_code(&world, "E2101"),
        "expected E2101 bound error, got:\n{}",
        world_diagnostics(&world, &analysis)
    );
}

#[test]
fn recursive_type_aliases_are_depth_guarded() {
    let analysis = analyze_clean(
        r#"
import type { Array } from "std/collections";
type Loop<T> = Loop<T>;
type Grow<T> = Grow<Array<T>>;
type LoopProbe = Loop<Int>;
type GrowProbe = Grow<Int>;
"#,
    );
    let mut world = build_type_world(&analysis);
    assert_eq!(
        lower_probe(&mut world, &analysis, "LoopProbe"),
        TypeId::ERROR
    );
    assert_eq!(
        lower_probe(&mut world, &analysis, "GrowProbe"),
        TypeId::ERROR
    );
    assert!(
        world_has_code(&world, "E2104"),
        "expected E2104 recursion diagnostic, got:\n{}",
        world_diagnostics(&world, &analysis)
    );
}

#[test]
fn conditional_types_distribute_over_unions_but_not_tuples() {
    let analysis = analyze_clean(
        r#"
type Dist<T> = T extends String ? Int : Boolean;
type DistUnion = Dist<Int | String>;
type DistTuple = Dist<[Int | String]>;
type DistNever = Dist<never>;
type BooleanOrInt = Boolean | Int;
type BooleanAlias = Boolean;
"#,
    );
    let mut world = build_type_world(&analysis);
    assert_same_probe(&mut world, &analysis, "DistUnion", "BooleanOrInt");
    assert_same_probe(&mut world, &analysis, "DistTuple", "BooleanAlias");
    assert_eq!(
        lower_probe(&mut world, &analysis, "DistNever"),
        TypeId::NEVER
    );
}

#[test]
fn pattern_matching_uses_declared_variance_and_structural_tuples() {
    let analysis = analyze_clean(
        r#"
import type { Array, ReadonlyArray } from "std/collections";
class Animal { name: String = ""; }
class Dog extends Animal { name: String = ""; }
type MutableArrayCase<T> = T extends Array<Animal> ? String : Boolean;
type MutableTupleCase<T> = T extends [Animal, String] ? String : Boolean;
type ReadonlyTupleCase<T> = T extends readonly [Animal, String] ? Int : Boolean;
type TupleToReadonlyArray<T> = T extends ReadonlyArray<infer E> ? E : never;
type MutArray = MutableArrayCase<Array<Dog>>;
type MutTuple = MutableTupleCase<[Dog, String]>;
type RoTuple = ReadonlyTupleCase<readonly [Dog, String]>;
type Elements = TupleToReadonlyArray<[Int, String]>;
type IntAlias = Int;
type StringAlias = String;
type BooleanAlias = Boolean;
type UnionAlias = Int | String;
"#,
    );
    let mut world = build_type_world(&analysis);
    assert_same_probe(&mut world, &analysis, "MutArray", "BooleanAlias");
    assert_same_probe(&mut world, &analysis, "MutTuple", "BooleanAlias");
    assert_same_probe(&mut world, &analysis, "RoTuple", "IntAlias");
    assert_same_probe(&mut world, &analysis, "Elements", "UnionAlias");
    assert!(
        world.diagnostics.is_empty(),
        "{}",
        world_diagnostics(&world, &analysis)
    );
}

#[test]
fn indexed_access_types_resolve() {
    let analysis = analyze_clean(
        r#"
import type { Array } from "std/collections";
type Pair = [Int, String, Boolean];
class Box { value: String = ""; readonly size: Int = 0; }

type TupleFirst = Pair[0];
type TupleLast = Pair[2];
type ArrayElement = Array<Int>[Int];
type FieldValue = Box["value"];
type ReadonlyField = Box["size"];
type Missing = Box["missing"];
type IntAlias = Int;
type BooleanAlias = Boolean;
type StringAlias = String;
"#,
    );
    let mut world = build_type_world(&analysis);
    assert_same_probe(&mut world, &analysis, "TupleFirst", "IntAlias");
    assert_same_probe(&mut world, &analysis, "TupleLast", "BooleanAlias");
    assert_same_probe(&mut world, &analysis, "ArrayElement", "IntAlias");
    assert_same_probe(&mut world, &analysis, "FieldValue", "StringAlias");
    assert_same_probe(&mut world, &analysis, "ReadonlyField", "IntAlias");
    assert_eq!(lower_probe(&mut world, &analysis, "Missing"), TypeId::ERROR);
    assert!(
        world_has_code(&world, "E2105"),
        "expected E2105 index diagnostic, got:\n{}",
        world_diagnostics(&world, &analysis)
    );
}
