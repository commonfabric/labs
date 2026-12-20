/**
 * Pattern tests for the Topics board's listing: the rows its `topics`, `index`
 * and `mentionable` publish, and the `number` column a topic is looked up by.
 *
 * The three lists are the rows of one query over the board's collection, one
 * row per topic in number order. A row carries copies of the topic's title,
 * number, times, comment count and author, and the topic itself as a
 * reference under `topic` and `piece`. The copies are the collection's, so
 * they are read here without reading a topic, and they follow the topic when
 * a verb changes it.
 *
 * The numbers themselves are in `naming.test.tsx`.
 */
import {
  action,
  assert,
  type Cell,
  equals,
  NAME,
  pattern,
  TESTS,
} from "commonfabric";
import Topics, { type TopicListing } from "./main.tsx";
import { type TopicOutput } from "./topic.tsx";

/** Whether `value` is a cell, which is what a listing row's `topic` holds. */
const isTopicCell = (value: unknown): value is Cell<TopicOutput> =>
  typeof value === "object" && value !== null && "resolveAsCell" in value;

/**
 * The topic a listing row refers to, as the cell its verbs are sent to, or
 * `undefined` for a row that is not there.
 */
const topicOf = (row?: { topic: unknown }): Cell<TopicOutput> | undefined =>
  isTopicCell(row?.topic) ? row.topic.resolveAsCell() : undefined;

/** The numbers and titles of `rows`, in the order the rows are in. */
const outline = (rows: readonly TopicListing[] | undefined): string =>
  (rows ?? []).map((row) => `${row.shortName}:${row.title}`).join("|");

