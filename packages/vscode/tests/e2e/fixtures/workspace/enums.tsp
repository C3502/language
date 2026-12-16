import { Optional } from "std"
import { Ordering } from "std/operator"

type Scalar = Number | String
enum Code { Ready = 1 }
const total = 1 + 2
enum Reply { Empty() }

const order = Ordering.Less
const ready = Code.Ready
const reply = Reply.Empty()
const invalidOptional = Optional.Undefined
const invalidScalar = Scalar.Number
