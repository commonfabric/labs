/** Moves songs to other keys, and writes, changes and removes one. */

import { button, field, test } from "@commonfabric/pattern-language/test";
import ChordSheet from "./main.tsx";

export const opens = test("puts the chords above their syllables", (t) => {
  const ada = t.owner("Ada");
  const folder = ChordSheet({});
  return [
    ada.presses(button("Down in the Valley")),
    ada.sees(
      folder.words,
      "\nDown in the valley, the valley so low," +
        "\n\nHang your head over, hear the wind blow." +
        "\n\nHear the wind blow, dear,\n\nhear the wind blow," +
        "\n\nHang your head over, hear the wind blow.\n" +
        "\n\nRoses love sunshine, violets love dew," +
        "\n\nAngels in heaven know I love you.",
    ),
    ada.sees(folder.key, "D"),
  ];
});

export const circle = test("goes through twelve keys and comes back", (t) => {
  const ada = t.owner("Ada");
  const folder = ChordSheet({
    songs: [{
      text: "{title: Test}\n{key: C}\n\n[C] [Am7] [E7/G#] [Bbmaj7]",
    }],
  });
  return [
    ada.sees(folder.chords, "C Am7 E7/G# Bbmaj7"),
    ada.presses(button("Half a step up")),
    ada.sees(folder.key, "Db"),
    ada.sees(folder.chords, "Db Bbm7 F7/A Cbmaj7"),
    ada.presses(button("Half a step up")),
    ada.sees(folder.chords, "D Bm7 F#7/A# Cmaj7"),
    ada.presses(button("Half a step up")),
    ada.sees(folder.chords, "Eb Cm7 G7/B Dbmaj7"),
    ada.presses(button("Half a step up")),
    ada.sees(folder.chords, "E C#m7 G#7/B# Dmaj7"),
    ada.presses(button("Half a step up")),
    ada.sees(folder.chords, "F Dm7 A7/C# Ebmaj7"),
    ada.presses(button("Half a step up")),
    // The bass would be C with two sharps. It gets the plain name.
    ada.sees(folder.key, "F#"),
    ada.sees(folder.chords, "F# D#m7 A#7/D Emaj7"),
    ada.presses(button("Half a step up")),
    ada.sees(folder.chords, "G Em7 B7/D# Fmaj7"),
    ada.presses(button("Half a step up")),
    ada.sees(folder.chords, "Ab Fm7 C7/E Gbmaj7"),
    ada.presses(button("Half a step up")),
    ada.sees(folder.chords, "A F#m7 C#7/E# Gmaj7"),
    ada.presses(button("Half a step up")),
    ada.sees(folder.chords, "Bb Gm7 D7/F# Abmaj7"),
    ada.presses(button("Half a step up")),
    ada.sees(folder.chords, "B G#m7 D#7/G Amaj7"),
    ada.presses(button("Half a step up")),
    ada.sees(folder.chords, "C Am7 E7/G# Bbmaj7"),
    ada.presses(button("Half a step down")),
    ada.sees(folder.key, "B"),
  ];
});

export const minor = test("moves a song in a minor key", (t) => {
  const ada = t.owner("Ada");
  const folder = ChordSheet({
    songs: [{
      text: "{title: Test}\n{key: Am}\n\n[Am] [G] [E7] [Dm6] [Bm7b5]",
    }],
  });
  return [
    ada.presses(button("Key of Ebm")),
    ada.sees(folder.chords, "Ebm Db Bb7 Abm6 Fm7b5"),
    ada.presses(button("Key of F#m")),
    ada.sees(folder.chords, "F#m E C#7 Bm6 G#m7b5"),
    ada.presses(button("Key of Dm")),
    ada.sees(folder.chords, "Dm C A7 Gm6 Em7b5"),
  ];
});

export const ownName = test("gives a key back the name it had", (t) => {
  const ada = t.owner("Ada");
  const folder = ChordSheet({
    songs: [{ text: "{title: Test}\n{key: Gb}\n\n[Gb] [Cb] [Db7]" }],
  });
  return [
    ada.presses(button("Key of D")),
    ada.sees(folder.chords, "D G A7"),
    ada.presses(button("Key of Gb")),
    ada.sees(folder.chords, "Gb Cb Db7"),
  ];
});

export const kinds = test("moves every kind of chord and no word", (t) => {
  const ada = t.owner("Ada");
  const folder = ChordSheet({
    songs: [{
      text: "{title: Test}\n{key: Bb}\n\n" +
        "[B♭6/9] [Ebm(maj7)] [F7sus4]\n[D+] [A°7] [Cadd9/E]\n" +
        "[Chorus] [N.C.] [Gm7] [Bridge]\nNo chord [here",
    }],
  });
  return [
    ada.presses(button("Key of A")),
    ada.sees(
      folder.chords,
      "A6/9 Dm(maj7) E7sus4\nC#+ G#°7 Badd9/D#\n" +
        "Chorus N.C. F#m7 Bridge\n",
    ),
    ada.sees(folder.words, "\n\n\nNo chord [here"),
  ];
});

