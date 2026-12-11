/** Plain JavaScript evaluation and propagation of unavailable inputs. */

import {
  isUnavailable,
  type Unavailable,
} from "@commonfabric/pattern-language";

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

type InputsWithAvailability<Inputs extends readonly unknown[]> = {
  readonly [Index in keyof Inputs]: Inputs[Index] | Unavailable;
};

function inputsAreAvailable<Inputs extends readonly unknown[]>(
  inputs: InputsWithAvailability<Inputs>,
): inputs is Inputs {
  return inputs.every((input) => !isUnavailable(input));
}

/**
 * Runs a derived expression with its unguarded inputs in source order.
 * Guarded paths are captured by the callback or read through a guard on a field
 * of an available row.
 */
export function evaluatePlain<Inputs extends readonly unknown[], Output>(
  inputs: InputsWithAvailability<Inputs>,
  expression: (...inputs: NoInfer<Inputs>) => Output,
): Output | Unavailable {
  if (inputsAreAvailable(inputs)) return expression(...inputs);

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
