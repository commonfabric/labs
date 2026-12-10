import { assertEquals } from "@std/assert";
import { expect } from "@std/expect";
import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import { parseIfcLabel } from "@commonfabric/runner/cfc";
import { describe, it, test } from "@commonfabric/test-support/test";

import {
  cfcResultFromRunscSidecar,
  deniedCfcResult,
} from "../src/sandbox/runsc-cfc-result.ts";

const command = { stdout: "out\n", stderr: "err\n", exitCode: 0 };

test("cfcResultFromRunscSidecar denies an unsupported version", () => {
  const r = cfcResultFromRunscSidecar(
    { version: 2, containerId: "c1", cfcTaint: {} },
    "c1",
    command,
  );
  assertEquals(r.stdout.policy, "denied");
  assertEquals(r.diagnostics?.[0]?.code, "runsc_cfc_sidecar_version");
});

test("cfcResultFromRunscSidecar denies a result for another container", () => {
  const r = cfcResultFromRunscSidecar(
    { version: 1, containerId: "other", cfcTaint: {} },
    "c1",
    command,
  );
  assertEquals(r.exitCode.policy, "denied");
  assertEquals(
    r.diagnostics?.[0]?.code,
    "runsc_cfc_sidecar_container_mismatch",
  );
  assertEquals(r.diagnostics?.[0]?.details?.actualContainerId, "other");
});

test("cfcResultFromRunscSidecar denies a result with no taint", () => {
  const r = cfcResultFromRunscSidecar(
    { version: 1, containerId: "c1" },
    "c1",
    command,
  );
  assertEquals(r.diagnostics?.[0]?.code, "runsc_cfc_sidecar_missing_taint");
});

test("cfcResultFromRunscSidecar observes a public taint and withholds a confidential one", () => {
  const pub = cfcResultFromRunscSidecar(
    {
      version: 1,
      containerId: "c1",
      sandboxId: "c1",
      waitStatus: 0,
      cfcTaint: { string: "{conf: ⊤, integ: ∅}", xattrJSON: {} },
    },
    "c1",
    command,
  );
  assertEquals(pub.stdout.policy, "observed");
  if (pub.stdout.policy === "observed") {
    assertEquals(pub.stdout.segments[0]?.text, "out\n");
  }
  assertEquals(pub.exitCode.policy, "observed");
  assertEquals(pub.diagnostics?.[0]?.details?.sandboxId, "c1");
  assertEquals(pub.diagnostics?.[0]?.details?.waitStatus, 0);

  const label = {
    confidentiality: [{
      subject: "did:key:alice",
      type: "gvisor.dev/gvisor/cfc/atom",
      typeCode: 1,
    }],
  };
  const secret = cfcResultFromRunscSidecar(
    {
      version: 1,
      containerId: "c1",
      cfcTaint: {
        string: "{conf: User(did:key:alice), integ: ∅}",
        xattrJSON: label,
      },
    },
    "c1",
    command,
  );
  // runsc's own atom has no meaning to the runner, so the label is unread.
  assertEquals(secret.stdout.policy, "opaque");
  assertEquals(secret.stderr.policy, "opaque");
  assertEquals(secret.exitCode.policy, "opaque");
  assertEquals(secret.stdout.label, label);
  if (secret.stdout.policy === "opaque") {
    assertEquals(secret.stdout.byteLength, undefined);
  }
  assertEquals(
    secret.diagnostics?.[0]?.details?.runscTaint,
    "{conf: User(did:key:alice), integ: ∅}",
  );
});

test("deniedCfcResult denies every channel with the reason", () => {
  const r = deniedCfcResult("code_x", "why", { k: "v" });
  assertEquals(r.stdout.policy, "denied");
  assertEquals(r.stderr.policy, "denied");
  assertEquals(r.exitCode.policy, "denied");
  assertEquals(r.diagnostics?.[0]?.details?.k, "v");
});

