/** Checks entry to a thread through its root and through a shared reply. */

import { button, test } from "@commonfabric/pattern-language/test";

import { Room } from "./room.tsx";

/** A shared reply opens its existing thread and cannot start another. */
export const both =
  test("opens the original thread from a reply shown in both places", (t) => {
    const alice = t.owner("Alice");
    const bob = t.writer("Bob");
    const room = Room({
      messages: [
        { key: "a", body: "Root", sentAt: 1 },
        { key: "b", body: "Other", sentAt: 2 },
        {
          key: "c",
          body: "First reply",
          sentAt: 3,
          replyTo: { thread: "a", shownIn: "thread" },
        },
        {
          key: "d",
          body: "Second reply",
          sentAt: 4,
          replyTo: { thread: "a", shownIn: "thread" },
        },
        {
          key: "e",
          body: "Both ways",
          sentAt: 5,
          replyTo: { thread: "a", shownIn: "both" },
        },
      ],
    });
    return [
      alice.sees(room.latest, [{ body: "Root" }, { body: "Other" }, {
        body: "Both ways",
      }]),
      alice.lacks(button("Thread · Both ways", room)),
      alice.presses(button("Thread · Other", room)),
      alice.sees(room.thread, [{ body: "Other" }]),
      alice.presses(button("Close thread", room)),
      alice.sees(room.thread, []),
      alice.presses(button("In a thread", room)),
      alice.sees(room.thread, [{ body: "Root" }, { body: "First reply" }, {
        body: "Second reply",
      }, { body: "Both ways" }]),
      bob.sees(room.thread, []),
      bob.sees(room.threads, [{ title: "Root", replyCount: 3 }]),
      bob.sends(
        room.followThread,
        ({ read }) => ({ reply: read(room.messages)[2] }),
      ).refused("handler"),
      bob.sees(room.thread, []),
    ];
  });

