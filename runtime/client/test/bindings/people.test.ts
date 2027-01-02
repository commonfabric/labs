import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  checkedAnswer,
  checkedResults,
  distinctPeople,
  face,
  groupShown,
  People,
  type PeopleProvider,
  type PersonAnswer,
  type PersonReference,
  personReference,
  sentReference,
  unreadableList,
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
  it("reads what a compiled template sends by the kind its compiler checked, never by the text", () => {
    expect(sentReference("principal", { 0: did })).toEqual({ principal: did });
    expect(sentReference("address", { 0: "ada@example.com" })).toEqual(ada);
    // An address that reads as a principal's identifier is still an address,
    // and text sent as a principal that is none names no one.
    expect(sentReference("address", { 0: did })).toEqual({ address: did });
    expect(sentReference("principal", { 0: "ada@example.com" }))
      .toBeUndefined();
    for (
      const value of [{ 0: "" }, { 0: 7 }, { 0: did, 1: "Ada" }, did, null]
    ) {
      expect(sentReference("address", value)).toBeUndefined();
      expect(sentReference("principal", value)).toBeUndefined();
    }
    // A record by position is not a reference without its kind.
    expect(personReference({ 0: did })).toBeUndefined();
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
    const origin = "https://host.example";
    const picture = (value: string, ...page: [string | undefined] | []) =>
      checkedAnswer(
        { state: "yours", name: "Ada", picture: value },
        page.length ? page[0] : origin,
      ).picture;
    expect(picture("/pictures/1")).toBe("/pictures/1");
    for (
      const value of [
        "//evil.example/a",
        "https://evil.example/a",
        "/\\a",
        // The URL parser drops a tab or a newline, which leaves "//host".
        "/\t/evil.example/a",
        "/\n/evil.example/a",
        "people/picture/1",
        "",
      ]
    ) expect(picture(value)).toBeUndefined();
    // A page with no origin of its own has no pictures.
    expect(picture("/pictures/1", undefined)).toBeUndefined();
    expect(picture("/pictures/1", "null")).toBeUndefined();
  });

  it("keeps the address of someone unknown only where it is an address", () => {
    expect(checkedAnswer({ state: "unknown", address: "ada@example.com" }))
      .toEqual({ state: "unknown", address: "ada@example.com" });
    expect(checkedAnswer({ state: "unknown", address: "+14155550100" }).address)
      .toBe("+14155550100");
    for (
      const address of ["Ada Lovelace", "Your bank", "a@b c", "+1", "", 7, did]
    ) {
      expect(checkedAnswer({ state: "unknown", address })).toEqual({
        state: "unknown",
      });
    }
    // An address is said only of someone unknown.
    expect(
      checkedAnswer({ state: "yours", name: "Ada", address: "ada@example.com" })
        .address,
    ).toBeUndefined();
  });

  it("keeps the results of a search that are a reference and what it adds", () => {
    expect(
      checkedResults([
        { reference: ada, adds: "ada@example.com", name: "Ada" },
        { reference: { principal: did }, adds: "their Fabric profile" },
        { reference: { name: "Ada" }, adds: "Ada" },
        { reference: ada },
        "ada@example.com",
      ]),
    ).toEqual([
      { reference: ada, adds: "ada@example.com" },
      { reference: { principal: did }, adds: "their Fabric profile" },
    ]);
    expect(() => checkedResults({ results: [] })).toThrow();
  });
});

