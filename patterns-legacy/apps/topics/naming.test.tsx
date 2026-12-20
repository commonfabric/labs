/**
 * Pattern tests for the numbers the Topics board gives its topics, and for
 * the number a topic stores and publishes.
 *
 * The board numbers a topic from its `lastNumber` counter in the transaction
 * that creates the topic: the first topic is `1`, the numbers are dense in
 * filing order through `addTopic` and the composer's submit alike, and a
 * board deployed with a counter continues from it. The board's survey rows,
 * its mention universe rows and its cards carry each topic's number.
 *
 * A topic publishes the `shortName` it stores, in its output and in its
 * header, whether or not a board holds it. `recordName` writes that store on
 * a topic that has none, writes nothing when asked for the number already
 * stored, and refuses a second number.
 *
 * `addTopic` failing on a counter that is not a count is in
 * `topics-rejections.test.tsx`, and what else a listing row carries is in
 * `listing.test.tsx`.
 *
 * Some runs log `sync-load-failure` lines at teardown, and they are acceptable.
 * Each Topic's `#profile` wish finds no profile in the test space and opens its
 * profile-create surface, a sidecar pattern the test runtime has no server to
 * load (`runtime/runner/src/builtins/wish.ts`); a topic created late in the
 * run can still be syncing for that when the harness disposes the runtime. The
 * run therefore ends on a write-free assertion, and nothing here depends on the
 * wish.
 */

import {
  action,
  assert,
  type Cell,
  Default,
  equals,
  NAME,
  pattern,
  TESTS,
  UI,
  Writable,
} from "commonfabric";
import {
  findNodeByProp,
  hasExactText,
  hasText,
  innermostNode,
} from "../../tools/test-support/vnode-helpers.ts";
import Topics, { submitProfileTopic, type TopicNames } from "./main.tsx";
import Topic, { TOPIC_STATE_VERSION, type TopicOutput } from "./topic.tsx";

/** Whether `value` is a cell, which is what a listing row's `topic` holds. */
const isTopicCell = (value: unknown): value is Cell<TopicOutput> =>
  typeof value === "object" && value !== null && "resolveAsCell" in value;

/**
 * The topic a listing row refers to, as the cell its verbs are sent to, or
 * `undefined` for a row that is not there.
 */
const topicOf = (row?: { topic: unknown }): Cell<TopicOutput> | undefined =>
  isTopicCell(row?.topic) ? row.topic.resolveAsCell() : undefined;

/**
 * The number badge under `node`, if one is rendered. A topic's number rides in
 * the one badge carrying `data-member-name`, so this says nothing about the
 * other badges a topic renders — a link's kind, for one.
 */
const numberBadge = (node: unknown): unknown =>
  findNodeByProp(node, "data-member-name", "");

/**
 * The number badge in the board card whose text carries `title`, so a board
 * rendering several cards is asked about one of them rather than about
 * whichever card the walk reaches first. `undefined` where that card renders
 * no badge, which `hasExactText` reads as no text at all.
 */
const cardBadge = (board: unknown, title: string): unknown =>
  numberBadge(
    innermostNode(
      board,
      (node) => hasText(node, title) && numberBadge(node) !== undefined,
    ),
  );

