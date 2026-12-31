import { expect } from "@std/expect";

import {
  type DeviceConnection,
  type DeviceIdentity,
  didFromDigest,
  DirectoryBusy,
  type RowDriver,
} from "@commonfabric/lib-shell/row";
import type { Bytes, ResultValue } from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { directoryPeople } from "../src/row/directory.ts";
import { committed, membersPanel } from "../src/row/members.ts";
import { openDirectory, rootTitle } from "../src/row/membership.ts";
import { installGlobals } from "./browser-globals.ts";

const owner = new Uint8Array(32).fill(1);
const principal = didFromDigest(owner);

/** One page as the server sends it: the place of each row, and its fields. */
function page(rows: ReturnType<typeof row>[], hasMore = false) {
  const places = rows.map(({ id }, at) => ({ kind: "place", id, at }));
  return { hasMore, edits: [...places, ...rows] };
}

function row(id: number, values: Record<string, ResultValue>) {
  return {
    kind: "update",
    id: new Uint8Array(32).fill(id).toHex(),
    fields: new Map(
      Object.entries(values).map(([name, value], index) => [
        index + 1,
        { field: { name }, value },
      ]),
    ),
  };
}

/**
 * Drives the panel up to the device review, which cancels the action. Each of the
 * members is the byte of an identity and a role.
 */
async function review(
  button: string,
  listing: "pages" | "absent" | "empty" | "failed",
  role = 3,
  members = [[1, role]],
  moreMembers = false,
) {
  const nodes: ReturnType<typeof createElement>[] = [];
  function createElement(tag: string) {
    return {
      tag,
      textContent: "",
      value: tag === "input" ? principal : "1",
      onclick: (_event: { isTrusted: boolean }) => Promise.resolve(),
      setAttribute() {},
      add() {},
      append() {},
      replaceChildren() {},
    };
  }
  const restore = installGlobals({
    document: {
      createElement(tag: string) {
        const node = createElement(tag);
        nodes.push(node);
        return node;
      },
    },
    Option: class {},
  });
  try {
    let details = "";
    const order: string[] = [];
    const device = {
      reviewSpace(_action: unknown, describe: () => string) {
        order.push("review");
        details = describe();
        throw new Error("Review canceled");
      },
    };
    const driver = {
      spaceInstance: () => "space",
      describe: () => ({
        exports: listing === "absent"
          ? [{ name: "members" }]
          : [{ name: "members" }, { kind: "view", name: "follows", id: 42 }],
      }),
      read(view: number, { window }: { window: { cursor: Bytes } }) {
        if (view === 3) {
          const rows = members.map(([n, value, length = 32]) =>
            row(n, {
              subject: { kind: "bytes", value: new Uint8Array(length).fill(n) },
              role: { kind: "enum", value },
            })
          );
          return page(rows, moreMembers);
        }
        if (view === 6) return { edits: [] };
        if (view !== 42) throw new Error("Unexpected view");
        order.push("follows");
        if (listing === "failed") throw new Error("Unavailable follows");
        if (listing === "empty") return { edits: [] };
        const issuer = { kind: "bytes", value: owner } as const;
        const lineage = (n: number): ResultValue => ({
          kind: "bytes",
          value: new Uint8Array(32).fill(n),
        });
        if (window.cursor.length) {
          if (window.cursor.toHex() !== "04".repeat(32)) {
            throw new Error("Wrong cursor");
          }
          return page([row(5, { issuer, lineage: lineage(5) })]);
        }
        return page(
          [
            row(1, {
              issuer,
              lineage: lineage(1),
              active: { kind: "bool", value: true },
            }),
            row(2, { issuer: lineage(9), lineage: lineage(2) }),
            row(3, {
              issuer,
              lineage: lineage(3),
              active: { kind: "bool", value: false },
            }),
            row(6, {
              issuer,
              lineage: lineage(6),
              holds: { kind: "bool", value: false },
            }),
            row(4, { issuer, sourceSpace: lineage(7), publisher: lineage(8) }),
          ],
          true,
        );
      },
    };
    await membersPanel(
      createElement("section") as unknown as HTMLElement,
      device as unknown as DeviceIdentity,
      { driver, nextRequest: () => 1 } as unknown as DeviceConnection,
      principal,
      () => {
        throw new Error("Unexpected directory read");
      },
    );
    const action = nodes.find((node) => node.textContent === button);
    if (!action) throw new Error("Missing action");
    await action.onclick({ isTrusted: true });
    return {
      details,
      order,
      output: nodes.filter((n) => n.tag === "output").map((n) => n.textContent),
      groups: nodes.filter((n) =>
        n.tag === "p" && n.textContent === "Group"
      ).length,
      members: nodes.filter((n) => n.tag === "span").map((n) => n.textContent),
    };
  } finally {
    restore();
  }
}

