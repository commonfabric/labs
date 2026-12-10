import { assertEquals } from "@std/assert";
import {
  CFC_ATOM_TYPE,
  CFC_RUNTIME_SUBJECT,
  cfcAtom,
  type CfcExternalIngestAtom,
  type CfcFetchExternalIngestAtom,
} from "./cfc.ts";
import { test } from "@commonfabric/test-support/test";

test("cfcAtom.resource builds a resource atom (default and explicit subject/scope)", () => {
  assertEquals(cfcAtom.resource("MyClass"), {
    type: CFC_ATOM_TYPE.Resource,
    class: "MyClass",
    subject: CFC_RUNTIME_SUBJECT,
  });

  const scope = cfcAtom.builtin("scope-source");
  assertEquals(cfcAtom.resource("MyClass", "did:web:example", scope), {
    type: CFC_ATOM_TYPE.Resource,
    class: "MyClass",
    subject: "did:web:example",
    scope,
  });
});

test("cfcAtom.caveat builds a caveat atom (with and without `by`)", () => {
  const source = cfcAtom.builtin("source");

  assertEquals(cfcAtom.caveat("derived-from", source), {
    type: CFC_ATOM_TYPE.Caveat,
    kind: "derived-from",
    source,
  });

  const by = cfcAtom.injectionSafe();
  assertEquals(cfcAtom.caveat("derived-from", source, by), {
    type: CFC_ATOM_TYPE.Caveat,
    kind: "derived-from",
    source,
    by,
  });
});

test("cfcAtom.builtin builds a builtin atom", () => {
  assertEquals(cfcAtom.builtin("navigateTo"), {
    type: CFC_ATOM_TYPE.Builtin,
    name: "navigateTo",
  });
});

test("cfcAtom.injectionSafe builds an injection-safe atom", () => {
  assertEquals(cfcAtom.injectionSafe(), {
    type: CFC_ATOM_TYPE.InjectionSafe,
  });
});

test("cfcAtom.userSurfaceInput builds a user-surface-input atom", () => {
  assertEquals(cfcAtom.userSurfaceInput("did:key:user", "chat", "digest123"), {
    type: CFC_ATOM_TYPE.UserSurfaceInput,
    user: "did:key:user",
    surface: "chat",
    valueDigest: "digest123",
  });
});

test("cfcAtom.externalIngest builds an external-ingest atom", () => {
  assertEquals(
    cfcAtom.externalIngest(
      "did:key:channel",
      "did:key:presenter",
      "2026-06-26T12:00:00.000Z",
      "sha256:abc",
    ),
    {
      type: CFC_ATOM_TYPE.ExternalIngest,
      channel: "did:key:channel",
      audience: "did:key:presenter",
      receivedAt: "2026-06-26T12:00:00.000Z",
      valueDigest: "sha256:abc",
    },
  );
});

test("cfcAtom.externalFetchIngest builds fetch provenance without an audience", () => {
  const atom = cfcAtom.externalFetchIngest(
    {
      url:
        "https://raw.githubusercontent.com/owner/repo/0123456789abcdef0123456789abcdef01234567/skills/plaid/SKILL.md",
      commitSha: "0123456789abcdef0123456789abcdef01234567",
    },
    "2026-09-01T12:00:00.000Z",
    "sha256:payload",
  );

  assertEquals(atom, {
    type: CFC_ATOM_TYPE.ExternalIngest,
    kind: "fetch",
    pinnedSource: {
      url:
        "https://raw.githubusercontent.com/owner/repo/0123456789abcdef0123456789abcdef01234567/skills/plaid/SKILL.md",
      commitSha: "0123456789abcdef0123456789abcdef01234567",
    },
    receivedAt: "2026-09-01T12:00:00.000Z",
    valueDigest: "sha256:payload",
  });
  assertEquals(Object.hasOwn(atom, "channel"), false);
  assertEquals(Object.hasOwn(atom, "audience"), false);
});

test("cfcAtom.externalUrlFetchIngest builds a URL fetch's provenance, which no reader takes for a pinned fetch", () => {
  const atom = cfcAtom.externalUrlFetchIngest(
    "https://images.example/harbor.png",
    "https://cdn.images.example/h/harbor.png",
    "2026-12-03T12:00:00.000Z",
    "sha256:picture",
  );

  assertEquals(atom, {
    type: CFC_ATOM_TYPE.ExternalIngest,
    kind: "url-fetch",
    url: "https://images.example/harbor.png",
    finalUrl: "https://cdn.images.example/h/harbor.png",
    receivedAt: "2026-12-03T12:00:00.000Z",
    valueDigest: "sha256:picture",
  });
  const pinnedSourceOf = (ingest: CfcExternalIngestAtom) =>
    ingest.kind === "fetch" ? ingest.pinnedSource : undefined;
  assertEquals(pinnedSourceOf(atom), undefined);
  assertEquals(Object.hasOwn(atom, "pinnedSource"), false);
  assertEquals(Object.hasOwn(atom, "channel"), false);
  assertEquals(Object.hasOwn(atom, "audience"), false);
  // @ts-expect-error A URL fetch's provenance is not a pinned fetch's.
  const pinned: CfcFetchExternalIngestAtom = atom;
  assertEquals(pinned.kind, "url-fetch");
});

test("cfcAtom.promptSlotBound builds a prompt-slot-bound atom", () => {
  const source = cfcAtom.userSurfaceInput("did:key:user", "chat", "digest123");
  assertEquals(
    cfcAtom.promptSlotBound(
      source,
      "instruction",
      "kernel",
      "did:web:example",
      "chat",
      "digest123",
    ),
    {
      type: CFC_ATOM_TYPE.PromptSlotBound,
      source,
      role: "instruction",
      kernelName: "kernel",
      subject: "did:web:example",
      surface: "chat",
      valueDigest: "digest123",
    },
  );
});
