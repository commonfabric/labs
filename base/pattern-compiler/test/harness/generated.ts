/** Well-typed programs generated independently of the compiler. */

import { admitted, type AdmittedFixture } from "./fixtures.ts";

/** Exercises the same source pipeline for systematically varied well-typed terms. */
export function* generatedPrograms(): Iterable<AdmittedFixture> {
  for (const radix of [2, 3, 5]) {
    for (const bias of [-4, 0, 6]) {
      const cases = [-10, -1, 0, 1, 12];
      const sum = cases.map((value) => value * radix + bias)
        .filter((value) => value >= 0).reduce(
          (total, value) => total + value,
          0,
        );
      yield admitted(
        `
        type Term = { kind: "constant"; value: number } | { kind: "linear"; value: number };
        function evaluate(term: Term): number {
          switch (term.kind) {
            case "constant": return term.value;
            case "linear": return term.value * ${radix} + (${bias});
          }
        }
        export function probe(values: number[]) {
          const terms = values.map((value): Term => ({ kind: "linear", value }));
          const result = terms.map(evaluate).filter((n) => n >= 0);
          return result.reduce((total, n) => total + n, evaluate({ kind: "constant", value: 1 }));
        }
      `,
        sum + 1,
        { probes: [{ name: "probe", inputs: () => ({ args: [[...cases]] }) }] },
      );
    }
  }
}