export default pattern(() => {
  const board = Topics({});

  const assert_board_lists_nothing = assert(() =>
    (board.topics ?? []).length === 0 &&
    (board.index ?? []).length === 0 &&
    (board.mentionable ?? []).length === 0
  );

  //
  // A row's scalars
  //

  // One topic an agent files, with a body. The assertion after it reads the
  // row and nothing else: no step before it reads, renders or calls the
  // topic.
  const action_agent_files_a_topic = action(() => {
    board.addTopic.send({
      title: "  Agent topic  ",
      body: "The living document.",
      agentName: "  Sol  ",
    });
  });
  const assert_row_carries_the_filed_scalars = assert(() =>
    (board.index ?? []).length === 1 &&
    board.index?.[0]?.[NAME] === "Agent topic" &&
    board.index?.[0]?.title === "Agent topic" &&
    board.index?.[0]?.shortName === "1" &&
    (board.index?.[0]?.createdAt ?? 0) > 0 &&
    board.index?.[0]?.commentCount === 0 &&
    board.index?.[0]?.lastActivityAt === board.index?.[0]?.createdAt &&
    board.index?.[0]?.authorKind === "agent" &&
    board.index?.[0]?.authorName === "Sol"
  );
  // A row holds no body, thread, verb or rendered view of its topic.
  const assert_row_carries_no_topic_content = assert(() => {
    const rows = board.index ?? [];
    if (rows.length !== 1) return false;
    const serialized = JSON.stringify(rows);
    return !serialized.includes("The living document.") &&
      !serialized.includes('"body"') &&
      !serialized.includes('"comments"') &&
      !serialized.includes('"addComment"') &&
      !serialized.includes("vnode");
  });

  //
  // The three lists
  //

  const action_file_two_more = action(() => {
    board.addTopic.send({ title: "Second topic", agentName: "Fable" });
    board.addTopic.send({ title: "Third topic", agentName: "Sol" });
  });
  const assert_three_lists_hold_the_same_rows = assert(() =>
    outline(board.topics) === "1:Agent topic|2:Second topic|3:Third topic" &&
    outline(board.index) === outline(board.topics) &&
    (board.mentionable ?? []).map((row) => `${row.shortName}:${row.title}`)
        .join("|") === outline(board.topics) &&
    board.topicCount === 3
  );
  // A mention universe row's `piece` is the topic its row lists, and the
  // topic of no other row. The reference resolves to the topic piece, whose
  // own title is the one the row copies.
  const assert_universe_piece_is_the_topic = assert(() =>
    equals(
      board.mentionable?.[1]?.piece as object,
      topicOf(board.topics?.[1]) as object,
    ) &&
    !equals(
      board.mentionable?.[1]?.piece as object,
      topicOf(board.topics?.[0]) as object,
    ) &&
    topicOf(board.topics?.[1])?.key("title").get() === "Second topic" &&
    board.mentionable?.[1]?.[NAME] === "Second topic"
  );

  // A comment on the first topic, sent to the topic its row refers to. The
  // row's count and activity time follow the topic's, and the lists stay in
  // number order with the first topic the most recently active.
  const action_comment_on_the_first = action(() => {
    topicOf(board.topics?.[0])?.key("addComment").send({
      body: "a first comment",
      agentName: "Fable",
    });
  });
  const assert_row_follows_a_comment = assert(() =>
    board.index?.[0]?.commentCount === 1 &&
    (board.index?.[0]?.lastActivityAt ?? 0) >=
      (board.index?.[0]?.createdAt ?? Infinity) &&
    board.index?.[0]?.lastActivityAt ===
      topicOf(board.topics?.[0])?.key("lastActivityAt").get() &&
    board.index?.[1]?.commentCount === 0
  );
  const assert_lists_stay_in_number_order = assert(() =>
    outline(board.index) === "1:Agent topic|2:Second topic|3:Third topic"
  );

  //
  // The number column
  //

  // A topic is looked up by its number with a query over the collection. The
  // number is bound as an integer, and the column holds one.
  const second = board.board.query<{ title: string; kind: string }>(
    "SELECT title, typeof(number) AS kind FROM topics WHERE number = :n",
    { params: { n: 2 } },
  );
  const absent = board.board.query<{ found: number }>(
    "SELECT count(*) AS found FROM topics WHERE number = :n",
    { params: { n: 9 } },
  );
  const assert_number_finds_exactly_one_topic = assert(() =>
    (second.result ?? []).length === 1 &&
    second.result?.[0]?.title === "Second topic" &&
    absent.result?.[0]?.found === 0
  );
  const assert_number_column_is_an_integer = assert(() =>
    second.result?.[0]?.kind === "integer"
  );

  //
  // An untitled topic
  //

  // The third topic's stored title is emptied at its input. No verb stores a
  // blank title, so this is the state of a topic whose title was written by
  // something other than the topic's verbs.
  const action_empty_the_third_title = action(() => {
    topicOf(board.topics?.[2])?.getArgumentCell<{ title: string }>()
      ?.key("title").set("");
  });
  const assert_untitled_row_reads_a_placeholder_name = assert(() =>
    (board.index ?? []).length === 3 &&
    board.index?.[2]?.shortName === "3" &&
    board.index?.[2]?.[NAME] === "(untitled topic)" &&
    board.index?.[2]?.title === "" &&
    board.mentionable?.[2]?.[NAME] === "(untitled topic)"
  );

  return {
    [TESTS]: [
      { assertion: assert_board_lists_nothing },
      { action: action_agent_files_a_topic },
      { assertion: assert_row_carries_the_filed_scalars },
      { assertion: assert_row_carries_no_topic_content },
      { action: action_file_two_more },
      { assertion: assert_three_lists_hold_the_same_rows },
      { assertion: assert_universe_piece_is_the_topic },
      { action: action_comment_on_the_first },
      { assertion: assert_row_follows_a_comment },
      { assertion: assert_lists_stay_in_number_order },
      { assertion: assert_number_finds_exactly_one_topic },
      { assertion: assert_number_column_is_an_integer },
      { action: action_empty_the_third_title },
      { assertion: assert_untitled_row_reads_a_placeholder_name },
    ],
  };
});