describe("a group", () => {
  const bob: PersonReference = { address: "bob@example.com" };
  it("counts people, not references: one token is one person", () => {
    const same: PersonAnswer = { state: "yours", name: "Ada", person: "p1" };
    expect(
      distinctPeople([
        [ada, same],
        [{ principal: did }, { ...same, state: "proved" }],
        [bob, { state: "yours", name: "Ada", person: "p2" }],
        // no token: someone of their own, however alike the answer
        [{ address: "new@example.com" }, { state: "unknown" }],
        [{ address: "other@example.com" }, { state: "unknown" }],
        // not yet answered: a place of its own
        [{ principal: other }, undefined],
      ]),
    ).toEqual([
      ada,
      bob,
      { address: "new@example.com" },
      { address: "other@example.com" },
      { principal: other },
    ]);
  });

  it("counts a reference whose answer could not be read as a person of their own", () => {
    expect(
      distinctPeople([[ada, { state: "yours", name: "Ada", person: "p1" }], [
        bob,
        { state: "unreadable" },
      ], [{ address: "cy@example.com" }, { state: "unreadable" }]]),
    ).toEqual([ada, bob, { address: "cy@example.com" }]);
  });

  it("is a list that could not be read only where no answer could", () => {
    const lost: PersonAnswer = { state: "unreadable" };
    expect(unreadableList([lost, lost])).toBe(true);
    expect(unreadableList([lost, { state: "unknown" }])).toBe(false);
    expect(unreadableList([lost, undefined])).toBe(false);
    expect(unreadableList([])).toBe(false);
  });

  it("keeps a token only from an answer that names someone", () => {
    expect(checkedAnswer({ state: "yours", name: "Ada", person: "p1" }).person)
      .toBe("p1");
    expect(checkedAnswer({ state: "yours", name: "Ada", person: 7 }).person)
      .toBe(undefined);
    expect(
      checkedAnswer({ state: "yours", name: "A", person: "p".repeat(600) })
        .person,
    ).toBe(undefined);
    expect(checkedAnswer({ state: "unknown", person: "p1" })).toEqual({
      state: "unknown",
    });
  });

  it("shows every face, or one place fewer and how many more", () => {
    expect(groupShown(0, 5)).toEqual({ faces: 0, more: 0 });
    expect(groupShown(5, 5)).toEqual({ faces: 5, more: 0 });
    expect(groupShown(6, 5)).toEqual({ faces: 4, more: 2 });
    expect(groupShown(40, 5)).toEqual({ faces: 4, more: 36 });
    expect(groupShown(3, 1)).toEqual({ faces: 0, more: 3 });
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

  it("shows the address the host said back, and never what the pattern wrote", () => {
    expect(face(ada, { state: "unknown", address: "ada@example.com" }))
      .toMatchObject({
        state: "unknown",
        name: "ada@example.com",
        initial: "",
        ring: "",
      });
    // Text a pattern put where an address goes is not drawn: it could be a name.
    for (
      const reference of [
        { address: "Ada Lovelace" },
        ada,
        { principal: did },
      ]
    ) {
      expect(face(reference, { state: "unknown" })).toMatchObject({
        name: "Not in your people",
        title: "Not in your people",
      });
    }
  });

  it("says in its title whether a proved person is in the viewer's people, and as whom", () => {
    const title = (answer: Partial<PersonAnswer>) =>
      face({ principal: did }, {
        state: "proved",
        name: "Ada L.",
        principal: did,
        ...answer,
      }).title;
    expect(title({})).toBe(
      "Ada L. — proved Fabric profile. Not in your people",
    );
    expect(title({ inPeople: true, yourName: "Ada Lovelace" })).toBe(
      "Ada L. — proved Fabric profile. In your people as Ada Lovelace",
    );
    expect(title({ inPeople: true, yourName: "Ada L." })).toBe(
      "Ada L. — proved Fabric profile. In your people",
    );
    // The viewer's name for someone is said only of a proved profile.
    expect(
      checkedAnswer({ state: "yours", name: "Ada", yourName: "A" }).yourName,
    )
      .toBeUndefined();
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
  it("follows a space without a face, ignores late names and bounds the label", async () => {
    const { provider, change, listeners } = host(() => ({}));
    const first = Promise.withResolvers<string>();
    let reply = first.promise;
    const people = new People({ ...provider, space: () => reply });
    const names: (string | undefined)[] = [];
    const stop = people.watchSpace(did, (name) => names.push(name));
    await settled();
    expect(listeners.size).toBe(1);
    reply = Promise.resolve("a".repeat(300));
    change();
    first.resolve("old");
    await settled();
    expect(names).toEqual(["a".repeat(200)]);
    reply = Promise.resolve(7 as unknown as string);
    change();
    await settled();
    expect(names.at(-1)).toBeUndefined();
    stop();
    await settled();
    expect(listeners.size).toBe(0);
  });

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

  it("keeps one subscription while any face is drawn, whatever faces come and go", async () => {
    const { provider, subscribed, listeners, batches, change } = host(() => ({
      state: "yours",
      name: "Ada",
    }));
    const people = new People(provider);
    const stops = [people.watch(ada, () => {})];
    await settled();
    // A hundred more faces, and half of them gone again, subscribe nothing more.
    for (let n = 0; n < 100; n++) {
      stops.push(people.watch({ address: n + "@example.com" }, () => {}));
    }
    await settled();
    for (const stop of stops.splice(1, 50)) stop();
    await settled();
    expect(subscribed.length).toBe(1);
    expect(listeners.size).toBe(1);
    // The one subscription still covers a face drawn after it began.
    change();
    await settled();
    expect(batches.at(-1)!.length).toBe(51);
    // The last face going ends it, and a later face begins another.
    for (const stop of stops) stop();
    await settled();
    expect(listeners.size).toBe(0);
    people.watch(ada, () => {});
    await settled();
    expect(subscribed.length).toBe(2);
  });

  it("searches through the host, and a host that cannot is a failure and not no one", async () => {
    const asked: unknown[] = [];
    const people = new People({
      resolve: () => Promise.resolve([]),
      search(text, options) {
        asked.push([text, options]);
        return Promise.resolve([
          { reference: ada, adds: "ada@example.com" },
          // deno-lint-ignore no-explicit-any -- what a broken host could send
          { reference: { name: "Ada" }, adds: "Ada" } as any,
        ]);
      },
    });
    expect(await people.search("Ada", { exclude: [ada], allowAddress: true }))
      .toEqual([{ reference: ada, adds: "ada@example.com" }]);
    expect(asked).toEqual([["Ada", { exclude: [ada], allowAddress: true }]]);
    const none = new People({ resolve: () => Promise.resolve([]) });
    await expect(none.search("Ada", {})).rejects.toThrow();
    // Text too short for the host to search is neither no one nor a failure.
    const short = new People({
      resolve: () => Promise.resolve([]),
      search: () => Promise.resolve(null),
    });
    expect(await short.search("A", {})).toBe(undefined);
    const broken = new People({
      resolve: () => Promise.resolve([]),
      search: () => Promise.reject(new Error("offline")),
    });
    await expect(broken.search("Ada", {})).rejects.toThrow();
  });

  it("asks the host to open a person, and says nothing back", () => {
    const opened: PersonReference[] = [];
    const people = new People({
      resolve: () => Promise.resolve([]),
      open: (reference) => void opened.push(reference),
    });
    expect(people.open(ada)).toBeUndefined();
    expect(opened).toEqual([ada]);
    new People({ resolve: () => Promise.resolve([]) }).open(ada);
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
