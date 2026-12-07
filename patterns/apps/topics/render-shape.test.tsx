/**
 * What the board and a topic render: that a card carries its topic's text,
 * that the body editor's completion source reaches it populated, and that an
 * entry of that source carries the number the board gave its topic. The
 * completion source is the board's `mentionable`, the rows of its listing
 * query.
 *
 * The three assertions over the board's card and the editor were validated
 * by mutation — remove the step that files a topic and each goes red — so none
 * of them is decoration.
 *
 * WHAT THIS CANNOT CATCH, stated because the gap is not obvious and I walked
 * into it: narrowing `mentionable` to a projection WITHOUT `[NAME]` leaves
 * every assertion here green. `cf-code-editor` declares its entries as
 * `Mentionable`, whose schema carries `required: [NAME]`
 * (`runtime/ui/src/v2/core/mentionable.ts`), but that filtering happens at
 * the COMPONENT's read in the browser. A pattern test sees the cell, not the
 * component's schema-filtered view of it, so the entries still carry their
 * name here however narrowly the pattern declared them. Only a browser test
 * crosses that boundary; `patterns/integration/topic-board-*` is
 * where that guard belongs.
 *
 * Separate from topics.test.tsx so that it keeps compiling while a change to
 * what the board publishes of a topic is in flight, which is when what the
 * board renders needs guarding.
 */
import { action, assert, NAME, pattern, TESTS, UI } from "commonfabric";
import Topics from "./main.tsx";
import Topic from "./topic.tsx";

interface TestVNode {
  type: "vnode";
  name: string;
  // deno-lint-ignore no-explicit-any
  props: Record<string, any>;
  children: unknown[];
}

const isVNode = (node: unknown): node is TestVNode =>
  typeof node === "object" && node !== null &&
  (node as { type?: unknown }).type === "vnode";

function findAllByTag(
  node: unknown,
  tag: string,
  found: TestVNode[] = [],
): TestVNode[] {
  // Resolved BEFORE either test, and before the array check so that a
  // cell-backed list of children is stepped through rather than skipped. A
  // compiled reactive child arrives cell-backed, and asking `isVNode` of the
  // cell rather than its value stops the walk one level above whatever it was
  // looking for. That failure is not silent here — the assertions below treat
  // "no editor found" as false — but a guard that reports a real render as a
  // regression is no more use than one that misses it. `propValue` returns a
  // non-cell unchanged, so this costs nothing on the plain path.
  const resolved = propValue(node);
  if (Array.isArray(resolved)) {
    resolved.forEach((child) => findAllByTag(child, tag, found));
    return found;
  }
  if (!isVNode(resolved)) return found;
  if (resolved.name === tag) found.push(resolved);
  for (const child of resolved.children ?? []) findAllByTag(child, tag, found);
  return found;
}

/** Compiled JSX props can be cell-backed even where the source wrote a plain
 * value, so every prop read goes through this. */
// deno-lint-ignore no-explicit-any
const propValue = (value: any): unknown =>
  value && typeof value.get === "function" ? value.get() : value;

/** Every string anywhere in a rendered subtree, so an assertion can ask what
 * the reader would SEE rather than what the model holds. */
function renderedText(node: unknown, into: string[] = []): string[] {
  // Resolved before the array check, for the reason given on `findAllByTag`.
  const resolved = propValue(node);
  if (Array.isArray(resolved)) {
    resolved.forEach((child) => renderedText(child, into));
    return into;
  }
  if (typeof resolved === "string") {
    into.push(resolved);
    return into;
  }
  if (!isVNode(resolved)) return into;
  for (const child of resolved.children ?? []) renderedText(child, into);
  return into;
}

