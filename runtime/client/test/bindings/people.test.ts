import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  checkedAnswer,
  face,
  People,
  type PeopleProvider,
  type PersonAnswer,
  type PersonReference,
  personReference,
} from "../../src/bindings/people.ts";
import { didFromDigest } from "@commonfabric/identity/peer";

const did = didFromDigest(Uint8Array.fromHex("12".repeat(32)));
const other = didFromDigest(Uint8Array.fromHex("34".repeat(32)));
const ada: PersonReference = { address: "ada@example.com" };

/** A host whose answers a test sets, and which records each batch. */
function host(answer: (reference: PersonReference) => unknown) {
  const batches: (readonly PersonReference[])[] = [];
  const subscribed: (readonly PersonReference[])[] = [];
  const listeners = new Set<() => void>();
  const provider: PeopleProvider = {
    resolve(references) {
      batches.push(references);
      // The provider's type is what a host promises. A test also sends what
      // a broken host could.
      return Promise.resolve(references.map(answer) as PersonAnswer[]);
    },
    subscribe(references, changed) {
      subscribed.push(references);
      listeners.add(changed);
      return () => listeners.delete(changed);
    },
  };
  return {
    provider,
    batches,
    subscribed,
    listeners,
    change: () => listeners.forEach((changed) => changed()),
  };
}

const settled = () => new Promise((resolve) => setTimeout(resolve));

describe("person references", () => {
  it("reads the record a compiled template sends by position", () => {
    expect(personReference({ 0: did })).toEqual({ principal: did });
    expect(personReference({ 0: "ada@example.com" })).toEqual(ada);
    expect(personReference({ 0: "" })).toBeUndefined();
    expect(personReference({ 0: 7 })).toBeUndefined();
    expect(personReference({ 0: did, 1: "Ada" })).toBeUndefined();
  });

  it("reads a principal or an address and nothing else", () => {
    expect(personReference({ principal: did })).toEqual({ principal: did });
    expect(personReference(ada)).toEqual(ada);
    for (
      const value of [
        undefined,
        "Ada",
        { name: "Ada" },
        { principal: "ada" },
        { address: "" },
        { address: "a".repeat(321) },
        // A reference names a person and carries no claim about them.
        { address: "ada@example.com", name: "Ada" },
        { principal: did, state: "proved" },
        { principal: did, address: "ada@example.com" },
      ]
    ) expect(personReference(value)).toBeUndefined();
  });
});

describe("a host's answer", () => {
  it("keeps a seal's principal only for a proved answer", () => {
    expect(checkedAnswer({ state: "proved", name: "Ada", principal: did }))
      .toMatchObject({ state: "proved", name: "Ada", principal: did });
    expect(checkedAnswer({ state: "yours", name: "Ada", principal: did }))
      .toMatchObject({ state: "yours", principal: undefined });
    expect(checkedAnswer({ state: "proved", principal: "ada" }).principal)
      .toBeUndefined();
  });

  it("tells not in your people from could not read", () => {
    expect(checkedAnswer({ state: "unknown" }).state).toBe("unknown");
    for (const value of [undefined, null, "yours", {}, { state: "sealed" }]) {
      expect(checkedAnswer(value).state).toBe("unreadable");
    }
  });

  it("takes a picture only from this origin", () => {
    const picture = (value: string) =>
      checkedAnswer({ state: "yours", name: "Ada", picture: value }).picture;
    expect(picture("/people/picture/1")).toBe("/people/picture/1");
    for (
      const value of ["//evil.example/a", "https://evil.example/a", "/\\a", ""]
    ) expect(picture(value)).toBeUndefined();
  });
});

