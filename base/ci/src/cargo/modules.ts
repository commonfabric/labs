/**
 * The modules of a Rust target and the files each is written in, read from
 * the target's root source file by the rules Rust finds a module's file by.
 */

import { existsSync } from "@std/fs/exists";
import * as path from "@std/path";

/**
 * One token of Rust source, with comments, whitespace, character literals
 * and lifetimes left out: an identifier, keyword or number, a string
 * literal with its value, or one punctuation character.
 */
export type Token =
  | { kind: "word"; text: string }
  | { kind: "string"; value: string; escaped: boolean }
  | { kind: "punct"; text: string };

/** The modules of a Rust target, as `modulesOf()` reads them. */
export interface ModuleTree {
  /**
   * Each module whose body is in a file of its own, by its path from the
   * root (the root itself under ""), and the files its items are written
   * in: its own files and those they paste in with `include!`. A module
   * declared once for each configuration, each time with a different
   * `path`, lists every one. A module whose body is written inline, such as
   * `mod tests { … }`, is not listed, and its items are in the files of the
   * nearest module that is.
   */
  modules: Map<string, readonly string[]>;

  /**
   * The files among those holding a test: an item marked by an attribute
   * whose path ends in `test`, such as `#[test]` or `#[tokio::test]`.
   */
  tested: Set<string>;
}

/**
 * The modules of the target whose root source file is `root`, with paths
 * as `root` is given, absolute or relative to the working directory.
 *
 * This reads the forms of module the runtime's crates use, by the rules
 * rustc finds them by, and throws for any other. A module's file is beside
 * a crate root or a `mod.rs`, or in a directory named for any other file,
 * each inline module around the declaration adding a directory of its
 * name, or of the path a `path` attribute on it names. A `path` attribute
 * on the declaration names the file instead, relative to the declaring
 * file's directory, or inside an inline module to the directory its
 * children would be in, and that file holds its own modules beside it, as
 * a `mod.rs` does. A file pasted in with `include!("…")` is one of the
 * pasting module's files. What a build writes into `OUT_DIR` is no file of
 * the repository.
 *
 * @throws where a module's file, or a file pasted in, is not where those
 * rules put it, or a module's is in two places, or is a module inside
 * itself, where a literal, comment or bracket is not closed, and for each
 * form this does not follow, naming the file and the form: a `path`
 * attribute given through `cfg_attr`, or a second one on one module; a
 * path written with an escape, or absolute; a test attribute whose path
 * starts or ends with `test` and is not one `tested` counts, or one given
 * through `cfg_attr`; an `include!` of other than one literal in
 * parentheses, or of a file that declares a module or pastes in another;
 * and a module a macro's rules declare or a file they paste in.
 */
