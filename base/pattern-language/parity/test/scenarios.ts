/** Shared traces, fixtures and observations for the plain and delivered routes. */

import { expect } from "@std/expect";

import type { Principal } from "../../src/authoring.ts";
import { cards, implementations, rows } from "../../fabrichat/conversation.ts";
import { fixtureView, runPlainProbe } from "../../test/harness/plain-module.ts";
import { createPatternProgram } from "../../test/plain-eval/program.ts";
import type { Counterpart } from "../harness.ts";
import { run } from "./native.ts";
import { callbackTests } from "./patterns.ts";

type State = Record<string, unknown>;
type Step = {
  actor: number;
  tag: string;
  event: string;
  text?: string;
  index?: number;
  detail?: { value: string };
  refuse_as?: number;
  refusal?: string;
};
type Element = {
  text: string;
  value: string;
  props?: State;
  pressed?: string;
};
type View = Record<string, Element[]>;
type Frame = {
  views: View[];
  outcome?: string;
  pinned?: Record<string, boolean>;
};
type Scenario = {
  name: string;
  files: string[];
  signers: number[];
  seeds?: unknown[];
  profile?: string;
  modules?: Record<string, string>;
  shared: State;
  personal: (actor: number) => State;
  steps: Step[];
  /** State retained across reloads and shared by one principal's sessions. */
  preferences?: (actor: number) => State;

  /** Independent observations over the same settled gesture history. */
  checks: Record<string, (frames: Frame[]) => void>;
};

const root = new URL("../../../../", import.meta.url);
const source = (path: string) => Deno.readTextFileSync(new URL(path, root));
function collection(rows: unknown[] = []) {
  return Object.assign(rows, {
    remove(item: unknown) {
      const i = rows.indexOf(item);
      if (i < 0) throw new Error("Missing collection item");
      rows.splice(i, 1);
    },
  });
}

function text(node: unknown): string {
  if (Array.isArray(node)) return node.map(text).join("");
  if (typeof node === "number" || typeof node === "string") return String(node);
  if (node && typeof node === "object" && "props" in node) {
    return text((node.props as State).children);
  }
  return "";
}

function project(node: unknown, view: View = {}): View {
  if (Array.isArray(node)) {
    for (const item of node) project(item, view);
  } else if (node && typeof node === "object" && "toggle" in node) {
    project(fixtureView(node), view);
  } else if (
    node && typeof node === "object" && "props" in node && "tag" in node
  ) {
    const props = node.props as State;
    if (typeof node.tag === "string") {
      (view[node.tag] ??= []).push({
        // These fixtures use plain text messages. The renderer turns the
        // markdown content property into child nodes before observation.
        text: node.tag === "cf-markdown"
          ? String(props.content)
          : text(props.children),
        value: String(props.value ?? ""),
        pressed: String(props["aria-pressed"]),
        props,
      });
    }
    project(props.children, view);
  }
  return view;
}

function plain(s: Scenario, modules: Record<string, string>) {
  const entry = "/" + s.files[0];
  const program = createPatternProgram(modules, entry);
  const context = { viewer: 1, issuer: 1, time: 0, utcDay: 1 };
  const perUser = new Map<number, State>();
  const locals = s.signers.map((user) => s.personal(user));
  const states = locals.map((local, i) => {
    const user = s.signers[i];
    if (!perUser.has(user)) perUser.set(user, s.preferences?.(user) ?? {});
    const preferences = perUser.get(user)!;
    const state = Object.create(null);
    for (const target of [s.shared, preferences, local]) {
      for (const key of Object.keys(target)) {
        Object.defineProperty(state, key, {
          get: () => target[key],
          set: (v) => target[key] = v,
          enumerable: true,
        });
      }
    }
    return state;
  });
  let frames: Frame[] = [];
  runPlainProbe(program, entry, {
    name: s.name,
    inputs: () => ({
      args: [],
      eventContext: context,
      integrityGuard: Object.assign(() => false, {
        role: () => context.viewer === 1 ? "owner" as const : "writer" as const,
        principals: (value: unknown, kind: string) =>
          kind === "represents-principal" &&
            s.signers.some((user) => user === value)
            ? [value as Principal]
            : [],
      }),
    }),
    observe(exports) {
      const pattern = exports[s.name];
      if (typeof pattern !== "function") {
        throw new Error("Missing pattern " + s.name);
      }
      const refresh = s.name === "FabriChat"
        ? providers(program, s.shared)
        : undefined;
      const render = (i: number) => {
        refresh?.paint();
        context.viewer = context.issuer = s.signers[i];
        return pattern(states[i], context);
      };
      const frame = (): Frame => ({
        views: states.map((_, i) => project(fixtureView(render(i)))),
      });
      frames = [frame()];
      for (const step of s.steps) {
        context.time++;
        const actor = step.actor;
        if (step.event === "profile") {
          states[actor].profile = {
            profile: { principal: s.signers[actor], displayName: step.text },
          };
          frames.push(frame());
          continue;
        }
        if (step.event === "reload") {
          Object.assign(locals[actor], s.personal(s.signers[actor]));
          frames.push(frame());
          continue;
        }
        const current = render(actor);
        const view = project(fixtureView(current));
        const key = step.event === "click" ? "onClick" : "on" + step.event;
        const matches = (view[step.tag] ?? []).filter((e) =>
          e.props?.[key] && (step.text === undefined || step.text === e.text)
        );
        if (step.index === undefined) {
          expect(matches.length, JSON.stringify(step)).toBe(1);
        }
        const fire = matches[step.index ?? 0]?.props?.[key];
        if (typeof fire !== "function") {
          throw new Error("Missing gesture " + JSON.stringify(step));
        }
        if (step.refuse_as !== undefined) {
          const other = step.refuse_as;
          context.issuer = s.signers[other];
          if (s.name === "LunchPoll" && step.text === "green") {
            const guest = render(other);
            const before = [guest.people.length, guest.votes.length];
            expect(() =>
              guest.cast(
                { option: guest.options[0], color: step.text },
                context,
              )
            ).toThrow("Join the poll before voting");
            expect([guest.people.length, guest.votes.length]).toEqual(before);
          } else expect(() => fire({ detail: step.detail })).toThrow();
          context.issuer = context.viewer = s.signers[actor];
        }
        const action = () => fire({ detail: step.detail });
        if (step.refusal) {
          expect(action, JSON.stringify(step)).toThrow(step.refusal);
        } else action();
        frames.push(frame());
      }
      if (refresh) frames[frames.length - 1].pinned = refresh.pins();
    },
  });
  return frames;
}

function click(text: string, actor = 0, index?: number): Step {
  return { actor, tag: "button", event: "click", text, index };
}
function enter(
  value: string,
  index = 0,
  actor = 0,
  tag = "cf-input",
  event = "cf-input",
): Step {
  return { actor, tag, event, detail: { value }, index };
}
function texts(f: Frame, tag: string, actor = 0) {
  return (f.views[actor][tag] ?? []).map((e) => e.text);
}
function values(f: Frame, tag = "cf-input", actor = 0) {
  return (f.views[actor][tag] ?? []).map((e) => e.value);
}
function buttons(f: Frame, actor = 0) {
  return texts(f, "button", actor);
}

function submit(value: string, index = 0, actor = 0) {
  return enter(value, index, actor, "cf-input", "cf-submit");
}

function reload(actor = 0): Step {
  return { event: "reload", tag: "", actor };
}

/** Names checkpoints by the last gesture that has settled at that frame. */
function script() {
  const steps: Step[] = [];
  function after(...events: Step[]) {
    for (const event of events) steps.push(event);
    return steps.length;
  }
  return { steps, after };
}

