/**
 * What a topic publishes about the topics that mention it when its board's
 * collection does not answer. A topic wired to no board has no collection to
 * ask, so it has no inbound references and reports no failure. A topic whose
 * collection fails the question reports the failure beside an empty list, so
 * that a reader can tell a failed question from an answer of none.
 */
import { assert, indexedCollections, pattern, TESTS } from "commonfabric";
import Topic, { type TopicMirrored } from "./topic.tsx";

export default pattern(() => {
  const boardless = Topic({ title: "On no board" });

  // A collection of topics declared without the relation tables the topic's
  // question reads, so that the question fails against it.
  const tableless = indexedCollections<{ topics: TopicMirrored }>({
    topics: { columns: { title: "text" } },
  });
  const unanswered = Topic({
    title: "On a collection that cannot answer",
    board: tableless,
  });

  const assert_boardless_topic_reports_no_failure = assert(() =>
    boardless.referencedByError === "" &&
    (boardless.referencedBy ?? []).length === 0
  );
  const assert_failed_question_is_reported = assert(() =>
    (unanswered.referencedByError ?? "") !== "" &&
    (unanswered.referencedBy ?? []).length === 0
  );

  return {
    [TESTS]: [
      { assertion: assert_boardless_topic_reports_no_failure },
      { assertion: assert_failed_question_is_reported },
    ],
  };
});