describe("rootTitle()", () => {
  it("says that a change with an unknown answer may have been saved (T-CONN-19)", () => {
    const clientEventId = "aa";
    expect(() => committed({ kind: "unknown", clientEventId })).toThrow(
      "The action may or may not have been saved.",
    );
    expect(() => committed({ kind: "fault", clientEventId, generation: 1n }))
      .toThrow("Something went wrong on this server.");
  });

  it("prefers a delegated title and never substitutes a name for a withheld title", async () => {
    const restore = installGlobals({ location: { host: "example.org" } });
    try {
      const output = {
        kind: "output",
        name: "name",
        id: 1,
        parameters: [],
        rows: {
          kind: "record",
          fields: [{ id: 1, type: { kind: "scalar", name: "string" } }],
        },
      };
      const title = {
        ...output,
        kind: "title",
        id: 2,
        origin: { instance: "provider" },
      };
      const exports = [output, title];
      let visible = true;
      const driver = {
        resolve: () => ({
          kind: "found",
          target: { kind: "instance" },
          space: owner.toHex(),
          entity: "root",
        }),
        describe: () => ({ exports }),
        read(
          view: number,
          options: { instance: string; projection: number[] },
        ) {
          expect(options.projection).toEqual([1]);
          expect(options.instance).toBe(view === 2 ? "provider" : "root");
          const name = view === 2 ? "Family" : "Home";
          return page([
            row(
              1,
              visible || view === 1
                ? { name: { kind: "text", value: name } }
                : {},
            ),
          ]);
        },
      } as unknown as RowDriver;
      expect(await rootTitle(driver, principal)).toBe("Family");
      visible = false;
      expect(await rootTitle(driver, principal)).toBeUndefined();
      exports.pop();
      expect(await rootTitle(driver, principal)).toBe("Home");
      exports.pop();
      expect(await rootTitle(driver, principal)).toBeUndefined();
    } finally {
      restore();
    }
  });
});