export default pattern(() => {
  //
  // The numbers a board gives
  //

  // The counter is held here so that the test reads what each create leaves
  // in it.
  const lastNumber = new Writable<number>(0);
  // The map a slug resolves a number through, held here for the same reason.
  const names = new Writable<TopicNames>({});
  // The count of topics filed, held here so that the composer bound below
  // advances the board's own.
  const topicCount = new Writable<number>(0);
  const board = Topics({ lastNumber, names, topicCount });

  const assert_board_starts_unnumbered = assert(() =>
    board.topicCount === 0 &&
    (board.index ?? []).length === 0 &&
    lastNumber.get() === 0
  );
  // The policy the board publishes beside the names, so a consumer deciding
  // whether it may hold a name rather than an identity reads the promise
  // instead of assuming one.
  const assert_declaration = assert(() =>
    board.naming?.policy?.allocator === "sequence" &&
    board.naming?.policy?.unique === "history" &&
    board.naming?.policy?.permanent === true &&
    board.naming?.policy?.reuse === false &&
    board.naming?.compact === true
  );

  // `addTopic`'s returned `name` is not observable here: a verb's result
  // reaches its caller through the handling's receipt, and `send()` gives a
  // pattern test nothing. The rows and the counter below show what each
  // create took; that the verb hands the number back is asserted where a
  // result is observable, in `runtime/cli/integration/topics-restore-drill.sh`.
  const action_add_first = action(() => {
    board.addTopic.send({
      title: "First topic",
      body: "The living document.",
      agentName: "Sol",
    });
  });
  const assert_first_topic_is_number_one = assert(() =>
    board.topicCount === 1 &&
    board.index?.[0]?.title === "First topic" &&
    board.index?.[0]?.shortName === "1" &&
    lastNumber.get() === 1
  );
  const action_add_second = action(() => {
    board.addTopic.send({ title: "Second topic", agentName: "Fable" });
  });
  const assert_counter_holds_the_last_number = assert(() =>
    board.topicCount === 2 && lastNumber.get() === 2
  );
  // A survey row carries its topic's title and the number the board gave it.
  const assert_index_rows_carry_the_number = assert(() =>
    (board.index ?? []).length === 2 &&
    board.index?.[0]?.title === "First topic" &&
    board.index?.[0]?.shortName === "1" &&
    board.index?.[1]?.title === "Second topic" &&
    board.index?.[1]?.shortName === "2"
  );
  // The board's cards show the titles and each topic's own number, in the one
  // badge a card marks with `data-member-name`.
  const assert_cards_show_the_number = assert(() =>
    hasExactText(cardBadge(board[UI], "First topic"), "1") &&
    hasExactText(cardBadge(board[UI], "Second topic"), "2") &&
    hasText(board[UI], "First topic") &&
    hasText(board[UI], "Second topic")
  );
  // The mention universe: one row per topic, each carrying its topic's
  // number. A `#42` completion matches a row's name and a mention's pill
  // shows it, so the row carrying `1` is what `#1` offers and what a pill for
  // that topic reads.
  const assert_universe_rows_carry_the_number = assert(() =>
    (board.mentionable ?? []).length === 2 &&
    board.mentionable?.[0]?.[NAME] === "First topic" &&
    board.mentionable?.[0]?.title === "First topic" &&
    board.mentionable?.[0]?.shortName === "1" &&
    board.mentionable?.[1]?.shortName === "2"
  );
  // The bound: topics carry bodies and threads, and the universe carries the
  // copied strings and nothing behind the reference beside them.
  const assert_reads_expand_no_topic = assert(() => {
    const universe = JSON.stringify(board.mentionable);
    return universe.includes('"shortName"') &&
      !universe.includes("The living document.") &&
      !universe.includes('"comments"') &&
      !universe.includes("vnode");
  });

  // The browser composer's submit, bound to the board's collection, its
  // mention universe and its counter, which is what the board binds it to.
  // Pattern tests provide no `#profile` wish result, so the profile name is
  // bound here as a plain value.
  const composerDraft = new Writable("Composed topic");
  const composerSubmit = submitProfileTopic({
    board: board.board,
    mentionable: board.mentionable,
    lastNumber,
    names,
    topicCount,
    newTitle: composerDraft,
    profileName: "Ada",
  });
  const action_compose_a_topic = action(() => {
    composerSubmit.send();
  });
  const action_add_after_the_composer = action(() => {
    board.addTopic.send({ title: "Fourth topic", agentName: "Sol" });
  });
  // Both ways of filing a topic take their numbers from the one counter, so
  // the numbers are dense in filing order whichever way each topic was filed.
  const assert_numbers_are_dense_across_both_creates = assert(() =>
    board.topicCount === 4 &&
    board.index?.[2]?.title === "Composed topic" &&
    board.index?.[2]?.shortName === "3" &&
    board.index?.[2]?.authorKind === "person" &&
    board.index?.[2]?.authorName === "Ada" &&
    board.index?.[3]?.title === "Fourth topic" &&
    board.index?.[3]?.shortName === "4" &&
    lastNumber.get() === 4 &&
    composerDraft.get() === ""
  );
  // Each create also writes its topic into the map under its number, which
  // is the key a slug bound to the map resolves `<collection>/<number>` by.
  const assert_names_map_holds_each_topic_under_its_number = assert(() => {
    const first = topicOf(board.index?.[0]);
    const third = topicOf(board.index?.[2]);
    return Object.keys(names.get()).join() === "1,2,3,4" &&
      first !== undefined && third !== undefined &&
      equals(names.key("1").resolveAsCell(), first) &&
      equals(names.key("3").resolveAsCell(), third);
  });

  // A board deployed with a counter gives its next topic the number after it.
  const laterNumber = new Writable<number>(41);
  const later = Topics({ lastNumber: laterNumber });
  const action_add_on_the_later_board = action(() => {
    later.addTopic.send({ title: "Later topic", agentName: "Sol" });
  });
  const assert_counter_continues_from_its_start = assert(() =>
    later.topicCount === 1 &&
    later.index?.[0]?.title === "Later topic" &&
    later.index?.[0]?.shortName === "42" &&
    laterNumber.get() === 42
  );

  //
  // What a topic stores
  //
  // A topic holds its own number and publishes what it holds, whether or not
  // a board holds the topic.
  //

  // A topic composed with no number has none, renders no badge, and does not
  // fail. Its output declares the property optional, so a reader sees no
  // `shortName` at all and not a blank one.
  const solo = Topic({ title: "Solo topic" });
  const assert_solo_topic_has_no_name = assert(() =>
    solo.shortName === undefined &&
    solo[NAME] === "Solo topic"
  );
  const assert_solo_topic_renders_no_badge = assert(() =>
    numberBadge(solo[UI]) === undefined &&
    hasText(solo[UI], "Solo topic")
  );

  // A topic composed with a number and no board publishes that number and
  // renders it.
  const loneNumber = new Writable<string | undefined>("7");
  const lone = Topic({ title: "Lone topic", shortName: loneNumber });
  const assert_lone_topic_publishes_its_number = assert(() =>
    lone.shortName === "7" &&
    hasExactText(numberBadge(lone[UI]), "7") &&
    lone[NAME] === "Lone topic" &&
    hasText(lone[UI], "Lone topic")
  );
  // `recordName` writes the store of a topic that has no number. This reads
  // the composed cell as well as the publication, which holds the two
  // together: a topic publishes the number its durable input holds.
  const blankNumber = new Writable<string | undefined>(undefined);
  const blank = Topic({ title: "Blank topic", shortName: blankNumber });
  const action_record_on_a_lone_topic = action(() => {
    blank.recordName.send({ name: "5" });
  });
  const assert_record_wrote_the_store = assert(() =>
    blankNumber.get() === "5" &&
    blank.shortName === "5" &&
    hasExactText(numberBadge(blank[UI]), "5")
  );

  // A topic composed with no `shortName` key at all, so that its durable
  // argument has no such path. `recordName` gives it a number, which it then
  // publishes, and it refuses a second one. That refusal is one of the
  // runtime errors this file expects: a topic that had stored nothing would
  // accept `9`.
  const keyless = Topic({ title: "Keyless topic", createdAt: 1 });
  const action_record_on_a_keyless_topic = action(() => {
    keyless.recordName.send({ name: "1" });
  });
  const assert_keyless_topic_is_numbered = assert(() =>
    keyless.shortName === "1"
  );
  const action_offer_the_keyless_topic_another = action(() => {
    keyless.recordName.send({ name: "9" });
  });
  const assert_keyless_topic_keeps_its_number = assert(() =>
    keyless.shortName === "1"
  );

  // A topic the board created stores the number the create gave it: it
  // refuses another number, and its row reads the same number afterwards. The
  // topic filed through the composer does the same. Each refusal is one of
  // the runtime errors this file expects, so a create that passed no number
  // into its topic makes the call succeed and the count fall.
  const action_record_a_second_number = action(() => {
    topicOf(board.topics?.[0])?.key("recordName").send({ name: "9" });
  });
  const action_offer_the_composed_topic_another = action(() => {
    topicOf(board.topics?.[2])?.key("recordName").send({ name: "9" });
  });
  const assert_created_topics_keep_their_numbers = assert(() =>
    board.index?.[0]?.shortName === "1" &&
    board.index?.[2]?.shortName === "3" &&
    (board.index ?? []).length === 4
  );

  // A write that cannot land on one call and lands on the next. This topic
  // opens at a state version no source supports, so `recordName` refuses
  // before its write as every verb does (`upgradeTopicState`). Once the
  // version is one the source supports, the same call stores the number.
  const blockedNumber = new Writable<string | undefined>(undefined);
  const blockedVersion = new Writable<number | Default<0>>(99);
  const blocked = Topic({
    title: "Blocked",
    createdAt: 1,
    shortName: blockedNumber,
    topicStateVersion: blockedVersion,
  });
  const action_record_blocked = action(() => {
    blocked.recordName.send({ name: "1" });
  });
  const assert_blocked_write_did_not_land = assert(() =>
    blockedNumber.get() === undefined && blocked.shortName === undefined
  );
  const action_unblock = action(() => {
    blockedVersion.set(TOPIC_STATE_VERSION);
  });
  const assert_rerun_completes_the_write = assert(() =>
    blockedNumber.get() === "1" && blocked.shortName === "1"
  );

  // `recordName` returns before it writes when the number asked for is the
  // number stored. A second write of the same string leaves every value it
  // could be compared against unchanged, so the topic is parked at a state
  // version no source supports: `upgradeTopicState` refuses such a version,
  // and `recordName` reaches it only by going on to write. No error
  // therefore means no write, and this file's count of expected errors has
  // no room for one here.
  const settledNumber = new Writable<string | undefined>("1");
  const settledVersion = new Writable<number | Default<0>>(99);
  const settled = Topic({
    title: "Settled",
    createdAt: 1,
    shortName: settledNumber,
    topicStateVersion: settledVersion,
  });
  const action_offer_the_settled_topic_its_own_number = action(() => {
    settled.recordName.send({ name: "1" });
  });
  const assert_second_run_wrote_nothing = assert(() =>
    settledNumber.get() === "1" &&
    settled.shortName === "1" &&
    settledVersion.get() === 99
  );

  return {
    // Four refusals a topic's own verb makes: the keyless topic, the
    // board-created topic and the composed topic each declining a second
    // number, and the blocked topic before its state version is one the
    // source supports. An exact count, so a guard that stopped refusing fails
    // here, and so does a same-number call that writes, which the settled
    // topic's parked version would refuse.
    expectRuntimeErrors: 4,
    [TESTS]: [
      { assertion: assert_board_starts_unnumbered },
      { assertion: assert_declaration },
      { action: action_add_first },
      { assertion: assert_first_topic_is_number_one },
      { action: action_add_second },
      { assertion: assert_counter_holds_the_last_number },
      { assertion: assert_index_rows_carry_the_number },
      { assertion: assert_cards_show_the_number },
      { assertion: assert_universe_rows_carry_the_number },
      { assertion: assert_reads_expand_no_topic },
      { action: action_compose_a_topic },
      { action: action_add_after_the_composer },
      { assertion: assert_numbers_are_dense_across_both_creates },
      { assertion: assert_names_map_holds_each_topic_under_its_number },
      { action: action_add_on_the_later_board },
      { assertion: assert_counter_continues_from_its_start },
      { assertion: assert_solo_topic_has_no_name },
      { assertion: assert_solo_topic_renders_no_badge },
      { assertion: assert_lone_topic_publishes_its_number },
      { action: action_record_on_a_lone_topic },
      { assertion: assert_record_wrote_the_store },
      { action: action_record_on_a_keyless_topic },
      { assertion: assert_keyless_topic_is_numbered },
      { action: action_offer_the_keyless_topic_another },
      { assertion: assert_keyless_topic_keeps_its_number },
      { action: action_record_a_second_number },
      { action: action_offer_the_composed_topic_another },
      { assertion: assert_created_topics_keep_their_numbers },
      { action: action_record_blocked },
      { assertion: assert_blocked_write_did_not_land },
      { action: action_unblock },
      { action: action_record_blocked },
      { assertion: assert_rerun_completes_the_write },
      { action: action_offer_the_settled_topic_its_own_number },
      { assertion: assert_second_run_wrote_nothing },
    ],
  };
});
