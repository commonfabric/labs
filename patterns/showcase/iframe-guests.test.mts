/**
 * Loads each shipped script in a sandboxed Chrome frame. A fixture parent
 * supplies the initial projection and records the SDK's outgoing verb call.
 */

import { expect } from "@std/expect";
// deno-lint-ignore no-external-import -- same browser driver as the row client
import { chromium, type FrameLocator } from "npm:playwright-core@1.56.1";

import { describe, it } from "@commonfabric/test-support/test";

import { DEFAULT_STATE as machine } from "./iframe-impossible-machine/model-types.mts";
import { DEFAULT_STATE as yard } from "./iframe-orbital-salvage-yard/model-types.mts";
import { DEFAULT_STATE as tape } from "./iframe-shared-tape-lab/model-types.mts";

/** Sends a single snapshot and returns the first action from the frame. */
async function exercise(
  name: string,
  inputs: Record<string, unknown>,
  rows: Record<string, object[]>,
  verb: string,
  interact: (frame: FrameLocator) => Promise<void>,
  documentName = "guest.html",
) {
  const dir = new URL("./iframe-" + name + "/", import.meta.url);
  const html = await Deno.readTextFile(new URL(documentName, dir));
  const script = await Deno.readTextFile(new URL("guest.js", dir));
  const srcdoc = html + "<script>" +
    script.replace(/<\/script/gi, "<\\/script") + "</script>";
  const collections = Object.fromEntries(
    Object.entries(rows).map(([field, entries]) => [field, {
      rows: entries.map((fields, i) => ({ id: "row-" + i, fields })),
      more: false,
    }]),
  );
  const browser = await chromium.launch({
    channel: "chrome",
    headless: true,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const page = await browser.newPage({
      viewport: { width: 1350, height: 930 },
    });
    // Give the parent a site before Chrome creates an opaque child frame.
    await page.route(
      "https://showcase.test/",
      (route) =>
        route.fulfill({
          contentType: "text/html",
          body: "<!doctype html><body>",
        }),
    );
    await page.goto("https://showcase.test/");
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.evaluate(({ srcdoc, inputs, collections, verb }) => {
      const frame = document.createElement("iframe");
      frame.setAttribute("sandbox", "allow-scripts");
      frame.allow = "autoplay *";
      frame.width = "1200";
      frame.height = "800";
      frame.onload = () => {
        const { port1, port2 } = new MessageChannel();
        port1.onmessage = ({ data }) => {
          if (data.kind === "hello") {
            port1.postMessage({
              kind: "init",
              version: 1,
              inputs: { started: true, ...inputs },
              collections,
              rows: {},
              unavailable: {},
              self: { id: "me", displayName: "Ada" },
              theme: {},
              presence: { jam: [] },
              assets: [],
              verbs: [verb],
              bounds: { window: 100 },
            });
          }
          if (data.kind === "call") {
            const result = document.createElement("output");
            result.textContent = JSON.stringify({
              name: data.name,
              args: data.args,
            });
            document.body.append(result);
            port1.postMessage({
              kind: "outcome",
              call: data.call,
              outcome: { kind: "committed" },
            });
          }
        };
        frame.contentWindow!.postMessage({ kind: "guest-port" }, "*", [port2]);
      };
      frame.srcdoc = srcdoc;
      document.body.append(frame);
    }, { srcdoc, inputs, collections, verb });
    await interact(page.frameLocator("iframe"));
    const call = JSON.parse(await page.locator("output").first().innerText());
    expect(errors).toEqual([]);
    expect(call.name).toBe(verb);
    return call.args;
  } finally {
    await browser.close();
  }
}

describe("compiled showcase guests", () => {
  const nodes = machine.nodes.map((
    { id, kind, label, position, parameters },
  ) => ({ id, kind, label, ...position, ...parameters }));

  it("advances the current fire turn", async () => {
    const args = await exercise(
      "firebreak-commons",
      { tool: "water", color: "amber", name: "Crew" },
      { actions: [] },
      "act",
      (f) => f.locator("#advance").click(),
    );
    expect(args.type).toBe("advance-turn");
    expect(args.turn).toBe(1);
  });
  it("advances the React simulation by one tick", async () => {
    const args = await exercise(
      "impossible-machine",
      { tick: 3, signals: true, selected: "" },
      { nodes, edges: machine.edges },
      "step",
      (f) => f.getByRole("button", { name: "Next simulation tick" }).click(),
    );
    expect(args).toEqual({ tick: 4 });
  });
  it("removes a conflicting wire by its original row handle", async () => {
    const args = await exercise(
      "impossible-machine",
      { tick: 3, signals: true, selected: "" },
      {
        nodes,
        edges: [machine.edges[0]!, {
          id: "alias",
          source: "gate-paradox",
          target: "sensor-moonlight",
        }],
      },
      "disconnect",
      (f) => f.locator("[data-remove-wire]").click(),
    );
    expect(args.wire).toBe("row-1");
  });
  it("rotates the selected module by handle", async () => {
    const modules = yard.modules.map(
      ({ id, kind, label, color, transform }) => {
        const [red, green, blue] = color;
        const [x, y, z] = transform.position;
        return {
          id,
          kind,
          label,
          red,
          green,
          blue,
          x,
          y,
          z,
          turns: 0,
          claim: "",
          target: "",
          connector: "",
          lock: "",
        };
      },
    );
    const args = await exercise(
      "orbital-salvage-yard",
      { tool: "move", accent: "#f4b860" },
      { modules, bookmarks: [] },
      "transform",
      async (f) => {
        await f.locator("[data-module-id]").first().click();
        await f.locator("#rotate-right").click();
      },
    );
    expect(args.part).toBe("row-0");
    expect(args.turns).toBe(1);
  });
  it("edits the shared tempo using the keyboard", async () => {
    const args = await exercise(
      "ring-loops",
      { tempoBpm: 96, color: "", volume: 0.7 },
      { notes: [], muted: [] },
      "setTempo",
      (f) => f.getByTestId("tempo").press("ArrowRight"),
    );
    expect(args).toEqual({ bpm: 97 });
  });
  it("selects a tape cue by handle after audio initialization", async () => {
    const annotations = tape.annotations.map((
      { range, id, label, note, initialConfidence },
    ) => ({ id, label, note, initialConfidence, ...range }));
    const args = await exercise(
      "shared-tape-lab",
      { selected: "", lastAssessment: "" },
      { annotations, assessments: [] },
      "select",
      (f) =>
        f.locator(".annotation-card .card-top button").first().press("Enter"),
    );
    expect(args).toEqual({ annotation: "row-0" });
  });
  it("changes the band in the current tab", async () => {
    const args = await exercise(
      "signal-atlas",
      { cursor: 72, band: "all" },
      { observations: [], routes: [] },
      "setBand",
      async (f) => {
        await f.locator("#band").selectOption("pulse");
      },
    );
    expect(args).toEqual({ value: "pulse" });
  });
  it("shows private entries and bookmarks the selected observation", async () => {
    const args = await exercise(
      "signal-atlas",
      { selected: "north" },
      {
        observations: [{ id: "north", label: "North" }],
        bookmarks: [{ observation_id: "north", note: "First reading" }],
        hypotheses: [{ title: "Echo", narrative: "Second pulse" }],
      },
      "bookmark",
      async (f) => {
        await f.locator("#bookmarks").getByText("First reading").waitFor();
        await f.locator("#hypotheses").getByText("Second pulse").waitFor();
        await f.locator("#bookmark-note").fill("Later reading");
        await f.locator("#add-bookmark").click();
      },
      "fieldbook.html",
    );
    expect(args.observationId).toBe("north");
    expect(args.note).toBe("Later reading");
  });
});