/** Exercises a ballot before and after the second participant becomes host. */
function poll(): Scenario {
  const { steps, after } = script();
  // Two principals with the same display name must still vote independently.
  after(
    { event: "profile", actor: 0, tag: "", text: "Alex" },
    { event: "profile", actor: 1, tag: "", text: "Alex" },
  );
  const joined = after(click("Join poll"));
  const empty = after(enter("  "), {
    ...submit("  "),
    refusal: "Enter an option title",
  });
  const tea = after(enter(" Tea "), { ...submit(" Tea "), refuse_as: 1 });
  const duplicate = after(enter("Tea"), {
    ...submit("Tea"),
    refusal: "Option already listed",
  });
  const green = after({ ...click("green"), refuse_as: 1 });
  const both = after(click("Join poll", 1), click("yellow", 1));
  const soup = after(
    enter("Soup"),
    { ...submit("Soup"), refuse_as: 1 },
    click("red", 1, 1),
  );
  const clear = after(click("Clear vote", 1, 0));
  const toggle = after(click("green", 0, 0));
  const yellow = after(click("green", 0, 0), click("yellow", 0, 0));
  const red = after(click("red", 0, 0));
  const tie = after(
    click("Clear vote", 1, 1),
    click("green", 0, 0),
    click("green", 1, 1),
  );
  const leading = after(click("red", 1, 0));
  const conflict = after(enter("Rice"), {
    ...click("Manage option", 0, 1),
    refuse_as: 1,
  }, {
    ...submit(" Tea ", 1),
    refusal: "Option already listed",
  });
  const rename = after({
    ...submit(" Miso ", 1),
    refuse_as: 1,
  });
  const logged = after({ ...click("Log visit", 0, 1), refuse_as: 1 });
  const pending = after(click("Manage option", 0, 1));
  const kept = after(click("Cancel edit"));
  const removed = after(click("Manage option", 0, 1), {
    ...click("Confirm removal · Miso"),
    refuse_as: 1,
  });
  const forgotten = after({ ...click("Remove visit"), refuse_as: 1 });
  const cancel = after(click("Reset votes"), click("Cancel reset"));
  const reset = after(click("Reset votes"), {
    ...click("Confirm reset"),
    refuse_as: 1,
  });
  const takeover = after(click("Claim host", 1));
  const newHost = after({ ...submit("Rice", 0, 1), refuse_as: 0 });
  const tallies = (frame: Frame, actor = 0) =>
    texts(frame, "li", actor).filter((t) => t.endsWith(" red"));
  const marked = (frame: Frame, actor: number) =>
    frame.views[actor].button.filter((e) => e.pressed === "true").map((e) =>
      e.text
    );
  return {
    name: "LunchPoll",
    files: ["main.tsx"],
    signers: [1, 2],
    profile: "Ada",
    seeds: [],
    shared: {
      people: collection(),
      options: collection(),
      votes: collection(),
      visits: collection(),
      question: "Where should we eat?",
      host: undefined,
    },
    preferences: (principal) => ({
      profile: principal === 1
        ? { profile: { principal, displayName: "Ada" } }
        : undefined,
      editing: undefined,
    }),
    personal: () => ({ optionDraft: "", confirmReset: false }),
    steps,
    checks: {
      roster(f) {
        expect(buttons(f[0])).toEqual(["Join poll"]);
        const first = texts(f[joined], "li");
        expect(first).toHaveLength(1);
        expect(first[0].trim()).not.toBe("");
        expect(texts(f[tea], "li", 1)[0]).toBe(first[0]);
        const names = texts(f[both], "li", 1).slice(0, 2);
        expect(names).toEqual(["Alex", "Alex"]);
        expect(texts(f[both], "li").slice(0, 2)).toEqual(names);
        expect(buttons(f[both], 1)).not.toContain("Join poll");
      },
      transfer(f) {
        expect(buttons(f[tea], 1)).toEqual(["Join poll"]);
        expect(values(f[both], "cf-input", 1)).toEqual([]);
        expect(buttons(f[both], 1)).not.toContain("Reset votes");
        expect(buttons(f[takeover], 1)).toContain("Reset votes");
        expect(buttons(f[takeover])).not.toContain("Reset votes");
        expect(values(f[takeover])).toEqual([]);
        expect(texts(f[newHost], "h2")).toEqual(["Tea", "Rice"]);
      },
      ballot(f) {
        expect(texts(f[empty], "h2")).toEqual([]);
        expect(values(f[empty])).toEqual(["  "]);
        expect(values(f[tea])).toEqual([""]);
        expect(values(f[duplicate])).toEqual(["Tea"]);
        expect(texts(f[duplicate], "h2", 1)).toEqual(["Tea"]);
        expect(tallies(f[toggle])).toContain("Tea: 0 green, 0 yellow, 0 red");
        expect(tallies(f[yellow])).toContain("Tea: 0 green, 1 yellow, 0 red");
        expect(tallies(f[red])).toContain("Tea: 0 green, 0 yellow, 1 red");
        expect(texts(f[tie], "p")).toEqual(["Top choice: Tea"]);
        expect(texts(f[leading], "p")).toEqual(["Top choice: Soup"]);
      },
      propagation(f) {
        expect(texts(f[green], "li", 1)).toHaveLength(2);
        expect(tallies(f[green], 1)).toEqual(["Tea: 1 green, 0 yellow, 0 red"]);
        expect(tallies(f[clear])).toEqual([
          "Tea: 1 green, 0 yellow, 0 red",
          "Soup: 0 green, 0 yellow, 1 red",
        ]);
      },
      independent(f) {
        for (const actor of [0, 1]) {
          expect(tallies(f[soup], actor)).toEqual([
            "Tea: 1 green, 1 yellow, 0 red",
            "Soup: 0 green, 0 yellow, 1 red",
          ]);
          expect(tallies(f[rename], actor)).toEqual([
            "Miso: 1 green, 0 yellow, 0 red",
            "Tea: 1 green, 0 yellow, 1 red",
          ]);
        }
      },
      option(f) {
        expect(marked(f[soup], 0)).toEqual(["green"]);
        expect(marked(f[soup], 1)).toEqual(["yellow", "red"]);
        expect(marked(f[clear], 1)).toEqual(["red"]);
        expect(values(f[conflict])).toEqual(["Rice", "Soup"]);
        expect(texts(f[conflict], "h2", 1)).toEqual(["Tea", "Soup"]);
        expect(values(f[rename])).toEqual(["Rice"]);
        expect(buttons(f[kept])).not.toContain("Confirm removal · Miso");
        expect(texts(f[kept], "h2", 1)).toEqual(["Tea", "Miso"]);
        expect(texts(f[pending], "h2")).toEqual(["Tea", "Miso"]);
        expect(buttons(f[pending], 1)).not.toContain("Confirm removal · Miso");
        expect(texts(f[removed], "h2", 1)).toEqual(["Tea"]);
        expect(buttons(f[removed])).not.toContain("Cancel edit");
        expect(values(f[removed])).toEqual(["Rice"]);
        expect(marked(f[removed], 1)).toEqual(["red"]);
      },
      host(f) {
        expect(texts(f[logged], "strong", 1)).toEqual(["Visited Miso"]);
        expect(buttons(f[logged], 1)).not.toContain("Remove visit");
        expect(texts(f[removed], "strong")).toEqual(["Visited Miso"]);
        expect(texts(f[forgotten], "strong")).toEqual([]);
        expect(buttons(f[cancel])).not.toContain("Confirm reset");
        expect(tallies(f[cancel])).toEqual(["Tea: 1 green, 0 yellow, 1 red"]);
        for (const actor of [0, 1]) {
          expect(tallies(f[reset], actor)).toEqual([
            "Tea: 0 green, 0 yellow, 0 red",
          ]);
          expect(texts(f[reset], "p", actor)).toEqual([]);
          expect(buttons(f[reset], actor)).not.toContain("Confirm reset");
        }
      },
    },
  };
}

