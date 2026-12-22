/** Generates typed functions whose results JavaScript itself determines. */

import type { CompiledCase } from "./compiled.ts";
import { evaluateScript, numberText } from "./observation.ts";
import { Random } from "./random.ts";
import { testModule } from "./staging.ts";

type Kind = "number" | "text" | "flag" | "numbers" | "texts";

/** Names in scope, by the type of their value. */
type Scope = Readonly<Record<Kind, readonly string[]>>;

interface Input {
  readonly a: number;
  readonly b: number;
  readonly s: string;
  readonly t: string;
  readonly p: boolean;
  readonly xs: readonly number[];
  readonly ss: readonly string[];
}

const kinds: readonly Kind[] = ["number", "text", "flag", "numbers", "texts"];

const parameters: Scope = {
  number: ["a", "b"],
  text: ["s", "t"],
  flag: ["p"],
  numbers: ["xs"],
  texts: ["ss"],
};

const numberLiterals =
  "0 1 2 3 -1 7 0.1 2.5 -3.5 1e21 1e-7 9007199254740991 100 255".split(" ");
const textLiterals = [
  ..."a|ab| b |A,b,,c|12px|0x1f|ß|é|𝄞z|10|-0|1e3|\n|$&|İ|".split("|"),
].map((text) => JSON.stringify(text));

/** Writes expressions and function bodies from one random sequence. */
class FunctionWriter {
  readonly #random: Random;
  #names = 0;

  constructor(random: Random) {
    this.#random = random;
  }

