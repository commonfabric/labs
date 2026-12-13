/** Shared traces, fixtures and observations for the plain and delivered routes. */

import { expect } from "@std/expect";

import { createPatternProgram } from "../../../pattern-compiler/src/lower/source.ts";
import {
  fixtureView,
  runPlainProbe,
} from "../../../pattern-compiler/test/harness/plain-module.ts";
import type { Counterpart } from "../harness.ts";
import { run } from "./native.ts";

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
};
type View = Record<string, Element[]>;
type Frame = { views: View[]; outcome?: string };
type Scenario = {
  name: string;
  files: string[];
  signers: number[];
  seeds?: unknown[];
  profile?: string;
  shared: State;
  personal: (actor: number) => State;
  steps: Step[];
  verify: (frames: Frame[]) => void;
};

const root = new URL("../../../../", import.meta.url);
const source = (path: string) => Deno.readTextFileSync(new URL(path, root));
function collection() {
  const rows: unknown[] = [];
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
    if (!perUser.has(user)) perUser.set(user, { shown: 50 });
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
  runPlainProbe(program, entry, {
    name: s.name,
    inputs: () => ({ args: [], eventContext: context }),
    observe(exports) {
      const pattern = exports[s.name];
      if (typeof pattern !== "function") {
        throw new Error("Missing pattern " + s.name);
      }
      const render = (i: number) => {
        context.viewer = context.issuer = s.signers[i];
        return pattern(states[i], context);
      };
      const frame = (): Frame => ({
        views: states.map((_, i) => project(fixtureView(render(i)))),
      });
      const frames = [frame()];
      for (const step of s.steps) {
        context.time++;
        const actor = step.actor;
        if (step.event === "profile") {
          locals[actor].profile = {
            principal: s.signers[actor],
            name: step.text,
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
        if (step.refusal) expect(action).toThrow(step.refusal);
        else action();
        frames.push(frame());
      }
      s.verify(frames);
    },
  });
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

function poll(): Scenario {
  const profiles = [1, 2].map((principal) => ({
    principal,
    name: "Participant " + principal,
  }));
  return {
    name: "LunchPoll",
    files: ["main.tsx"],
    signers: [1, 2],
    seeds: JSON.parse(source("runtime/row-client/demo/lunch-poll.json")).rows,
    shared: {
      people: collection(),
      options: collection(),
      votes: collection(),
      visits: collection(),
      question: "Where should we eat?",
      host: undefined,
    },
    personal: (actor) => ({
      profile: profiles[actor - 1],
      optionDraft: "",
      confirmReset: false,
      removeTarget: undefined,
    }),
    steps: [
      click("Join poll"),
      enter("  ", 0, 0, "cf-input", "cf-submit"),
      { ...enter(" Tea ", 0, 0, "cf-input", "cf-submit"), refuse_as: 1 },
      { ...click("green"), refuse_as: 1 },
      click("Join poll", 1),
      click("yellow", 1),
      { ...enter("Soup", 0, 0, "cf-input", "cf-submit"), refuse_as: 1 },
      click("red", 1, 1),
      click("Clear vote", 1, 0),
      click("green", 0, 0),
      click("Reset votes"),
      click("Confirm reset"),
      click("Claim host", 1),
    ],
    verify(f) {
      expect(buttons(f[13], 1)).toContain("Reset votes");
      expect(buttons(f[13])).not.toContain("Reset votes");
      expect(texts(f[2], "h2")).toEqual([]);
      expect(buttons(f[3], 1)).toEqual(["Join poll"]);
      expect(texts(f[3], "h2", 1)).toEqual(["Tea"]);
      expect(texts(f[4], "li", 1)).toHaveLength(2);
      expect(texts(f[4], "li", 1)).toContain("Tea: 1 green, 0 yellow, 0 red");
      expect(buttons(f[5], 1)).not.toContain("Reset votes");
      expect(values(f[5], "cf-input", 1)).toEqual([]);
      for (const who of [0, 1]) {
        expect(texts(f[8], "li", who)).toContain(
          "Tea: 1 green, 1 yellow, 0 red",
        );
        expect(texts(f[8], "li", who)).toContain(
          "Soup: 0 green, 0 yellow, 1 red",
        );
        expect(texts(f[9], "li", who)).toContain(
          "Tea: 1 green, 0 yellow, 0 red",
        );
        expect(texts(f[10], "li", who)).toContain(
          "Tea: 0 green, 0 yellow, 0 red",
        );
        expect(texts(f[12], "li", who)).toContain(
          "Soup: 0 green, 0 yellow, 0 red",
        );
        expect(texts(f[12], "p", who)).toEqual([]);
      }
    },
  };
}

function home(): Scenario {
  return {
    name: "Home",
    files: ["main.tsx", "model.ts", "cards.tsx"],
    signers: [1, 2],
    seeds: [{
      relation: "/PerSpace",
      subject: 1,
      fields: { owner: { context: "principal" } },
    }, { relation: "directory", fields: { label: "Private" } }],
    shared: {
      owner: 1,
      directory: [{ label: "Private" }],
      profiles: [],
      journal: [],
      runs: [],
      spaces: [],
      shared: [],
      refusals: [],
      pieces: [],
      favorites: [],
      defaultProfile: "",
    },
    personal: () => ({
      query: "",
      thought: "",
      profileName: "",
      tab: "spaces",
      spaceLabel: "",
      selected: "",
      title: "",
      defaultAppUrl: "",
    }),
    steps: [
      click("Self"),
      enter("Quiet morning"),
      { ...click("Add entry"), refuse_as: 1 },
      enter(""),
      click("Add entry"),
      click("Profile"),
      enter(" Ada "),
      click("Create profile"),
      enter("Bea"),
      click("Create profile"),
      { actor: 0, tag: "", event: "reload" },
      click("Profile"),
      click("Set default"),
      enter("Cam"),
      click("Create profile"),
      { actor: 0, tag: "", event: "reload" },
      click("Profile"),
    ],
    verify(f) {
      for (const frame of f) {
        expect(texts(frame, "p", 1)).toEqual(["Home unavailable"]);
        expect(buttons(frame, 1)).toEqual([]);
        expect(texts(frame, "strong", 1)).toEqual([]);
      }
      expect(texts(f[3], "p")).toEqual(["Quiet morning"]);
      expect(values(f[4])).toEqual([""]);
      expect(texts(f[5], "p")).toEqual(["Quiet morning"]);
      expect(texts(f[8], "strong")).toContain("Ada");
      for (const name of ["Ada", "Bea"]) {
        expect(texts(f[12], "strong"))
          .toContain(name);
      }
      expect(values(f[12])).toEqual([""]);
      expect(texts(f[17], "strong").toSorted()).toEqual(
        [...texts(f[12], "strong"), "Cam"].sort(),
      );
      expect(texts(f[17], "div").some((t) => t.endsWith("BeaDefault"))).toBe(
        true,
      );
      expect(texts(f[12], "div").some((t) => t.endsWith("AdaDefault"))).toBe(
        true,
      );
      expect(texts(f[13], "div").some((t) => t.endsWith("BeaDefault"))).toBe(
        true,
      );
    },
  };
}

function chat(): Scenario {
  const message = (v: string, actor = 0) => enter(v, 0, actor, "cf-textarea");
  return {
    name: "FabriChat",
    files: ["main.tsx", "rows.tsx", "pieces.tsx"],
    signers: [1, 2],
    profile: source("base/pattern-language/fidelity/profile/main.tsx"),
    shared: {
      members: [],
      messages: [],
      cards: [],
      attachments: [],
      rooms: [],
      offers: [],
      bodies: [],
      reactions: collection(),
    },
    personal: (actor) => ({
      profile: actor === 1 ? { principal: 1, name: "Ada" } : undefined,
      current: "studio",
      count: 30,
      strip: false,
      draft: "",
      replyDraft: "",
      pending: undefined,
      editing: undefined,
      quote: undefined,
      picked: undefined,
      thread: undefined,
    }),
    steps: [
      message("unavailable", 1),
      {
        ...enter("", 0, 1, "cf-textarea", "cf-submit"),
        refusal: "Set a profile first",
      },
      message("  "),
      { ...click("Send"), refusal: "Empty message" },
      message("Hello"),
      enter("", 0, 0, "cf-textarea", "cf-submit"),
      { ...click("Edit"), refuse_as: 1 },
      message("Updated"),
      click("Save"),
      click("👍 0"),
      click("👍 1 ✓"),
      click("Clear", 1),
      message("main draft"),
      click("0 replies"),
      enter("Reply", 1, 0, "cf-textarea"),
      enter("", 1, 0, "cf-textarea", "cf-submit"),
      click("Close thread"),
      { event: "profile", actor: 1, tag: "", text: "Bea" },
      message("Second author", 1),
      enter("", 0, 1, "cf-textarea", "cf-submit"),
      click("👍 0", 1, 0),
    ],
    verify(f) {
      expect(texts(f[0], "p", 1)).toContain(
        "Set a display name in your home profile to send messages.",
      );
      expect(values(f[2], "cf-textarea", 1)).toEqual(["unavailable"]);
      expect(values(f[4], "cf-textarea")).toEqual(["  "]);
      expect(texts(f[4], "article")).toEqual([]);
      expect(values(f[6], "cf-textarea")).toEqual([""]);
      expect(values(f[6], "cf-textarea", 1)).toEqual(["unavailable"]);
      expect(buttons(f[6])).toContain("Edit");
      expect(buttons(f[6], 1)).not.toContain("Edit");
      expect(buttons(f[6], 1)).not.toContain("Delete");
      expect(texts(f[6], "article", 1).join("")).toContain("Ada");
      expect(texts(f[9], "article", 1).join("")).toContain("(edited)");
      expect(texts(f[6], "cf-markdown", 1)).toEqual(["Hello"]);
      expect(texts(f[9], "cf-markdown", 1)).toEqual(["Updated"]);
      expect(buttons(f[10], 1)).toContain("👍 1");
      expect(buttons(f[11], 1)).toContain("👍 0");
      expect(values(f[12], "cf-textarea", 1)).toEqual([""]);
      expect(values(f[16], "cf-textarea")).toEqual(["main draft", ""]);
      expect(buttons(f[17])).toContain("1 reply");
      expect(values(f[20], "cf-textarea", 1)).toEqual([""]);
      expect(texts(f[20], "article").join("")).toContain("Bea");
      expect(values(f[20], "cf-textarea")).toEqual(["main draft"]);
      expect(buttons(f[21])).toContain("👍 1");
      expect(texts(f[21], "cf-markdown"))
        .toContain("Second author");
    },
  };
}

function topics(): Scenario {
  const steps: Step[] = [
    { ...click("File Topic"), refusal: "A topic needs a title" },
    enter("   ", 1),
    enter("Alpha", 2),
    { ...click("File Topic"), refusal: "Enter a display name" },
    enter("Ada", 1),
    enter("garden", 3),
    click("File Topic"),
    enter("Beta", 2),
    enter("", 3),
    click("File Topic"),
    click("#1 Alpha · 0 comments"),
    enter("Only Alpha", 4),
    click("Post Comment"),
    click("#2 Beta · 0 comments"),
    click("Words"),
    enter("  GaRD  "),
    enter(""),
    click("Activity"),
  ];
  for (let i = 3; i <= 51; i++) {
    steps.push(enter("Card " + i, 2), click("File Topic"));
  }
  steps.push(
    click("Show More (+50)"),
    { actor: 0, tag: "", event: "reload" },
    click("Show Fewer (-50)"),
  );
  return {
    name: "Topics",
    files: ["ui.tsx"],
    signers: [1, 2, 1],
    shared: {
      topics: [],
      comments: [],
      links: [],
      mentions: [],
      lastNumber: 0,
      filedCount: 0,
    },
    personal: () => ({
      selectedNumber: 0,
      title: "",
      body: "",
      commentDraft: "",
      authorName: "Guest",
      query: "",
      needle: "",
      mode: "activity",
    }),
    steps,
    verify(f) {
      expect(texts(f[4], "strong")).toContain("0 filed");
      expect(values(f[6], "cf-input", 1)).toEqual(["", "Guest", "", ""]);
      expect(buttons(f[10], 1)).toContain("#1 Alpha · 0 comments");
      expect(texts(f[13], "p")).toContain("Only Alpha");
      expect(texts(f[14], "p")).not.toContain("Only Alpha");
      expect(values(f[14])[4]).toBe("");
      expect(buttons(f[16])).toContain("#1 Alpha · 1 comments");
      expect(buttons(f[16])).not.toContain("#2 Beta · 0 comments");
      expect(buttons(f[17])).toContain("#2 Beta · 0 comments");
      const cards = (frame: Frame, actor = 0) =>
        buttons(frame, actor).filter((t) => t.startsWith("#"));
      const [full, more, reopened, fewer] = f.slice(-4);
      expect(cards(reopened)).toEqual(cards(more));
      expect(cards(full)).toHaveLength(50);
      // Server timestamps can tie within a burst. Check identities across the
      // window boundary without imposing a different secondary sort key.
      expect(cards(more).slice(0, 50)).toEqual(cards(full));
      expect(cards(more).toSorted()).toEqual(
        [
          "#1 Alpha · 1 comments",
          "#2 Beta · 0 comments",
          ...Array.from(
            { length: 49 },
            (_, i) => "#" + (i + 3) + " Card " + (i + 3) + " · 0 comments",
          ),
        ].sort(),
      );
      expect(cards(more)).toHaveLength(51);
      expect(cards(more, 1)).toHaveLength(50);
      expect(cards(more, 2)).toHaveLength(51);
      expect(cards(fewer, 2)).toHaveLength(50);
      expect(values(f[6], "cf-input", 2)).toEqual(["", "Guest", "", ""]);
      expect(cards(fewer)).toEqual(cards(full));
    },
  };
}

/** The four installed UI entries and their observable acceptance scenarios. */
const workloads = new Map([
  ["apps/lunch-poll", poll],
  ["apps/topics", topics],
  ["system/fabrichat", chat],
  ["system/home", home],
]);

/** Evaluates the same authored files and checks the same observations on both routes. */
export function counterpart(path: string, bin: string): Counterpart {
  const s = workloads.get(path)!();
  const modules = Object.fromEntries(
    s.files.map((file) => [file, source("patterns-row/" + path + "/" + file)]),
  );
  return {
    plain: () => plain(s, modules),
    async rendered() {
      const lines = await run(bin, [], {
        entry: s.files[0],
        modules,
        signers: s.signers,
        profile: s.profile,
        seeds: s.seeds,
        steps: s.steps,
      });
      const frames: Frame[] = lines.map((line) => JSON.parse(line));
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
      s.verify(frames);
    },
  };
}
