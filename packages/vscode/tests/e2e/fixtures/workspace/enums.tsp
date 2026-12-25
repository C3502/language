import { Optional } from "std/types"
import { Ordering } from "std/operator"

type Scalar = Int | String
enum Code { Ready = 1 }
const total = 1 + 2
enum Reply { Empty() }

const order = Ordering.Less
const ready = Code.Ready
const reply = Reply.Empty()
const optional: Optional<Scalar> = undefined
