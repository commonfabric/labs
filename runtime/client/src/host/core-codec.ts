/** The render and gesture data that crosses the browser core ABI. */

import type { PresentMessage } from "../protocol/presence.ts";
import type { Bytes, EventMessage, PatternStep } from "../protocol/mod.ts";
import type {
  Change,
  InstanceRef,
  RenderEvent,
  TemplateDef,
  TemplateKey,
} from "../render/mod.ts";

/** A decoded template and the plan constants it references. */
export interface TemplateRegistration {
  readonly key: TemplateKey;
  readonly definition: TemplateDef;
  readonly constants: ReadonlyMap<number, unknown>;
}

/** An absent label keeps a room subscribed without publishing or clearing. */
export type RoomSnapshot =
  | PresentMessage
  | Pick<PresentMessage, "kind" | "room" | "subId">;

/** A core-produced batch of template registrations and DOM commands. */
export interface RenderBatch {
  /** Next stored row deadline, in host clock milliseconds. */
  readonly deadlineMs?: number;

  /** Complete membership across subscriptions when the core includes it. */
  readonly publications?: readonly RoomSnapshot[];

  readonly templates?: readonly TemplateRegistration[];
  readonly changes: readonly Change[];
}

/**
 * A local render batch and, for a durable action, its outbound event and the
 * subscription that owns the gesture. The subscription number is host-side
 * metadata, including for gestures in nested render instances.
 */
export type SubmitResult =
  & RenderBatch
  & (
    | { readonly event?: undefined; readonly wait?: GestureWait }
    | {
      readonly event: EventMessage;
      readonly subId: number;
      readonly wait?: undefined;

      /** The pending events that this one can run before (CLIENT-139). */
      readonly independentOf?: readonly string[];

      /**
       * Whether the event names earlier ones whose changes the core did not know.
       * The core can still replace its message (CLIENT-53).
       */
      readonly unanswered?: boolean;
    }
  );

/** What a painted template belongs to. A press on it has the same address. */
export interface PaintedPlace {
  /** The subscription that shows the template. */
  readonly subId: number;
  readonly space: string;

  /** Empty if the subscription names no instance. */
  readonly instance: string;

  /** The nested patterns of the instance around it, from the outside. */
  readonly path: readonly PatternStep[];
  readonly planHash: string;
  readonly view: number;
  readonly template: number;

  /** The row that the template shows. */
  readonly row?: string;
}

/**
 * A press that uses a value which an earlier press can still change. The host
 * makes the same gesture again when the earlier ones have their answers.
 */
export interface GestureWait {
  readonly subId: number;

  /** Names the press when the host makes the gesture again. */
  readonly number: number;

  /** The identifier of the event that the press can still make. */
  readonly id: string;

  /** Whether the person made one of the earlier presses in the same way. */
  readonly repeats: boolean;

  /** The identifiers of the events of the earlier presses. */
  readonly earlier: readonly string[];
}

/**
 * The browser core's representation of gestures and render batches. Reply
 * decoders receive the success payload after the CRAB header and status.
 * Use `FrameReader` in payload mode to read its UTF-16 text fields.
 * `deliver` reconciles confirmed and pending state together and stages server
 * changes for `tick`. Its reply echoes the applied delivery number and lists
 * the verified plans currently installed.
 * A subscription unsubscribe returns the commands that unmount its instances.
 */
export interface HostCoreCodec {
  /**
   * Encodes one gesture as a CRAB request. The bridge adds the host time.
   * `behind` counts the `Baseline` changes applied since the person made it.
   * `waited` is the number of a press that has waited (`GestureWait`).
   */
  encodeGesture(event: RenderEvent, behind?: number, waited?: number): Bytes;

  /** Asks for the place of each painted template, for the editors in them. */
  encodeLocate(painted: readonly InstanceRef[]): Bytes;

  /** Decodes a place for each template that is still painted. */
  decodeLocate(payload: Bytes): readonly (PaintedPlace | undefined)[];

  /** Decodes a gesture's immediate changes and optional durable event. */
  decodeSubmit(payload: Bytes): SubmitResult;

  /**
   * Decodes changes emitted by `tick` or subscription `unsubscribe`,
   * including registrations for new templates and refusal notices.
   */
  decodeChanges(payload: Bytes): RenderBatch;

  /** Stamps an owned transport fragment with its contiguous core ordinal. */
  encodeDelivery(
    bytes: Bytes,
    ordinal: bigint,
    mode:
      | "live"
      | "answer"
      | "answerWithMounts"
      | "mountReuse"
      | "replacement"
      | "replay"
      | "windowRefusal",
    recovered?: readonly boolean[],
  ): Bytes;

  /**
   * Verifies the applied ordinal before returning the plans that the core
   * holds. The reply to a first leaves out every other version of the pattern
   * that its view shows. The reply to any other delivery has all of them.
   */
  decodeDelivery(
    payload: Bytes,
    ordinal: bigint,
    cancel?: (id: string) => void,
  ): readonly string[];
}
