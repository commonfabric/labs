/** A discussion board with durable filings and replies in creation order. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
} from "@commonfabric/pattern-language";

interface Filing {
  author: string;
  body: string;
  continuation: string[];
  title: string;
}

interface Topic extends Filing {
  issuer: Principal;
  number: number;
}

interface Reply {
  author: string;
  continuation: string[];
  removed: boolean;
  text: string;
  topic: Topic;
}

interface Comment extends Reply {
  issuer: Principal;
}

interface Board {
  topics: Default<Topic[], []>;
  comments: Default<Comment[], []>;
}

const file = handler<{ rows: Filing[] }, Board>(({ rows }, s, { issuer }) => {
  let number = s.topics.length;
  for (const row of rows) {
    if (row.title.trim() === "" || row.author.trim() === "") {
      throw new Error("Enter a title and author.");
    }
    number += 1;
    s.topics.push({
      author: row.author,
      body: row.body,
      continuation: row.continuation,
      title: row.title,
      issuer,
      number,
    });
  }
});
const comment = handler<{ rows: Reply[] }, Board>(({ rows }, s, { issuer }) => {
  for (const row of rows) {
    if (
      row.removed || row.topic.number < 1 ||
      row.author.trim() === "" || row.text.trim() === ""
    ) throw new Error("Expected a live reply.");
    s.comments.push({
      author: row.author,
      continuation: row.continuation,
      text: row.text,
      topic: row.topic,
      removed: false,
      issuer,
    });
  }
});

/** Exposes both collections with their authenticated issuers. */
export const Topics = pattern((s: PatternState<Board>) => ({
  topics: s.topics.map((row) => ({
    author: row.author,
    body: row.body,
    continuation: row.continuation,
    issuer: row.issuer,
    number: row.number,
    title: row.title,
  })),
  comments: s.comments.map((row) => ({
    author: row.author,
    continuation: row.continuation,
    issuer: row.issuer,
    text: row.text,
    topic: row.topic,
  })),
  file: file(s),
  comment: comment(s),
}));
