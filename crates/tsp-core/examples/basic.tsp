import { User as Person, type Account } from "./models"

export const answer: Number = 42

export function twice(value: Number): Number {
  return value + value
}

export class User implements Entity<User> {
  public name: String = "Zero"

  greet(other: Number): String {
    if (other > 0) {
      return this.name
    } else {
      return "nobody"
    }
  }
}

const square = (value: Number) => value ** 2
const people: Person[] = [Person("Zero")]
twice(21)