  #name(prefix: string): string {
    return prefix + this.#names++;
  }

  #leaf(kind: Kind, scope: Scope): string {
    const random = this.#random;
    if (scope[kind].length && random.chance(0.75)) {
      return random.pick(scope[kind]);
    }
    const number = () => `(${random.pick(numberLiterals)})`;
    const text = () => random.pick(textLiterals);
    switch (kind) {
      case "number":
        return number();
      case "text":
        return text();
      case "flag":
        return random.pick(["true", "false"]);
      case "numbers":
        return `[${number()}, ${number()}, ${number()}]`;
      case "texts":
        return `[${text()}, ${text()}]`;
    }
  }

  #callback(
    depth: number,
    scope: Scope,
    from: Kind,
    to: Kind,
    indexed = false,
  ): string {
    const item = this.#name("item");
    const index = this.#name("index");
    let inner = extend(scope, from, item);
    if (indexed) inner = extend(inner, "number", index);
    return `(${item}${indexed ? ", " + index : ""}) => ${
      this.expression(to, depth, inner)
    }`;
  }

  #reducer(depth: number, scope: Scope, from: Kind, to: Kind): string {
    const total = this.#name("total");
    const item = this.#name("item");
    const inner = extend(extend(scope, to, total), from, item);
    return `(${total}, ${item}) => ${this.expression(to, depth, inner)}, ${
      this.#leaf(to, scope)
    }`;
  }

  /** Writes an expression of the given type over the names in scope. */
  expression(kind: Kind, depth: number, scope: Scope): string {
    const random = this.#random;
    if (depth <= 0 || random.chance(0.08)) return this.#leaf(kind, scope);
    const next = depth - 1;
    const n = () => this.expression("number", next, scope);
    const s = () => this.expression("text", next, scope);
    const p = () => this.expression("flag", next, scope);
    const ns = () => this.expression("numbers", next, scope);
    const ss = () => this.expression("texts", next, scope);
    const each = (from: Kind, to: Kind, indexed = false) =>
      this.#callback(next, scope, from, to, indexed);
    const reduce = (from: Kind, to: Kind) =>
      this.#reducer(next, scope, from, to);
    // The checker refuses to compare two literals that differ.
    const compared = (kind: Kind) => {
      const value = this.expression(kind, next, scope);
      const names = value.replaceAll(/"(?:[^"\\]|\\.)*"/g, "");
      return /^(?:"|\(-?\d)/.test(value) && !/\b[a-z]\w*\d/.test(names)
        ? random.pick(scope[kind])
        : value;
    };
    const any = (...choices: string[]) => random.pick(choices);
    const forms: Record<Kind, readonly (() => string)[]> = {
      number: [
        () => `(${n()} ${any("+", "-", "*", "/", "%")} ${n()})`,
        () => `(${n()} ${any("+", "-", "*", "/", "%")} ${n()})`,
        () => `(-${n()})`,
        () => `Math.${any("floor", "ceil", "round", "trunc", "abs")}(${n()})`,
        () => `Math.${any("min", "max")}(${n()}, ${n()})`,
        () => `(${p()} ? ${n()} : ${n()})`,
        () => `${s()}.length`,
        () => `${s()}.${any("indexOf", "lastIndexOf")}(${s()})`,
        () => `(${s()}.codePointAt(${n()}) ?? -1)`,
        () => `${ns()}.length`,
        () => `${ns()}.indexOf(${n()})`,
        () => `(${ns()}.at(${n()}) ?? ${n()})`,
        () => `${ns()}.reduce(${reduce("numbers", "number")})`,
        () => `${ss()}.reduce(${reduce("texts", "number")})`,
        () => `(${ns()}.find(${each("number", "flag")}) ?? ${n()})`,
        () =>
          `${ns()}.${any("findIndex", "findLastIndex")}(${
            each("number", "flag")
          })`,
        () => `Number(${s()})`,
        () => `new Set(${ns()}).size`,
      ],
      text: [
        () => `(${s()} + ${s()})`,
        () => `\`\${${s()}}:\${${n()}}\``,
        () => `String(${n()})`,
        () => `String(${p()})`,
        () => `${s()}.slice(${n()}, ${n()})`,
        () => `${s()}.slice(${n()})`,
        () =>
          `${s()}.${
            any("toUpperCase", "toLowerCase", "trim", "trimStart", "trimEnd")
          }()`,
        () =>
          `${s()}.${any("padStart", "padEnd")}(${random.integer(9)}, ${s()})`,
        () => `${s()}.repeat(${random.integer(4)})`,
        () => `${s()}.replace(${s()}, ${s()})`,
        () => `${s()}.replace(/[a-c]+/gu, ${s()})`,
        () => `(${p()} ? ${s()} : ${s()})`,
        () => `${ss()}.join(${s()})`,
        () => `(${ss()}.at(${n()}) ?? ${s()})`,
        () => `${ns()}.map(${each("number", "text", true)}).join("|")`,
        () => `${ss()}.reduce(${reduce("texts", "text")})`,
        () => `(${n()} % 1000).toFixed(${random.integer(5)})`,
      ],
      flag: [
        () =>
          `(${compared("number")} ${
            any("<", "<=", ">", ">=", "===", "!==")
          } ${n()})`,
        // Text compares by code point in the language, so leave out order.
        () => `(${compared("text")} ${any("===", "!==")} ${s()})`,
        () => `(${p()} ${any("&&", "||")} ${p()})`,
        () => `!${p()}`,
        () => `${s()}.${any("includes", "startsWith", "endsWith")}(${s()})`,
        () => `${ns()}.includes(${n()})`,
        () => `${ns()}.some(${each("number", "flag")})`,
        () => `${ss()}.every(${each("text", "flag")})`,
        () => `Number.${any("isInteger", "isNaN", "isFinite")}(${n()})`,
        () => `new Set(${ss()}).has(${s()})`,
      ],
      numbers: [
        () => `${ns()}.map(${each("number", "number", true)})`,
        () => `${ns()}.filter(${each("number", "flag")})`,
        () => `${ns()}.slice(${n()}, ${n()})`,
        () => `[...${ns()}, ${n()}]`,
        () => `${ns()}.concat(${ns()})`,
        () => {
          // A comparison that answers NaN leaves the order to the engine.
          const [x, y, z] = ["x", "y", "z"].map((name) => this.#name(name));
          return `${ns()}.filter((${x}) => !Number.isNaN(${x})).toSorted((${y}, ${z}) => ${y} === ${z} ? 0 : ${y} ${
            any("<", ">")
          } ${z} ? -1 : 1)`;
        },
        () => `${ns()}.toReversed()`,
        () => `${ss()}.map(${each("text", "number", true)})`,
        () => {
          const item = this.#name("item");
          return `${ns()}.flatMap((${item}) => [${item}, ${n()}])`;
        },
        () => `[...new Set(${ns()})]`,
        () => `(${p()} ? ${ns()} : ${ns()})`,
      ],
      texts: [
        () => `${ss()}.map(${each("text", "text", true)})`,
        () => `${ss()}.filter(${each("text", "flag")})`,
        () => `${s()}.split(${any('","', '""', '"a"', '" "')})`,
        () => `${ns()}.map(${each("number", "text")})`,
        () => `[...${ss()}, ${s()}]`,
        () => `${ss()}.toReversed()`,
        () => `${ss()}.slice(${n()})`,
        () => `(${p()} ? ${ss()} : ${ss()})`,
      ],
    };
    return random.pick(forms[kind])();
  }

  /** Writes the statements of a function that shows every value it computes. */
  body(): string {
    const random = this.#random;
    let scope = parameters;
    const lines: string[] = [];
    const shown: string[] = [];
    for (let count = 3 + random.integer(4); count > 0; count--) {
      const kind = random.pick(kinds);
      const name = this.#name("value");
      lines.push(`const ${name} = ${this.expression(kind, 3, scope)};`);
      shown.push(show(kind, name));
      scope = extend(scope, kind, name);
    }
    if (random.chance(0.3)) {
      lines.push(
        `if (${this.expression("flag", 2, scope)}) return ${shown[0]};`,
      );
    }
    return [...lines, `return ${shown.join(' + "~" + ')};`].join("\n  ");
  }
}