/** Exercises the owner's private panels while a visitor stays connected. */
function home(): Scenario {
  const { steps, after } = script();
  const tab = (text: string) => ({ ...click(text), tag: "cf-tab" });
  const spaces = [
    { did: "workspace", name: "Office", membershipId: "", role: "" },
    { did: "second", name: "School", membershipId: "", role: "" },
  ];
  const shared = ["Studio", "Class", "Team", "Old", "Future", "Book club"].map((
    title,
    i,
  ) => ({
    title,
    did: "social-" + i,
    host: i === 1 ? "North" : "South",
    kind: i === 1 ? "loom" : "chat",
    membership: i === 3
      ? "deleted"
      : i === 4
      ? "future"
      : i === 5
      ? "offered"
      : "saved",
    revision: 1,
    receipt: "",
  }));
  const refusals = [{
    code: "inbox-access-refused",
    noticed: "Monday",
    own: false,
  }];
  const owner = (text: string, index?: number) => ({
    ...click(text, 0, index),
    refuse_as: 1,
  });
  const journal = after(
    tab("Self"),
    enter("Quiet morning"),
    owner("Add entry"),
  );
  const blank = after(enter(""), click("Add entry"));
  const returned = after(reload(), tab("Profile"));
  const runs = after(tab("Agent runs"));
  const added = after(
    tab("Spaces"),
    enter(" Local "),
    submit(" Local "),
    submit(" Local "),
  );
  const removed = after(owner("✕", 2));
  const created = after(
    enter("/app", 1),
    click("Office"),
    enter("Plan"),
    owner("New note"),
    enter("Buy tea"),
    click("New task"),
  );
  const done = after(owner("Complete"));
  const other = after(
    click("Reopen"),
    click(" Favorite", 0, 0),
    click(" Favorite", 0, 0),
    click(" Favorite", 0, 1),
    click("Close"),
    click("School"),
  );
  const favorites = after(tab("Favorites"));
  const pinned = after(
    enter(" Work "),
    click("Set tag", 0, 1),
    click("Pin to top", 0, 1),
  );
  const unfavorited = after(owner("Remove", 0));
  const settings = after(reload());
  const cleared = after(enter("", 1), reload());
  const chats = after(tab("Chats"));
  const catalog = after(tab("Social spaces"));
  const looms = after(click("Looms"));
  const find = after(click("All types"), enter("  noRTh "));
  const missing = after(enter("absent"));
  const archived = after(enter(""), owner("Archive", 0));
  const hidden = after(click("Chats", 0, 0));
  const persisted = after(reload(), tab("Social spaces"), click("Archived"));
  const back = after(owner("Restore"), click("Saved"));
  const deleted = after(click("Deleted"));
  const future = after(click("Other states"));
  const labels = (frame: Frame) => texts(frame, "strong").slice(1);
  return {
    name: "Home",
    files: ["main.tsx", "model.ts", "cards.tsx", "inbox.ts"],
    signers: [1, 2],
    seeds: [
      {
        relation: "/PerSpace",
        subject: 1,
        fields: { owner: { context: "principal" } },
      },
      { relation: "directory", fields: { label: "Private" } },
      ...Object.entries({ spaces, shared, refusals }).flatMap((
        [relation, rows],
      ) =>
        rows.map((fields) => ({
          relation,
          fields,
          private: true,
          singleton: false,
        }))
      ),
    ],
    shared: {
      owner: 1,
      directory: [{ label: "Private" }],
      profiles: [],
      blocked: [],
      personas: [],
      agentNotices: [],
      spaceActs: [],
      receipts: [],
      profileRoot: "",
      journal: [],
      runs: [],
      protocolRuns: [],
      choices: [],
      offers: [],
      spaces: collection(spaces),
      shared,
      refusals,
      pieces: [],
      favorites: collection(),
    },
    preferences: () => ({ defaultProfile: undefined, defaultAppUrl: "" }),
    personal: () => ({
      query: "",
      thought: "",
      profileName: "",
      tab: "spaces",
      spaceLabel: "",
      selected: "",
      title: "",
      tag: "",
      membership: "saved",
      kind: "",
    }),
    steps,
    checks: {
      ownerOnly(f) {
        for (const frame of f) {
          expect(texts(frame, "p", 1)).toEqual(["Home unavailable"]);
          for (
            const tag of [
              "button",
              "cf-input",
              "article",
              "strong",
              "aside",
              "code",
              "cf-badge",
            ]
          ) expect(texts(frame, tag, 1)).toEqual([]);
        }
        expect(texts(f[missing], "p")).toContain(
          "No social spaces match this view.",
        );
        expect(texts(f[missing], "p")).not.toContain("Home unavailable");
      },
      directory(f) {
        expect(texts(f[journal], "p")).toContain("Quiet morning");
        expect(values(f[blank])).toEqual([""]);
        expect(texts(f[blank], "p")).toEqual(texts(f[journal], "p"));
        expect(texts(f[runs], "p")).toContain("No agent runs yet.");
        expect(texts(f[added], "span").filter((t) => t.includes("Local label")))
          .toEqual(["Local · Local label"]);
        expect(texts(f[removed], "span")).not.toContain("Local · Local label");
        expect(labels(f[created])).toEqual(["Plan", "Buy tea"]);
        expect(texts(f[done], "cf-badge")).toContain("Done");
        expect(buttons(f[done])).toContain("Reopen");
        expect(texts(f[other], "p")).toContain("No pieces yet.");
        expect(labels(f[favorites])).toEqual(["Plan", "Buy tea"]);
        expect(labels(f[pinned])).toEqual(["Buy tea", "Plan"]);
        expect(texts(f[pinned], "article")[0]).toContain("Work");
        expect(labels(f[unfavorited])).toEqual(["Plan"]);
        expect(values(f[settings])).toEqual(["", "/app"]);
        expect(values(f[cleared])).toEqual(["", ""]);
      },
      notice(f) {
        for (const i of [0, journal, returned, chats]) {
          expect(texts(f[i], "aside")[0]).toContain(
            "Home was refused access to it.",
          );
          expect(texts(f[i], "aside")[0]).toContain("First noticed Monday");
          expect(texts(f[i], "code")[0]).toBe("inbox-access-refused");
        }
      },
      list(f) {
        expect(labels(f[chats])).toEqual(["Studio", "Team"]);
        expect(labels(f[catalog])).toEqual(["Studio", "Class", "Team"]);
        expect(texts(f[catalog], "code").slice(1)).toEqual([
          "social-0",
          "social-1",
          "social-2",
        ]);
        expect(labels(f[looms])).toEqual(["Class"]);
        expect(labels(f[find])).toEqual(["Class"]);
        expect(labels(f[missing])).toEqual([]);
      },
      archive(f) {
        expect(labels(f[archived])).toEqual(["Class", "Team"]);
        expect(labels(f[hidden])).toEqual(["Team"]);
        expect(labels(f[persisted])).toEqual(["Studio"]);
        expect(labels(f[back])).toEqual(["Studio", "Class", "Team"]);
      },
      deleted(f) {
        expect(labels(f[chats])).not.toContain("Old");
        expect(labels(f[deleted])).toEqual(["Old"]);
        expect(buttons(f[deleted])).not.toContain("Restore");
        expect(labels(f[future])).toEqual(["Future", "Book club"]);
        expect(texts(f[future], "article")[1]).toContain("chat · offered");
        expect(buttons(f[future])).not.toContain("Archive");
      },
    },
  };
}

/** Evaluates the authored providers over independent pin state on every paint. */
function providers(
  program: ReturnType<typeof createPatternProgram>,
  shared: State,
) {
  const states = new Map<string, { pinned: boolean }>();
  const items = cards.map(([kind, title]) => {
    const name = implementations.get(kind);
    const state = { pinned: false, title, question: title };
    if (!name) return;
    states.set("pieces.tsx#" + name, state);
    let render: (() => unknown) | undefined;
    runPlainProbe(program, "/pieces.tsx", {
      name,
      observe(exports) {
        const pattern = exports[name];
        if (typeof pattern !== "function") throw new Error("Missing provider");
        render = () => pattern(state);
      },
    });
    return render;
  });
  const catalog = shared.cards;
  if (!Array.isArray(catalog)) throw new Error("Missing card catalog");
  return {
    pins: () =>
      Object.fromEntries(
        [...states].map(([key, state]) => [key, state.pinned]),
      ),
    paint() {
      const attachments = [];
      for (const [i, render] of items.entries()) {
        if (!render) continue;
        const item = render();
        catalog[i].item = item;
        attachments.push(item);
      }
      shared.attachments = attachments;
    },
  };
}

/** Gives each conversation its own authored providers and message history. */
function conversation(
  steps: Step[],
  prior: string[],
  checks: Scenario["checks"],
): Scenario {
  const history = prior.map((text, sent) => ({
    room: "studio",
    sent,
    stamp: "Earlier",
    edited: false,
    status: "live",
    replies: 0,
    body: { name: "Ada", author: 1, text },
  }));
  return {
    name: "FabriChat",
    files: [
      "main.tsx",
      "rows.tsx",
      "pieces.tsx",
      "logic.ts",
      "membership.ts",
      "profile-view.ts",
      "../fabrifile/main.tsx",
    ],
    signers: [1, 2],
    profile: "Ada",
    seeds: [
      ...rows.filter((r) => r.relation === "cards")
        .map((row) => ({
          ...row,
          singleton: false,
          provider: implementations.has(row.id)
            ? "pieces.tsx#" + implementations.get(row.id)
            : undefined,
        })),
      ...history.flatMap(({ body, ...row }, i) => [
        {
          relation: "bodies",
          singleton: false,
          id: "body" + i,
          fields: { ...body, author: { principal: true } },
        },
        {
          relation: "messages",
          singleton: false,
          fields: { ...row, body: { ref: "body" + i } },
        },
      ]),
    ],
    shared: {
      members: [],
      uploads: [],
      files: [],
      title: "Design studio",
      direct: "group",
      invitations: [],
      departed: false,
      deleted: false,
      messages: [...history],
      cards: cards.map(([kind, title, value]) => ({
        kind,
        title,
        value,
        room: "studio",
        pinChanges: 0,
      })),
      attachments: [],
      bodies: collection(history.map((m) => m.body)),
      reactions: collection(),
    },
    preferences: (actor) => ({
      profile: actor === 1
        ? { profile: { principal: 1, displayName: "Ada" } }
        : undefined,
      current: "studio",
      strip: false,
      pending: undefined,
      editing: undefined,
      quote: undefined,
      picked: undefined,
      thread: undefined,
    }),
    personal: () => ({ count: 30, draft: "", replyDraft: "" }),
    steps,
    checks,
  };
}