describe("directoryPeople()", () => {
  it("reads persona labels and active profile names from the viewer's Home", async () => {
    const guest = didFromDigest(new Uint8Array(32).fill(7));
    const text = (value: string): ResultValue => ({ kind: "text", value });
    const profile: ResultValue[] = [
      { kind: "bool", value: true },
      text("Benjamin"),
      { kind: "opaque", value: new TextEncoder().encode(guest) },
    ];
    const persona = [
      text("control"),
      text("Ben"),
      text(guest),
      text("profile"),
      text("home"),
    ];
    const verbs = ["recordPersona", "updatePersonaReadsFor", "removePersona"];
    const called: string[] = [];
    const driver = {
      describe: () => ({
        planHash: "home",
        exports: [
          { kind: "output", name: "personas", id: 1 },
          { kind: "output", name: "profileNames", id: 2 },
          ...verbs.map((name, id) => ({ kind: "verb", name, id })),
        ],
      }),
      list(view: { id: number }) {
        const fields = (view.id === 1 ? persona : profile).map((item, i) =>
          [i, item] as const
        );
        return [{ kind: "record", fields: new Map(fields) }];
      },
      event: (id: number) => id,
      invoke(id: number) {
        called.push(verbs[id]);
        return { kind: "committed" };
      },
    };
    const home = await openDirectory(
      driver as unknown as RowDriver,
      principal,
      "home",
    );
    const people = directoryPeople(
      principal,
      () => Promise.resolve(home),
      undefined,
    );
    const [saved] = await home.personas();
    expect(saved).toEqual({
      control: "control",
      label: "Ben",
      principal: guest,
      profileAddress: "profile",
      readsFor: "home",
    });
    await home.recordPersona(saved);
    await home.updatePersonaReadsFor(guest, "work");
    await home.removePersona(guest);
    expect(called).toEqual(verbs);
    const stranger = didFromDigest(new Uint8Array(32).fill(8));
    const address = "contact@example.org";
    expect(
      await people.resolve([{ principal: guest }, { principal }, { address }, {
        principal: stranger,
      }]),
    ).toEqual([
      {
        state: "proved",
        principal: guest,
        name: "Benjamin",
        yourName: "Ben",
        inPeople: true,
      },
      { state: "yours", name: "You" },
      { state: "unknown", address },
      { state: "unknown" },
    ]);
    expect(await people.search!("Ben", { exclude: [{ principal: guest }] }))
      .toEqual([]);
    expect(await people.search!("  ", {})).toBeUndefined();
    profile.pop();
    await expect(home.profileNames()).rejects.toThrow();
    persona.pop();
    await expect(home.personas()).rejects.toThrow("Incomplete directory row");
  });

  it("draws an unknown face when Home offers neither list", async () => {
    const driver = { describe: () => ({ exports: [] }) };
    const home = await openDirectory(
      driver as unknown as RowDriver,
      principal,
      "home",
    );
    const people = directoryPeople(
      principal,
      () => Promise.resolve(home),
      undefined,
    );
    expect(
      await people.resolve([{
        principal: didFromDigest(new Uint8Array(32).fill(6)),
      }]),
    ).toEqual([{ state: "unknown" }]);
  });

  it("does not request new lookups when Home is missing", async () => {
    const failed = Promise.withResolvers<never>();
    const provider = directoryPeople(
      principal,
      () => failed.promise,
      undefined,
    );
    let refreshes = 0;
    const stop = provider.subscribe!([], () => refreshes++);
    failed.reject(new Error("Personal directory not installed"));
    await failed.promise.catch(() => {});
    stop();
    expect(refreshes).toBe(0);
  });

  it("refreshes after a busy directory and releases the replacement subscription", async () => {
    let opens = 0;
    let changes = 0;
    const connected = Promise.withResolvers<AbortSignal>();
    const provider = directoryPeople(principal, () => {
      if (!opens++) return Promise.reject(new DirectoryBusy(1));
      return Promise.resolve({
        personas: () => Promise.resolve([]),
        profileNames: () => Promise.resolve([]),
        watchNames(signal, changed) {
          changed();
          connected.resolve(signal);
          return Promise.resolve();
        },
      });
    }, undefined);
    const stop = provider.subscribe!([], () => changes++);
    const signal = await connected.promise;
    stop();
    expect(signal.aborted).toBe(true);
    expect(changes).toBe(2);
  });

  it("follows local and inherited names until the last face leaves", async () => {
    const watched: [string, number][] = [];
    const stopped: AbortSignal[] = [];
    const rename = Promise.withResolvers<void>();
    const changed = Promise.withResolvers<void>();
    const ready = Promise.withResolvers<void>();
    const driver = {
      describe: () => ({
        exports: [
          { kind: "output", name: "personas", id: 1 },
          {
            kind: "output",
            name: "profileNames",
            id: 2,
            origin: { instance: "provider" },
          },
          { kind: "output", name: "spaces", id: 3 },
          { kind: "output", name: "pendingRuns", id: 4 },
        ],
      }),
      async *follow(
        instance: string,
        id: number,
        { signal, wholeList }: { signal: AbortSignal; wholeList: boolean },
      ) {
        expect(wholeList).toBe(true);
        watched.push([instance, id]);
        stopped.push(signal);
        yield "baseline";
        if (id === 2) {
          await rename.promise;
          yield "rename";
        }
      },
    };
    const home = await openDirectory(
      driver as unknown as RowDriver,
      principal,
      "home",
    );
    const people = directoryPeople(
      principal,
      () => Promise.resolve(home),
      undefined,
    );
    let changes = 0;
    const stop = people.subscribe!([], () => {
      changes++;
      if (changes === 1) ready.resolve();
      if (changes === 2) changed.resolve();
    });
    await ready.promise;
    expect(watched).toEqual([["home", 1], ["provider", 2], ["home", 3]]);
    rename.resolve();
    await changed.promise;
    stop();
    expect(stopped.every((signal) => signal.aborted)).toBe(true);
    const early = people.subscribe!([], () => changes++);
    early();
    await Promise.resolve();
    expect(watched.length).toBe(3);
  });

  it("abandons superseded searches before reading the lists", async () => {
    let reads = 0;
    const people = directoryPeople(principal, () =>
      Promise.resolve({
        watchNames: () => Promise.resolve(),
        personas: () => {
          reads++;
          return Promise.resolve([]);
        },
        profileNames: () => {
          reads++;
          return Promise.resolve([]);
        },
      }), undefined);
    const search = new AbortController();
    const query = () => people.search!("Ben", { signal: search.signal });
    const pending = query();
    search.abort();
    await expect(pending).rejects.toThrow();
    await expect(query()).rejects.toThrow();
    expect(reads).toBe(0);
  });

  it("can pick an exact identity when Home cannot answer a name search", async () => {
    const guest = didFromDigest(new Uint8Array(32).fill(3));
    const people = directoryPeople(
      principal,
      () => Promise.reject(new Error("Home unavailable")),
      undefined,
    );
    expect(await people.search!(guest, {})).toEqual([{
      reference: { principal: guest },
      adds: guest,
    }]);
    await expect(people.search!("Ben", {})).rejects.toThrow("Home unavailable");
  });

  it("keeps the viewer's name beside the chosen profile and excludes the viewer from a search", async () => {
    const guest = didFromDigest(new Uint8Array(32).fill(3));
    let label = "Ben";
    const people = directoryPeople(principal, () =>
      Promise.resolve({
        watchNames: () => Promise.resolve(),
        personas: () =>
          Promise.resolve([{
            principal: guest,
            label,
            control: "",
            profileAddress: "",
            readsFor: "",
          }]),
        profileNames: () =>
          Promise.resolve([
            { principal: guest, name: "Benjamin", isDefault: true },
            { principal: guest, name: "Other", isDefault: false },
          ]),
      }), undefined);
    expect(await people.resolve([{ principal: guest }])).toEqual([{
      state: "proved",
      name: "Benjamin",
      principal: guest,
      yourName: "Ben",
      inPeople: true,
    }]);
    expect(await people.search!("Ben", {})).toEqual([{
      reference: { principal: guest },
      adds: "Ben",
    }]);
    expect(await people.search!("You", {})).toEqual([]);
    const unknown = didFromDigest(new Uint8Array(32).fill(4));
    expect(await people.search!(unknown, {})).toEqual([{
      reference: { principal: unknown },
      adds: unknown,
    }]);
    expect(await people.search!(principal, {})).toEqual([]);
    expect(await people.search!(unknown, { exclude: [{ address: unknown }] }))
      .toEqual([]);
    expect(
      await people.search!(unknown, {
        exclude: [{ principal: unknown }],
      }),
    ).toEqual([]);
    label = "";
    expect(await people.resolve([{ principal: guest }])).toMatchObject([{
      state: "proved",
      inPeople: true,
    }]);
    expect(await people.search!("Ben", {})).toEqual([{
      reference: { principal: guest },
      adds: "Benjamin",
    }]);
    const address = "a@example.org";
    expect(await people.search!(address, { allowAddress: true })).toEqual([{
      reference: { address },
      adds: address,
    }]);
    expect(
      await people.search!(address, {
        allowAddress: true,
        exclude: [{ address }],
      }),
    ).toEqual([]);
  });
});

