import { Promise } from 'std/async'
import { Error } from 'std'

new Promise<String, Error>((resolve, reject): void => {
  resolve("Hello, Promise!")
}).then((value): void => {
})