/** VIEW-87 keeps the root even when the reply window drops older replies. */
export const tail =
  test("keeps the last hundred replies in insertion order after the root", (t) => {
    const ada = t.owner("Ada");
    const room = Room({
      messages: [{ key: "a", body: "Root", sentAt: 0 }, {
        key: "1",
        body: "Reply 1",
        sentAt: 1,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "2",
        body: "Reply 2",
        sentAt: 2,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "3",
        body: "Reply 3",
        sentAt: 3,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "4",
        body: "Reply 4",
        sentAt: 4,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "5",
        body: "Reply 5",
        sentAt: 5,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "6",
        body: "Reply 6",
        sentAt: 6,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "7",
        body: "Reply 7",
        sentAt: 7,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "8",
        body: "Reply 8",
        sentAt: 8,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "9",
        body: "Reply 9",
        sentAt: 9,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "10",
        body: "Reply 10",
        sentAt: 10,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "11",
        body: "Reply 11",
        sentAt: 11,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "12",
        body: "Reply 12",
        sentAt: 12,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "13",
        body: "Reply 13",
        sentAt: 13,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "14",
        body: "Reply 14",
        sentAt: 14,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "15",
        body: "Reply 15",
        sentAt: 15,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "16",
        body: "Reply 16",
        sentAt: 16,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "17",
        body: "Reply 17",
        sentAt: 17,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "18",
        body: "Reply 18",
        sentAt: 18,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "19",
        body: "Reply 19",
        sentAt: 19,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "20",
        body: "Reply 20",
        sentAt: 20,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "21",
        body: "Reply 21",
        sentAt: 21,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "22",
        body: "Reply 22",
        sentAt: 22,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "23",
        body: "Reply 23",
        sentAt: 23,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "24",
        body: "Reply 24",
        sentAt: 24,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "25",
        body: "Reply 25",
        sentAt: 25,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "26",
        body: "Reply 26",
        sentAt: 26,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "27",
        body: "Reply 27",
        sentAt: 27,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "28",
        body: "Reply 28",
        sentAt: 28,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "29",
        body: "Reply 29",
        sentAt: 29,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "30",
        body: "Reply 30",
        sentAt: 30,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "31",
        body: "Reply 31",
        sentAt: 31,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "32",
        body: "Reply 32",
        sentAt: 32,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "33",
        body: "Reply 33",
        sentAt: 33,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "34",
        body: "Reply 34",
        sentAt: 34,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "35",
        body: "Reply 35",
        sentAt: 35,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "36",
        body: "Reply 36",
        sentAt: 36,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "37",
        body: "Reply 37",
        sentAt: 37,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "38",
        body: "Reply 38",
        sentAt: 38,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "39",
        body: "Reply 39",
        sentAt: 39,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "40",
        body: "Reply 40",
        sentAt: 40,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "41",
        body: "Reply 41",
        sentAt: 41,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "42",
        body: "Reply 42",
        sentAt: 42,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "43",
        body: "Reply 43",
        sentAt: 43,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "44",
        body: "Reply 44",
        sentAt: 44,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "45",
        body: "Reply 45",
        sentAt: 45,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "46",
        body: "Reply 46",
        sentAt: 46,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "47",
        body: "Reply 47",
        sentAt: 47,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "48",
        body: "Reply 48",
        sentAt: 48,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "49",
        body: "Reply 49",
        sentAt: 49,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "50",
        body: "Reply 50",
        sentAt: 50,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "51",
        body: "Reply 51",
        sentAt: 51,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "52",
        body: "Reply 52",
        sentAt: 52,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "53",
        body: "Reply 53",
        sentAt: 53,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "54",
        body: "Reply 54",
        sentAt: 54,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "55",
        body: "Reply 55",
        sentAt: 55,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "56",
        body: "Reply 56",
        sentAt: 56,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "57",
        body: "Reply 57",
        sentAt: 57,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "58",
        body: "Reply 58",
        sentAt: 58,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "59",
        body: "Reply 59",
        sentAt: 59,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "60",
        body: "Reply 60",
        sentAt: 60,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "61",
        body: "Reply 61",
        sentAt: 61,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "62",
        body: "Reply 62",
        sentAt: 62,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "63",
        body: "Reply 63",
        sentAt: 63,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "64",
        body: "Reply 64",
        sentAt: 64,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "65",
        body: "Reply 65",
        sentAt: 65,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "66",
        body: "Reply 66",
        sentAt: 66,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "67",
        body: "Reply 67",
        sentAt: 67,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "68",
        body: "Reply 68",
        sentAt: 68,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "69",
        body: "Reply 69",
        sentAt: 69,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "70",
        body: "Reply 70",
        sentAt: 70,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "71",
        body: "Reply 71",
        sentAt: 71,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "72",
        body: "Reply 72",
        sentAt: 72,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "73",
        body: "Reply 73",
        sentAt: 73,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "74",
        body: "Reply 74",
        sentAt: 74,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "75",
        body: "Reply 75",
        sentAt: 75,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "76",
        body: "Reply 76",
        sentAt: 76,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "77",
        body: "Reply 77",
        sentAt: 77,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "78",
        body: "Reply 78",
        sentAt: 78,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "79",
        body: "Reply 79",
        sentAt: 79,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "80",
        body: "Reply 80",
        sentAt: 80,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "81",
        body: "Reply 81",
        sentAt: 81,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "82",
        body: "Reply 82",
        sentAt: 82,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "83",
        body: "Reply 83",
        sentAt: 83,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "84",
        body: "Reply 84",
        sentAt: 84,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "85",
        body: "Reply 85",
        sentAt: 85,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "86",
        body: "Reply 86",
        sentAt: 86,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "87",
        body: "Reply 87",
        sentAt: 87,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "88",
        body: "Reply 88",
        sentAt: 88,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "89",
        body: "Reply 89",
        sentAt: 89,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "90",
        body: "Reply 90",
        sentAt: 90,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "91",
        body: "Reply 91",
        sentAt: 91,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "92",
        body: "Reply 92",
        sentAt: 92,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "93",
        body: "Reply 93",
        sentAt: 93,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "94",
        body: "Reply 94",
        sentAt: 94,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "95",
        body: "Reply 95",
        sentAt: 95,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "96",
        body: "Reply 96",
        sentAt: 96,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "97",
        body: "Reply 97",
        sentAt: 97,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "98",
        body: "Reply 98",
        sentAt: 98,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "99",
        body: "Reply 99",
        sentAt: 99,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "100",
        body: "Reply 100",
        sentAt: 100,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "101",
        body: "Reply 101",
        sentAt: 101,
        replyTo: { thread: "a", shownIn: "thread" },
      }, {
        key: "102",
        body: "Reply 102",
        sentAt: 102,
        replyTo: { thread: "a", shownIn: "thread" },
      }],
    });
    return [
      ada.sends(
        room.openThread,
        ({ read }) => ({ root: read(room.messages)[0] }),
      ),
      ada.sees(
        room.thread,
        (rows) =>
          rows.length === 101 && rows[0].key === "a" && rows[1].key === "3" &&
          rows[50].key === "52" && rows[100].key === "102",
      ),
      ada.presses(button("Close thread", room)),
      ada.sees(room.thread, []),
      ada.presses(button("Thread · Root", room)),
      ada.sees(room.threads, [{ title: "Root", replyCount: 102 }]),
      ada.sees(
        room.thread,
        (rows) =>
          rows.length === 101 && rows[0].key === "a" && rows[1].key === "3" &&
          rows[100].key === "102",
      ),
    ];
  });