/** Stop after the first toggle so the parked note must be pinned. The longer
 * conversation below checks the state after two toggles and a poll pin. */
function attachmentComposer(): Scenario {
  const { steps, after } = script();
  const picked = after(click("Field notes"));
  const detached = after(click("Field notes ×"));
  const sent = after(click("Field notes"), click("Send"));
  const pin = after(click("Toggle pin · Field notes"));
  return conversation(steps, [], {
    emptyWindow(f) {
      for (const actor of [0, 1]) {
        expect(texts(f[0], "article", actor)).toEqual([]);
        expect(buttons(f[0], actor)).not.toContain("Show earlier messages");
      }
    },
    attachment(f) {
      expect(buttons(f[picked])).toContain("Field notes ×");
      expect(buttons(f[detached])).not.toContain("Field notes ×");
      expect(texts(f[detached], "article")).toEqual([]);
      expect(buttons(f[sent])).not.toContain("Field notes ×");
      expect(texts(f[sent], "cf-markdown", 1)).toEqual([
        "",
        "Meet at the north gate.",
      ]);
      expect(texts(f[pin], "small", 1)).toContain("Pin changes · 1");
      expect(f[pin].pinned).toEqual({
        "pieces.tsx#Note": true,
        "pieces.tsx#Poll": false,
        "pieces.tsx#LinkCard": false,
      });
    },
  });
}

/** Session paging over a full window and a newly committed message. */
function timeline(): Scenario {
  const { steps, after } = script();
  const run = Array.from({ length: 31 }, (_, i) => "Message " + (i + 1));
  const recent = after(enter("Message 31", 0, 0, "cf-textarea"), click("Send"));
  const earlier = after(click("Show earlier messages"));
  const reset = after(reload());
  const bodies = (f: Frame, actor = 0) => texts(f, "cf-markdown", actor);
  return conversation(steps, run.slice(0, 30), {
    newest(f) {
      expect(bodies(f[0])).toEqual(run.slice(0, 30));
      expect(bodies(f[recent])).toEqual(run.slice(1));
      expect(buttons(f[recent])).toContain("Show earlier messages");
    },
    whole(f) {
      expect(bodies(f[earlier])).toEqual(run);
      expect(buttons(f[earlier])).not.toContain("Show earlier messages");
    },
    windowSessions(f) {
      expect(bodies(f[earlier], 1)).toEqual(run.slice(1));
      expect(buttons(f[earlier], 1)).toContain("Show earlier messages");
    },
    windows(f) {
      expect(bodies(f[reset])).toEqual(run.slice(1));
      expect(buttons(f[reset])).toContain("Show earlier messages");
    },
  });
}