export const quick = test("counts each of three quick presses", (t) => {
  const ada = t.owner("Ada");
  const folder = ChordSheet({});
  return [
    // The page can send several presses before it shows the first one.
    ada.sends(folder.move, { by: -1 }),
    ada.sends(folder.move, { by: -1 }),
    ada.sends(folder.move, { by: -1 }),
    ada.sees(folder.key, "E"),
    // Another song starts in its own key.
    ada.presses(button("Greensleeves")),
    ada.sees(folder.key, "Am"),
  ];
});

export const narrow = test("breaks a long line with its chords", (t) => {
  const ada = t.owner("Ada");
  const folder = ChordSheet({
    songs: [{
      text: "{title: Test}\r\n{key: C}\r\n\r\n[C]One two three four five six " +
        "seven [F]eight nine ten [G7]eleven\r\n{comment: Chorus}\r\n[Cmaj7]A[Dm7]lone",
    }],
  });
  return [
    ada.sees(
      folder.words,
      "\nOne two three four five six seven eight\n\nnine ten eleven\n\n" +
        "\nA     lone",
    ),
    ada.sees(
      folder.chords,
      "C                                 F\n\n         G7\n\nChorus\n" +
        "Cmaj7 Dm7\n",
    ),
  ];
});

export const writes = test("writes a song and changes its key", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const folder = ChordSheet({ songs: [] });
  return [
    ada.presses(button("+ New song")),
    ada.fills(field("Song"), "[G]Hello"),
    ada.sends(folder.save, { text: "[G]Hello" }).refused("handler"),
    ada.fills(field("Song"), "{title: Hello}\n{key: G}\n[G]Hello, [Em]moon"),
    ada.presses(button("Keep this song")),
    ada.sees(folder.titles, ["Hello"]),

    // One tab moves the song. Everybody sees the key that is written down.
    ada.presses(button("Key of Bb")),
    ben.sees(folder.key, "G"),
    ada.presses(button("Write it down in this key")),
    ben.sees(folder.key, "Bb"),
    ben.sees(folder.chords, "Bb     Gm\n"),
    ada.sees(folder.chords, "Bb     Gm\n"),
  ];
});

export const twice = test("writes the key down once for two people", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const folder = ChordSheet({
    songs: [{ text: "{title: Test}\n{key: C}\n[C]La [G7]la" }],
  });
  return [
    ada.presses(button("Key of D")),
    ben.presses(button("Key of D")),
    // Ben's page still shows the song in C when he presses.
    ada.sends(folder.keepKey, ({ read }) => ({
      song: read(folder.songs)[0],
      key: "D",
    })),
    ben.sends(folder.keepKey, ({ read }) => ({
      song: read(folder.songs)[0],
      key: "D",
    })),
    ada.sees(folder.chords, "D  A7\n"),
    ben.sees(folder.chords, "D  A7\n"),
  ];
});

export const long = test("keeps no song that is too long", (t) => {
  const ada = t.owner("Ada");
  const folder = ChordSheet({ songs: [] });
  return [
    // Two hundred chords are more than the page can work on.
    ada.sends(folder.save, {
      text: "{title: La}\n{key: C}\n" +
        "[C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C]" +
        "[C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C]" +
        "[C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C]" +
        "[C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C]" +
        "[C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C]" +
        "[C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C]" +
        "[C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C]" +
        "[C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C]" +
        "[C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C]" +
        "[C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C][C]",
    }).refused("handler"),
  ];
});

export const removes = test("keeps a text while others remove it", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const folder = ChordSheet({
    songs: [
      { text: "{title: One}\n{key: G}\n[G]One" },
      { text: "{title: Two}\n{key: D}\n[D]Two" },
    ],
  });
  return [
    ada.presses(button("Two")),
    // A song that is saved begins in the key that it is written in.
    ada.presses(button("Half a step up")),
    ada.presses(button("Change the song")),
    ben.presses(button("Two")),
    ben.presses(button("Take it out")),
    ben.sees(folder.titles, ["One"]),
    ben.sees(folder.key, "G"),
    ada.fills(field("Song"), "{title: Two}\n{key: E}\n[E]Two"),
    ada.presses(button("Keep this song")),
    ada.sees(folder.titles, ["One", "Two"]),
    ada.sees(folder.key, "E"),

    ben.presses(button("Put it back")),
    ben.sees(folder.titles, ["One", "Two", "Two"]),
    ben.sees(folder.key, "D"),
    ben.lacks(button("Put it back")),
  ];
});

export const reads = test("lets a reader move a song for themselves", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const folder = ChordSheet({});
  return [
    cleo.presses(button("Half a step up")),
    cleo.sees(folder.key, "Ab"),
    ada.sees(folder.key, "G"),
  ];
});

export const strange = test("moves a song only to a key", (t) => {
  const ada = t.owner("Ada");
  const folder = ChordSheet({
    songs: [{ text: "{title: Test}\n{key: C}\n[C]La [G7]la" }],
  });
  return [
    ada.sends(folder.keepKey, ({ read }) => ({
      song: read(folder.songs)[0],
      key: "hello",
    })).refused("handler"),
    // A song in C does not become a minor one.
    ada.sends(folder.keepKey, ({ read }) => ({
      song: read(folder.songs)[0],
      key: "Dm",
    })).refused("handler"),
    ada.sees(folder.chords, "C  G7\n"),
    ada.sends(folder.keepKey, ({ read }) => ({
      song: read(folder.songs)[0],
      key: "Ab",
    })),
    ada.sees(folder.key, "Ab"),
  ];
});
