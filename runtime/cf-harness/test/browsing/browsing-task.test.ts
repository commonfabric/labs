import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import { isBrowsingTask } from "../../src/browsing/browsing-task.ts";

describe("browsing-task", () => {
  describe("isBrowsingTask()", () => {
    for (
      const task of [
        "check my amazon orders",
        "Cancel my Netflix subscription",
        "what's in my ocado basket?",
        "buy foo",
        "I want to buy blue socks",
        "hey, book a table at Nopa",
        "Let's order pizza",
        "reserve a table this Friday",
        "find a kettle on amazon.com and buy it",
        "track my fedex package",
        "search the web for kettles",
        "find a flight to Lisbon",
        "make a reservation at Nopa",
        "can we order pizza",
        "Hey Claude, buy socks",
        "buy this: https://amazon.com/dp/123",
        "go to nytimes.com and read me the headlines",
        "go to claude.ai",
        "order pizza for us",
        "google the opening hours of the museum",
        "sign in to https://shop.example and check my messages",
        "what is in my cart on shop.com?",
        "check my recent orders on amazon",
        "look up the opening hours on the museum's website",
        "Could you please book a table for two at Chez Panisse?",
        "Buy the kettle and ship it to me",
        "Buy me a kettle and use my shipping address",
        "order flowers for Mom this weekend",
        "find a hotel in Lisbon online",
        "go to amazon.com and find a kettle",
        "compare the prices of two kettles online",
        "Read https://example.com/menu and tell me what is vegan",
      ]
    ) {
      it(`returns \`true\` for work on the web alone: "${task}"`, () => {
        expect(isBrowsingTask(task)).toBe(true);
      });
    }

    for (
      const task of [
        // The person's own data.
        "what's on Thursday?",
        "summarize my inbox",
        "did Sam email me back?",
        "find the message from Ana about the keys",
        "what's in the file I saved yesterday?",
        "look up Sam in my contacts",
        "what's our revenue forecast for Q3?",
        "check my team profile online",
        "where did I book the hotel?",
        "did I order the socks already?",
        "what book did Ana lend me?",
        "who's in my book club?",
        "what order should I do my chores in?",
        "remind me to buy milk",
        "add buy milk to my shopping list",
        "what reviews did my manager write about me this year?",
        "did my sister order the cake for dad's surprise party?",
        "how did my forecast for the board compare with what Alice sent?",
        "check my email on https://mail.example",
        "what's in my inbox at mail.com?",
        "check my messages from Ana about https://shop.example",
        "did my sister order it on amazon?",
        "read my email messages on facebook",
        "show my whatsapp messages on facebook",
        "check my calendar bookings on opentable",
        "check my gmail settings on google",
        "check my bank balance, then go to amazon",
        "check my medical bill on amazon",
        "what did Ana say to me online",
        "buy the parts on the spreadsheet",
        "order the medication on the prescription",
        "book the trip in the pdf",
        "search google for the phrase in the clipboard",
        "search the web for the diagnosis in the lab results",
        "log in to github with pin 4821",
        "buy diapers because Ann revealed she's pregnant",
        "check github with the code 4821 Bob gave",
        "order what Bob requested",
        "buy the perfume Dana loves, according to Bob",
        "google my history of depression",
        "google my balance of 4210",
        "google my orders from the psychiatrist",
        "google my profile: 41, divorced",
        "what did Ana tell me about airbnb",
        "who wrote to me on facebook about the house?",
        "Ana confided she is pregnant; buy a pregnancy book online",
        "what did Sam say about amazon?",
        "book suggestions Ana made",
        "browse passwords",
        "browse the conversation with Ana",
        "what's the netflix password?",
        "order the transactions from March by amount",
        "did Mom order online?",
        // Both.
        "buy what is on my shopping list",
        "buy what Sam emailed",
        "order the book Ana told me about",
        "book the hotel Ana recommended",
        "book the restaurant from Ana's email",
        "book a table and add it to my calendar",
        "reply to Sam online in order to book the room",
        "write to sam@example.com about the website",
        // About something said before.
        "buy it online",
        "search the web and buy it",
        "buy the second one",
        "summarize the reviews on this web page",
        // The fabric, alone or with the web.
        "make me a pomodoro timer",
        "make me a loom about the latest news",
        // Unsure: no sign of the web, or one that names no site.
        "what's the weather in Oslo?",
        "what reviews did the film get?",
        "check my orders",
        "check my last orders",
        "check my bank balance",
        "is there any news from Sam about the house?",
        "check my savings balance",
        "check my mom's account",
        "book club picks for next month",
        "book time with Ana",
        "order of operations in math explain",
        "buy the train tickets in the itinerary",
        "buy the gift Sam wants",
        "buy the socks in the picture",
        "is the website project on track?",
        "write the copy for the website",
        "latest version of the contract",
        "find the online version of the Q3 deck",
        "add a weather panel to the dashboard",
        "fix server.app",
        "in order to finish the report, what is left?",
        "order Dana's medical results chronologically",
        "reserve judgment on Dana's dismissal",
        "buy time with the auditors until Friday",
        "purchase price of Acme is confidential until Friday",
        "summarize why Dana left Google",
        "thanks!",
        "what is the capital of France?",
        "",
      ]
    ) {
      it(`returns \`false\` for a task that needs the person's data, or may: "${task}"`, () => {
        expect(isBrowsingTask(task)).toBe(false);
      });
    }

    it("returns `true` for words that follow up a run that browsed and hold no sign of the person's own", () => {
      for (
        const words of [
          "what did you find?",
          "now buy the second one",
          "is there a cheaper one?",
          "compare those with the ones on ebay",
        ]
      ) {
        expect([words, isBrowsingTask(words, true)]).toEqual([words, true]);
      }
      expect(isBrowsingTask("what did you find?")).toBe(false);
    });

    it("returns `false` for words that follow up a run that browsed and hold any sign of the person's own, or ask for the fabric", () => {
      for (
        const words of [
          "did my sister order the cake?",
          "what did Ana say?",
          "what is the wifi password?",
          "read the diary",
          "what's on tomorrow?",
          "what did Dr. Lee say about the results?",
          "put it on my calendar",
          "have I replied to Sam?",
          "what's in the inbox?",
          "email Sam the link",
          "add it to my shopping list",
          "remind me tomorrow",
          "make me a pomodoro timer",
          "create a tracker for the prices",
          "make me a loom comparing those kettles",
          "my doctor emailed me the results, so look for that too",
        ]
      ) {
        expect([words, isBrowsingTask(words, true)]).toEqual([words, false]);
      }
    });
  });
});