/** Traces two independent readers of a catalog with three live providers. */
function chat(): Scenario {
  const { steps, after } = script();
  const message = (v: string, actor = 0) => enter(v, 0, actor, "cf-textarea");
  const send = (index = 0, actor = 0) =>
    enter("", index, actor, "cf-textarea", "cf-submit");
  const bodies = (frame: Frame, actor = 0) =>
    texts(frame, "cf-markdown", actor);
  const drafts = (frame: Frame, actor = 0) =>
    values(frame, "cf-textarea", actor);
  const roster = (frame: Frame, actor = 0) =>
    texts(frame, "p", actor).filter((t) => t.startsWith("● ")).map((t) =>
      t.replace(/ did:peer:\S+$/, "").trim()
    );
  const reply = (value: string, actor = 0) =>
    enter(value, 1, actor, "cf-textarea");
  const pinControl = (title: string, actor = 0) =>
    click("Toggle pin · " + title, actor);
  const refused = after(message("unavailable", 1), {
    ...send(0, 1),
    refusal: "Set a profile first",
  });
  const empty = after(message("  "), {
    ...click("Send"),
    refusal: "Empty message",
  });
  const hello = after(click("Join participants"), message("Hello"), send());
  const edit = after({ ...click("Edit"), refuse_as: 1 });
  const badEdit = after(message(" "), {
    ...click("Save"),
    refusal: "Empty message",
  });
  const saved = after(message("Updated"), click("Save"));
  const liked = after(click("👍 0"));
  const off = after(click("👍 1 ✓"));
  const cleared = after(click("Clear", 1));
  const ready = after({ event: "profile", actor: 1, tag: "", text: "Bea" });
  const watched = after(click("Join participants", 1), click("👍 0", 1));
  const firstReply = after(
    message("main draft", 1),
    click("0 replies", 1),
    reply("From Bea", 1),
    send(1, 1),
  );
  const together = after(click("👍 1"), click("❤️ 0", 1, 0));
  const remaining = after(click("👍 2 ✓", 1));
  const again = after(click("👍 1", 1), click("👍 2 ✓"));
  const own = after(
    { ...click("Edit reply", 1), refuse_as: 0 },
    message("Revised", 1),
    click("Save", 1),
  );
  const hidden = after(
    reply("Discard", 1),
    click("Reply in thread", 1),
    click("Delete reply", 1, 1),
    { ...click("Delete message and keep author name", 1), refuse_as: 0 },
  );
  const main = after(
    click("Close thread", 1),
    message("Second author", 1),
    send(0, 1),
  );
  const opened = after(message("main draft"), click("2 replies"));
  const separate = after(click("0 replies", 1), reply("private draft", 1));
  const retry = after(reply("  "), { ...send(1), refusal: "Empty message" });
  const replied = after(reply("Reply"), send(1));
  const other = after(reply("Different", 1), click("Reply in thread", 1));
  const closed = after(click("Close thread"), click("Close thread", 1));
  const quoting = after(click("Quote", 0, 1));
  const wrong = after(click("3 replies"), reply("In thread"), send(1));
  const quoted = after(click("Close thread"), message("Answer"), click("Send"));
  const stale = after(
    click("Quote", 0, 1),
    click("Delete", 1),
    click("Keep message", 1),
  );
  const deleted = after(click("Delete", 1), {
    ...click("Delete message and keep author name", 1),
    refuse_as: 0,
  });
  const invalid = after(message("Preserved"), {
    ...click("Send"),
    refusal: "Invalid quote",
  });
  const recovered = after(click("Cancel quote"), send());
  const tombstone = after(click("1 reply"), reply("After deletion"), send(1));
  const moderation = after(click("Close thread"), click("Obliterate", 0, 1));
  const kept = after(click("Keep message"));
  const swapped = after(click("Edit", 0, 0), click("Edit", 0, 1));
  const canceled = after(click("Cancel edit"));
  const note = after(click("Field notes"), click("Send"));
  const pin = after(pinControl("Field notes", 1));
  const unpin = after(pinControl("Field notes"));
  const poll = after(
    click("Best day?"),
    message("Vote"),
    click("Send"),
    pinControl("Best day?"),
  );
  const persisted = after(reload());
  return conversation(steps, [], {
    retry(f) {
      expect(drafts(f[retry])).toEqual(["main draft", "  "]);
      expect(drafts(f[replied])).toEqual(["main draft", ""]);
      expect(drafts(f[replied], 1)).toEqual(["", "private draft"]);
      expect(bodies(f[replied]).at(-1)).toBe("Reply");
    },
    participants(f) {
      expect(bodies(f[hello], 1)).toEqual(["Hello"]);
      expect(buttons(f[liked])).toContain("👍 1 ✓");
      expect(texts(f[ready], "p", 1)).toContain("Bea");
      expect(buttons(f[watched], 1)).toContain("👍 1 ✓");
      expect(bodies(f[main])).toEqual(["Updated", "Second author"]);
    },
    participation(f) {
      expect(roster(f[empty])).toEqual([]);
      expect(roster(f[hello], 1)).toEqual(["● Ada"]);
      expect(roster(f[ready])).toEqual(["● Ada"]);
      for (const i of [watched, main]) {
        expect(roster(f[i])).toEqual(["● Ada", "● Bea"]);
      }
    },
    firstAct(f) {
      expect(buttons(f[watched])).toContain("👍 1");
      expect(buttons(f[watched], 1)).toContain("👍 1 ✓");
      expect(texts(f[firstReply], "article", 1).at(-1)).toContain("You");
      expect(bodies(f[firstReply], 1).at(-1)).toBe("From Bea");
      expect(texts(f[opened], "article")[3]).toContain("Bea");
    },
    multiUser(f) {
      expect(bodies(f[main], 1)).toEqual(bodies(f[main]));
      expect(texts(f[main], "article", 1)[0]).toContain("Ada");
      expect(texts(f[main], "article")[1]).toContain("Bea");
      expect(buttons(f[main]).filter((t) => t.startsWith("👍"))).toEqual([
        "👍 1",
        "👍 0",
      ]);
      expect(buttons(f[main], 1).filter((t) => t.startsWith("👍"))).toEqual([
        "👍 1 ✓",
        "👍 0",
      ]);
    },
    sharedRoom(f) {
      expect(buttons(f[edit])).toContain("Cancel edit");
      expect(buttons(f[edit], 1)).not.toContain("Cancel edit");
      expect(buttons(f[remaining])).toContain("👍 1 ✓");
      expect(buttons(f[remaining], 1)).toContain("👍 1");
      expect(buttons(f[again])).toContain("👍 1");
      expect(buttons(f[again], 1)).toContain("👍 1 ✓");
      expect(texts(f[saved], "article", 1)[0]).toContain("(edited)");
      expect(bodies(f[saved], 1)).toEqual(["Updated"]);
      expect(bodies(f[stale])).toContain("Second author");
      expect(bodies(f[deleted])).not.toContain("Second author");
      expect(texts(f[deleted], "blockquote")).toEqual(["Message deleted"]);
      expect(texts(f[kept], "article")[1]).toContain("Message deleted");
    },
    toggles(f) {
      expect(buttons(f[liked], 1)).toContain("👍 1");
      expect(buttons(f[off])).toContain("👍 0");
      expect(buttons(f[off], 1)).toContain("👍 0");
      expect(buttons(f[remaining], 1)).toContain("❤️ 1 ✓");
    },
    tally(f) {
      for (const actor of [0, 1]) {
        expect(buttons(f[together], actor)).toContain("👍 2 ✓");
      }
      expect(buttons(f[together])).toContain("❤️ 1");
      expect(buttons(f[together], 1)).toContain("❤️ 1 ✓");
    },
    replyAuthor(f) {
      expect(bodies(f[own], 1)).toEqual(["Updated", "Updated", "Revised"]);
      expect(buttons(f[hidden], 1).filter((t) => t === "Delete reply"))
        .toHaveLength(1);
      expect(texts(f[opened], "article").at(-1)).toContain("Message deleted");
      expect(buttons(f[opened])).not.toContain("Edit reply");
      expect(buttons(f[opened])).not.toContain("Delete reply");
    },
    viewer(f) {
      for (const actor of [0, 1]) {
        expect(texts(f[main], "article", actor)[actor]).toContain("You");
        expect(buttons(f[main], actor).filter((t) => t === "Edit"))
          .toHaveLength(1);
        expect(buttons(f[main], actor).filter((t) => t === "Delete"))
          .toHaveLength(1);
      }
      expect(buttons(f[hello], 1)).not.toContain("Edit");
      expect(buttons(f[hello], 1)).not.toContain("Delete");
    },
    groupAccess(f) {
      expect(texts(f[watched], "p")).toContain("Manage access in Members.");
      expect(texts(f[watched], "p", 1)).not.toContain(
        "Manage access in Members.",
      );
      expect(buttons(f[main]).filter((t) => t === "Obliterate")).toHaveLength(
        2,
      );
      expect(buttons(f[main], 1)).not.toContain("Obliterate");
      expect(texts(f[deleted], "article")[1]).toContain("Bea");
      expect(buttons(f[moderation])).toContain(
        "Remove message and author details",
      );
      expect(buttons(f[moderation], 1)).not.toContain(
        "Remove message and author details",
      );
      expect(texts(f[kept], "article")[1]).toContain("Bea");
    },
    counts(f) {
      for (const actor of [0, 1]) {
        expect(
          buttons(f[closed], actor).filter((t) =>
            t.endsWith("reply") || t.endsWith("replies")
          ),
        ).toEqual(["3 replies", "1 reply"]);
      }
    },
    mainOnly(f) {
      expect(bodies(f[closed])).toEqual(["Updated", "Second author"]);
      expect(bodies(f[closed], 1)).not.toContain("Different");
      expect(buttons(f[closed])).not.toContain("Close thread");
    },
    staleQuote(f) {
      expect(bodies(f[invalid])).toEqual(bodies(f[deleted]));
      expect(drafts(f[invalid])).toEqual(["Preserved"]);
      expect(buttons(f[invalid])).toContain("Cancel quote");
      expect(bodies(f[recovered]).at(-1)).toBe("Preserved");
      expect(bodies(f[tombstone]).slice(-2)).toEqual([
        "Different",
        "After deletion",
      ]);
    },
    composer(f) {
      expect(drafts(f[hello])).toEqual([""]);
      expect(texts(f[quoted], "blockquote", 1)).toEqual(["Second author"]);
      expect(bodies(f[quoted], 1).at(-1)).toBe("Answer");
      expect(buttons(f[quoted])).not.toContain("Cancel quote");
      expect(drafts(f[quoted])).toEqual([""]);
    },
    reader(f) {
      expect(buttons(f[quoting])).toContain("Cancel quote");
      expect(buttons(f[quoting], 1)).not.toContain("Cancel quote");
      expect(buttons(f[persisted])).not.toContain("Cancel quote");
      expect(drafts(f[persisted])).toEqual([""]);
      expect(bodies(f[persisted])).toEqual(bodies(f[poll]));
    },
    refusals(f) {
      const prompt =
        "Set a display name in your home profile to send messages.";
      expect(texts(f[0], "p", 1)).toContain(prompt);
      expect(texts(f[ready], "p", 1)).not.toContain(prompt);
      expect(drafts(f[hello], 1)).toEqual(["unavailable"]);
      expect(drafts(f[refused], 1)).toEqual(["unavailable"]);
      expect(drafts(f[cleared], 1)).toEqual([""]);
      expect(bodies(f[empty], 1)).toEqual([]);
      expect(drafts(f[empty])).toEqual(["  "]);
      expect(drafts(f[badEdit])).toEqual([" "]);
      expect(bodies(f[badEdit], 1)).toEqual(["Hello"]);
      expect(buttons(f[badEdit])).toContain("Save");
    },
    replyCounts(f) {
      expect(buttons(f[firstReply])).toContain("1 reply");
      expect(buttons(f[hidden])).toContain("2 replies");
      expect(buttons(f[retry], 1)).toContain("2 replies");
      expect(buttons(f[replied], 1)).toContain("3 replies");
    },
    quoteRules(f) {
      expect(bodies(f[wrong])).toEqual([...bodies(f[other]), "In thread"]);
      expect(drafts(f[wrong])).toEqual(["main draft", ""]);
      expect(buttons(f[wrong])).toContain("Cancel quote");
      expect(buttons(f[wrong])).toContain("4 replies");
    },
    editor(f) {
      expect(buttons(f[swapped]).filter((t) => t === "Cancel edit"))
        .toHaveLength(1);
      expect(texts(f[swapped], "div")).toContain(
        "Cancel editEditing “Answer”",
      );
      expect(buttons(f[canceled])).not.toContain("Save");
      expect(bodies(f[canceled])).toEqual(bodies(f[kept]));
    },
    sessions(f) {
      expect(drafts(f[separate])).toEqual(["main draft", ""]);
      expect(drafts(f[separate], 1)).toEqual(["", "private draft"]);
      expect(bodies(f[other], 1)).toEqual([
        "Updated",
        "Second author",
        "Second author",
        "Different",
      ]);
      expect(bodies(f[other])).not.toContain("Different");
    },
    threads(f) {
      expect(bodies(f[other])).toEqual([
        "Updated",
        "Second author",
        "Updated",
        "Revised",
        "Reply",
      ]);
      expect(buttons(f[other]).filter((t) => t === "Edit reply"))
        .toHaveLength(1);
      expect(buttons(f[other]).filter((t) => t === "Delete reply"))
        .toHaveLength(1);
    },
    pin(f) {
      expect(bodies(f[poll], 1).at(-1)).toBe("Vote");
      expect(bodies(f[note], 1)).toContain("Meet at the north gate.");
      expect(texts(f[pin], "small")).toContain("Pin changes · 1");
      expect(texts(f[unpin], "small", 1)).toContain("Pin changes · 2");
      expect(texts(f[poll], "small", 1)).toContain("Pin changes · 1");
      expect(f.at(-1)?.pinned).toEqual({
        "pieces.tsx#Note": false,
        "pieces.tsx#Poll": true,
        "pieces.tsx#LinkCard": false,
      });
    },
  });
}

