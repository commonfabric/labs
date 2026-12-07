/**
 * The names a host bind hides from the sandbox, and the other spellings a
 * host volume reads as each.
 *
 * A mask covers one directory entry, by name. A volume that ignores case,
 * as macOS volumes do by default, reads `.GIT` as `.git`, so the sandbox
 * would reach the real `.git` through any spelling the mask does not cover.
 * APFS also folds `ſ` to `s`, `K` (the Kelvin sign) to `k`, `ß` to `ss` and
 * the Latin ligatures to their letters; HFS+ ignores some characters
 * altogether, so it reads `.g` + U+200C + `it` as `.git` too. Hidden names are
 * therefore kept to ASCII letters, digits, `.`, `-` and `_`, for which the
 * spellings below are every one a volume that folds case can read as the
 * name, and a volume that ignores characters is found by a probe and
 * refused.
 */

/**
 * The spellings, beside its ASCII case, that some volume reads as each
 * letter or run of letters: every code point in Unicode 15 whose case
 * folding, or upper- or lower-case mapping, is ASCII, and `İ` decomposed.
 * APFS reads all but `ı` and `İ` as the letters; a volume that compares
 * upper-cased names may read those two as `i`.
 */
const NON_ASCII_SPELLINGS: ReadonlyArray<readonly [string, readonly string[]]> =
  [
    ["ffi", ["\uFB03"]], // ﬃ
    ["ffl", ["\uFB04"]], // ﬄ
    ["ff", ["\uFB00"]], // ﬀ
    ["fi", ["\uFB01"]], // ﬁ
    ["fl", ["\uFB02"]], // ﬂ
    ["ss", ["\u00DF", "\u1E9E"]], // ß, ẞ
    ["st", ["\uFB05", "\uFB06"]], // ﬅ, ﬆ
    ["i", ["\u0131", "\u0130", "I\u0307"]], // ı, İ, and İ decomposed
    ["k", ["\u212A"]], // the Kelvin sign
    ["s", ["\u017F"]], // ſ
  ];

/** The most spellings a hidden name may have: a mask is mounted for each the volume reads as it. */
const MAX_HIDDEN_NAME_SPELLINGS = 256;

/** A name of at most 255 characters, as a directory entry is on APFS and ext4. */
const HIDDEN_NAME = /^[A-Za-z0-9._-]{1,255}$/;

/**
 * Helper for `hiddenNameSpellings()` and `requireHiddenMountNames()`: the
 * ways the start of `rest` may be spelled, each with how much of `rest` it
 * spells.
 */
const spellingsOfStart = (
  rest: string,
): Array<{ spelling: string; length: number }> => {
  const first = rest[0];
  const asciiCases = [...new Set([first.toLowerCase(), first.toUpperCase()])];
  return [
    ...asciiCases.map((spelling) => ({ spelling, length: 1 })),
    ...NON_ASCII_SPELLINGS.flatMap(([letters, spellings]) =>
      rest.slice(0, letters.length).toLowerCase() === letters
        ? spellings.map((spelling) => ({ spelling, length: letters.length }))
        : []
    ),
  ];
};

/** How many spellings `hiddenNameSpellings(name)` returns, counted without making them. */
const countSpellings = (name: string): number => {
  const counts = new Array<number>(name.length + 1).fill(0);
  counts[name.length] = 1;
  for (let at = name.length - 1; at >= 0; at--) {
    counts[at] = spellingsOfStart(name.slice(at)).reduce(
      (total, { length }) => total + counts[at + length],
      0,
    );
  }
  return counts[0];
};

/**
 * Every spelling of the hidden name `name` that a volume which folds case
 * may read as `name`, `name` itself first. Only those the host's volume
 * does read as it are masked.
 */
export const hiddenNameSpellings = (name: string): readonly string[] => {
  const from = (at: number): string[] =>
    at === name.length ? [""] : spellingsOfStart(name.slice(at)).flatMap((
      { spelling, length },
    ) => from(at + length).map((tail) => spelling + tail));
  return [...new Set([name, ...from(0)])];
};

/**
 * Whether `component`, one name in a path, is a spelling of the hidden name
 * `name`. Characters a volume may ignore are dropped and the rest composed
 * first, so this errs toward refusing.
 */
export const spellsHiddenName = (name: string, component: string): boolean =>
  hiddenNameSpellings(name).includes(
    component.replace(/\p{Default_Ignorable_Code_Point}/gu, "").normalize(
      "NFC",
    ),
  );

/**
 * Names a volume reads as `name` only if it ignores some characters in
 * names, which gives `name` more spellings than masks can cover:
 *
 * - a zero-width non-joiner after its first character, which HFS+ ignores;
 * - a byte-order mark before it, which exFAT on macOS drops;
 * - a dot after it, which FAT on Linux drops, as exFAT there does by default
 *   and Windows does over SMB;
 * - a space after it, which Windows drops over SMB.
 */
export const hiddenNameIgnoringProbes = (name: string): string[] => [
  `${name.slice(0, 1)}\u200C${name.slice(1)}`,
  `\uFEFF${name}`,
  `${name}.`,
  `${name} `,
];

/**
 * `names`, the names a host bind hides, once each is checked: a single name
 * in the mount's root made of at most 255 ASCII letters, digits, `.`, `-`
 * and `_`,
 * neither `.` nor `..`, with at most {@link MAX_HIDDEN_NAME_SPELLINGS}
 * spellings, and none given twice in any spelling. `label` names the mount
 * in a refusal.
 *
 * A single name, because the mount's root is the one directory above it that
 * a job cannot move. A job that may write a mount may rename any directory
 * inside it; if `a` held a hidden `a/.git`, it could rename `a` while its
 * container runs, and the next container, finding no `a/.git`, would show the
 * one now at the new name.
 *
 * @throws When a name breaks one of those rules.
 */
export const requireHiddenMountNames = (
  label: string,
  names: readonly string[],
): readonly string[] => {
  const seen = new Set<string>();
  for (const name of names) {
    if (!HIDDEN_NAME.test(name) || name === "." || name === "..") {
      throw new Error(
        `${label} may hide only a name in its root, not \`${name}\`, and one made of at most 255 ASCII letters, digits, \`.\`, \`-\` and \`_\``,
      );
    }
    const spellings = countSpellings(name);
    if (spellings > MAX_HIDDEN_NAME_SPELLINGS) {
      throw new Error(
        `${label} may hide only a name with at most ${MAX_HIDDEN_NAME_SPELLINGS} spellings, since a volume that ignores case needs a mask for each; \`${name}\` has ${spellings}`,
      );
    }
    if (seen.has(name.toLowerCase())) {
      throw new Error(`${label} hides \`${name}\` twice`);
    }
    seen.add(name.toLowerCase());
  }
  return names;
};
