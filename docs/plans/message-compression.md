# Compress large messages to the browser

Status: the owner has approved the design. It needs the agreement of the
protocol's maintainer and a security review before it merges.
[CONN-27](../specs/compiled-row-runtime/17-connection-and-compatibility.md)
states the protocol.

## The problem

Opening a large Topic on the live board takes about 0.8 s from a machine with a
28 ms round trip. About 0.7 s of that is waiting for one uncompressed message of
1,101,105 bytes. Text is sent as two bytes for each character.

## The design

1. A client that can read compressed messages lists a new feature, `compressed`,
   when it opens a session. The browser lists it. The `cf` command, the
   file-system mount and older clients do not, and receive what they receive
   now.
2. The server wraps a large message in a new message kind that holds the length
   of the original message and one DEFLATE stream. The browser restores the
   original bytes before anything else reads them, so no other code changes.
3. Inside the stream, each text of 256 or more UTF-16 units is compressed alone.
   The compressor forgets everything between two texts. All other bytes are
   stored as they are.
4. The server finds the texts with the decoder of the message format, never by
   searching for bytes that look like text. A message that this step does not
   understand is sent uncompressed. It covers the texts of rows and of changes to
   rows and views. Texts in the ready-made drawing of an opening view, and in the
   windows of child views, are stored as they are.
5. Only the server compresses, and only for the browser's session socket.
   Messages from the browser stay as they are.

## Security

Somebody who watches the network sees the size of each message, although not its
content. If private text and an outsider's text are compressed together, a
repeated phrase makes the message smaller. An outsider who can add text and
watch sizes can then guess the private text piece by piece.

Compressing each text alone prevents this. The size of the stream is a sum with
one term for each text, and no term depends on another text. The rule needs no
labels: two texts with the same label can still have different writers, such as
a private note and an imported mail that only the same person may read.

What stays visible, for the security review to judge:

- The size of a compressed text says roughly how repetitive it is, in addition
  to how long it is. The length is visible today.
- One text that a pattern builds from private text and an outsider's text is
  compressed as one text. The attack above remains possible inside it.

The Contextual Flow Control specification names the network observer in §9.6 and
leaves controls against that observer to the deployment. This design changes no
label rule and adds no check. It is a host arrangement in the terms of
[the correspondence procedure](../development/cfc-spec-correspondence.md).

## Limits

- **Expansion.** The browser refuses a stated length above the existing message
  limit, which is 16 MiB and 64 bytes. It stops reading when the stream exceeds
  the stated length.
- **Order.** The browser's decompressor answers later, not at once. Messages
  that arrive meanwhile wait, so that their order stays the same.
- **Server work.** A message without a long text is not compressed. No state is
  kept between messages. A message above 32 KiB is compressed away from the
  threads that serve sockets. The largest message below took about 15 ms on a
  developer's machine that was running other work.
- **Browser download.** The browser's own decompressor is used, so the
  WebAssembly module does not grow.

## Expected gain

The largest message of the generated board of 4,800 Topics, with DEFLATE level 6.
The size for this design comes from the implementation. The times are calculated
for 15 Mbit/s, not measured.

| Method | Bytes | Time to transfer |
| --- | --- | --- |
| As now | 831,918 | 444 ms |
| One byte for each character, no compression | 464,889 | 248 ms |
| This design | 313,978 | 167 ms |
| The whole message compressed together | 183,018 | 98 ms |

## Measured gain

The Topics benchmark on the generated board of 4,800 Topics, in Chrome, with a
28 ms round trip and 15 Mbit/s. The server build was the same with and without
compression, and only the browser's feature list differed. Each cell gives the
lowest and highest median of three runs with five samples each.

| Action | Without | With | Bytes without | Bytes with |
| --- | --- | --- | --- | --- |
| Open a large Topic, first time | 617–683 ms | 393–460 ms | 837,000 | 319,000 |
| Open it again | 561–593 ms | 310–385 ms | 822,000 | 305,000 |
| Open the next Topic | 282–314 ms | 194–234 ms | 363,000 | 147,000 |
| Follow a backlink to a large Topic | 569–649 ms | 317–402 ms | 819,000 | 301,000 |

The first load of the board sends about 82,000 bytes in both cases. In 40 first
loads that alternated between the two settings, its median was 1,363 ms without
compression and 1,386 ms with it. These loads vary much: the 95% interval of the
difference is −378 to 302 ms.

## Alternatives

- **The compression extension of WebSocket.** Once it is agreed, the browser may
  also compress what it sends, and the page cannot prevent that. It can then mix
  texts in one message. The server's WebSocket library does not support the
  extension.
- **The whole message together.** It saves about 70 ms more on this message and
  permits the attack described above.
- **One byte for each character.** It is simpler and avoids compression, and
  gives about 70% of this design's gain. It is the fallback if the security
  review objects.

## Proof that it works

- Property test: replacing one text by another changes the size of the message by
  an amount that does not depend on the other texts in it.
- Browser and Rust tests for order, for a stream that exceeds its stated length,
  for a damaged stream and for a client that does not list the feature.
- The Topics benchmark before and after, with 4,800 Topics, 28 ms and 15 Mbit/s.