/** Follows directed edges and filtered discussions before filling the page. */
function topics(): Scenario {
  const { steps, after } = script();
  const file = click("File Topic");
  const post = click("Post Comment");
  const alpha = "#1 Alpha · 0 comments";
  const beta = "#2 Beta · 0 comments";
  const gamma = "#3 Gamma · 0 comments";
  const body = "    garden notes\nline two\n";
  const empty = after({ ...file, refusal: "A topic needs a title" });
  const unsigned = after(enter("  ", 1), enter(" Alpha ", 2), enter(body, 3), {
    ...file,
    refusal: "Enter a display name",
  });
  const filed = after(enter(" Ada ", 1), file);
  const opened = after(click(alpha, 1));
  const other = after(
    enter("Bea", 1, 1),
    enter("Beta", 2, 1),
    click("File Topic", 1),
  );
  const three = after(enter("Gamma", 2), enter("", 3), file, click(beta));
  const target = after(click("Mention #1 Alpha"), click("Mention #1 Alpha"));
  const two = after(click("Mention #3 Gamma"));
  const inbound = after(click(gamma));
  const follow = after(click("#2 Beta"));
  const followedPost = after(enter("On Beta", 4), post);
  const undone = after(
    click("Retract comment"),
    click("Unmention #3"),
    click(gamma),
  );

  const bad = after(click(alpha), enter("   ", 4), {
    ...post,
    refusal: "A comment needs text",
  });
  const comment = after(enter("  First  ", 4), post);
  const second = after(enter("Second", 4, 1), click("Post Comment", 1));
  const third = after(enter("Third", 4), post);
  const middle = after({
    ...click("Retract comment", 0, 1),
    refusal: "Only the author",
  }, click("Retract comment", 1, 1));
  const last = after(click("Retract comment", 0, 1));
  const invalid = after(enter("file:///local", 5), {
    ...click("Add link"),
    refusal: "Enter an HTTP or HTTPS URL",
  });
  const links = after(
    enter(" https://example.org/one ", 5),
    click("Add link"),
    enter("http://example.org/two", 5, 1),
    click("Add link", 1),
  );
  const retracted = after(click("Retract link", 1, 1));
  const switched = after(enter("Pending", 4), click(beta));
  const blank = after(enter(" ", 2), {
    ...click("Update title"),
    refusal: "A topic needs a title",
  });
  const edited = after(
    enter(" New beta ", 2),
    click("Update title"),
    enter("Blue sky", 3),
    click("Update body"),
  );
  const search = after(click("Words"), enter("  GaRD  "));
  const title = after(enter("new BE"));
  const none = after(enter("blue garden"));
  const all = after(enter("   "));
  const activity = after(enter("garden"), click("Activity"));
  after(reload(), reload(1));
  for (let i = 4; i <= 51; i++) after(enter("Card " + i, 2), file);
  const full = steps.length;
  const more = after(click("Show More (+50)"));
  const reopened = after(reload());
  const fewer = after(click("Show Fewer (-50)"));
  const one = "#1 Alpha · 1 comments";
  const cold = after(reload(), click("Show More (+50)"), click(one));
  const raised = after(enter("Newest", 4), post);
  const cards = (frame: Frame, actor = 0) =>
    buttons(frame, actor).filter((t) => t.endsWith(" comments"));
  const named = "#2 New beta · 0 comments";
  return {
    name: "Topics",
    files: ["ui.tsx", "board.ts", "audit.ts"],
    signers: [1, 2, 1],
    shared: {
      topics: [],
      comments: [],
      links: [],
      mentions: collection(),
      lastNumber: 0,
      filedCount: 0,
    },
    preferences: () => ({ shown: 50 }),
    personal: () => ({
      selectedNumber: 0,
      title: "",
      body: "",
      commentDraft: "",
      authorName: "Guest",
      query: "",
      needle: "",
      mode: "activity",
      url: "",
    }),
    steps,
    checks: {
      validation(f) {
        for (const i of [empty, unsigned]) {
          expect(texts(f[i], "strong")).toEqual(["0 filed"]);
          expect(cards(f[i], 1)).toEqual([]);
        }
        expect(values(f[unsigned]).slice(2)).toEqual([" Alpha ", body]);
        expect(cards(f[bad])).toContain(alpha);
        expect(values(f[bad])[4]).toBe("   ");
        expect(texts(f[invalid], "code")).toEqual([]);
        expect(values(f[invalid])[5]).toBe("file:///local");
        expect(texts(f[blank], "h2")).toEqual(["#2 Beta"]);
      },
      naming(f) {
        expect(cards(f[filed], 1)).toEqual([alpha]);
        expect(cards(f[other]).toSorted()).toEqual([beta, alpha].sort());
        expect(texts(f[three], "h2")).toEqual(["#2 Beta"]);
        expect(texts(f[three], "strong")[0]).toBe("3 filed");
      },
      listing(f) {
        expect(cards(f[0])).toEqual([]);
        expect(cards(f[three], 2).toSorted()).toEqual(
          [gamma, beta, alpha].sort(),
        );
        expect(cards(f[edited], 2).toSorted()).toEqual(
          [named, one, gamma].sort(),
        );
        expect(texts(f[edited], "p", 2)).toEqual([
          "Select a topic to read the discussion.",
        ]);
      },
      shape(f) {
        expect(buttons(f[three])).toContain("Mention #1 Alpha");
        expect(buttons(f[three])).not.toContain("Mention #2 Beta");
        expect(buttons(f[edited])).not.toContain("Mention #2 New beta");
      },
      initialBody(f) {
        expect(texts(f[opened], "p", 1)).toEqual([body]);
        expect(texts(f[opened], "small", 1)).toEqual([]);
        expect(
          texts(f[edited], "small").some((t) =>
            /^Body edited by Ada at [0-9]+$/.test(t)
          ),
        ).toBe(true);
      },
      authors(f) {
        for (const actor of [1, 2]) {
          expect(values(f[filed], "cf-input", actor)).toEqual([
            "",
            "Guest",
            "",
            "",
          ]);
        }
        expect(texts(f[opened], "strong", 1)).toContain("Ada");
        expect(texts(f[three], "strong")).toContain("Bea");
        for (const actor of [0, 1]) {
          expect(texts(f[second], "strong", actor)).toEqual([
            "3 filed",
            "Ada",
            "Ada",
            "Bea",
          ]);
          expect(texts(f[second], "p", actor)).toEqual([
            body,
            "First",
            "Second",
          ]);
        }
      },
      noEdges(f) {
        expect(cards(f[three])).toHaveLength(3);
        expect(buttons(f[three]).filter((t) => t.startsWith("Unmention")))
          .toEqual([]);
        expect(buttons(f[three], 1)).not.toContain("#2 Beta");
      },
      backlink(f) {
        expect(buttons(f[target], 1).filter((t) => t === "#2 Beta")).toEqual([
          "#2 Beta",
        ]);
        expect(buttons(f[edited], 1)).toContain("#2 New beta");
        expect(buttons(f[edited], 1)).not.toContain("#2 Beta");
      },
      directed(f) {
        expect(buttons(f[inbound])).toContain("#2 Beta");
        expect(buttons(f[inbound], 1)).toContain("#2 Beta");
        expect(buttons(f[two])).not.toContain("#1 Alpha");
        expect(buttons(f[two])).not.toContain("#3 Gamma");
        expect(buttons(f[undone])).toContain("Mention #2 Beta");
        expect(buttons(f[undone])).not.toContain("Mention #3 Gamma");
        expect(buttons(f[undone])).not.toContain("#3 Gamma");
      },
      unmention(f) {
        expect(buttons(f[undone])).not.toContain("#2 Beta");
        expect(buttons(f[undone], 1)).toContain("#2 Beta");
      },
      cold(f) {
        expect(texts(f[cold], "h2")).toEqual(["#1 Alpha"]);
        expect(texts(f[cold], "p")).toEqual([body, "First"]);
        expect(texts(f[cold], "code")).toEqual(["https://example.org/one"]);
      },
      navigate(f) {
        expect(texts(f[inbound], "h2")).toEqual(["#3 Gamma"]);
        expect(texts(f[follow], "h2")).toEqual(["#2 Beta"]);
        expect(texts(f[followedPost], "p")).toContain("On Beta");
        expect(cards(f[followedPost], 1)).toContain("#2 Beta · 1 comments");
        expect(texts(f[followedPost], "p", 1)).not.toContain("On Beta");
        expect(texts(f[comment], "p", 1)).toEqual([body, "First"]);
        expect(texts(f[switched], "p")).not.toContain("First");
        expect(values(f[switched]).slice(4)).toEqual(["", ""]);
      },
      count(f) {
        expect(cards(f[comment], 2)).toContain(one);
        expect(cards(f[third], 2)).toContain("#1 Alpha · 3 comments");
        expect(cards(f[last], 2)).toContain(one);
      },
      activity(f) {
        // The server can stamp adjacent filings in one second. Revisit
        // an early card after a full page of later activity.
        expect(cards(f[cold]).indexOf(one)).toBeGreaterThan(0);
        expect(cards(f[raised])[0]).toBe("#1 Alpha · 2 comments");
        expect(cards(f[raised]).slice(1)).toEqual(
          cards(f[cold]).filter((t) => t !== one),
        );
        expect(cards(f[middle])).toContain("#1 Alpha · 2 comments");
      },
      identity(f) {
        expect(texts(f[middle], "p", 1)).toEqual([body, "First", "Third"]);
        expect(texts(f[last], "p")).toEqual([body, "First"]);
        expect(buttons(f[last]).filter((t) => t === "Retract comment"))
          .toHaveLength(1);
      },
      retract(f) {
        expect(texts(f[last], "small")).toEqual([
          "Comment retracted by Bea",
          "Comment retracted by Ada",
        ]);
        expect(texts(f[links], "code", 1)).toEqual([
          "https://example.org/one",
          "http://example.org/two",
        ]);
        expect(texts(f[retracted], "code")).toEqual([
          "https://example.org/one",
        ]);
        expect(texts(f[retracted], "small")).toContain("Link retracted by Bea");
        expect(texts(f[switched], "code")).toEqual([]);
      },
      board(f) {
        expect(texts(f[edited], "p")).toEqual(["Blue sky"]);
        expect(texts(f[edited], "small")).toContain("Title edited by Ada");
        expect(cards(f[search])).toEqual([one]);
        expect(cards(f[title])).toEqual([named]);
        expect(cards(f[none])).toEqual([]);
        expect(cards(f[all]).toSorted()).toEqual([named, one, gamma].sort());
        expect(cards(f[activity])).toEqual(cards(f[all]));
        expect(cards(f[none], 2)).toHaveLength(3);
      },
      page(f) {
        const grow = "Show More (+50)", shrink = "Show Fewer (-50)";
        expect(cards(f[full])).toHaveLength(50);
        expect(buttons(f[full])).toContain(grow);
        expect(buttons(f[full])).not.toContain(shrink);
        expect(buttons(f[more])).not.toContain(grow);
        expect(buttons(f[more])).toContain(shrink);
        expect(cards(f[more]).slice(0, 50)).toEqual(cards(f[full]));
        expect(cards(f[more]).toSorted()).toEqual(
          [
            one,
            named,
            gamma,
            ...Array.from(
              { length: 48 },
              (_, i) => "#" + (i + 4) + " Card " + (i + 4) + " · 0 comments",
            ),
          ].sort(),
        );
        expect(cards(f[fewer])).toEqual(cards(f[full]));
        expect(buttons(f[fewer])).not.toContain(shrink);
      },
      preference(f) {
        expect(cards(f[more], 2)).toEqual(cards(f[more]));
        expect(cards(f[more], 1)).toEqual(cards(f[full]));
        expect(cards(f[reopened])).toEqual(cards(f[more]));
        expect(cards(f[fewer], 2)).toEqual(cards(f[full]));
      },
    },
  };
}

