import { isObjectNotArray } from "@commonfabric/js-values/types";

/** A value JSON can carry. */
export type Json =
  | null
  | boolean
  | number
  | string
  | Json[]
  | { [key: string]: Json };

/** `value`, where it is an object rather than an array or a scalar. */
export function objectOf(
  value: Json | undefined,
): { [key: string]: Json } | undefined {
  return isObjectNotArray(value) ? value : undefined;
}

/** `value`'s own property `key`, where `value` is an object that has one. */
export function field(value: Json | undefined, key: string): Json | undefined {
  const object = objectOf(value);
  return object !== undefined && Object.hasOwn(object, key)
    ? object[key]
    : undefined;
}
