/** Shared projection and the events accepted from the frame. */

import type { Principal } from "@commonfabric/pattern-language";

/** The range changes as a pair, independently of label and text. */

export interface Annotation {
  id: string;
  startSeconds: number;
  endSeconds: number;
  label: string;
  note: string;
  initialConfidence: number;
  author?: Principal;
}

/** Independent readings retained in arrival order. */

export interface Assessment {
  id: string;
  annotationId: string;
  reviewer: Principal;
  confidence: number;
}

/** The frame receives only these inputs and capabilities. */

export interface Contract {
  inputs: {
    annotations: Annotation[];
    assessments: Assessment[];
    selected: string;
    lastAssessment: string;
    started: boolean;
  };
  // deno-lint-ignore ban-types -- the guest asks for identity alone
  self: {};
  verbs: {
    start: void;
    annotate: {
      newId: string;
      startSeconds: number;
      endSeconds: number;
      label: string;
      note: string;
      initialConfidence: number;
    };
    edit: {
      annotation: Annotation;
      rangeChanged: boolean;
      startSeconds: number;
      endSeconds: number;
      label: string;
      note: string;
    };
    select: { annotation: Annotation };
    assess: { annotation: Annotation; id: string; confidence: number };
  };
}