export default pattern(() => {
  const board = Topics({});

  const action_file_a_topic = action(() => {
    board.addTopic.send({
      title: "Rendered topic",
      body: "the living document",
      agentName: "Fable",
    });
  });

  // Wired the way `addTopic` wires its own children, so the mention universe
  // under test is the board's own.
  const detail = Topic({
    title: "Detail topic",
    mentionable: board.mentionable,
    board: board.board,
  });

  const action_open_the_editor = action(() => {
    detail.startEditBody.send();
  });

  // A comment, then the same comment revised. `editComment` is reached on the
  // instance this file composes.
  const action_comment_on_detail = action(() => {
    detail.addComment.send({ body: "as first written", agentName: "Fable" });
  });
  const action_revise_that_comment = action(() => {
    const comment = detail.comments[0];
    if (comment) {
      detail.editComment.send({
        comment,
        body: "as revised",
        agentName: "Fable",
      });
    }
  });

  // The board's card list renders the rows of the board's card query. If
  // those rows stop carrying a field a card reads, the card goes blank while
  // every assertion over the board's data stays green.
  const assert_card_shows_its_topic = assert(() => {
    const text = renderedText(board[UI]).join(" ");
    return text.includes("Rendered topic") &&
      text.includes("the living document");
  });

  // The break this file exists for: the editor's completion source must reach
  // it non-empty, and each entry must carry the display name the component
  // declares as required.
  const assert_editor_receives_mentionables = assert(() => {
    const editors = findAllByTag(detail[UI], "cf-code-editor");
    if (editors.length !== 1) return false;
    const entries = propValue(editors[0].props["$mentionable"]);
    if (!Array.isArray(entries) || entries.length === 0) return false;
    return entries.every((entry) => {
      const name = propValue((entry as Record<string, unknown>)?.[NAME]);
      return typeof name === "string" && name.length > 0;
    });
  });

  // The board numbers the filed topic `1`, and the entry standing for it in
  // the editor's completion source carries that number, so a `#1` query
  // offers that topic and a mention of it shows the number.
  const assert_editor_entries_carry_the_number = assert(() => {
    const editors = findAllByTag(detail[UI], "cf-code-editor");
    if (editors.length !== 1) return false;
    const entries = propValue(editors[0].props["$mentionable"]);
    if (!Array.isArray(entries) || entries.length !== 1) return false;
    const entry = entries[0] as Record<string, unknown>;
    return board.index?.[0]?.shortName === "1" &&
      propValue(entry?.[NAME]) === "Rendered topic" &&
      propValue(entry?.shortName) === "1";
  });

  // An edit is only honest if a reader can see one happened, and `editedAt`
  // is written by the verb rather than shown by anything that reads it. These
  // two assertions are a pair on purpose: the first says the marker is absent
  // when nothing was revised, so the second cannot pass on a marker that is
  // simply always there.
  // The thread composer is bound to a session draft, so it leaves clearing
  // to the submit's handler: a refused submit keeps the text. Unbound, the
  // field clears itself on every click, whatever the handler does.
  const assert_composer_bound_to_a_draft = assert(() => {
    const composers = findAllByTag(detail[UI], "cf-submit-input");
    if (composers.length !== 1) return false;
    const draft = propValue(composers[0].props["$draft"]) as
      | { value?: unknown; revision?: unknown }
      | undefined;
    return typeof draft?.value === "string" &&
      typeof draft?.revision === "string";
  });

  const assert_no_edited_marker_before = assert(() => {
    const text = renderedText(detail[UI]).join(" ");
    return text.includes("as first written") && !text.includes("edited");
  });
  const assert_edited_marker_after = assert(() => {
    const text = renderedText(detail[UI]).join(" ");
    return text.includes("as revised") && text.includes("edited");
  });

  return {
    [UI]: board[UI],
    [TESTS]: [
      { action: action_file_a_topic },
      { render: board[UI] },
      { assertion: assert_card_shows_its_topic },
      { action: action_open_the_editor },
      { render: detail[UI] },
      { assertion: assert_editor_receives_mentionables },
      { assertion: assert_editor_entries_carry_the_number },
      { assertion: assert_composer_bound_to_a_draft },
      { action: action_comment_on_detail },
      { render: detail[UI] },
      { assertion: assert_no_edited_marker_before },
      { action: action_revise_that_comment },
      { render: detail[UI] },
      { assertion: assert_edited_marker_after },
    ],
  };
});
