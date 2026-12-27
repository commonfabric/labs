/**
 * The drawing paper. It follows the pointer or the arrow keys, paints the same
 * round dots as the shop, and sends the whole drawing after each stroke.
 * Crayons, undo and everything else are the shop's own controls.
 */

import { connect } from "@commonfabric/pattern-language/guest";

import {
  between,
  type Dot,
  dropCovered,
  LAYERS,
  onPaper,
  PAPER,
  readPicture,
  width,
  writeLayers,
} from "../crayon.mts";
import type { PaperContract } from "./contract.ts";

connect<PaperContract>().then((shop) => {
  const canvas = document.querySelector("canvas")!;
  const context = canvas.getContext("2d")!;

  /** Finished strokes, oldest first. A stored drawing counts as one. */
  let strokes: Dot[][] = [];
  /** The stroke under way. */
  let stroke: Dot[] | undefined;
  /** The finger, pen or mouse that draws it, or nothing for the arrow keys. */
  let pointer: number | undefined;
  /** Drawings sent and not yet seen again among the inputs. */
  let sent: string[] = [];
  /** The newest drawing that still has to reach the shop. */
  let unsent: string | undefined;
  /** Ends the pause before a drawing goes out again. */
  let hurry = () => {};
  let sending = false;
  let stored = "";
  let undone = shop.inputs.undone ?? 0;
  /** Where the arrow keys have moved the crayon. */
  const crayon = { x: PAPER / 2, y: PAPER / 2, visible: false };

  function paintDot({ x, y, ink, spread }: Dot) {
    context.fillStyle = ink;
    context.beginPath();
    context.arc(x, y, width(spread) / 2, 0, 7);
    context.fill();
  }

  function paint() {
    const pixels = Math.round(canvas.clientWidth * devicePixelRatio);
    if (canvas.width !== pixels) canvas.width = canvas.height = pixels;
    context.setTransform(pixels / PAPER, 0, 0, pixels / PAPER, 0, 0);
    context.clearRect(0, 0, PAPER, PAPER);
    strokes.forEach((dots) => dots.forEach(paintDot));
    stroke?.forEach(paintDot);
    if (crayon.visible) {
      context.strokeStyle = shop.inputs.ink ?? "#333";
      context.lineWidth = 1.5;
      context.beginPath();
      context.arc(crayon.x, crayon.y, stroke ? 5 : 8, 0, 7);
      context.stroke();
    }
  }

  function send() {
    let layers = writeLayers(strokes.flat());
    if (layers.length > LAYERS) {
      strokes = [dropCovered(strokes.flat())];
      layers = writeLayers(strokes.flat());
    }
    // A paper that is full keeps what fits, and the last strokes go.
    while (layers.length > LAYERS) {
      const dots = strokes.flat();
      strokes = [dots.slice(0, Math.floor(dots.length * 0.95))];
      layers = writeLayers(strokes.flat());
    }
    unsent = layers.join("|");
    if (sending) hurry();
    else void deliver();
  }

  /**
   * Hands over one drawing at a time, and always the newest. A child cannot
   * read why a stroke was not stored, so a drawing that did not arrive goes out
   * again, after longer and longer pauses of up to a minute, until the shop takes
   * it or a newer one.
   */
  async function deliver() {
    sending = true;
    for (let refusals = 0; unsent !== undefined;) {
      const picture = unsent;
      unsent = undefined;
      if (sent.at(-1) !== picture) sent.push(picture);
      const outcome = await shop.verbs.drew({ picture });
      if (outcome.kind === "committed") {
        refusals = 0;
        continue;
      }
      if (outcome.kind === "closed") break;
      const pause = Math.min(400 * 2 ** refusals++, 60_000);
      unsent ??= picture;
      await new Promise<void>((resume) => {
        hurry = resume;
        setTimeout(resume, pause);
      });
    }
    sending = false;
  }

  function start(x: number, y: number) {
    stroke = [{
      x: onPaper(x),
      y: onPaper(y),
      ink: shop.inputs.ink ?? "#333",
      spread: shop.inputs.spread ?? 1,
    }];
  }

  function reach(x: number, y: number) {
    const last = stroke?.at(-1);
    if (stroke && last) {
      for (const dot of between(last, x, y)) stroke.push(dot);
    }
  }

  function lift() {
    if (stroke === undefined) return;
    strokes.push(stroke);
    stroke = undefined;
    pointer = undefined;
    send();
    paint();
  }

  function place(event: PointerEvent) {
    const box = canvas.getBoundingClientRect();
    return [
      (event.clientX - box.left) / box.width * PAPER,
      (event.clientY - box.top) / box.height * PAPER,
    ] as const;
  }

  canvas.addEventListener("pointerdown", (event) => {
    if (!event.isPrimary || event.button !== 0 || pointer !== undefined) return;
    // The arrow keys may have a stroke under way.
    lift();
    pointer = event.pointerId;
    canvas.setPointerCapture(pointer);
    crayon.visible = false;
    start(...place(event));
    paint();
  });
  canvas.addEventListener("pointermove", (event) => {
    if (event.pointerId !== pointer) return;
    for (const step of event.getCoalescedEvents()) reach(...place(step));
    paint();
  });
  /** Another finger on the paper does not end the stroke. */
  function release(event: PointerEvent) {
    if (event.pointerId === pointer) lift();
  }
  canvas.addEventListener("pointerup", release);
  canvas.addEventListener("pointercancel", release);

  canvas.addEventListener("keydown", (event) => {
    const step = event.shiftKey ? 16 : 5;
    const [dx, dy] = {
      ArrowLeft: [-step, 0],
      ArrowRight: [step, 0],
      ArrowUp: [0, -step],
      ArrowDown: [0, step],
    }[event.key] ?? [0, 0];
    if (event.key === " ") {
      if (stroke) lift();
      else start(crayon.x, crayon.y);
    } else if (dx === 0 && dy === 0) return;
    event.preventDefault();
    crayon.visible = true;
    crayon.x = onPaper(crayon.x + dx);
    crayon.y = onPaper(crayon.y + dy);
    reach(crayon.x, crayon.y);
    paint();
  });
  canvas.addEventListener("blur", () => {
    crayon.visible = false;
    lift();
    paint();
  });

  /** Follows the stored drawing unless it is one that this paper sent. */
  function follow() {
    const { picture = "", undone: count = 0 } = shop.inputs;
    if (picture !== stored) {
      stored = picture;
      const seen = sent.lastIndexOf(picture);
      if (seen >= 0) sent = sent.slice(seen + 1);
      else {
        sent = [];
        strokes = picture === "" ? [] : [readPicture(picture)];
      }
    }
    if (count > undone && strokes.length > 0) {
      strokes.pop();
      send();
    }
    undone = count;
    paint();
  }

  follow();
  shop.onChange(follow);
  new ResizeObserver(paint).observe(canvas);
});