describe("openDirectory()", () => {
  for (const inheritedList of [true, false]) {
    const test = inheritedList
      ? "reads the inherited list and submits the local verb to the wrapper"
      : "reads the local list and pins the inherited verb to the provider";
    it(test, async () => {
      const provider = {
        instance: "provider",
        planHash: "page",
        lineage: "line",
      };
      const local = { instance: "wrapper", planHash: "shell" };
      const list = inheritedList ? provider : local;
      const verb = inheritedList ? local : provider;
      const description = {
        planHash: local.planHash,
        delegated: true,
        exports: [
          {
            kind: "output",
            name: "spaces",
            id: 2,
            origin: inheritedList ? provider : undefined,
            rows: { kind: "record", fields: [{ id: 1 }] },
          },
          {
            kind: "verb",
            name: "acknowledgeSpaceAct",
            id: 2,
            origin: inheritedList ? undefined : provider,
          },
        ],
      };
      const fields = new Map<number, ResultValue>(
        [principal, "membership", "Home", "owner"].map((value, i) => [
          i,
          { kind: "text", value },
        ]),
      );
      // Neither of the first two answers settles the event.
      const answers = [
        { kind: "busy", retryAfterMs: 1 },
        { kind: "rejected", reason: { class: "unavailable" } },
        { kind: "committed" },
      ];
      const sent: unknown[] = [];
      const driver = {
        describe(instance: string) {
          expect(instance).toBe(local.instance);
          return description;
        },
        list(view: unknown, options: unknown, api: unknown) {
          expect(view).toBe(description.exports[0]);
          expect(options).toEqual({ instance: list.instance });
          expect(api).toBe(description);
          return [{ kind: "record", fields }];
        },
        event(
          handler: number,
          _args: Bytes,
          eventId: string,
          binding: unknown,
        ) {
          return { handler, eventId, binding };
        },
        invoke(event: unknown) {
          expect(event).toEqual({
            handler: 2,
            eventId: "event",
            binding: { instance: verb.instance, planHash: verb.planHash },
          });
          sent.push(event);
          return answers.shift();
        },
      };
      const directory = await openDirectory(
        driver as unknown as RowDriver,
        principal,
        local.instance,
      );
      expect(await directory.spaces()).toEqual([{
        did: principal,
        membershipId: "membership",
        name: "Home",
        role: "owner",
      }]);
      expect((await directory.acknowledge("run", "step", "event")).kind).toBe(
        "committed",
      );
      expect(sent.length).toBe(3);
      expect(new Set(sent).size).toBe(1);
    });
  }
});

