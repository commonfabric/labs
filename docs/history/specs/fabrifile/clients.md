---
status: historical
created: 2026-10-21
archived: 2026-12-15
reason: "The compiled row runtime replaces the Cell-based product contracts."
---

# FabriFile: requirements on clients

A client is a program that reads and writes a store on a person's behalf: the
shell, rendering [`FileStoreView`](FileStoreView.md), or a separate application
embedding the runtime, which draws files with its own toolkit. This document
states what every client must do, and must not do.

## Finding a store

A client finds a space's store through the space's root, by its `fileStore` link
(see [`FileStore.md`](FileStore.md#where-it-lives)), and reads the store's
`files` group (see [`FileStoreOutput`](FileStoreOutput.md#views)). A client that
draws natively reads only that group, and never instantiates the view, so it
loads no rendering code.

## Adding a file

Adding a file is two steps, and the client does both:

1. Store the bytes in the blob store of the store's space, with the runtime
   client's `uploadBlob()`, giving the media type, the bytes and the file's
   name ([files](../../../common/capabilities/files.md)). The runtime writes the
   blob's record in a commit on its own session in that space, so the upload
   is admitted only for a principal the space's access list grants `WRITE`. It
   returns the blob's `id` and the URL the space's host serves it at.
   `cf-file-input` does this step for a VDOM host.
2. Send the store's `add`, with the blob reference `{ space, id }`, and the
   name, the media type and the size the client stored.

A client MUST name, in `add`, the blob it stored, with the name and media type
it stored it with, since the store can't yet check them (see
[prerequisites](README.md#prerequisites)). A client SHOULD send `onConflict:
"rename"` for a name the person didn't choose, such as a pasted image's, and
`"refuse"` for a name they typed, so that they can choose another. Either way,
the client names a `requestId`, and reads the outcome's `name`: when it differs
from the name the client sent, the store chose it, and the client tells the
person which name their file has.

A blob stored by step 1 and never added is not a file. Nothing lists it, and
nothing deletes it.

## Attaching a file

Something that refers to a file, such as a chat message's attachment, holds a
link to its [`FileEntry`](FileEntry.md), and reads the name, the media type and
the blob through the link, under the reader's own access. It MUST NOT copy them:
a copy carries the copier's label rather than the entry's, and doesn't learn of
a rename or a removal.

A file attached to a chat message is added to the store of the room's space
first, and the message links the entry. A file someone attaches from another
space is added there again, as a new entry for the same bytes, so that it is as
private as the room, and not as the space it came from.

A client that adds a file to a store for a message, and does not send that
message, removes the entry again with `remove`, under a request id of its own
rather than its `add`'s, since a store acts on a request id once. It removes
only entries whose `add` outcome it received. It removes nothing else in the store. A file taken
out of a draft is removed once its `add` is done; an `add` refused, or never
sent, added nothing. A client SHOULD say, once, a `remove` the store refuses,
other than `not-found`, and MUST NOT retry it. Re-attaching a removed file is a
new `add`.

## Showing a file

A client fetches a file's bytes from its blob's space's blob store, by
`blob.id`, at `GET /<space>/blobs/<id>`. It decides how to show the file from
`mediaType`, never from the name's extension or from what the route serves: the
route serves only a few image types as their own type, and every other type as
`application/octet-stream`
([files](../../../common/capabilities/files.md#what-the-store-provides)).

A client showing a link to a removed entry shows that the file was removed, and
doesn't fetch it (see [removed entries](FileEntry.md#removed-entries)).

## Offering a change

A client offers a person a removal or a rename of an entry where the store's
`entryRights` says the store would admit it (see
[`FileStoreOutput`](FileStoreOutput.md#facts)), so that it offers nothing the
store would refuse and hides nothing it would allow. Where `entryRights` is
absent, the client offers a change by its own rule, and shows what the store
refuses.

## Mirroring a store

A program that keeps a local copy of a space's files, such as a sync daemon
writing them into a directory, reads `entries`, and writes each entry's bytes to
a file named by the entry's name. The [name rules](FileEntry.md#names) are what
make that safe without renaming: a name is one path segment, and never `.`,
`..`, or hidden. Such a program:

- MUST still refuse a name it can't write, rather than trust that the store
  checked it;
- MUST detect two names that its file system treats as one, as a file system
  that ignores case does, rather than let one file replace the other;
- SHOULD key what it has fetched by entry, which a rename keeps, so that a
  rename moves a file rather than fetching it again: a rename changes an
  entry's `blob`, but never its bytes;
- removes a file, or keeps it, when its entry leaves `entries`, as the program
  documents.

## What a client must not do, in one place

- Hold a file's bytes, or a data URL of them, in a cell.
- Store a blob URL in place of a blob reference.
- Identify a file by its name, which changes, or by its blob, which two entries
  can share. A file is its entry, compared with `equals()`.
- Copy an entry's fields into another record, rather than linking the entry.
- Load the store's view to use a store.

## Open questions

- **An entry no message links.** A client removes what it added for a message
  it did not send, but a client that quits or crashes with a draft open leaves
  that draft's entries in the store, listed like any other. Such an entry is
  acceptable: a store is meant to be reachable and managed directly, through
  its view ([`FileStoreView`](FileStoreView.md)) or a client's own rendering
  of it, where a person can remove it like any other entry. Whether a store
  does anything more about an entry no message links, and how it would know,
  is not decided.