/** Writes the text of a named value. */
function show(kind: Kind, name: string): string {
  switch (kind) {
    case "number":
      return `numberText(${name})`;
    case "text":
      return name;
    case "flag":
      return `String(${name})`;
    case "numbers":
      return `${name}.map((n) => numberText(n)).join(",")`;
    case "texts":
      return `${name}.map((text) => "<" + text + ">").join(",")`;
  }
}

function extend(scope: Scope, kind: Kind, name: string): Scope {
  // A reducer names an array's item by the type of the array.
  const item = kind === "numbers" && !name.startsWith("value")
    ? "number"
    : kind === "texts" && !name.startsWith("value")
    ? "text"
    : kind;
  return { ...scope, [item]: [...scope[item], name] };
}

function drawInput(random: Random): Input {
  return {
    a: random.pick([0, 1, -1, 2, 0.5, -2.5, 1.7, 1e21, 123456789.125]),
    b: random.pick([0, 1, 2.5, -7, -0.6, 10, 1e-7, 4]),
    s: random.pick([
      ..."a|abc|Hello, World|𝄞a𝄞|é|10| 7 |cab b1|ßa|".split("|"),
    ]),
    t: random.pick([..."b|,|a|zz|İ|1|".split("|")]),
    p: random.chance(0.5),
    xs: random.list(4, () => random.pick([3, 1, 2, 0, -4, 2.5, -1.5, 10])),
    ss: random.list(3, () => random.pick([..."b|a|c1|𝄞|A,b|".split("|")])),
  };
}

/** Stages one generated function, called by a handler and by a live view. */
function functionCase(
  id: string,
  random: Random,
): CompiledCase | undefined {
  const compute = `${numberText}
function compute(a: number, b: number, s: string, t: string, p: boolean, xs: readonly number[], ss: readonly string[]): string {
  ${new FunctionWriter(random).body()}
}
`;
  const inputs = Array.from({ length: 6 }, () => drawInput(random));
  const expected = evaluateScript(
    `${compute} return inputs.map((i) => compute(i.a, i.b, i.s, i.t, i.p, i.xs, i.ss));`,
    { inputs },
  ) as string[];
  // `cf test` misreads a lone surrogate in a literal, and long results say
  // little more than short ones.
  if (expected.some((text) => text.length > 4000 || !text.isWellFormed())) {
    return;
  }
  const call = (from: string) =>
    `compute(${
      ["a", "b", "s", "t", "p", "xs", "ss"].map((name) => `${from}.${name}`)
        .join(", ")
    })`;
  return {
    id,
    files: {
      "main.tsx":
        `import { type Default, handler, pattern, type PatternState } from "@commonfabric/pattern-language";
${compute}
type Input = { a: number; b: number; s: string; t: string; p: boolean; xs: number[]; ss: string[] };
type State = { a: Default<number, 0>; b: Default<number, 0>; s: Default<string, "">; t: Default<string, "">; p: Default<boolean, false>; xs: Default<number[], []>; ss: Default<string[], []>; handled: Default<string, ""> };
const run = handler<Input, State>((event, state) => {
  state.a = event.a; state.b = event.b; state.s = event.s; state.t = event.t; state.p = event.p; state.xs = event.xs; state.ss = event.ss;
  state.handled = ${call("event")};
});
export default pattern((state: PatternState<State>) => ({ run: run(state), handled: state.handled, live: ${
          call("state")
        } }));
`,
      "main.test.ts": testModule(
        id,
        inputs.map((input, index) => {
          const text = JSON.stringify(expected[index]);
          return `ada.sends(app.run, ${
            JSON.stringify(input)
          }), ada.sees(app.handled, ${text}), ada.sees(app.live, ${text})`;
        }).join(",\n    "),
      ),
    },
  };
}

/** Generates `count` functions. Equal seeds give equal functions. */
export function functionCases(seed: number, count: number): CompiledCase[] {
  const random = new Random(seed);
  const cases: CompiledCase[] = [];
  while (cases.length < count) {
    const next = functionCase(`function-${seed}-${cases.length}`, random);
    if (next) cases.push(next);
  }
  return cases;
}
