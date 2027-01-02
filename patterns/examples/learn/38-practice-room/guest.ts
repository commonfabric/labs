/**
 * Clicks and swings. The sound is why this part is a frame: a native view can
 * play no sound at a time that it chooses. Everything else stays on the page.
 *
 * The page loads `guest.js`, which holds this file and its imports. After a
 * change, build it again with `deno task bundle-iframe-guests`.
 */

import { connect } from "@commonfabric/pattern-language/guest";

import { type Pulse, takeBeats } from "./beats.mts";
import type { MetronomeContract } from "./contract.ts";

/** Clicks are given to the sound card this many seconds before they sound. */
const AHEAD = 0.2;

/** One short click. The sound card starts it at exactly `at`. */
function click(audio: AudioContext, at: number, accent: boolean) {
  const tone = audio.createOscillator();
  const loudness = audio.createGain();
  tone.frequency.value = accent ? 1600 : 1000;
  loudness.gain.setValueAtTime(accent ? 0.6 : 0.4, at);
  loudness.gain.exponentialRampToValueAtTime(0.001, at + 0.06);
  tone.connect(loudness).connect(audio.destination);
  tone.start(at);
  tone.stop(at + 0.07);
}

connect<MetronomeContract>().then((page) => {
  const toggle = document.getElementById("toggle")!;
  const lights = document.getElementById("lights")!;
  const arm = document.getElementById("arm")!;
  const weight = document.getElementById("weight")!;
  const problem = document.getElementById("problem")!;
  const still = matchMedia("(prefers-reduced-motion: reduce)");

  let audio: AudioContext | undefined;
  let stop: (() => void) | undefined;

  // An input can be missing for a moment, for example while the page loads.
  const tempo = () => page.inputs.tempo ?? 60;
  const beats = () => page.inputs.beats ?? 4;

  /** Draws what depends on the page's values. Runs after each change. */
  function draw() {
    while (lights.childElementCount > beats()) lights.lastChild!.remove();
    while (lights.childElementCount < beats()) {
      lights.append(document.createElement("i"));
    }
    // As on a wooden metronome, a high weight makes a slow beat.
    const height = 24 + (tempo() - 30) * 0.3;
    weight.setAttribute("transform", `translate(0 ${height})`);
  }

  function start() {
    // A browser allows sound after a press in this frame. So the button is
    // here too, and not on the page.
    const context = audio ??= new AudioContext();
    void context.resume();
    const began = context.currentTime + 0.1;
    const pulse: Pulse = { at: began, place: 0 };
    const sounding: Pulse[] = [];
    let side = 1;

    // This timer may come late. It only has to come before `AHEAD` is over.
    const timer = setInterval(() => {
      const now = context.currentTime;
      const due = takeBeats(pulse, now, now + AHEAD, tempo(), beats());
      for (const beat of due) {
        click(context, beat.at, beat.place === 0);
        sounding.push(beat);
      }
    }, 50);

    let frame = requestAnimationFrame(function swing() {
      const now = context.currentTime;
      while (sounding.length > 1 && sounding[1].at <= now) {
        sounding.shift();
        side = -side;
      }
      const beat = sounding[0];
      if (beat !== undefined && beat.at <= now) {
        [...lights.children].forEach((light, place) =>
          light.classList.toggle("now", place === beat.place)
        );
        const share = Math.min(1, (now - beat.at) * tempo() / 60);
        const angle = still.matches ? 0 : 20 * side * Math.cos(Math.PI * share);
        arm.style.transform = `rotate(${angle}deg)`;
      }
      frame = requestAnimationFrame(swing);
    });

    toggle.textContent = "Stop";
    problem.textContent = "";

    return async () => {
      clearInterval(timer);
      cancelAnimationFrame(frame);
      stop = undefined;
      toggle.textContent = "Start";
      arm.style.transform = "";
      for (const light of lights.children) light.classList.remove("now");
      const seconds = Math.round(Math.max(0, context.currentTime - began));
      void context.suspend();
      // The page runs its handler, and the answer says whether it accepted.
      const outcome = await page.verbs.stopped({ seconds });
      if (outcome.kind !== "committed") {
        problem.textContent = "The time was not counted.";
      }
    };
  }

  toggle.addEventListener("click", () => {
    if (stop === undefined) stop = start();
    else stop();
  });
  page.onChange(draw);
  draw();
});
