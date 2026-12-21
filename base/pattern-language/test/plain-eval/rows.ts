/** Fixture labels and row-set reads for plain JavaScript evaluation. */

import {
  type Available,
  isRefused,
  isUnavailable,
  type Unavailable,
  unavailable,
} from "@commonfabric/pattern-language";
import type {
  PlainEvalIntegrityGuard,
  PlainFieldRead,
  PlainPrincipalReader,
} from "@commonfabric/pattern-language/plain-eval";

import { preferUnavailable } from "./evaluate.ts";

/** Labels keyed by row identity and then by field path. */
export type RowLabelTable<Row extends object, Label> = ReadonlyMap<
  Row,
  ReadonlyMap<string, Label>
>;

/** A collection occurrence with the viewer's read result and its schema's skip permission. */
export interface PlainRow<Row extends object> {
  readonly value: Available<Row>;
  readonly permitsSkip?: boolean;
}

/** The integrity required at one field path. */
export interface IntegrityCheck<Requirement> {
  readonly field: string;
  readonly requirement: Requirement;
}

/** A row-set read's requested mode and field requirements. */
export interface RowReadOptions<Requirement> {
  readonly mode?: "strict" | "skip";
  readonly checks?: readonly IntegrityCheck<Requirement>[];
}

/** Fixture labels and the kernel comparison used to check them. */
export interface PlainEvalOptions<Row extends object, Label, Requirement> {
  readonly role?: PlainEvalIntegrityGuard["role"];
  readonly rowLabels: RowLabelTable<Row, Label>;
  readonly principals?: (
    label: Label,
    kind: Parameters<PlainPrincipalReader>[1],
  ) => ReturnType<PlainPrincipalReader>;
  readonly meetsIntegrity: (label: Label, requirement: Requirement) => boolean;
}

/** Reads against a viewer's fixture rows and their field labels. */
export interface PlainEvalContext<Row extends object, Requirement> {
  hasIntegrity(row: Row, field: string, requirement: Requirement): boolean;

  /** Supplies the erased requirement and the origin of a fixture callback's read. */
  integrityGuard(
    resolve: (value: unknown, read?: PlainFieldRead) =>
      | (PlainFieldRead & { readonly requirement: Requirement })
      | undefined,
  ): PlainEvalIntegrityGuard;

  readRows<Selected extends Row>(
    rows: readonly PlainRow<Selected>[],
    options?: RowReadOptions<Requirement>,
  ): Available<Selected[]>;
}

/** Supplies integrity checks and row modes for a fixture's viewer-readable rows. */
export function createPlainEvalContext<Row extends object, Label, Requirement>(
  { rowLabels, meetsIntegrity, principals, role }: PlainEvalOptions<
    Row,
    Label,
    Requirement
  >,
): PlainEvalContext<Row, Requirement> {
  const labels: ReadonlyMap<unknown, ReadonlyMap<string, Label>> = rowLabels;

  // Ruling needed (LABEL-92): An integrity a reader requires.
  function hasIntegrity(
    row: unknown,
    field: string,
    requirement: Requirement,
  ): boolean {
    const label = labels.get(row)?.get(field);
    return label !== undefined && meetsIntegrity(label, requirement);
  }

  // Ruling needed (LABEL-92): An integrity a reader requires.
  // Ruling needed (LABEL-39 to LABEL-41): What each row mode reveals.
  // Ruling needed (LANG-2): A strict read and a withheld row outside its window.
  function readRows<Selected extends Row>(
    rows: readonly PlainRow<Selected>[],
    { mode = "strict", checks = [] }: RowReadOptions<Requirement> = {},
  ): Available<Selected[]> {
    if (mode !== "strict" && mode !== "skip") {
      throw new TypeError("Unsupported plain evaluation row mode");
    }
    const visible: Selected[] = [];
    let preferred: Unavailable | undefined;
    for (const { value, permitsSkip } of rows) {
      const result = isUnavailable(value) ||
          checks.every(({ field, requirement }) =>
            hasIntegrity(value, field, requirement)
          )
        ? value
        : unavailable({ reason: "refused" });

      if (!isUnavailable(result)) {
        visible.push(result);
      } else if (!(mode === "skip" && permitsSkip && isRefused(result))) {
        preferred = preferUnavailable(preferred, result);
      }
    }
    return preferred ?? visible;
  }

  return {
    hasIntegrity,
    integrityGuard(resolve) {
      const guard: PlainEvalIntegrityGuard = (value, read) => {
        const check = resolve(value, read);
        if (check === undefined) return false;
        const origin = read ?? check;
        return hasIntegrity(origin.row, origin.field, check.requirement);
      };
      if (role) guard.role = role;
      if (principals) {
        guard.principals = function* (value, kind, read) {
          const target = labels.get(value);
          const fields = target ?? labels.get(read?.row);
          if (!fields) return;
          for (const [name, label] of fields) {
            if (target || read?.field === name) yield* principals(label, kind);
          }
        };
      }
      return guard;
    },
    readRows,
  };
}
