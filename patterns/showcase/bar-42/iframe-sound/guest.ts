/** Plays some bars of the score with one voice louder than the others. */

import { connect } from "@commonfabric/pattern-language/guest";

import type { Contract } from "./contract.ts";
import { firstNote, hertz, tones } from "./tones.mts";

/** Seconds from the press to the first tone. */
const LEAD = 0.15;

connect<Contract>().then((guest) => {
  const play = document.getElementById("play") as HTMLButtonElement;
  const note = document.getElementById("note") as HTMLButtonElement;
  const others = document.getElementById("others") as HTMLInputElement;
  const slow = document.getElementById("slow") as HTMLInputElement;
  const where = document.getElementById("where")!;
  let audio: AudioContext | undefined;
  let quiet: GainNode | undefined;
  let stop: (() => void) | undefined;

  const inputs = () => {
    const { from = 1, to = 1, voice = 0, notes = "" } = guest.inputs;
    return { from, to, voice, notes };
  };

  const render = () => {
    const { from, to, voice } = inputs();
    if (stop === undefined) {
      play.textContent = from === to
        ? `Play bar ${from}`
        : `Play bars ${from} to ${to}`;
    }
    note.disabled = voice === 0;
  };

  /** A soft reed-like tone that swells and fades. */
  function sing(
    context: AudioContext,
    into: AudioNode,
    pitch: number,
    at: number,
    seconds: number,
    level: number,
  ): OscillatorNode {
    const tone = context.createOscillator();
    tone.type = "triangle";
    tone.frequency.value = hertz(pitch);
    const swell = context.createGain();
    swell.gain.setValueAtTime(0, at);
    swell.gain.linearRampToValueAtTime(level, at + 0.05);
    swell.gain.setValueAtTime(level, at + Math.max(0.06, seconds - 0.09));
    swell.gain.linearRampToValueAtTime(0, at + seconds);
    tone.connect(swell).connect(into);
    tone.start(at);
    tone.stop(at + seconds + 0.02);
    return tone;
  }

  function open(): AudioContext {
    audio ??= new AudioContext();
    void audio.resume();
    return audio;
  }

  function begin() {
    const context = open();
    const { from, to, voice, notes } = inputs();
    const beat = slow.checked ? 1 : 0.6;
    const start = context.currentTime + LEAD;
    const own = context.createGain();
    own.gain.value = 0.5;
    own.connect(context.destination);
    quiet = context.createGain();
    quiet.gain.value = voice === 0 ? 0.25 : Number(others.value) / 400;
    quiet.connect(context.destination);
    const sounding = tones(notes, from, to).map((t) =>
      sing(
        context,
        t.voice === voice ? own : quiet!,
        t.pitch,
        start + t.at * beat,
        t.beats * beat,
        t.voice === voice ? 0.5 : 0.35,
      )
    );
    const bars = to - from + 1;
    const timer = setInterval(() => {
      const bar = Math.floor((context.currentTime - start) / beat / 3);
      if (bar >= bars) stop?.();
      else where.textContent = `Bar ${from + Math.max(0, bar)}`;
    }, 100);
    stop = () => {
      clearInterval(timer);
      for (const tone of sounding) tone.stop();
      where.textContent = "";
      stop = undefined;
      render();
    };
    play.textContent = "Stop";
  }

  play.addEventListener("click", () => stop === undefined ? begin() : stop());
  note.addEventListener("click", () => {
    const { from, voice, notes } = inputs();
    const first = firstNote(notes, from, voice);
    if (first === undefined) return;
    const context = open();
    sing(
      context,
      context.destination,
      first.pitch,
      context.currentTime + 0.05,
      1.8,
      0.3,
    );
  });
  others.addEventListener("input", () => {
    if (quiet !== undefined && inputs().voice !== 0) {
      quiet.gain.value = Number(others.value) / 400;
    }
  });
  guest.onChange(() => {
    stop?.();
    render();
  });
  render();
});
