// SYNTAX TEST "source.tsp" "TSP escaping effect rows"

export interface Box<T with E> {
  run(): T with E
//         ^^^^ keyword.other.tsp
//              ^ -keyword.other.tsp
}

export interface Runnable<with Policy> {}
//                        ^^^^ keyword.other.tsp
//                             ^^^^^^ -keyword.other.tsp

const box: Box<Int with Policy, ParseError> = pureBox
//                 ^^^^ keyword.other.tsp
const a: Action<Int with E> = () => 42
//                  ^^^^ keyword.other.tsp
const value = obj.with
//                ^^^^ variable.other.property.tsp
//                ^^^^ -keyword.other.tsp
