/** Exercises the projections and gestures of Shared Tape Lab. */

import { test } from "@commonfabric/pattern-language/test";

import App from "./main.tsx";

/** Two editors share a scene while each controls their own view. */
export const scene =
  test("Shared Tape Lab synchronizes edits across principals", (t) => {
    const a = t.owner("Ada");
    const b = t.writer("Ben");
    const r = t.reader("Reader");
    const p = App({});
    return [
      a.sends(p.start, undefined),
      b.sends(p.start, undefined),
      r.sends(p.start, undefined).refused("policy"),
      a.sends(
        p.edit,
        ({ read }) => ({
          annotation: read(p.annotations)[0],
          rangeChanged: false,
          startSeconds: 0,
          endSeconds: 0,
          label: "Calls",
          note: "",
        }),
      ),
      b.sees(p.annotations, [{ label: "Calls", startSeconds: 3.2 }, {
        label: "Wing rustle",
      }]),
      b.sees(p.selected, ""),
      b.sends(
        p.assess,
        ({ read }) => ({
          annotation: read(p.annotations)[0],
          id: "one",
          confidence: 0.4,
        }),
      ),
      a.sees(p.assessments, [{ confidence: 0.4 }]),
      a.sees(p.lastAssessment, ""),

      b.sends(p.annotate, {
        newId: "dusk",
        label: "Bird",
        note: "A chirp",
        startSeconds: 1,
        endSeconds: 2,
        initialConfidence: 0.6,
      }),
      r.sees(p.annotations, (rows) => rows.length === 3),
      b.sees(p.selected, "dusk"),
      a.sends(p.select, ({ read }) => ({ annotation: read(p.annotations)[1] })),
      b.sees(p.selected, "dusk"),
      a.sees(p.selected, "seed-wing-rustle"),
      a.sends(p.annotate, {
        newId: "invalid",
        label: "Bird",
        note: "A chirp",
        startSeconds: 2,
        endSeconds: 1,
        initialConfidence: 0.6,
      }).refused("handler"),
    ];
  });