export async function modulesOf(root: string): Promise<ModuleTree> {
  const modules = new Map<string, string[]>();
  const tested = new Set<string>();
  const visited = new Set<string>();
  // `around` holds the files of the modules around this one, outermost
  // first.
  const visit = async (
    file: string,
    module: readonly string[],
    directory: string,
    around: readonly string[],
  ) => {
    if (around.includes(file)) {
      throw new Error(`${file} is a module inside itself`);
    }
    const key = `${module.join("::")}\0${file}`;
    if (visited.has(key)) return;
    visited.add(key);
    const read = await readFile(file);
    const listed = modules.getOrInsertComputed(module.join("::"), () => []);
    listed.push(file);
    if (read.tests) tested.add(file);
    for (const pasted of read.included) {
      if (!existsSync(pasted)) {
        throw new Error(`${file} pastes in ${pasted}, which is not there`);
      }
      const inPasted = await readFile(pasted);
      if (inPasted.declared.length > 0 || inPasted.included.length > 0) {
        throw new Error(
          `${pasted}, which ${file} pastes in, declares a module or pastes ` +
            `in a file, which this does not follow`,
        );
      }
      if (!listed.includes(pasted)) listed.push(pasted);
      if (inPasted.tests) tested.add(pasted);
    }
    for (const { name, inline, at } of read.declared) {
      let parent = directory;
      for (const [depth, enclosing] of inline.entries()) {
        parent = enclosing.at === undefined
          ? path.join(parent, enclosing.name)
          : path.join(depth === 0 ? path.dirname(file) : parent, enclosing.at);
      }
      const child = [...module, ...inline.map(({ name }) => name), name];
      if (at !== undefined) {
        const named = path.join(
          inline.length === 0 ? path.dirname(file) : parent,
          at,
        );
        if (!existsSync(named)) {
          throw new Error(
            `${file} declares the module ${name} in ${at}, which is not there`,
          );
        }
        await visit(named, child, path.dirname(named), [...around, file]);
        continue;
      }
      const [found, ...also] = [
        path.join(parent, `${name}.rs`),
        path.join(parent, name, "mod.rs"),
      ].filter((candidate) => existsSync(candidate));
      if (found === undefined || also.length > 0) {
        throw new Error(
          `${file} declares the module ${name}, ` +
            (found === undefined
              ? `whose file is not ${name}.rs or ${name}/mod.rs where Rust ` +
                `would look for it; a module only some configurations build ` +
                `is read as always built`
              : `which has both ${name}.rs and ${name}/mod.rs`),
        );
      }
      await visit(
        found,
        child,
        path.basename(found) === "mod.rs"
          ? path.dirname(found)
          : path.join(parent, name),
        [...around, file],
      );
    }
  };
  await visit(root, [], path.dirname(root), []);
  return { modules, tested };
}

/** An inline module around a declaration. */
interface Inline {
  name: string;

  /** The directory a `path` attribute on it names, as written. */
  at?: string;
}

/** One module a file declares whose body is in another file. */
interface Declaration {
  name: string;

  /** The inline modules around the declaration, outermost first. */
  inline: Inline[];

  /** The file a `path` attribute names for it, as written. */
  at?: string;
}

/**
 * What one file says of the modules: those it declares in other files, the
 * files it pastes in, and whether it holds a test, its macros' rules
 * included.
 */
