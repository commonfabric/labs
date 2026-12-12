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
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value
    : undefined;
}

/** `value`'s property `key`, where `value` is an object that has one. */
export function field(value: Json | undefined, key: string): Json | undefined {
  return objectOf(value)?.[key];
}