test("cfcResultFromRunscSidecar denies a malformed taint rather than reading it as public", () => {
  for (
    const cfcTaint of [
      {},
      { string: 7 },
      { xattrJSON: "not-an-object" },
      { string: "{conf: ⊤, integ: ∅}", xattrJSON: ["x"] },
    ]
  ) {
    const r = cfcResultFromRunscSidecar(
      { version: 1, containerId: "c1", cfcTaint } as Parameters<
        typeof cfcResultFromRunscSidecar
      >[0],
      "c1",
      command,
    );
    assertEquals(r.stdout.policy, "denied", JSON.stringify(cfcTaint));
    assertEquals(r.diagnostics?.[0]?.code, "runsc_cfc_sidecar_malformed_taint");
  }
});

// ---------------------------------------------------------------------------
// The verdict table: every row names the verdict for the direct runsc driver.
// Beside an `xattrJSON` object the driver requires `string`, when present, to
// agree with it.
// ---------------------------------------------------------------------------

type Verdict = "observed" | "opaque" | "denied";

const EMPTY = "{conf: ⊤, integ: ∅}";
const ALICE = "{conf: User(did:key:alice), integ: ∅}";
const aliceAtom = { type: CFC_ATOM_TYPE.User, subject: "did:key:alice" };
const bobAtom = { type: CFC_ATOM_TYPE.User, subject: "did:key:bob" };

interface VerdictRow {
  name: string;
  cfcTaint: unknown;
  direct: Verdict;
}

const same = (
  name: string,
  cfcTaint: unknown,
  verdict: Verdict,
): VerdictRow => ({ name, cfcTaint, direct: verdict });