/** The four installed UI entries and their observable acceptance scenarios. */
const support = (file: string) =>
  source("runtime/core/cf/tests/fixtures/parity/support/" + file);

/** Exercise the same registrations as the native profile test, opening another Home session with only its shared rows and the owner's preferences. */
async function profiles(cases: Map<string, Counterpart>) {
  const s = home();
  const modules = Object.fromEntries(
    s.files.map((file) => [file, source("patterns/system/home/" + file)]),
  );
  const entry = "/main.tsx";
  const context = { viewer: 1, issuer: 1, time: 0, utcDay: 1 };
  const target = (displayName: string) => ({
    profile: { principal: 1, displayName },
  });
  const ada = target("Ada"), bea = target("Bea");
  const owner = { ...s.shared, ...s.preferences!(1) };
  const report = await callbackTests();
  runPlainProbe(createPatternProgram(modules, entry), entry, {
    name: "Home",
    inputs: () => ({ args: [], eventContext: context }),
    observe(exports) {
      const render = exports.Home;
      if (typeof render !== "function") throw new Error("Missing Home");
      const open = () =>
        Object.assign(Object.create(owner), s.personal(1), { tab: "profile" });
      let state = open();
      const view = () => render(state, context);
      const register = (t: ReturnType<typeof target>) => {
        context.time++;
        view().addProfile({
          root: "cf://localhost/" + t.profile.displayName.toLowerCase() +
            "/~root",
          target: t,
        });
        owner.defaultProfile = state.defaultProfile;
      };
      const record = (name: string, check: () => void) => {
        cases.set(name, {
          plain: check,
          rendered() {
            expect(report.kind).toBe("Passed");
            expect(report.tests.filter((t) => t.passed).map((t) => t.name))
              .toContain("keeps registered profiles across Home sessions");
          },
        });
      };
      const empty = view().profile;
      register(ada);
      const first = view().profile;
      record("create", () => {
        expect(empty).toBeUndefined();
        expect(first).toBe(ada);
      });
      state = open();
      const restored = view().profile;

      register(bea);
      register(bea);
      const second = view();
      record("append", () => {
        expect(restored).toBe(ada);
        expect(second.profile).toBe(ada);
        expect(second.profiles).toHaveLength(2);
      });
      view().chooseProfile({ profile: state.profiles[1] });
      owner.defaultProfile = state.defaultProfile;
      const choice = view().profile;

      ada.profile.displayName = "Edited";
      const edited = project(fixtureView(view()));
      record(
        "edit",
        () => expect(edited.strong.map((e) => e.text)).toContain("Edited"),
      );
      register(target("Cleo"));
      register(target("Dina"));
      state = open();
      const latest = view();
      record("choose", () => {
        expect(choice).toBe(bea);
        expect(latest.profile).toBe(bea);
        expect(latest.profiles.map((p: { address: string }) => p.address))
          .toEqual(
            ["ada", "bea", "cleo", "dina"].map((name) =>
              "cf://localhost/" + name + "/~root"
            ),
          );
      });
    },
  });
}

