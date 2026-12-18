/** Exercises the projections and gestures of Orbital Salvage Yard. */

import { test } from "@commonfabric/pattern-language/test";

import App from "./main.tsx";

/** Two editors share a scene while each controls their own view. */
export const scene =
  test("Orbital Salvage Yard synchronizes edits across principals", (t) => {
    const a = t.owner("Ada");
    const b = t.writer("Ben");
    const r = t.reader("Reader");
    const p = App({});
    return [
      a.sends(p.start, undefined),
      b.sends(p.start, undefined),
      r.sends(p.start, undefined).refused("policy"),
      a.sees(p.modules, (rows) => rows.length === 4),
      a.sends(
        p.transform,
        ({ read }) => ({
          part: read(p.modules)[0],
          x: 4,
          y: 2,
          z: 3,
          turns: 0,
          rotate: false,
        }),
      ),
      b.sees(p.modules, (rows) => rows[0].x === 4),
      b.sends(p.bookmark, { moduleId: "module-junction-nine", enabled: true }),
      a.sees(p.bookmarks, []),
      b.sees(p.bookmarks, [{ moduleId: "module-junction-nine" }]),

      b.sends(
        p.snap,
        ({ read }) => ({
          part: read(p.modules)[1],
          claim: "bad",
          connector: "east-lock",
          target: "module-junction-nine",
          lock: "east-lock",
          turns: 0,
        }),
      ).refused("handler"),
      b.sends(
        p.snap,
        ({ read }) => ({
          part: read(p.modules)[1],
          claim: "bad",
          connector: "port-lock",
          target: "module-junction-nine",
          lock: "base-lock",
          turns: 0,
        }),
      ).refused("handler"),
      b.sends(
        p.snap,
        ({ read }) => ({
          part: read(p.modules)[1],
          claim: "join",
          connector: "port-lock",
          target: "module-junction-nine",
          lock: "east-lock",
          turns: 0,
        }),
      ),
      a.sees(p.modules, (rows) => rows[1].claim === "join"),
      a.sends(
        p.transform,
        ({ read }) => ({
          part: read(p.modules)[1],
          x: 6,
          y: 1,
          z: 2,
          turns: 1,
          rotate: true,
        }),
      ),
      b.sees(p.modules, (rows) => rows[1].claim === "" && rows[1].turns === 1),
      a.sends(p.add, {
        newId: "relay",
        label: "Relay",
        kind: "relay",
        x: 1,
        y: 1,
        z: 2,
        turns: 0,
        red: 0.2,
        green: 0.5,
        blue: 0.6,
        claim: "",
        target: "",
        connector: "",
        lock: "",
      }),
      r.sees(p.modules, (rows) => rows.length === 5),
      a.sends(p.setTool, { tool: "inspect" }),
      b.sees(p.tool, "move"),
      a.sends(p.setAccent, { accent: "#aabbcc" }),
      b.sees(p.accent, "#f4b860"),
    ];
  });

/** Every path that places a module uses whole quarter turns. */
export const placement =
  test("rejects blank module IDs and fractional rotations", (t) => {
    const a = t.owner("Ada");
    const p = App({});
    return [
      a.sends(p.start, undefined),
      a.sends(p.add, {
        newId: "",
        label: "Relay",
        kind: "relay",
        x: 1,
        y: 1,
        z: 2,
        turns: 0,
        red: 0.2,
        green: 0.5,
        blue: 0.6,
        claim: "",
        target: "",
        connector: "",
        lock: "",
      }).refused("handler"),
      a.sends(p.add, {
        newId: "relay",
        label: "Relay",
        kind: "relay",
        x: 1,
        y: 1,
        z: 2,
        turns: 0.5,
        red: 0.2,
        green: 0.5,
        blue: 0.6,
        claim: "",
        target: "",
        connector: "",
        lock: "",
      }).refused("handler"),
      a.sends(p.bookmark, { moduleId: " ", enabled: true }).refused("handler"),
      a.sends(p.transform, ({ read }) => ({
        part: read(p.modules)[1],
        x: 5,
        y: 1.2,
        z: 0,
        turns: -0.5,
        rotate: true,
      })).refused("handler"),
      a.sends(p.snap, ({ read }) => ({
        part: read(p.modules)[1],
        claim: "join",
        connector: "port-lock",
        target: "module-junction-nine",
        lock: "east-lock",
        turns: 1.5,
      })).refused("handler"),
      a.sees(
        p.modules,
        (rows) =>
          rows.length === 4 && rows[1].turns === 0 && rows[1].claim === "",
      ),
      a.sees(p.bookmarks, []),
    ];
  });