const VERDICT_TABLE: VerdictRow[] = [
  // What runsc writes.
  same(
    "what runsc writes for a public result",
    { string: EMPTY, xattrJSON: {} },
    "observed",
  ),
  same("what runsc writes for a confidential result", {
    string: ALICE,
    xattrJSON: { confidentiality: [aliceAtom] },
  }, "observed"),
  same("an integrity claim alone", {
    string: "{conf: ⊤, integ: {did:key:bob}}",
    xattrJSON: { integrity: [bobAtom] },
  }, "observed"),
  same("a clause of alternatives", {
    string: "{conf: User(did:key:alice) ∨ User(did:key:bob), integ: ∅}",
    xattrJSON: { confidentiality: [{ anyOf: [aliceAtom, bobAtom] }] },
  }, "observed"),
  same("empty arrays written out", {
    string: EMPTY,
    xattrJSON: { confidentiality: [], integrity: [] },
  }, "observed"),
  same("the xattr form alone, empty", { xattrJSON: {} }, "observed"),
  same("the xattr form alone, confidential", {
    xattrJSON: { confidentiality: [aliceAtom] },
  }, "observed"),

  // No representation at all, or one of the wrong type: denied.
  same("an empty taint", {}, "denied"),
  same("a null xattrJSON", { string: EMPTY, xattrJSON: null }, "denied"),
  same("an array xattrJSON", { string: "x", xattrJSON: [] }, "denied"),
  same("a string xattrJSON", { xattrJSON: "not-an-object" }, "denied"),
  same("a number string", { string: 5, xattrJSON: {} }, "denied"),
  same("a number string alone", { string: 7 }, "denied"),

  // The string form alone is never readable, whatever it spells.
  same("the empty spelling with no xattrJSON", { string: EMPTY }, "opaque"),
  same("an empty string alone", { string: "" }, "opaque"),
  same("a whitespace string alone", { string: "  \n" }, "opaque"),
  same("a bare-braces string alone", { string: "{}" }, "opaque"),
  same("a tainted string alone", { string: ALICE }, "opaque"),

  // Both forms present: a blank string never agrees.
  same(
    "an empty string beside an empty xattr",
    { string: "", xattrJSON: {} },
    "opaque",
  ),
  same(
    "a whitespace string beside an empty xattr",
    { string: " \t\n", xattrJSON: {} },
    "opaque",
  ),
  same("an empty string beside a tainted xattr", {
    string: "",
    xattrJSON: { confidentiality: [aliceAtom] },
  }, "opaque"),

  // Both forms present and they disagree: withheld.
  same(
    "a tainted string beside an empty xattr",
    { string: ALICE, xattrJSON: {} },
    "opaque",
  ),
  same(
    "an unfamiliar spelling beside an empty xattr",
    { string: "{conf: public, integ: empty}", xattrJSON: {} },
    "opaque",
  ),
  same(
    "the empty spelling, padded, beside an empty xattr",
    { string: ` ${EMPTY}\n`, xattrJSON: {} },
    "opaque",
  ),
  same("the empty spelling beside a tainted xattr", {
    string: EMPTY,
    xattrJSON: { confidentiality: [aliceAtom] },
  }, "opaque"),
  same("the empty spelling beside an integrity-tainted xattr", {
    string: EMPTY,
    xattrJSON: { integrity: [aliceAtom] },
  }, "opaque"),

  // `confidentiality` / `integrity` present and not an array: unreadable.
  same("an object confidentiality", {
    string: EMPTY,
    xattrJSON: { confidentiality: {} },
  }, "denied"),
  same("an object confidentiality holding an empty array", {
    string: EMPTY,
    xattrJSON: { confidentiality: { a: [] } },
  }, "denied"),
  same("a primitive confidentiality", {
    string: EMPTY,
    xattrJSON: { confidentiality: "secret" },
  }, "denied"),
  same("a null confidentiality", {
    string: EMPTY,
    xattrJSON: { confidentiality: null },
  }, "denied"),
  same("an object integrity", {
    string: EMPTY,
    xattrJSON: { integrity: {} },
  }, "denied"),
  same("a primitive integrity", {
    string: EMPTY,
    xattrJSON: { confidentiality: [], integrity: 0 },
  }, "denied"),

  // Arrays whose items are not atoms the runner reads: withheld.
  same("an atom with no type", {
    string: ALICE,
    xattrJSON: { confidentiality: [{ subject: "did:key:alice" }] },
  }, "opaque"),
  same("a bare string clause", {
    string: ALICE,
    xattrJSON: { confidentiality: ["did:key:alice"] },
  }, "opaque"),
  same("one of runsc's own atoms", {
    string: ALICE,
    xattrJSON: {
      confidentiality: [{
        subject: "did:key:alice",
        type: "gvisor.dev/gvisor/cfc/atom",
        typeCode: 1,
      }],
    },
  }, "opaque"),
  same("runsc's own spelling of a clause of alternatives", {
    string: "{conf: User(did:key:alice) ∨ User(did:key:bob), integ: ∅}",
    xattrJSON: {
      confidentiality: [{
        anyOf: [aliceAtom, bobAtom],
        type: "gvisor.dev/gvisor/cfc/anyOf",
      }],
    },
  }, "opaque"),
  same("a readable clause beside an unreadable one", {
    string: ALICE,
    xattrJSON: { confidentiality: [aliceAtom, { subject: "x" }] },
  }, "opaque"),

  // Keys runsc does not write: not evidence of any label.
  same("unfamiliar keys with empty values", {
    string: EMPTY,
    xattrJSON: { conf: [], labels: {} },
  }, "opaque"),
  same("one unfamiliar key holding an empty array", {
    string: EMPTY,
    xattrJSON: { conf: [] },
  }, "opaque"),
  same("an unfamiliar key beside empty known ones", {
    string: EMPTY,
    xattrJSON: { confidentiality: [], integrity: [], extra: { inner: [] } },
  }, "opaque"),
  same("an unfamiliar key holding a primitive", {
    string: EMPTY,
    xattrJSON: { extra: "secret" },
  }, "opaque"),
  same("an unfamiliar key holding a nested object with content", {
    string: EMPTY,
    xattrJSON: { extra: { inner: [{ subject: "x" }] } },
  }, "opaque"),
  same("an unfamiliar key beside a confidential label", {
    string: ALICE,
    xattrJSON: { confidentiality: [aliceAtom], extra: [] },
  }, "opaque"),
];

