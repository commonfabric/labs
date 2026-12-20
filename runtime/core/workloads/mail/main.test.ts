import { test } from "@commonfabric/pattern-language/test";
import Mirror from "./main.ts";

export const mirror =
  test("mirrors, lists threads, opens one, searches", (t) => {
    const owner = t.owner("Ada");
    const store = Mirror({});
    return [
      owner.sees(store.threads, []),
      owner.sends(store.append, {
        batch: [
          {
            key: "m1",
            conversation: "a",
            sender: "ada@example.com",
            subject: "plum harvest",
            snippet: "snippet 1",
            body: "body 1",
            sentAt: 1,
            fromMe: false,
          },
          {
            key: "m2",
            conversation: "b",
            sender: "ada@example.com",
            subject: "fig jam",
            snippet: "snippet 2",
            body: "body 2",
            sentAt: 2,
            fromMe: false,
          },
          {
            key: "m3",
            conversation: "a",
            sender: "ada@example.com",
            subject: "plum again",
            snippet: "snippet 3",
            body: "body 3",
            sentAt: 3,
            fromMe: false,
          },
        ],
      }),
      owner.sees(store.ingested, 3),
      owner.sees(store.threads, [
        { conversation: "a", subject: "plum again" },
        { conversation: "b", subject: "fig jam" },
      ]),
      owner.sends(store.select, { conversation: "a" }),
      owner.sends(store.search, { text: "fig" }),
      owner.sends(store.upsert, {
        batch: [
          {
            key: "m2",
            conversation: "b",
            sender: "ada@example.com",
            subject: "fig preserve",
            snippet: "snippet 2",
            body: "body 2",
            sentAt: 3,
            fromMe: false,
          },
          {
            key: "m4",
            conversation: "c",
            sender: "ada@example.com",
            subject: "pear",
            snippet: "snippet 4",
            body: "body 4",
            sentAt: 4,
            fromMe: false,
          },
        ],
      }),
      owner.sees(store.ingested, 4),
      owner.sees(store.threads, [
        { conversation: "c", subject: "pear" },
        { conversation: "a", subject: "plum again" },
        { conversation: "b", subject: "fig preserve" },
      ]),
      owner.sends(store.upsert, {
        batch: [{
          key: "m1",
          conversation: "a",
          sender: "ada@example.com",
          subject: "plum update",
          snippet: "one",
          body: "body 1",
          sentAt: 5,
          fromMe: false,
        }],
      }),
      owner.sees(store.threads, [
        { conversation: "a", subject: "plum update" },
        { conversation: "c", subject: "pear" },
        { conversation: "b", subject: "fig preserve" },
      ]),
    ];
  });
