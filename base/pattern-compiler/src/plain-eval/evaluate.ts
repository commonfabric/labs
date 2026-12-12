/** Plain JavaScript evaluation and propagation of unavailable inputs. */

import {
  isUnavailable,
  type Unavailable,
} from "@commonfabric/pattern-language";
import {
  type PlainEvalIntegrityGuard,
  withPlainEvalIntegrity,
} from "@commonfabric/pattern-language/plain-eval";

const reasonRank = {
  error: 0,
  obsolete: 0,
  refused: 0,
  pending: 1,
  syncing: 2,
} satisfies Record<Unavailable["reason"], number>;

export function preferUnavailable(
  first: Unavailable | undefined,
  next: Unavailable,
): Unavailable {
  return first === undefined ||
      reasonRank[next.reason] < reasonRank[first.reason]
    ? next
    : first;
}

/** Bindings that may each be unavailable before evaluation. */
export type InputsWithAvailability<Inputs extends readonly unknown[]> = {
  readonly [Index in keyof Inputs]: Inputs[Index] | Unavailable;
};

function inputsAreAvailable<Inputs extends readonly unknown[]>(
  inputs: InputsWithAvailability<Inputs>,
): inputs is Inputs {
  return inputs.every((input) => !isUnavailable(input));
}

/**
 * Runs a fixture callback with its unguarded inputs in source order.
 * Guarded paths are captured by the callback or read through a guard on a field
 * of an available row. Use `evaluatePlainSource` for authored code.
 */
export function evaluatePlain<Inputs extends readonly unknown[], Output>(
  inputs: InputsWithAvailability<Inputs>,
  expression: (...inputs: NoInfer<Inputs>) => Output,
  integrityGuard?: PlainEvalIntegrityGuard,
): Output | Unavailable {
  if (inputsAreAvailable(inputs)) {
    return withPlainEvalIntegrity(integrityGuard, () => expression(...inputs));
  }

  let preferred: Unavailable | undefined;
  for (const input of inputs) {
    if (isUnavailable(input)) preferred = preferUnavailable(preferred, input);
  }
  if (preferred === undefined) {
    throw new Error(
      "Plain evaluation inputs changed while reading availability",
    );
  }
  return preferred;
}