describe("membersPanel()", () => {
  it("reviews the first personal grant after read-only group entries", async () => {
    const grants = [[1, 1, 34], [2, 1, 70], [1, 1]];
    const shown = await review("Revoke", "empty", 3, grants);
    expect(shown.groups).toBe(2);
    expect(shown.details).toContain(principal);
    expect(shown.details).toContain("Remove membership");
  });

  for (const more of [false, true]) {
    const test = more
      ? "keeps the order of the server if there are more members"
      : "shows owners first, and equal roles in the order of the server";
    it(test, async () => {
      const members = [[1, 1], [2, 3], [3, 2], [4, 1], [5, 3]];
      const shown = await review("Revoke", "empty", 3, members, more);
      const names = ["sender", "reader", "writer", "owner"];
      const expected = more ? [1, 2, 3, 4, 5] : [2, 5, 3, 1, 4];
      expect(shown.members).toEqual(expected.map((n) => {
        const [, role] = members[n - 1];
        return `${didFromDigest(new Uint8Array(32).fill(n))} · ${names[role]}`;
      }));
    });
  }

  for (const button of ["Revoke", "Grant"]) {
    it(
      "lists the owner's active follows across pages before " + button,
      async () => {
        const { details, order } = await review(button, "pages");
        expect(order).toEqual(["follows", "follows", "review"]);
        expect(details).toContain(principal);
        expect(details).toContain("Current role: owner");
        expect(details).toContain(
          button === "Grant" ? "New role: reader" : "Remove membership",
        );
        expect(details).toContain("continue running");
        expect(details).toContain("unfollows");
        expect(details).toContain("Standing follow");
        expect(details).toContain(
          "Source " + didFromDigest(new Uint8Array(32).fill(7)),
        );
        expect(details).toContain(
          "Publisher " + didFromDigest(new Uint8Array(32).fill(8)),
        );
        expect(details).toContain("01".repeat(32));
        expect(details).toContain("05".repeat(32));
        expect(details).not.toContain("02".repeat(32));
        expect(details).not.toContain("03".repeat(32));
        expect(details).not.toContain("06".repeat(32));
      },
    );
  }
  it("distinguishes an empty view from an unavailable export", async () => {
    expect((await review("Revoke", "empty")).details).toContain(
      "No active follows",
    );
    expect((await review("Revoke", "absent")).details).toContain(
      "does not list follows",
    );
    expect((await review("Revoke", "pages", 1)).order).toEqual(["review"]);
  });
  it("stops before review when the advertised view fails", async () => {
    const { order, output } = await review("Grant", "failed");
    expect(order).toEqual(["follows"]);
    expect(output).toContain("Unavailable follows");
  });
});
