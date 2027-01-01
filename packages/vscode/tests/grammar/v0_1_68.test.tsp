// SYNTAX TEST "source.tsp" "TSP v0.1.68 contextual effect declarations"

  export effect AskConfirm {
//       ^^^^^^ storage.type.tsp
//              ^^^^^^^^^^ entity.name.type.tsp
  }

  effect State<T> extends Base<T> {
//^^^^^^ storage.type.tsp
//       ^^^^^ entity.name.type.tsp
  }

  const effect = 1
//      ^^^^^^ -storage.type.tsp

  function f(effect: Int): Int { return effect }
//           ^^^^^^ -storage.type.tsp

  obj.effect
//    ^^^^^^ -storage.type.tsp
