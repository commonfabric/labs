/** Source spellings for operations in the bootstrap execution profile. */

import type { LibraryOpId } from "../../plan/schema.ts";

/** Fixed scalar and generic shapes used by the compiler's library calls. */
export type Shape =
  | "Bool"
  | "Number"
  | "Int"
  | "String"
  | "Scalar"
  | "Array"
  | "ScalarArray"
  | "OptionalItem"
  | "Record"
  | "OptionalString"
  | "OptionalNumber"
  | "Strings";

/** A signature from `runtime/core/oplib/src/profile.rs`. */
export interface LibrarySignature {
  readonly id: LibraryOpId;
  readonly required: readonly Shape[];
  readonly result: Shape;
  readonly optional?: readonly Shape[];
  readonly rest?: Shape;
  readonly regex?: true;
}

/** Profile identifiers used directly by language operators. */
export const profile = {
  stringLength: 0,
  stringConcat: 1,
  stringIndex: 13,
  stringLess: 36,
  stringGreater: 37,
  numberToString: 42,
  intToString: 64,
  arrayLength: 74,
  arrayAt: 79,
} as const;

/** Portable operations selected after resolving the standard-library symbol. */
export const library: ReadonlyMap<string, LibrarySignature> = new Map([
  ["String.concat", {
    id: 1,
    required: ["String", "String"],
    rest: "String",
    result: "String",
  }],
  ["String.charAt", {
    id: 2,
    required: ["String", "Number"],
    result: "String",
  }],
  ["RegExp.test", { id: 3, required: ["String"], result: "Bool", regex: true }],
  ["String.normalize", {
    id: 5,
    required: ["String", "String"],
    result: "String",
  }],
  ["String.at", {
    id: 14,
    required: ["String", "Number"],
    result: "OptionalString",
  }],
  ["String.charCodeAt", {
    id: 15,
    required: ["String", "Number"],
    result: "Number",
  }],
  ["String.codePointAt", {
    id: 16,
    required: ["String", "Number"],
    result: "OptionalNumber",
  }],
  ["String.slice", {
    id: 17,
    required: ["String"],
    optional: ["Number", "Number"],
    result: "String",
  }],
  ["String.substring", {
    id: 18,
    required: ["String", "Number"],
    optional: ["Number"],
    result: "String",
  }],
  ["String.indexOf", {
    id: 19,
    required: ["String", "String"],
    optional: ["Number"],
    result: "Number",
  }],
  ["String.lastIndexOf", {
    id: 20,
    required: ["String", "String"],
    optional: ["Number"],
    result: "Number",
  }],
  ["String.includes", {
    id: 21,
    required: ["String", "String"],
    optional: ["Number"],
    result: "Bool",
  }],
  ["String.startsWith", {
    id: 22,
    required: ["String", "String"],
    optional: ["Number"],
    result: "Bool",
  }],
  ["String.endsWith", {
    id: 23,
    required: ["String", "String"],
    optional: ["Number"],
    result: "Bool",
  }],
  ...(["trim", "trimStart", "trimEnd", "toLowerCase", "toUpperCase"] as const)
    .map(
      (
        name,
        index,
      ): [string, LibrarySignature] => [`String.${name}`, {
        id: 24 + index,
        required: ["String"],
        result: "String",
      }],
    ),
  ["String.padStart", {
    id: 29,
    required: ["String", "Number"],
    optional: ["String"],
    result: "String",
  }],
  ["String.padEnd", {
    id: 30,
    required: ["String", "Number"],
    optional: ["String"],
    result: "String",
  }],
  ["String.repeat", {
    id: 31,
    required: ["String", "Number"],
    result: "String",
  }],
  ["String.split", {
    id: 32,
    required: ["String"],
    optional: ["String", "Number"],
    result: "Strings",
  }],
  ["String.replace", {
    id: 33,
    required: ["String", "String", "String"],
    result: "String",
  }],
  ["String.replaceAll", {
    id: 34,
    required: ["String", "String", "String"],
    result: "String",
  }],
  ["NumberConstructor.parseFloat", {
    id: 39,
    required: ["String"],
    result: "Number",
  }],
  ["NumberConstructor.parseInt", {
    id: 40,
    required: ["String", "Number"],
    result: "Number",
  }],
  ["Number.toFixed", {
    id: 41,
    required: ["Number", "Number"],
    result: "String",
  }],
  ["Number.toString", { id: 42, required: ["Number"], result: "String" }],
  ...(["isFinite", "isInteger", "isNaN", "isSafeInteger"] as const).map(
    (
      name,
      index,
    ): [string, LibrarySignature] => [`NumberConstructor.${name}`, {
      id: 44 + index,
      required: ["OptionalNumber"],
      result: "Bool",
    }],
  ),
  ...([
    "abs",
    "ceil",
    "floor",
    "round",
    "trunc",
    "sign",
    "sqrt",
    "exp",
    "log",
    "log2",
    "log10",
  ] as const).map(
    (
      name,
      index,
    ): [string, LibrarySignature] => [`Math.${name}`, {
      id: 48 + index,
      required: ["Number"],
      result: "Number",
    }],
  ),
  ["Math.pow", { id: 59, required: ["Number", "Number"], result: "Number" }],
  ...(["min", "max", "hypot"] as const).map(
    (
      name,
      index,
    ): [string, LibrarySignature] => [`Math.${name}`, {
      id: 60 + index,
      required: [],
      rest: "Number",
      result: "Number",
    }],
  ),
  ["BigInt.toString", { id: 64, required: ["Int"], result: "String" }],
  ["Array.at", {
    id: 79,
    required: ["Array", "Number"],
    result: "OptionalItem",
  }],
  ["Array.includes", {
    id: 80,
    required: ["ScalarArray", "Scalar"],
    optional: ["Number"],
    result: "Bool",
  }],
  ["Array.indexOf", {
    id: 81,
    required: ["ScalarArray", "Scalar"],
    optional: ["Number"],
    result: "Number",
  }],
  ["Array.lastIndexOf", {
    id: 82,
    required: ["ScalarArray", "Scalar"],
    optional: ["Number"],
    result: "Number",
  }],
  ["Array.toSorted", { id: 85, required: ["Array"], result: "Array" }],
  ["Array.toReversed", { id: 87, required: ["Array"], result: "Array" }],
  ["Array.slice", {
    id: 90,
    required: ["Array"],
    optional: ["Number", "Number"],
    result: "Array",
  }],
  ["Array.join", {
    id: 99,
    required: ["Array"],
    optional: ["String"],
    result: "String",
  }],
  ["ObjectConstructor.keys", {
    id: 104,
    required: ["Record"],
    result: "Strings",
  }],
  ["ObjectConstructor.assign", {
    id: 107,
    required: ["Record"],
    rest: "Record",
    result: "Record",
  }],
]);
