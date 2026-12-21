/** Detail pages of one Topic, as the board's `detail` view delivers them. */

/** The row address prefix of the example board's space. */
export const space = "cf://localhost:8090/did:peer:example/cfrow1:";

/** The address of top/7 on the example board. */
export const topic = space + "a".repeat(64);

/**
 * The detail page of top/7, with a comment by Ben for each entry of
 * `comments`. `number` fills the Topic's number field.
 */
export function detailPage(comments: string[] = [], number: unknown = 7) {
  const replies = comments.map((body, i) => ({
    0: space + (i + 1).toString(16).padStart(64, "0"),
    1: { 0: "Ben", 1: [], 2: 200, 3: body, 4: topic },
  }));
  const thread = {
    0: topic,
    1: { 0: 500, 1: "Ada", 2: "Body", 3: [], 4: 100, 5: number, 6: "Pie" },
  };
  return {
    status: "first",
    edits: [{ op: "place", address: topic, at: 0 }, {
      op: "update",
      address: topic,
      fields: { 42: { 0: [], 1: [], 2: replies, 3: 1, 4: [thread] } },
    }],
  };
}
