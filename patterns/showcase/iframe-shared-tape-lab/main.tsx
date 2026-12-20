/** Shared Tape Lab stores shared edits separately from viewer settings. */

import {
  type Default,
  guest,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type PerUser,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import type { Annotation, Assessment, Contract } from "./contract.ts";

/** Shared rows and scoped preferences projected into the frame. */
interface State {
  annotations: PerSpace<Default<Annotation[], []>>;
  assessments: PerSpace<Default<Assessment[], []>>;
  selected: PerUser<Default<string, "">>;
  lastAssessment: PerUser<Default<string, "">>;
  started: PerSpace<Default<boolean, false>>;
}

const Frame = guest<Contract>({
  document: "./guest.html",
  script: "./guest.js",
  grants: ["autoplay"],
});

const start = handler<void, State>((_, s) => {
  if (s.started) return;
  for (
    const row of [{
      id: "seed-frog-cluster",
      startSeconds: 3.2,
      endSeconds: 5.8,
      label: "Frog cluster",
      note: "Three short calls above the low water tone.",
      initialConfidence: 0.82,
    }, {
      id: "seed-wing-rustle",
      startSeconds: 10.4,
      endSeconds: 12.1,
      label: "Wing rustle",
      note: "A dry flutter crosses the right side of the sound field.",
      initialConfidence: 0.64,
    }]
  ) s.annotations.push(row);
  s.started = true;
});

const annotate = handler<
  {
    newId: string;
    startSeconds: number;
    endSeconds: number;
    label: string;
    note: string;
    initialConfidence: number;
  },
  State
>((e, s, { issuer }) => {
  if (
    e.startSeconds < 0 || e.endSeconds > 18 || e.endSeconds <= e.startSeconds ||
    e.initialConfidence < 0 || e.initialConfidence > 1 ||
    e.label.trim() === "" || e.note.trim() === "" || s.annotations.some((a) =>
      a.id === e.newId
    )
  ) throw new Error("Invalid annotation.");
  s.annotations.push({
    id: e.newId,
    startSeconds: e.startSeconds,
    endSeconds: e.endSeconds,
    label: e.label,
    note: e.note,
    initialConfidence: e.initialConfidence,
    author: issuer,
  });
  s.selected = e.newId;
});

const edit = handler<
  {
    annotation: Annotation;
    rangeChanged: boolean;
    startSeconds: number;
    endSeconds: number;
    label: string;
    note: string;
  },
  State
>((e, s) => {
  const row = s.annotations.find((a) => a === e.annotation);
  if (row === undefined) throw new Error("Missing annotation.");
  if (e.rangeChanged) {
    if (
      e.startSeconds < 0 || e.endSeconds > 18 || e.endSeconds <= e.startSeconds
    ) throw new Error("Invalid range.");
    row.startSeconds = e.startSeconds;
    row.endSeconds = e.endSeconds;
  }
  if (e.label !== "") row.label = e.label;
  if (e.note !== "") row.note = e.note;
  s.selected = row.id;
});

const select = handler<{ annotation: Annotation }, State>((e, s) => {
  if (s.annotations.includes(e.annotation)) s.selected = e.annotation.id;
});

const assess = handler<
  { annotation: Annotation; id: string; confidence: number },
  State
>((e, s, { issuer }) => {
  if (
    !s.annotations.includes(e.annotation) || e.confidence < 0 ||
    e.confidence > 1
  ) throw new Error("Invalid reading.");
  s.assessments.push({
    id: e.id,
    annotationId: e.annotation.id,
    reviewer: issuer,
    confidence: e.confidence,
  });
  s.lastAssessment = e.id;
});

/** Binds the same actions for browser and native clients. */
export default pattern((s: PatternState<State>) => ({
  annotations: s.annotations,
  assessments: s.assessments,
  selected: s.selected,
  lastAssessment: s.lastAssessment,
  started: s.started,
  start: start(s),
  annotate: annotate(s),
  edit: edit(s),
  select: select(s),
  assess: assess(s),
  [TITLE]: "Shared Tape Lab",
  [UI]: (
    <Frame
      self
      annotations={s.annotations}
      assessments={s.assessments}
      selected={s.selected}
      lastAssessment={s.lastAssessment}
      started={s.started}
      onStart={start(s)}
      onAnnotate={annotate(s)}
      onEdit={edit(s)}
      onSelect={select(s)}
      onAssess={assess(s)}
    />
  ),
}));
