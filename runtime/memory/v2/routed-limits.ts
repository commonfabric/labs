/**
 * The routed bounds the SDK applies as well as the frame parser and the
 * toolshed. They are apart from the parser so that the client does not
 * import the parser's codecs.
 */

/** Most `holdings` one frame may name; the router's `HOLDINGS_LIMIT`. */
export const ROUTED_HOLDINGS_LIMIT = 8192;

/**
 * JSON values in one frame by default: the router's default `max_frame_slots`
 * and the toolshed's default `limits.frameSlots`. Also the cap on the
 * toolshed's own inputs, which are not frames (its policy config, the
 * directory snapshot, the epoch ledger's lines and a link agent's flags), as
 * the router applies its default to its own inputs. A frame's cap is the
 * receiver's: the toolshed's `limits.frameSlots` or the SDK's cap learned
 * from `hello.ok.routerFrameSlots`, with this default when it is absent.
 */
export const ROUTED_DEFAULT_SLOT_LIMIT = 150_000;

/**
 * Maximum queued bytes on one ticketed data socket by default, and the
 * default bound on one routed request, on the wire and expanded alike: a
 * toolshed's default `limits.requestBytes` and `limits.requestExpandedBytes`,
 * the SDK's bound when the router advertises none, and the bound on a request
 * sent in legacy (unstreamed) routed framing. The router's `QUEUE_LIMIT`.
 */
export const ROUTED_QUEUE_LIMIT = 4 * 1024 * 1024;

/**
 * Most bytes one streamed routed request may take on the wire, whatever a
 * router advertises: the router protocol's `ROUTER_BODY_LIMIT`, repeated here so
 * that the client does not import the router protocol; a test holds the two
 * equal.
 */
export const ROUTED_BODY_LIMIT = 64 * 1024 * 1024;

/** Byte bounds on one routed request, on the wire and expanded. */
export interface RoutedRequestBounds {
  /**
   * Most bytes of the body on the wire: a text body's UTF-8, or the routed
   * compression envelope.
   */
  readonly raw: number;

  /** Most UTF-8 bytes of the text the body expands to; at least `raw`. */
  readonly expanded: number;
}

/**
 * Most encoded bytes of one part of a message split for a routed peer: a sync
 * the toolshed splits for a client that takes one in parts (`syncPartsV1`),
 * and a watch set the SDK stages in parts (`watchSetPartsV1`). A message is
 * split only when it could not go whole, past the bytes a response (16 MiB
 * expanded when compressed, 8 MiB as text, or 256 MiB and 64 MiB to a client
 * with `routedLargeMessagesV1`) or a request (its connection's request bound)
 * may take, or past the frame cap; a part is well under those, so that the
 * router can send other toolsheds' messages to the client between one sync's
 * parts. A toolshed sends a sync's parts back to back on its socket.
 */
export const ROUTED_PART_BYTES = 1024 * 1024;
