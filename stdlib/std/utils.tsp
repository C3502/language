//! Utility standard library module (`std/utils`).
//!
//! This file is an ambient declaration surface. Precise utility member
//! contracts remain pending in v0.1.57, so only canonical identities are fixed.

/** Mathematical constants and operations. Detailed contracts are pending. */
export declare const Math: Object

/** Date and time value object. */
export declare class Date {
  /** Creates a date value whose arguments are determined by the runtime contract. */
  constructor()
}

/** JSON encoding and decoding utilities. Detailed contracts are pending. */
export declare const JSON: Object

/** Host logging and diagnostic output utilities. */
export declare const console: Object
