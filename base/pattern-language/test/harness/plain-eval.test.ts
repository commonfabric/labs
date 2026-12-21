import { expect } from "@std/expect";

import {
  hasError,
  hasIntegrity,
  isObsolete,
  isPending,
  isRefused,
  isSyncing,
  isUnavailable,
  myRole,
  type Principal,
  principalOf,
  unavailable,
} from "@commonfabric/pattern-language";
import { describe, it } from "@commonfabric/test-support/test";
import { utf8Compare as compareCodePoints } from "@commonfabric/text/utf8";

import { evaluatePlain } from "../plain-eval/evaluate.ts";
import {
  createPlainEvalContext,
  type RowLabelTable,
} from "../plain-eval/rows.ts";
import { evaluatePlainSource } from "../plain-eval/source.ts";

describe("plain-eval", () => {
  it("checks each bigint addition in a reduction before adding the next term", () => {
    const maximum = 9223372036854775807n;
    const sum = (values: bigint[]) =>
      evaluatePlainSource(
        [values.map((amount) => ({ amount }))],
        "(rows) => rows.reduce((sum, row) => sum + row.amount, 0n)",
      );
    expect(() => sum([maximum, 1n, -1n])).toThrow(
      new RangeError("IntegerOverflow"),
    );
    expect(sum([maximum, -1n, 1n])).toBe(maximum);
  });

  it("uses the supplied binding in plain evaluation", () => {
    expect(evaluatePlain([{ taster: { name: "Alex" } }], (s) => s.taster.name))
      .toBe("Alex");
  });

  it("T-LANG-26 uses the current fixture for the viewer and ten room references", () => {
    const rooms = Array.from({ length: 10 }, (_, id) => ({ id }));
    const roles = ["sender", "reader", "writer", "owner"] as const;
    const context = createPlainEvalContext({
      rowLabels: new Map(),
      meetsIntegrity: () => false,
      role: (ref) =>
        ref
          ? roles[rooms.findIndex((r) => r === ref) % roles.length]
          : "writer",
    });
    const read = () =>
      evaluatePlainSource(
        [rooms, myRole],
        "(rooms, role) => [role(), ...rooms.map(room => role(room))]",
        context.integrityGuard(() => undefined),
      );
    expect(read()).toEqual([
      "writer",
      ...rooms.map((r) => roles[r.id % roles.length]),
    ]);
    expect(() => myRole()).toThrow("viewer role");
  });

  it("T-LANG-25 reads one principal from the selected field or projected row", () => {
    const a = Object.assign({} as Principal, { id: 1 });
    const b = Object.assign({} as Principal, { id: 2 });
    const row = { name: "same", bio: "same" };
    const labels = new Map([["name", a], ["bio", a]]);
    const context = createPlainEvalContext({
      rowLabels: new Map([[row, labels]]),
      meetsIntegrity: () => false,
      principals: (subject, kind) => kind === "authored-by" ? [subject] : [],
    });
    const read = () =>
      evaluatePlainSource(
        [row, principalOf, { profile: row }],
        '(r, get, state) => [get(r.name,"authored-by"),get(r.bio,"authored-by"),get(state.profile,"authored-by"),get(r,"represents-principal")]',
        context.integrityGuard(() => undefined),
      );
    expect(read()).toEqual([a, a, a, undefined]);
    labels.set("bio", b);
    expect(read()).toEqual([a, b, undefined, undefined]);
  });

  describe("evaluatePlain()", () => {
    it("runs an ordinary expression over the viewer's rows in input order", () => {
      const rows = [{ label: "\u{10000}", count: 2 }, {
        label: "\ue000",
        count: 4,
      }];
      const result = evaluatePlain(
        [rows, 2],
        (visible, minimum) =>
          visible.filter((row) => row.count >= minimum)
            .toSorted((a, b) => compareCodePoints(a.label, b.label))
            .map((row) => row.label),
      );

      expect(result).toEqual(["\ue000", "\u{10000}"]);
      expect(rows.map((row) => row.label)).toEqual(["\u{10000}", "\ue000"]);
    });

    it("compares and sorts authored strings by code point", () => {
      expect(evaluatePlainSource(
        [],
        String.raw`() => [
          "\u{10000}" < "\uE000",
          "\u{10000}" <= "\uE000",
          "\u{10000}" > "\uE000",
          "\uE000" >= "\u{10000}",
          ["\u{10000}", "\uE000"].sort(),
          ["\u{10000}", "\uE000"].toSorted(undefined),
          ["\uE000", "\u{10000}", "\uD800"]?.["sort"](),
        ]`,
      )).toEqual([
        false,
        false,
        true,
        false,
        ["\uE000", "\u{10000}"],
        ["\uE000", "\u{10000}"],
        ["\uD800", "\uE000", "\u{10000}"],
      ]);
    });

    it("preserves numeric comparisons and explicit sort comparators", () => {
      expect(evaluatePlainSource(
        [[2, 10, 1]],
        `(values: number[]) => [
          2 < 10,
          NaN >= 1,
          values.toSorted(),
          values.sort((left, right) => right - left),
        ]`,
      )).toEqual([true, false, [1, 10, 2], [10, 2, 1]]);
    });

    it("sorts by code point when the method is wrapped in type expressions", () => {
      expect(evaluatePlainSource(
        [],
        String.raw`() => [
          (["\u{10000}", "\uE000"].sort satisfies () => string[])(),
          ((["\u{10000}", "\uE000"]["toSorted" as "toSorted"]) as () => string[])(),
        ]`,
      )).toEqual([["\uE000", "\u{10000}"], ["\uE000", "\u{10000}"]]);
    });

    it("preserves null and undefined as distinct JavaScript values", () => {
      const decoded = JSON.parse('{"text":null}');
      expect(evaluatePlainSource(
        [decoded, undefined],
        "(decoded, absent) => [decoded.text, absent, decoded.text === absent]",
      )).toEqual([null, undefined, false]);
    });

    it("passes an empty array and an absent point read through as values", () => {
      const rows: { name?: string }[] = [];
      expect(evaluatePlain([rows, undefined, ""], (visible, missing, text) => [
        visible.length,
        missing,
        text,
      ])).toEqual([0, undefined, ""]);
    });

    it("propagates an unavailable binding instead of evaluating it as an empty array", () => {
      const missing = unavailable({ reason: "syncing" });
      let evaluated = false;
      const result = evaluatePlain([missing], () => {
        evaluated = true;
        return 0;
      });
      expect(evaluated).toBe(false);
      expect(result).toBe(missing);
      expect(evaluatePlainSource([missing], "() => { throw Error(); }")).toBe(
        missing,
      );
    });

    it("preserves the first reason in the highest-ranked tier and its details", () => {
      const pending = unavailable({ reason: "pending" });
      const syncing = unavailable({ reason: "syncing" });
      const refused = unavailable({ reason: "refused" });
      const fault = unavailable({
        reason: "error",
        kind: "failed-effect",
        message: "Try again",
      });
      const obsolete = unavailable({
        reason: "obsolete",
        message: "Use the new source",
      });
      expect(evaluatePlain([syncing, pending], () => 0)).toBe(pending);
      expect(evaluatePlain([pending, refused, fault], () => 0)).toBe(refused);
      expect(evaluatePlain([syncing, fault, obsolete], () => 0)).toBe(fault);
      expect(evaluatePlain([obsolete, fault], () => 0)).toBe(obsolete);
      expect(evaluatePlain([fault], () => 0)).toMatchObject({
        reason: "error",
        kind: "failed-effect",
        message: "Try again",
      });
    });

    it("lets an expression inspect guarded fields independently", () => {
      const row = {
        name: "Aster",
        description: unavailable({ reason: "pending" }),
      };
      const title = evaluatePlain([row.name], (name) => name.toUpperCase());
      const guarded = evaluatePlain(
        [row],
        ({ description }) => isPending(description) ? "Loading" : description,
      );

      expect(title).toBe("ASTER");
      expect(guarded).toBe("Loading");
      expect(evaluatePlain([row.description], () => "ready")).toBe(
        row.description,
      );
    });

    it("surfaces an unexpected exception from the expression", () => {
      expect(() =>
        evaluatePlain([], () => {
          throw new Error("Unexpected expression failure");
        })
      ).toThrow("Unexpected expression failure");
    });
  });

  describe("availability guards", () => {
    it("recognizes each wrapper and reserves messages for errors and obsolete sources", () => {
      expect(isPending(unavailable({ reason: "pending" }))).toBe(true);
      expect(isSyncing(unavailable({ reason: "syncing" }))).toBe(true);
      expect(isRefused(unavailable({ reason: "refused" }))).toBe(true);
      expect(hasError(unavailable({
        reason: "error",
        kind: "assertion",
        message: "Invalid request",
      }))).toBe(true);
      expect(isObsolete(unavailable({ reason: "obsolete" }))).toBe(true);
      expect(
        isObsolete(
          unavailable({ reason: "obsolete", message: "Use the new source" }),
        ),
      ).toBe(true);
      expect(isUnavailable(undefined)).toBe(false);
      expect(isUnavailable(null)).toBe(false);
      expect(isUnavailable({ reason: "refused" })).toBe(false);
      expect(hasError(unavailable({ reason: "refused" }))).toBe(false);
    });
    it("throws for an unsupported reason", () => {
      // @ts-expect-error Exercise an input from an untyped fixture.
      expect(() => unavailable({ reason: "waiting" }))
        .toThrow("Unsupported unavailable reason");
    });
  });

  describe("compareCodePoints()", () => {
    it("orders astral characters after U+E000 through U+FFFF", () => {
      expect(compareCodePoints("\u{10000}", "\ue000")).toBeGreaterThan(0);
      expect(compareCodePoints("\u{10000}", "\uffff")).toBeGreaterThan(0);
      expect(compareCodePoints("\uffff", "\u{10000}")).toBeLessThan(0);
      expect(compareCodePoints("\u{10000}", "\u{10001}")).toBeLessThan(0);
    });

    it("orders unpaired surrogates at their own values and respects prefixes", () => {
      expect(compareCodePoints("\ud800x", "\u{10000}")).toBeLessThan(0);
      expect(compareCodePoints("\udfff", "\ue000")).toBeLessThan(0);
      expect(compareCodePoints("\u{10000}", "\u{10000}a")).toBeLessThan(0);
      expect(compareCodePoints("\u{10000}", "\u{10000}")).toBe(0);
      expect(compareCodePoints("", "a")).toBeLessThan(0);
    });
  });

  describe("integrity and row modes", () => {
    it("checks the requested field on each row by identity using the supplied comparison", () => {
      const verified = { title: "Order", details: { note: "Pick up" } };
      const unverified = { ...verified };
      const sameLabel = { issuer: "reviewer", grade: 3 };
      const rowLabels: RowLabelTable<typeof verified, typeof sameLabel> =
        new Map([
          [
            verified,
            new Map([["details.note", sameLabel], ["title", {
              issuer: "other",
              grade: 3,
            }]]),
          ],
          [
            unverified,
            new Map([["details.note", { issuer: "reviewer", grade: 1 }]]),
          ],
        ]);
      const context = createPlainEvalContext({
        rowLabels,
        meetsIntegrity: (
          label,
          required: { issuer: string; minimum: number },
        ) =>
          label.issuer === required.issuer && label.grade >= required.minimum,
      });
      const requirement = { issuer: "reviewer", minimum: 2 };
      expect(context.hasIntegrity(verified, "details.note", requirement)).toBe(
        true,
      );
      expect(context.hasIntegrity(verified, "title", requirement)).toBe(false);
      expect(context.hasIntegrity({ ...verified }, "details.note", requirement))
        .toBe(false);

      const checkNote = (row: typeof verified) =>
        context.integrityGuard((value) =>
          value === row.details.note
            ? { row, field: "details.note", requirement }
            : undefined
        );
      for (
        const [row, expected] of [
          [verified, true],
          [unverified, false],
          [{ ...verified }, false],
        ] as const
      ) {
        expect(evaluatePlain(
          [row],
          (row) => hasIntegrity(row.details.note),
          checkNote(row),
        )).toBe(expected);
      }
      expect(evaluatePlainSource(
        [verified, hasIntegrity],
        "(row, hasIntegrity) => hasIntegrity(row.details.note)",
        checkNote(verified),
      )).toBe(true);
      expect(() => hasIntegrity(verified)).toThrow("inside plain evaluation");

      expect(evaluatePlain([], () => {
        expect(() =>
          evaluatePlain([], () => {
            expect(hasIntegrity(unverified.details.note)).toBe(false);
            throw new Error("Inner evaluation failed");
          }, checkNote(unverified))
        ).toThrow("Inner evaluation failed");
        return hasIntegrity(verified.details.note);
      }, checkNote(verified))).toBe(true);

      const rows = [{ value: unverified, permitsSkip: true }, {
        value: verified,
      }];
      const checks = [{ field: "details.note", requirement }];
      expect(isRefused(context.readRows(rows, { checks }))).toBe(true);
      const visible = context.readRows(rows, { mode: "skip", checks });
      expect(visible).toEqual([verified]);
      expect(evaluatePlain([visible], (rows) => rows[0])).toBe(verified);
    });

    it("checks equal values against each read's own row and field in one expression", () => {
      const details = { note: "Same", title: "Same" };
      const verified = { details };
      const unverified = { details };
      const context = createPlainEvalContext({
        rowLabels: new Map([
          [verified, new Map([["details.note", "reviewed"]])],
          [unverified, new Map([["details.note", "unreviewed"]])],
        ]),
        meetsIntegrity: (label, required: string) => label === required,
      });
      const guard = context.integrityGuard(() => ({
        row: verified,
        field: "details.note",
        requirement: "reviewed",
      }));
      expect(evaluatePlainSource(
        [verified, unverified, hasIntegrity],
        "(first, second, check) => [check(first.details.note), check(second.details.note)]",
        guard,
      )).toEqual([true, false]);
      expect(evaluatePlainSource(
        [[verified], hasIntegrity],
        '(rows, check) => [check(rows[0].details["note"]), check(rows[0].details.title)]',
        guard,
      )).toEqual([true, false]);
      expect(evaluatePlainSource(
        [verified, (value: string) => value],
        "(row, hasIntegrity) => hasIntegrity(row.details.note)",
      )).toBe("Same");
    });

    it("keeps the origin of equal field values in local constants", () => {
      const verified = { title: "Same" };
      const unverified = { title: "Same" };
      const context = createPlainEvalContext({
        rowLabels: new Map([
          [verified, new Map([["title", "reviewed"]])],
          [unverified, new Map([["title", "unreviewed"]])],
        ]),
        meetsIntegrity: (label, required: string) => label === required,
      });
      const guard = context.integrityGuard((_, read) =>
        read && { ...read, requirement: "reviewed" }
      );
      expect(evaluatePlainSource(
        [verified, unverified, hasIntegrity],
        `(first, second, check) => {
          const a = first.title, b = second["title"];
          return [check(a), check(b)];
        }`,
        guard,
      )).toEqual([true, false]);
    });

    it("uses the captured field value and resolves each constant in its own scope", () => {
      let reads = 0;
      const verified = {
        get title() {
          reads++;
          return "Original";
        },
      };
      const unverified = { title: "Original" };
      const context = createPlainEvalContext({
        rowLabels: new Map([[verified, new Map([["title", "reviewed"]])]]),
        meetsIntegrity: (label, required: string) => label === required,
      });
      const guard = context.integrityGuard((value, read) =>
        value === "Original" && read
          ? { ...read, requirement: "reviewed" }
          : undefined
      );
      expect(evaluatePlainSource(
        [verified, unverified, hasIntegrity],
        `(first, second, check) => {
          const checkOuter = () => check(title);
          const title = first.title;
          const checkInner = () => {
            const title = second.title;
            return check(title);
          };
          return [checkOuter(), checkInner(), title];
        }`,
        guard,
      )).toEqual([true, false, "Original"]);
      expect(reads).toBe(1);
    });

    it("keeps every readable occurrence and checks all required fields", () => {
      const first = { title: "Aster" };
      const second = { title: "Birch" };
      const rowLabels = new Map([
        [first, new Map([["title", true], ["description", false]])],
        [second, new Map([["title", true], ["description", true]])],
      ]);
      const context = createPlainEvalContext({
        rowLabels,
        meetsIntegrity: (label, requirement: boolean) => label === requirement,
      });
      const checks = [
        { field: "title", requirement: true },
        { field: "description", requirement: true },
      ];
      const visible = context.readRows([
        { value: second },
        { value: first, permitsSkip: true },
        { value: second },
      ], { mode: "skip", checks });
      expect(visible).toEqual([second, second]);
      expect(evaluatePlain([visible], (rows) => rows[0] === rows[1])).toBe(
        true,
      );
    });

    it("requires permission to skip each withheld row, including a refused member", () => {
      const refused = unavailable({ reason: "refused" });
      const visible = { title: "Visible" };
      const context = createPlainEvalContext({
        rowLabels: new Map(),
        meetsIntegrity: () => true,
      });
      const permitted = { value: refused, permitsSkip: true };
      const strict = { value: refused };
      expect(context.readRows([permitted, { value: visible }])).toBe(refused);
      expect(
        context.readRows([permitted, { value: visible }], { mode: "skip" }),
      )
        .toEqual([visible]);
      expect(
        context.readRows([permitted, { value: visible }, strict], {
          mode: "skip",
        }),
      )
        .toBe(refused);
    });

    it("propagates required fields that are unready or faulted under skip", () => {
      const context = createPlainEvalContext({
        rowLabels: new Map(),
        meetsIntegrity: () => true,
      });
      const pending = unavailable({ reason: "pending" });
      const fault = unavailable({
        reason: "error",
        kind: "assertion",
        message: "Input is invalid",
      });
      const row = { title: "Visible", required: pending };
      const value = evaluatePlain([row.required], () => row);
      expect(context.readRows([{ value, permitsSkip: true }], { mode: "skip" }))
        .toBe(pending);
      expect(context.readRows([
        { value: pending, permitsSkip: true },
        { value: fault, permitsSkip: true },
      ], { mode: "skip" })).toBe(fault);
    });
  });
});