const resultOf = (cfcTaint: unknown) =>
  cfcResultFromRunscSidecar(
    { version: 1, containerId: "c1", cfcTaint },
    "c1",
    command,
  );

const verdictOf = (cfcTaint: unknown): Verdict => {
  const r = resultOf(cfcTaint);
  // The three channels always carry one verdict between them.
  assertEquals(r.stderr.policy, r.stdout.policy);
  assertEquals(r.exitCode.policy, r.stdout.policy);
  return r.stdout.policy;
};

test("cfcResultFromRunscSidecar verdict table, direct runsc driver", () => {
  for (const row of VERDICT_TABLE) {
    assertEquals(
      verdictOf(row.cfcTaint),
      row.direct,
      `${row.name}: ${JSON.stringify(row.cfcTaint)}`,
    );
  }
});

test("cfcResultFromRunscSidecar names the container id in a mismatch", () => {
  assertEquals(
    cfcResultFromRunscSidecar(
      { version: 1, containerId: "other", cfcTaint: {} },
      "c1",
      command,
    ).diagnostics?.[0]?.message,
    "runsc CFC result sidecar did not match the container ID",
  );
});

test("cfcResultFromRunscSidecar carries the readable part of a withheld label", () => {
  const r = cfcResultFromRunscSidecar(
    {
      version: 1,
      containerId: "c1",
      cfcTaint: {
        string: "{conf: ⊤, integ: {did:key:bob}}",
        xattrJSON: { integrity: [{ subject: "did:key:bob" }] },
      },
    },
    "c1",
    command,
  );
  assertEquals(r.stdout.policy, "opaque");
  assertEquals(r.stdout.label, { integrity: [{ subject: "did:key:bob" }] });
});

describe("runsc-cfc-result", () => {
  describe("cfcResultFromRunscSidecar()", () => {
    it("reports a confidential result's text and exit status as observed, under the label it parses", () => {
      const r = cfcResultFromRunscSidecar(
        {
          version: 1,
          containerId: "c1",
          cfcTaint: {
            string: ALICE,
            xattrJSON: { confidentiality: [aliceAtom] },
          },
        },
        "c1",
        { stdout: "out\n", stderr: "err\n", exitCode: 3 },
      );
      const label = { confidentiality: [aliceAtom] };
      expect(r.stdout).toEqual({
        channel: "stdout",
        policy: "observed",
        label,
        segments: [{ text: "out\n", label, offset: 0, byteLength: 4 }],
      });
      expect(r.stderr).toMatchObject({ policy: "observed", label });
      expect(r.exitCode).toEqual({ policy: "observed", label, value: 3 });
    });

    it("gives every observed row of the table exactly the label its xattr parses as", () => {
      // A consumer decides by fitting this label, so no clause may be lost.

      let observedRows = 0;
      for (const row of VERDICT_TABLE) {
        const r = resultOf(row.cfcTaint);
        if (r.stdout.policy !== "observed") continue;
        observedRows++;
        const { xattrJSON } = row.cfcTaint as { xattrJSON: unknown };
        expect(r.stdout.label).toEqual(parseIfcLabel(xattrJSON));
        expect(r.exitCode.label).toEqual(r.stdout.label);
      }
      expect(observedRows).toBeGreaterThan(1);
    });

    it("denies a result whose container id is not a string, naming the actual id as empty", () => {
      for (const containerId of [undefined, 42, ["c1"]]) {
        const r = cfcResultFromRunscSidecar(
          { version: 1, containerId, cfcTaint: {} },
          "c1",
          command,
        );
        expect(r.stdout.policy).toBe("denied");
        expect(r.diagnostics?.[0]?.code).toBe(
          "runsc_cfc_sidecar_container_mismatch",
        );
        expect(r.diagnostics?.[0]?.details).toEqual({
          expectedContainerId: "c1",
          actualContainerId: "",
        });
      }
    });
  });
});
