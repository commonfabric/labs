/** Compatibility primitives for compiling the existing local row workload wire shape. */

import type { Statement } from "./authoring.ts";

/** Integer validated by the prototype row engine at the storage boundary. */
export type Integer = number;

/** Reads the existing opaque wire key of a verified local statement. */
export declare function rowKey(row: Statement): string;

/** Compares two existing statement keys in the prototype's stable row order. */
export declare function compareRowKeys(
  left: Statement,
  right: Statement,
): number;

/** Refuses the event without applying any row edits when a condition fails. */
export declare function require(condition: boolean): asserts condition;
