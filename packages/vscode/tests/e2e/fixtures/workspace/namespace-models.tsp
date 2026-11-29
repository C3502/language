export namespace Models {
  export interface User {
    name: String
  }

  class UserImpl implements User {
    name: String = "namespace-member"
  }

  export function make(): User {
    return new UserImpl()
  }
}