function manager(): Scenario {
  const { steps, after } = script();
  const complete = click("Complete");
  const refused = after(
    click("First tab"),
    submit("Garden"),
    click("Prepare"),
    {
      ...click("Unexpected grant"),
      refusal: "Invitation differs from the reviewed proposal.",
    },
  );
  const garden = after(complete);
  const retry = after(complete);
  const second = after(
    click("Second tab", 1),
    submit("School", 0, 1),
    click("Prepare", 1),
    click("Complete", 1),
  );
  const studio = after(submit("Studio"), click("Prepare"), complete);
  const last = after(reload());
  return {
    name: "ManagerView",
    files: ["manager.tsx"],
    modules: {
      "manager.tsx": support("manager.tsx"),
      "starts.ts": source("patterns/system/fabrichat/starts.ts"),
    },
    signers: [1, 1],
    seeds: [{
      relation: "proposals",
      singleton: false,
      fields: { title: "", direct: false, session: 0 },
    }],
    shared: {
      prepared: false,
      proposals: [{ title: "", direct: false, session: 0 }],
    },
    preferences: () => ({
      rooms: [],
      requests: [],
      sessions: 0,
      recipient: undefined,
    }),
    personal: () => ({ name: "", selected: undefined, startSession: 0 }),
    steps,
    checks: {
      unexpectedGrant(f) {
        expect(texts(f[refused], "p")).toEqual([]);
        expect(texts(f[refused], "code", 1)).toEqual([]);
      },
      startSession(f) {
        expect(texts(f[garden], "small")).toEqual([
          "cf://localhost/Garden/~root",
          "None",
        ]);
        expect(texts(f[garden], "small", 1)).toEqual(["None", "None"]);
        expect(texts(f[garden], "span")).toEqual(texts(f[garden], "h2"));
        expect(texts(f[garden], "span")).not.toEqual(texts(f[garden], "h2", 1));
      },
      interleaved(f) {
        expect(texts(f[studio], "small")).toEqual([
          "cf://localhost/Studio/~root",
          "cf://localhost/Garden/~root",
        ]);
        expect(texts(f[studio], "small", 1)).toEqual([
          "cf://localhost/School/~root",
          "None",
        ]);
        const first = texts(f[studio], "h2")[0],
          second = texts(f[studio], "h2", 1)[0];
        expect(first).not.toBe(second);
        for (const actor of [0, 1]) {
          expect(texts(f[studio], "span", actor)).toEqual([
            first,
            second,
            first,
          ]);
        }
      },
      created(f) {
        expect(texts(f[garden], "code")).toEqual([
          "cf://localhost/Garden/~root",
        ]);
        expect(texts(f[garden], "p")).toEqual(["Group Garden"]);
      },
      afterRefusal(f) {
        expect(texts(f[refused], "code")).toEqual([]);
        expect(texts(f[refused], "p")).toEqual([]);
        expect(texts(f[garden], "code")).toEqual([
          "cf://localhost/Garden/~root",
        ]);
      },
      alone(f) {
        expect(texts(f[garden], "p", 1)).toEqual(["Group Garden"]);
        expect(texts(f[garden], "h2", 1)).toEqual(["0"]);
      },
      creation(f) {
        expect(texts(f[retry], "p")).toEqual(["Group Garden"]);
        expect(texts(f[retry], "code")).toHaveLength(1);
      },
      consecutive(f) {
        expect(texts(f[second], "p", 1)).toEqual([
          "Group Garden",
          "Group School",
        ]);
        expect(texts(f[second], "code")).toEqual([
          "cf://localhost/Garden/~root",
          "cf://localhost/School/~root",
        ]);
      },
      repeated(f) {
        expect(texts(f[last], "code")).toEqual(
          ["Garden", "School", "Studio"].map((name) =>
            "cf://localhost/" + name + "/~root"
          ),
        );
      },
      catalog(f) {
        expect(texts(f[last], "p")).toEqual([
          "Group Garden",
          "Group School",
          "Group Studio",
        ]);
      },
    },
  };
}

function directRoom(): Scenario {
  const { steps, after } = script();
  const joined = after(click("Join participants"));
  const first = after(enter("Personal", 0, 0, "cf-textarea"), click("Send"));
  const ready = after({ event: "profile", actor: 1, tag: "", text: "Bea" });
  const member = after(click("Join participants", 1));
  const answer = after(
    enter("Private reply", 0, 1, "cf-textarea"),
    click("Send", 1),
    reload(),
  );
  const s = conversation(steps, [], {
    creator(f) {
      expect(texts(f[joined], "p", 1).some((t) => t.startsWith("● Ada"))).toBe(
        true,
      );
    },
    sender(f) {
      for (const label of ["Edit", "Delete", "Obliterate"]) {
        expect(buttons(f[first])).toContain(label);
        expect(buttons(f[first], 1)).not.toContain(label);
      }
    },
    join(f) {
      expect(buttons(f[ready], 1)).toContain("Join participants");
      expect(buttons(f[member], 1)).not.toContain("Join participants");
      expect(texts(f[member], "p").some((t) => t.startsWith("● Bea"))).toBe(
        true,
      );
    },
    invitedSend(f) {
      for (const actor of [0, 1]) {
        expect(texts(f[answer], "cf-markdown", actor)).toEqual([
          "Personal",
          "Private reply",
        ]);
      }
      expect(buttons(f[answer]).filter((t) => t === "Obliterate")).toHaveLength(
        1,
      );
      expect(buttons(f[answer], 1)).not.toContain("Obliterate");
      expect(buttons(f[answer], 1)).toContain("Edit");
    },
    invite(f) {
      expect(texts(f[answer], "p")).not.toContain("Manage access in Members.");
      expect(texts(f[answer], "p", 1)).not.toContain(
        "Manage access in Members.",
      );
    },
  });
  s.shared.direct = "direct";
  s.seeds!.push({ relation: "/PerSpace", fields: { direct: "direct" } });
  return s;
}

const workloads = new Map([
  ["apps/lunch-poll", [poll]],
  ["apps/topics", [topics]],
  ["system/fabrichat", [
    chat,
    attachmentComposer,
    timeline,
    manager,
    directRoom,
  ]],
  ["system/home", [home]],
]);

/** Evaluates the same authored files and checks the same observations on both routes. */
export async function counterparts(path: string, bin: string) {
  const results = await Promise.allSettled(
    workloads.get(path)!.map((make) => execute(make(), path, bin)),
  );
  const cases = new Map<string, Counterpart>();
  for (const result of results) {
    if (result.status === "rejected") throw result.reason;
    for (const [name, check] of result.value) {
      if (cases.has(name)) throw new Error("Duplicate counterpart " + name);
      cases.set(name, check);
    }
  }
  if (path === "system/home") await profiles(cases);
  return cases;
}

async function execute(s: Scenario, path: string, bin: string) {
  const modules = s.modules ?? Object.fromEntries(
    s.files.map((file) => [file, source("patterns/" + path + "/" + file)]),
  );
  const evaluated = plain(s, modules);
  // The standalone deployment has no Home wish provider. The staged pattern
  // stores issuer-attested records locally, so a missing profile is undefined
  // and a present profile cannot be an unavailable external reference.
  if (s.profile) {
    const poll = s.name === "LunchPoll";
    const file = poll ? "main.tsx" : "rows.tsx";
    modules["test-profile.ts"] = support("test-profile.ts");
    const wish = 'profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;';
    expect(modules[file]).toContain(wish);
    modules[file] = modules[file].replace(wish, "").replace(
      poll ? "interface Poll {" : "interface Chat {",
      poll
        ? "interface Poll extends TestProfiles {"
        : "interface Chat extends TestProfiles {",
    );
    for (
      const f
        of (poll ? ["main.tsx"] : ["main.tsx", "profile-view.ts", "rows.tsx"])
    ) {
      modules[f] =
        'import {setTestProfile, type TestProfiles, type TestView} from "./test-profile.ts";\n' +
        modules[f].replaceAll("InstanceRef<ProfileView>", "TestView").replace(
          " || isUnavailable(profile.profile)",
          "",
        );
    }
    const tag = poll ? "<section>" : "<h4>Conversations</h4>";
    const control = poll
      ? '<cf-textarea id="test-profile" oncf-submit={setTestProfile(state)} />'
      : '<cf-input id="test-profile" oncf-submit={setTestProfile(s)} />';
    expect(modules["main.tsx"]).toContain(tag);
    modules["main.tsx"] = modules["main.tsx"].replace(tag, tag + control);
    if (!poll) {
      modules["fabrifile.tsx"] = modules["../fabrifile/main.tsx"];
      delete modules["../fabrifile/main.tsx"];
      for (const file of ["main.tsx", "rows.tsx"]) {
        modules[file] = modules[file].replace(
          "../fabrifile/main.tsx",
          "./fabrifile.tsx",
        );
      }
    }
  }
  const profileTag = s.name === "LunchPoll" ? "cf-textarea" : "cf-input";
  const request = {
    entry: s.files[0],
    modules,
    signers: s.signers,
    seeds: s.seeds,
    steps: s.profile
      ? [
        { event: "profile", actor: 0, tag: profileTag, text: s.profile },
        ...s.steps.map((step) =>
          step.event === "profile" ? { ...step, tag: profileTag } : step
        ),
      ]
      : s.steps,
  };

  const lines = await run(bin, [], request);
  if (s.profile) lines.shift();
  const pins = s.name === "FabriChat" ? lines.pop() : undefined;
  const frames: Frame[] = lines.map((line) => JSON.parse(line));
  if (pins) frames[frames.length - 1].pinned = JSON.parse(pins);
  expect(frames).toHaveLength(s.steps.length + 1);
  for (const [i, step] of s.steps.entries()) {
    if (step.event === "reload" || step.event === "profile") continue;
    const actual = frames[i + 1].outcome;
    if (step.refusal) {
      expect(["blocked", "refused"], JSON.stringify(step))
        .toContain(actual);
    } else if (step.refuse_as !== undefined) {
      expect(actual, JSON.stringify(step)).toBe("committed");
    } else {
      expect(["committed", "local"], JSON.stringify(step)).toContain(
        actual,
      );
    }
  }
  expect(frames.some((f) => f.outcome === "committed")).toBe(true);
  const cases = new Map<string, Counterpart>();
  for (const [name, check] of Object.entries(s.checks)) {
    cases.set(name, {
      plain: () => check(evaluated),
      rendered: () => check(frames),
    });
  }
  return cases;
}