describe("a face", () => {
  it("is a blank before the answer and when the host could not read", () => {
    for (const answer of [undefined, { state: "unreadable" } as const]) {
      expect(face(ada, answer)).toMatchObject({
        name: "",
        initial: "",
        ring: "",
        title: "",
      });
    }
  });

  it("shows an address as written when it is not in the viewer's people", () => {
    expect(face(ada, { state: "unknown" })).toMatchObject({
      state: "unknown",
      name: "ada@example.com",
      initial: "",
      ring: "",
    });
    // A principal's identifier is not text a face shows.
    expect(face({ principal: did }, { state: "unknown" }).name).toBe(
      "Not in your people",
    );
  });

  it("draws the viewer's own name on a grey ring", () => {
    const drawn = face(ada, { state: "yours", name: "ada lovelace" });
    expect(drawn).toMatchObject({ name: "ada lovelace", initial: "A" });
    expect(drawn.ring).toMatch(/^#[0-9a-f]{6}$/);
    expect(face(ada, { state: "yours", name: "ada lovelace" }).ring).toBe(
      drawn.ring,
    );
  });

  it("draws a seal only when proved, from the principal the host named", () => {
    const proved = face({ principal: did }, {
      state: "proved",
      name: "Ada",
      principal: did,
    });
    expect(proved.ring).toMatch(/^conic-gradient\(/);
    expect(
      face({ principal: did }, {
        state: "proved",
        name: "Ada",
        principal: other,
      }).ring,
    ).not.toBe(proved.ring);
    // A proved principal reference is sealed by its own principal. A proved
    // address the host names no principal for has no seal, so it is a blank.
    expect(face({ principal: did }, { state: "proved", name: "Ada" }).ring)
      .toBe(proved.ring);
    expect(face(ada, { state: "proved", name: "Ada" })).toMatchObject({
      state: "unreadable",
      name: "",
      ring: "",
    });
    // The viewer's own understanding of the same principal carries no seal.
    expect(face({ principal: did }, { state: "yours", name: "Ada" }).ring)
      .not.toMatch(/gradient/);
  });
});

describe("the faces of a mount", () => {
  it("asks for the references of one task in one batch", async () => {
    const { provider, batches } = host((reference) =>
      "address" in reference
        ? { state: "yours", name: "Ada" }
        : { state: "unknown" }
    );
    const people = new People(provider);
    const seen: string[] = [];
    people.watch(ada, (answer) => seen.push("a:" + answer.state));
    people.watch(ada, (answer) => seen.push("again:" + answer.state));
    people.watch(
      { principal: did },
      (answer) => seen.push("p:" + answer.state),
    );
    expect(batches).toEqual([]);
    await settled();
    expect(batches).toEqual([[ada, { principal: did }]]);
    expect(seen).toEqual(["a:yours", "again:yours", "p:unknown"]);
    // A later face of the same reference draws the held answer and asks nothing.
    people.watch(ada, (answer) => seen.push("late:" + answer.state));
    expect(seen.at(-1)).toBe("late:yours");
    await settled();
    expect(batches.length).toBe(1);
  });

  it("asks again when the host announces a change, and only for faces still drawn", async () => {
    let name = "Ada";
    const { provider, batches, subscribed, listeners, change } = host(() => ({
      state: "yours",
      name,
    }));
    const people = new People(provider);
    const names: (string | undefined)[] = [];
    const stop = people.watch(ada, (answer) => names.push(answer.name));
    const stopOther = people.watch({ principal: did }, () => {});
    await settled();
    expect(subscribed).toEqual([[ada, { principal: did }]]);
    stopOther();
    await settled();
    // The host hears which references are still drawn.
    expect(subscribed.at(-1)).toEqual([ada]);
    expect(listeners.size).toBe(1);
    name = "Ada Lovelace";
    change();
    await settled();
    expect(names).toEqual(["Ada", "Ada Lovelace"]);
    expect(batches.at(-1)).toEqual([ada]);
    stop();
    await settled();
    expect(listeners.size).toBe(0);
    change();
    await settled();
    expect(batches.length).toBe(2);
  });

  it("draws could not read when the host fails or answers short", async () => {
    for (
      const resolve of [
        () => Promise.reject(new Error("offline")),
        () => Promise.resolve([]),
        () => {
          throw new Error("broken");
        },
      ]
    ) {
      const people = new People({ resolve });
      const seen: string[] = [];
      people.watch(ada, (answer) => seen.push(answer.state));
      await settled();
      expect(seen).toEqual(["unreadable"]);
    }
  });

  it("keeps the newer answer when an older batch settles last", async () => {
    const pending: PromiseWithResolvers<readonly PersonAnswer[]>[] = [];
    const listeners: (() => void)[] = [];
    const people = new People({
      resolve() {
        pending.push(Promise.withResolvers());
        return pending.at(-1)!.promise;
      },
      subscribe(_references, changed) {
        listeners.push(changed);
        return () => {};
      },
    });
    const names: (string | undefined)[] = [];
    people.watch(ada, (answer) => names.push(answer.name));
    await settled();
    listeners[0]();
    await settled();
    pending[1].resolve([{ state: "yours", name: "new" }]);
    await settled();
    pending[0].resolve([{ state: "yours", name: "old" }]);
    await settled();
    expect(names).toEqual(["new"]);
  });
});
