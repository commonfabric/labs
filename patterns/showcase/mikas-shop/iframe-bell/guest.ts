/**
 * The counter bell. It rings when somebody buys something, and it reads the
 * customer's message aloud to a shopkeeper who cannot read yet. A pattern has
 * no sound of its own, which is the only reason for this frame.
 */

import { connect } from "@commonfabric/pattern-language/guest";

import type { BellContract } from "./contract.ts";

connect<BellContract>().then((shop) => {
  const button = document.querySelector("button")!;
  const ear = document.querySelector("#ear")!;
  const bell = document.querySelector("#bell")!;
  let customers = shop.inputs.customers ?? 0;
  let audio: AudioContext | undefined;
  /** A message that somebody asked to hear before there was a voice. */
  let unread: string | undefined;

  function light(sounding: boolean) {
    button.classList.toggle("sounding", sounding);
  }

  /** Strikes a small brass bell twice. */
  function ring() {
    audio ??= new AudioContext();
    // Without a press in this tab the browser may keep the sound back.
    void audio.resume();
    for (const [pitch, delay] of [[1568, 0], [2093, 0.14]]) {
      for (const [partial, loudness] of [[1, 0.18], [2.76, 0.07]]) {
        const at = audio.currentTime + delay;
        const tone = audio.createOscillator();
        const volume = audio.createGain();
        tone.frequency.value = pitch * partial;
        volume.gain.setValueAtTime(loudness, at);
        volume.gain.exponentialRampToValueAtTime(0.0001, at + 1.1 / partial);
        tone.connect(volume).connect(audio.destination);
        tone.start(at);
        tone.stop(at + 1.2);
      }
    }
    light(true);
    setTimeout(() => light(false), 500);
  }

  function read(text: string) {
    speechSynthesis.cancel();
    const message = new SpeechSynthesisUtterance(text);
    // A voice that is not on the device would send the text to its maker.
    const voices = speechSynthesis.getVoices().filter((v) => v.localService);
    const voice = voices.find((v) => v.default) ??
      voices.find((v) => v.lang.startsWith(navigator.language.slice(0, 2))) ??
      voices[0];
    unread = voice === undefined ? text : undefined;
    if (voice === undefined) return;
    message.voice = voice;
    message.rate = 0.9;
    message.onstart = () => light(true);
    message.onend = message.onerror = () => light(false);
    speechSynthesis.speak(message);
  }

  function show() {
    const text = shop.inputs.text ?? "";
    ear.toggleAttribute("hidden", text === "");
    bell.toggleAttribute("hidden", text !== "");
    button.ariaLabel = text === "" ? "Ring the bell" : "Hear the message";
    const count = shop.inputs.customers ?? 0;
    if (count > customers) ring();
    customers = count;
  }

  button.addEventListener("click", () => {
    const text = shop.inputs.text ?? "";
    if (text === "") ring();
    else read(text);
  });

  // The first request for the voices often finds an empty list and makes the
  // browser load them.
  speechSynthesis.onvoiceschanged = () => {
    if (unread !== undefined && unread === shop.inputs.text) read(unread);
  };
  speechSynthesis.getVoices();
  show();
  shop.onChange(show);
});
