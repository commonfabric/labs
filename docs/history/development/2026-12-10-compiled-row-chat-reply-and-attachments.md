---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record a reported FabriChat interaction failure and the evidence for three related milestone changes."
---

# Opening a reply and editing attachments

On the served FabriChat page, a reader clicked Reply in a 390 × 800 Chromium
viewport. The thread mounted 851 pixels below the top of the viewport, and
the button kept keyboard focus. Existing browser checks waited for the reply
field and then filled it. Playwright could scroll to that field even when a
person would have seen no response to the click.

An empty thread now focuses the writer's reply field. A thread with replies
and a thread opened by a reader focus the heading. Closing the thread focuses
the message control that opened it. A separate packaged browser check clicked
Reply in General and in a membership-scoped room, closed and reopened a draft,
sent it to the original root and confirmed the resulting reply as another
member. Opening an existing discussion brought its heading into view.

The attachment renderer treated authorship as sufficient reason to mount an
upload form on every saved message. The editor now owns the lifetime of that
form. Canceling clears a selected file. Other members can still see and download
an admitted attachment after the author closes the editor. New messages and
thread replies keep their composer attachment controls.

## Other milestone decisions

- A parked named room used an existing-session first-frame request while its
  shell loaded. Each arm used 12 samples per room size over a 50 ms relay.
  At 30 messages, median time to trusted input fell from 220.10 to 211.85 ms,
  and the maximum rose from 241.70 to 250.40 ms. At 120 messages the median
  fell from 232.25 to 210.25 ms. Preloading two additional renderer modules
  delayed other scripts on HTTP/1 connections. This comparison used plain
  messages on one local machine.
- An imported child module bound two to eight verbs to the same row occurrence.
  In the option-card sample, Like and Clear updated the same voter mark. The
  independent provider path still had one verb and the installed single-verb
  interface lacked an in-place transition to multiple verbs.
- The opt-in local record connector admitted a string answer and an unsigned
  count. Complete malformed frames settled without a value. The request kept
  its external identity across a process kill. The first decoder put the cold
  Wasm profile 591 bytes above the 250,000-byte compressed budget in this
  checkout. Checking the two sink names as part of ordinary plan verification
  kept the typed execution path and reduced the measured profile to 249,751
  bytes. General model-output authority remained open.