async function readFile(
  file: string,
): Promise<{ declared: Declaration[]; included: string[]; tests: boolean }> {
  const tokens = rustTokens(await Deno.readTextFile(file), file);
  const declared: Declaration[] = [];
  const included: string[] = [];
  let tests = false;
  // The braces open around the current token: each the inline module it
  // opens, or undefined for any other, such as a function's or a macro's.
  const open: (Inline | undefined)[] = [];
  // The `path` attribute on the item the next tokens declare, if any.
  let marked: string | undefined;
  // Where the rules of the `macro_rules!` the current token is in end.
  let rulesEnd = -1;
  const wordAt = (i: number) => {
    const token = tokens[i];
    return token?.kind === "word" ? token.text : undefined;
  };
  const punct = (i: number, text: string) => {
    const token = tokens[i];
    return token?.kind === "punct" && token.text === text;
  };
  const opening = (i: number) =>
    punct(i, "(") || punct(i, "[") || punct(i, "{");
  const unfollowed = (form: string): never => {
    throw new Error(
      `${file} has ${form}, which the module reading ` +
        `(base/ci/src/cargo/modules.ts) does not follow: extend the reading ` +
        `to follow it as rustc does`,
    );
  };
  // A file a literal names, as rustc reads it.
  const named = (literal: { value: string; escaped: boolean }) => {
    if (literal.escaped) unfollowed("a path written with an escape");
    if (path.isAbsolute(literal.value)) unfollowed("an absolute path");
    return literal.value;
  };
  for (let i = 0; i < tokens.length; i++) {
    const name = wordAt(i + 1);
    const inRules = i < rulesEnd;
    if (punct(i, "#") && (punct(i + 1, "[") || punct(i + 2, "["))) {
      const start = punct(i + 1, "[") ? i + 1 : i + 2;
      const end = closing(tokens, start, file);
      const attribute = tokens.slice(start + 1, end);
      const [first, equals, value] = attribute;
      const last = attributePath(attribute).at(-1) ?? "";
      if (last === "cfg_attr") {
        if (
          givenThrough(attribute).some((given) => {
            const named = attributePath(given).at(-1) ?? "";
            return named === "path" || /^test|test$/.test(named);
          })
        ) unfollowed("a path or a test attribute given through cfg_attr");
      } else if (
        first?.kind === "word" && first.text === "path" &&
        equals?.kind === "punct" && equals.text === "=" &&
        value?.kind === "string"
      ) {
        if (marked !== undefined) unfollowed("two path attributes on one item");
        marked = named(value);
      } else if (last === "test") {
        tests = true;
      } else if (/^test|test$/.test(last)) {
        unfollowed(`the test attribute ${last}`);
      }
      i = end;
    } else if (
      inRules && wordAt(i) === "mod" &&
      (punct(i + 1, "$") ? punct(i + 3, ";") : punct(i + 2, ";"))
    ) {
      unfollowed("a module a macro's rules declare");
    } else if (wordAt(i) === "mod" && name !== undefined && punct(i + 2, ";")) {
      declared.push({
        name: name.replace(/^r#/, ""),
        inline: open.filter((inline) => inline !== undefined),
        ...(marked === undefined ? {} : { at: marked }),
      });
      marked = undefined;
      i += 2;
    } else if (wordAt(i) === "mod" && name !== undefined && punct(i + 2, "{")) {
      open.push({
        name: name.replace(/^r#/, ""),
        ...(marked === undefined ? {} : { at: marked }),
      });
      marked = undefined;
      i += 2;
    } else if (
      wordAt(i) === "macro_rules" && punct(i + 1, "!") &&
      wordAt(i + 2) !== undefined && opening(i + 3)
    ) {
      // What a macro's rules expand to is declared where the macro is used.
      // Their tests are written here all the same.
      rulesEnd = Math.max(rulesEnd, closing(tokens, i + 3, file));
      marked = undefined;
    } else if (wordAt(i) === "include" && punct(i + 1, "!") && opening(i + 2)) {
      const end = closing(tokens, i + 2, file);
      const argument = tokens[i + 3];
      // What a build writes into `OUT_DIR`, named through `env!("OUT_DIR")`.
      const generated = tokens.slice(i + 3, end).some((token, at, inside) => {
        const [bang, open, name] = inside.slice(at + 1, at + 4);
        return token.kind === "word" && token.text === "env" &&
          bang?.kind === "punct" && bang.text === "!" &&
          open?.kind === "punct" && open.text === "(" &&
          name?.kind === "string" && name.value === "OUT_DIR";
      });
      if (inRules) unfollowed("an include! in a macro's rules");
      if (
        punct(i + 2, "(") && argument?.kind === "string" && end === i + 4
      ) {
        included.push(path.join(path.dirname(file), named(argument)));
      } else if (!generated) {
        unfollowed("an include! of other than one literal in parentheses");
      }
      i = end;
    } else if (punct(i, "{")) {
      open.push(undefined);
      marked = undefined;
    } else if (punct(i, "}")) {
      open.pop();
      marked = undefined;
    } else if (punct(i, ";")) {
      marked = undefined;
    }
  }
  return { declared, included, tests };
}

/**
 * The attributes a `cfg_attr(predicate, …)`'s tokens give, those a
 * `cfg_attr` among them gives in their place.
 */
function givenThrough(attribute: readonly Token[]): (readonly Token[])[] {
  const given: Token[][] = [];
  let part: Token[] | undefined;
  let depth = 0;
  for (const token of attribute) {
    if (token.kind === "punct" && ")]}".includes(token.text)) depth--;
    if (depth === 1 && token.kind === "punct" && token.text === ",") {
      part = [];
      given.push(part);
    } else if (depth >= 1) part?.push(token);
    if (token.kind === "punct" && "([{".includes(token.text)) depth++;
  }
  return given.filter((one) => one.length > 0).flatMap((one) =>
    attributePath(one).at(-1) === "cfg_attr" ? givenThrough(one) : [one]
  );
}

/**
 * The path an attribute's tokens open with, as its segments: `tokio::test`
 * for `#[tokio::test(flavor = "multi_thread")]`.
 */
function attributePath(attribute: readonly Token[]): string[] {
  const end = attribute.findIndex((token) =>
    token.kind === "string" || (token.kind === "punct" && token.text !== ":")
  );
  return attribute.slice(0, end === -1 ? attribute.length : end).flatMap((
    token,
  ) => token.kind === "word" ? [token.text] : []);
}

/**
 * The index of the bracket closing the one at `start` in the tokens of
 * `file`.
 */
function closing(
  tokens: readonly Token[],
  start: number,
  file: string,
): number {
  let depth = 0;
  for (let i = start; i < tokens.length; i++) {
    const token = tokens[i]!;
    if (token.kind !== "punct") continue;
    if ("([{".includes(token.text)) depth++;
    if (")]}".includes(token.text) && --depth === 0) return i;
  }
  throw new Error(`${file} has a bracket that is not closed`);
}

/**
 * One token of Rust source at the expression's `lastIndex`, or the opening
 * of a literal or comment whose end `rustTokens()` finds.
 */
const TOKEN = new RegExp(
  [
    String.raw`(?<space>\s+|\/\/[^\n]*)`,
    String.raw`(?<block>\/\*)`,
    String.raw`(?<raw>(?:b|c)?r(?<hashes>#*)")`,
    String.raw`(?<quoted>(?:b|c)?")`,
    // A character literal, or a lifetime or label, which has no closing
    // quote after its first character.
    String
      .raw`(?<quote>'(?:\\(?:u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^\\'])'|')`,
    String.raw`(?<word>(?:r#)?[\p{XID_Start}_]\p{XID_Continue}*|[0-9]\w*)`,
    String.raw`(?<punct>[^])`,
  ].join("|"),
  "uy",
);

/** The tokens of `text`, the Rust source of `file`. */
export function rustTokens(text: string, file: string): Token[] {
  const tokens: Token[] = [];
  TOKEN.lastIndex = 0;
  while (TOKEN.lastIndex < text.length) {
    const { groups } = TOKEN.exec(text)!;
    if (groups!.block !== undefined) {
      let depth = 1;
      let i = TOKEN.lastIndex;
      while (depth > 0) {
        if (i >= text.length) {
          throw new Error(`${file} has a block comment that is not closed`);
        }
        if (text.startsWith("/*", i)) depth++, i += 2;
        else if (text.startsWith("*/", i)) depth--, i += 2;
        else i++;
      }
      TOKEN.lastIndex = i;
    } else if (groups!.raw !== undefined) {
      const close = `"${groups!.hashes}`;
      const end = text.indexOf(close, TOKEN.lastIndex);
      if (end === -1) {
        throw new Error(`${file} has a raw string literal that is not closed`);
      }
      tokens.push({
        kind: "string",
        value: text.slice(TOKEN.lastIndex, end),
        escaped: false,
      });
      TOKEN.lastIndex = end + close.length;
    } else if (groups!.quoted !== undefined) {
      let i = TOKEN.lastIndex;
      let value = "";
      let escaped = false;
      while (text[i] !== '"') {
        if (i >= text.length) {
          throw new Error(`${file} has a string literal that is not closed`);
        }
        if (text[i] === "\\") {
          escaped = true;
          i++;
        }
        value += text[i];
        i++;
      }
      tokens.push({ kind: "string", value, escaped });
      TOKEN.lastIndex = i + 1;
    } else if (groups!.word !== undefined) {
      tokens.push({ kind: "word", text: groups!.word });
    } else if (groups!.punct !== undefined) {
      tokens.push({ kind: "punct", text: groups!.punct });
    }
  }
  return tokens;
}
