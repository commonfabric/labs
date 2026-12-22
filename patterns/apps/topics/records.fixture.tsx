// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Exposes the board's stored rows so a test can pass one to a handler. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import {
  type Board,
  citeTopic,
  comment,
  file,
  link,
  mention,
  retractComment,
  retractLink,
  revise,
  unmention,
} from "./board.ts";

/** Binds the handlers that take a topic, comment or link row. */
export const Records = pattern((s: PatternState<Board>) => ({
  topics: s.topics,
  comments: s.comments,
  links: s.links,
  mentions: s.mentions,
  edges: s.mentions.map((row) => ({
    source: row.source.number,
    target: row.target.number,
    title: row.target.title,
  })),
  revision: s.revision ?? 0,
  file: file(s),
  comment: comment(s),
  link: link(s),
  mention: mention(s),
  cite: citeTopic(s),
  retractComment: retractComment(s),
  retractLink: retractLink(s),
  update: revise(s),
  unmention: unmention(s),
  [UI]: <div />,
}));
