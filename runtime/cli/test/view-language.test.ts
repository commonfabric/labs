/**
 * Language selection: declarative metadata covers filenames, aliases,
 * shebangs, and signatures, with plain text when none match. Transformed
 * compiler output selects TypeScript through a separate path. `languageMatchingSources` falls back from
 * filenames to content evidence, and `diffSemanticsFor` composes the diff view's
 * semantic layer from the languages present, scoped to each one's files.
 */

import { assert, assertEquals, assertThrows } from "@std/assert";
import { expect } from "@std/expect";
import { join } from "@std/path";
import {
  _internal as languageInternals,
  decodeLanguageInput,
  diffSemanticsFor,
  filenameSettlesLanguage,
  indexLanguagesByName,
  languageForFile,
  languageForName,
  languageForSource,
  languageForTransformedOutput,
  languageIds,
  languageMatchingSources,
  type LanguageMetadata,
  languageNames,
  metadataMatchesSharedExtension,
  metadataNamesFilename,
  metadataPatternMatchesFilename,
  prepareLanguages,
  renderedLinesFor,
} from "../lib/view/languages/language.ts";
import type { LanguageDecoder } from "../lib/view/languages/decoder.ts";
import { typeScriptLanguage } from "../lib/view/languages/typescript/language.ts";
import { markdownLanguage } from "../lib/view/languages/markdown/language.ts";
import {
  jsoncLanguage,
  jsonLanguage,
  jsonLinesLanguage,
} from "../lib/view/languages/json/language.ts";
import { yamlLanguage } from "../lib/view/languages/yaml/language.ts";
import {
  bazelignoreLanguage,
  dockerignoreLanguage,
  gitignoreLanguage,
} from "../lib/view/languages/ignore/language.ts";
import { pythonLanguage } from "../lib/view/languages/python/language.ts";
import {
  goLanguage,
  goModLanguage,
  goSumLanguage,
} from "../lib/view/languages/go/language.ts";
import { swiftLanguage } from "../lib/view/languages/swift/language.ts";
import { kotlinLanguage } from "../lib/view/languages/kotlin/language.ts";
import { rustLanguage } from "../lib/view/languages/rust/language.ts";
import { tomlLanguage } from "../lib/view/languages/toml/language.ts";
import { hclLanguage } from "../lib/view/languages/hcl/language.ts";
import {
  cFamilyHeaderLanguage,
  cLanguage,
  cppLanguage,
  cudaLanguage,
} from "../lib/view/languages/c-family/language.ts";
import { starlarkLanguage } from "../lib/view/languages/starlark/language.ts";
import { bazelrcLanguage } from "../lib/view/languages/bazelrc/language.ts";
import { cssLanguage } from "../lib/view/languages/css/language.ts";
import { shellLanguage } from "../lib/view/languages/shell/language.ts";
import { htmlLanguage } from "../lib/view/languages/html/language.ts";
import { makeLanguage } from "../lib/view/languages/make/language.ts";
import { dockerfileLanguage } from "../lib/view/languages/dockerfile/language.ts";
import { propertiesLanguage } from "../lib/view/languages/properties/language.ts";
import { gitConfigLanguage } from "../lib/view/languages/git-config/language.ts";
import { proguardLanguage } from "../lib/view/languages/proguard/language.ts";
import { directiveLanguage } from "../lib/view/languages/directive/language.ts";
import { iniLanguage } from "../lib/view/languages/ini/language.ts";
import { orgLanguage } from "../lib/view/languages/org/language.ts";
import {
  csvLanguage,
  datLanguage,
  tsvLanguage,
} from "../lib/view/languages/table/language.ts";
import { gitAttributesLanguage } from "../lib/view/languages/gitattributes/language.ts";
import { leanLanguage } from "../lib/view/languages/lean/language.ts";
import { leanToolchainLanguage } from "../lib/view/languages/lean-toolchain/language.ts";
import { dotLanguage } from "../lib/view/languages/dot/language.ts";
import { dotenvLanguage } from "../lib/view/languages/dotenv/language.ts";
import { assemblyLanguage } from "../lib/view/languages/assembly/language.ts";
import { sqlLanguage } from "../lib/view/languages/sql/language.ts";
import { systemdLanguage } from "../lib/view/languages/systemd/language.ts";
import { xmlLanguage } from "../lib/view/languages/xml/language.ts";
import { authorizedKeysLanguage } from "../lib/view/languages/authorized-keys/language.ts";
import { binaryLanguage } from "../lib/view/languages/binary/language.ts";
import { plainTextLanguage } from "../lib/view/languages/plain-text/language.ts";
import {
  buildDiffDocument,
  type DiffMaps,
  type DiffWorkspace,
} from "../lib/view/diffdoc.ts";
import { parseDiff } from "../lib/view/diff.ts";
import type { Line } from "../lib/view/model.ts";
import { describe, it, test } from "@commonfabric/test-support/test";

await prepareLanguages([typeScriptLanguage]);

test("languageForFile: named files resolve and missing names use plain text", () => {
  for (const ts of ["a.ts", "a.tsx", "a.mts", "a.cts", "a.js", "a.jsx"]) {
    assertEquals(languageForFile(ts).id, "typescript", ts);
  }
  for (const name of ["a.mtsx", "a.ctsx", "a.mjsx", "a.cjsx"]) {
    assertEquals(languageForFile(name).id, "plain-text", name);
  }
  assertEquals(languageForFile("README.md").id, "markdown");
  assertEquals(languageForFile("deno.jsonc").id, "jsonc");
  assertEquals(languageForFile("workflow.yml").id, "yaml");
  assertEquals(languageForFile("script.py").id, "python");
  expect(languageForFile("asset.png").id).toBe("binary");
  expect(languageForFile("payload.bin").id).toBe("binary");
  assertEquals(languageForFile("notes.xyz").id, "plain-text");
  assertEquals(languageForFile("LICENSE").id, "plain-text");
  // A version file is plain text by name, whatever its content looks like.
  assertEquals(
    languageForSource(".bazelversion", "<?xml 8.3.1").id,
    "plain-text",
  );
  assertEquals(languageForFile(undefined).id, "plain-text");
  assertEquals(languageForTransformedOutput().id, "typescript");
});

test("language metadata matches extensions, exact names, and compound patterns", () => {
  const metadata: LanguageMetadata = {
    extensions: [".demo"],
    filenames: ["BUILD"],
    filenamePatterns: [/^Dockerfile\..+$/i],
    aliases: ["example"],
    interpreters: ["example-runner"],
    signatures: [],
    sharedExtensions: [{
      extension: ".shared",
      content: (text) => text.startsWith("demo:"),
    }],
  };

  assert(metadataNamesFilename(metadata, "/repo/source.DEMO"));
  assert(metadataNamesFilename(metadata, "/repo/BUILD"));
  assert(!metadataNamesFilename(metadata, "containers/Dockerfile.x86_64"));
  assert(
    metadataPatternMatchesFilename(metadata, "containers/Dockerfile.x86_64"),
  );
  assert(
    metadataPatternMatchesFilename(metadata, "containers/DOCKERFILE.debug"),
  );
  assert(!metadataPatternMatchesFilename(metadata, "/repo/BUILD"));
  for (const name of ["/repo/build", "/repo/demo", undefined]) {
    assert(!metadataNamesFilename(metadata, name));
    assert(!metadataPatternMatchesFilename(metadata, name));
  }
});

test("language metadata claims a shared extension only with its evidence", () => {
  const metadata: LanguageMetadata = {
    extensions: [],
    filenames: [],
    filenamePatterns: [],
    aliases: [],
    interpreters: [],
    signatures: [],
    sharedExtensions: [{
      extension: ".shared",
      content: (text) => text.startsWith("demo:"),
    }],
  };

  assert(!metadataNamesFilename(metadata, "/repo/source.shared"));
  assert(
    metadataMatchesSharedExtension(metadata, "/repo/source.shared", "demo:"),
  );
  assert(
    metadataMatchesSharedExtension(metadata, "/repo/source.SHARED", "demo:"),
  );
  assert(
    !metadataMatchesSharedExtension(metadata, "/repo/source.shared", "other"),
  );
  assert(
    !metadataMatchesSharedExtension(metadata, "/repo/source.other", "demo:"),
  );
  assert(!metadataMatchesSharedExtension(metadata, undefined, "demo:"));
});

test("filenameSettlesLanguage: a name settles only when a language claims it", () => {
  // LICENSE is plain text by name, so it settles as much as a JSON file does.
  for (
    const name of ["a.json", "LICENSE", "containers/Dockerfile.debug"]
  ) {
    assert(filenameSettlesLanguage(name), name);
  }
  for (const name of ["notes.xyz", "script", undefined]) {
    assert(!filenameSettlesLanguage(name), String(name));
  }
  // A template settles exactly when its host's name does.
  assert(filenameSettlesLanguage("deploy.sh.j2"));
  assert(!filenameSettlesLanguage("notes.xyz.j2"));
});

test("languageForFile: named JavaScript uses the TypeScript-family parser", () => {
  const source = "export const answer = 42;\n";
  const doc = languageForFile("answer.js").parseDocument(source, "answer.js");
  assertEquals(doc.text, source);
  assert(doc.lines[0].spans.some((span) => span.cls === "storageKeyword"));
});

test("languageForName: identifiers and aliases resolve explicit overrides", () => {
  assertEquals(languageForName("typescript"), typeScriptLanguage);
  assertEquals(languageForName("js"), typeScriptLanguage);
  assertEquals(languageForName("markdown"), markdownLanguage);
  assertEquals(languageForName("md"), markdownLanguage);
  assertEquals(languageForName("json"), jsonLanguage);
  assertEquals(languageForName("jsonc"), jsoncLanguage);
  assertEquals(languageForName("json-lines"), jsonLinesLanguage);
  assertEquals(languageForName("jsonl"), jsonLinesLanguage);
  assertEquals(languageForName("ndjson"), jsonLinesLanguage);
  assertEquals(languageForName("yaml"), yamlLanguage);
  assertEquals(languageForName("yml"), yamlLanguage);
  expect(languageForName("gitignore")).toBe(gitignoreLanguage);
  expect(languageForName("dockerignore")).toBe(dockerignoreLanguage);
  expect(languageForName("bazelignore")).toBe(bazelignoreLanguage);
  assertEquals(languageForName("python"), pythonLanguage);
  assertEquals(languageForName("py"), pythonLanguage);
  assertEquals(languageForName("go"), goLanguage);
  assertEquals(languageForName("golang"), goLanguage);
  assertEquals(languageForName("go-mod"), goModLanguage);
  assertEquals(languageForName("gowork"), goModLanguage);
  assertEquals(languageForName("go-sum"), goSumLanguage);
  assertEquals(languageForName("swift"), swiftLanguage);
  assertEquals(languageForName("kotlin"), kotlinLanguage);
  assertEquals(languageForName("kt"), kotlinLanguage);
  assertEquals(languageForName("rust"), rustLanguage);
  assertEquals(languageForName("rs"), rustLanguage);
  assertEquals(languageForName("toml"), tomlLanguage);
  assertEquals(languageForName("hcl"), hclLanguage);
  assertEquals(languageForName("opentofu"), hclLanguage);
  assertEquals(languageForName("terraform"), hclLanguage);
  assertEquals(languageForName("lean"), leanLanguage);
  assertEquals(languageForName("lean4"), leanLanguage);
  assertEquals(languageForName("lean-toolchain"), leanToolchainLanguage);
  assertEquals(languageForName("c"), cLanguage);
  assertEquals(languageForName("cpp"), cppLanguage);
  assertEquals(languageForName("c++"), cppLanguage);
  assertEquals(languageForName("cuda"), cudaLanguage);
  assertEquals(languageForName("h"), cFamilyHeaderLanguage);
  assertEquals(languageForName("starlark"), starlarkLanguage);
  assertEquals(languageForName("bazel"), starlarkLanguage);
  assertEquals(languageForName("bzl"), starlarkLanguage);
  assertEquals(languageForName("bazelrc"), bazelrcLanguage);
  assertEquals(languageForName("css"), cssLanguage);
  assertEquals(languageForName("shell"), shellLanguage);
  assertEquals(languageForName("sh"), shellLanguage);
  assertEquals(languageForName("bash"), shellLanguage);
  assertEquals(languageForName("html"), htmlLanguage);
  assertEquals(languageForName("make"), makeLanguage);
  assertEquals(languageForName("makefile"), makeLanguage);
  assertEquals(languageForName("mk"), makeLanguage);
  assertEquals(languageForName("dockerfile"), dockerfileLanguage);
  assertEquals(languageForName("docker"), dockerfileLanguage);
  assertEquals(languageForName("containerfile"), dockerfileLanguage);
  assertEquals(languageForName("properties"), propertiesLanguage);
  assertEquals(languageForName("java-properties"), propertiesLanguage);
  assertEquals(languageForName("proguard"), proguardLanguage);
  assertEquals(languageForName("r8"), proguardLanguage);
  assertEquals(languageForName("ini"), iniLanguage);
  assertEquals(languageForName("dosini"), iniLanguage);
  assertEquals(languageForName("gitattributes"), gitAttributesLanguage);
  assertEquals(languageForName("dot"), dotLanguage);
  assertEquals(languageForName("graphviz"), dotLanguage);
  assertEquals(languageForName("dotenv"), dotenvLanguage);
  assertEquals(languageForName("git-config"), gitConfigLanguage);
  assertEquals(languageForName("gitmodules"), gitConfigLanguage);
  assertEquals(languageForName("systemd"), systemdLanguage);
  assertEquals(languageForName("systemd-unit"), systemdLanguage);
  assertEquals(languageForName("xml"), xmlLanguage);
  assertEquals(languageForName("svg"), xmlLanguage);
  assertEquals(languageForName("plist"), xmlLanguage);
  assertEquals(languageForName("org"), orgLanguage);
  assertEquals(languageForName("orgmode"), orgLanguage);
  assertEquals(languageForName("nginx"), directiveLanguage);
  assertEquals(languageForName("netdata"), directiveLanguage);
  expect(languageForName("csv")).toBe(csvLanguage);
  expect(languageForName("tsv")).toBe(tsvLanguage);
  expect(languageForName("dat")).toBe(datLanguage);
  expect(languageForName("assembly")).toBe(assemblyLanguage);
  expect(languageForName("asm")).toBe(assemblyLanguage);
  assertEquals(languageForName("sql"), sqlLanguage);
  expect(languageForName("authorized-keys")).toBe(authorizedKeysLanguage);
  expect(languageForName("ssh-public-key")).toBe(authorizedKeysLanguage);
  expect(languageForName("jinja")?.id).toBe("jinja");
  expect(languageForName("j2")).toBe(languageForName("jinja"));
  expect(languageForName("terraform-template")?.id).toBe("terraform-template");
  expect(languageForName("tftpl")).toBe(languageForName("terraform-template"));
  expect(languageForName("binary")).toBe(binaryLanguage);
  expect(languageForName("bytes")).toBe(binaryLanguage);
  assertEquals(languageForName("plain-text"), plainTextLanguage);
  assertEquals(languageForName("plaintext"), plainTextLanguage);
  assertEquals(languageForName("TypeScript"), undefined);
  assertEquals(languageForName("ruby"), undefined);
  expect(languageIds()).toEqual([
    "typescript",
    "markdown",
    "jsonc",
    "json",
    "json-lines",
    "yaml",
    "gitignore",
    "dockerignore",
    "bazelignore",
    "python",
    "go",
    "go-mod",
    "go-sum",
    "swift",
    "kotlin",
    "rust",
    "toml",
    "hcl",
    "lean",
    "lean-toolchain",
    "c",
    "cpp",
    "cuda",
    "c-family-header",
    "starlark",
    "bazelrc",
    "css",
    "shell",
    "make",
    "dockerfile",
    "properties",
    "ini",
    "dot",
    "dotenv",
    "git-config",
    "systemd",
    "proguard",
    "gitattributes",
    "linker-script",
    "html",
    "xml",
    "org",
    "directive",
    "csv",
    "tsv",
    "dat",
    "assembly",
    "sql",
    "authorized-keys",
    "jinja",
    "terraform-template",
    "binary",
    "plain-text",
  ]);
  expect(languageNames()).toEqual([
    "typescript",
    "ts",
    "javascript",
    "js",
    "markdown",
    "md",
    "jsonc",
    "json",
    "json-lines",
    "jsonl",
    "ndjson",
    "yaml",
    "yml",
    "gitignore",
    "dockerignore",
    "bazelignore",
    "python",
    "py",
    "go",
    "golang",
    "go-mod",
    "gomod",
    "gowork",
    "go-sum",
    "gosum",
    "swift",
    "kotlin",
    "kt",
    "rust",
    "rs",
    "toml",
    "hcl",
    "opentofu",
    "tofu",
    "terraform",
    "tf",
    "lean",
    "lean4",
    "lean-toolchain",
    "c",
    "cpp",
    "c++",
    "cxx",
    "cuda",
    "c-family-header",
    "h",
    "starlark",
    "bazel",
    "bzl",
    "star",
    "bazelrc",
    "css",
    "shell",
    "sh",
    "bash",
    "make",
    "makefile",
    "mk",
    "dockerfile",
    "docker",
    "containerfile",
    "properties",
    "java-properties",
    "ini",
    "dosini",
    "cfg",
    "dot",
    "graphviz",
    "gv",
    "dotenv",
    "git-config",
    "gitconfig",
    "gitmodules",
    "systemd",
    "systemd-unit",
    "proguard",
    "r8",
    "gitattributes",
    "linker-script",
    "ld",
    "lds",
    "linkerscript",
    "html",
    "xml",
    "svg",
    "plist",
    "org",
    "orgmode",
    "directive",
    "nginx",
    "apache",
    "apacheconf",
    "nftables",
    "nft",
    "netdata",
    "sysusers",
    "csv",
    "tsv",
    "dat",
    "assembly",
    "asm",
    "sql",
    "authorized-keys",
    "ssh-authorized-keys",
    "ssh-public-key",
    "jinja",
    "jinja2",
    "j2",
    "terraform-template",
    "tftpl",
    "binary",
    "bytes",
    "plain-text",
    "text",
    "plaintext",
  ]);
});

describe("language byte decoding", () => {
  it("selects binary bytes before implicit text", () => {
    const encode = (text: string) => new TextEncoder().encode(text);

    expect(
      decodeLanguageInput("asset.png", encode("printable")).language,
    ).toBe(binaryLanguage);
    expect(
      decodeLanguageInput(
        "source.ts",
        new Uint8Array([0x61, 0x00, 0x62]),
      ).language,
    ).toBe(binaryLanguage);
    expect(
      decodeLanguageInput("notes.txt", new Uint8Array([0xff, 0xfe])).language,
    ).toBe(binaryLanguage);
    expect(
      decodeLanguageInput("source.ts", encode("const x = 1;")).language,
    ).toBe(typeScriptLanguage);
    expect(
      decodeLanguageInput(
        undefined,
        encode("#!/usr/bin/env python3\nprint('ok')\n"),
      ).language,
    ).toBe(pythonLanguage);
  });

  it("uses the byte-language fallback after a decoder failure", () => {
    const bytes = new TextEncoder().encode("valid UTF-8");
    const rejectedDecoder: LanguageDecoder = {
      ...plainTextLanguage.input.decoder,
      decode: () => {
        throw new TypeError("selected decoder rejected input");
      },
    };
    const byteFallback = { ...binaryLanguage, id: "byte-fallback" };

    const decoded = languageInternals.decodeTextInput(
      "source.ts",
      typeScriptLanguage.input.decoder,
      bytes,
      byteFallback,
    );
    expect(decoded.language).toBe(typeScriptLanguage);
    expect(decoded.source.text).toBe("valid UTF-8");
    expect(decoded.source.encode(decoded.source.text)).toEqual(bytes);

    const fallback = languageInternals.decodeTextInput(
      "source.selected",
      rejectedDecoder,
      bytes,
      byteFallback,
    );
    expect(fallback.language).toBe(byteFallback);
    expect(fallback.source.encode(fallback.source.text)).toEqual(bytes);

    expect(() =>
      languageInternals.decodeTextInput(
        "source.selected",
        rejectedDecoder,
        bytes,
        undefined,
      )
    ).toThrow(
      "No byte language available",
    );
  });
});

test("language names reject ambiguous identifiers and aliases", () => {
  const collidingLanguage = {
    ...markdownLanguage,
    id: "other-markdown",
    metadata: {
      ...markdownLanguage.metadata,
      aliases: ["typescript"],
    },
  };
  assertThrows(
    () =>
      indexLanguagesByName([
        typeScriptLanguage,
        collidingLanguage,
      ]),
    Error,
    'Language name "typescript" belongs to both typescript and other-markdown',
  );
});

test("languageForSource: filenames precede direct and env shebangs", () => {
  assertEquals(
    languageForSource(
      "tool",
      "#!/usr/bin/python3.12\nprint('selected from a direct shebang')\n",
    ),
    pythonLanguage,
  );
  assertEquals(
    languageForSource(
      undefined,
      "#!/usr/bin/env -S deno run --allow-read\nconsole.log('deno');\n",
    ),
    typeScriptLanguage,
  );
  for (
    const shebang of [
      '#!/usr/bin/python3 "unterminated',
      "#!/usr/bin/python3 trailing\\",
    ]
  ) {
    assertEquals(
      languageForSource("tool", `${shebang}\n`),
      pythonLanguage,
      shebang,
    );
  }
  assertEquals(
    languageForSource(
      "tool",
      "#!/usr/bin/env -u PYTHONPATH python3\nprint('env options');\n",
    ),
    pythonLanguage,
  );
  for (
    const shebang of [
      "#!/usr/bin/env -v CF_VIEW_REVIEW=1 python3",
      "#!/usr/bin/env -- CF_VIEW_REVIEW=1 python3",
      "#!/usr/bin/env --unset PYTHONPATH python3",
      "#!/usr/bin/env -iu PYTHONPATH python3",
      "#!/usr/bin/env -iP /usr/bin python3",
      "#!/usr/bin/env -iC /tmp python3",
      "#!/usr/bin/env -iuPYTHONPATH python3",
      "#!/usr/bin/env -S CF_VIEW_REVIEW=1 python3 -u",
      '#!/usr/bin/env -S CF_VIEW_REVIEW="quoted value" python3 -u',
      "#!/usr/bin/env -S -u PYTHONPATH python3",
      "#!/usr/bin/env -S -iu PYTHONPATH python3",
      "#!/usr/bin/env -S -iP /usr/bin python3",
      "#!/usr/bin/env -S -iC /tmp python3",
      "#!/usr/bin/env -S -iuPYTHONPATH python3",
      "#!/usr/bin/env -S -- python3",
      "#!/usr/bin/env -S -- CF_VIEW_REVIEW=1 python3",
      "#!/usr/bin/env -S -S python3",
      '#!/usr/bin/env -S -S "" python3',
      '#!/usr/bin/env -S -S "-u" PYTHONPATH python3',
      '#!/usr/bin/env -S -S "--" CF_VIEW_REVIEW=1 python3',
      '#!/usr/bin/env -S -S "python3 -u"',
      '#!/usr/bin/env -S -S "CF_VIEW_REVIEW=1" python3',
      '#!/usr/bin/env -S --split-string "python3 -u"',
      "#!/usr/bin/env -S --split-string=python3",
      '#!/usr/bin/env -S --split-string="python3 -u"',
      '#!/usr/bin/env -S --split-string="CF_VIEW_REVIEW=1" python3',
      "#!/usr/bin/env -S -vS python3",
      "#!/usr/bin/env -S -vSpython3",
      '#!/usr/bin/env -S -vS"python3 -u"',
      "#!/usr/bin/env -S -S#ignored python3",
      "#!/usr/bin/env -S --split-string=#ignored python3",
      "#!/usr/bin/env -S CF=has\\\\backslash python3",
      '#!/usr/bin/env -S "CF=has\\$dollar" python3',
      "#!/usr/bin/env -S 'CF=has\\ttext' python3",
      "#!/usr/bin/env -S CF=one\\ two python3",
      "#!/usr/bin/env -S CF=one\\\ttwo python3",
      '#!/usr/bin/env -S "CF=one\\ two" python3',
      "#!/usr/bin/env -S CF=one\\_python3",
      '#!/usr/bin/env -S "CF=one\\_two" python3',
      "#!/usr/bin/env -S ${CF_VIEW_BIN}/python3",
      '#!/usr/bin/env -S "${CF_VIEW_BIN}/python3"',
      "#!/usr/bin/env -S '$CF_VIEW_BIN/python3'",
      "#!/usr/bin/env -S python3\\c ignored",
      "#!/usr/bin/env -S python3 # ignored",
      "#!/usr/bin/env --split-string python3 -u",
      "#!/usr/bin/env --split-string=CF_VIEW_REVIEW=1 python3 -u",
      "#!/usr/bin/env -vS python3 -S",
      "#!/usr/bin/env -vSpython3 -S",
      "#!/usr/bin/env python3 --split-string=node",
    ]
  ) {
    assertEquals(
      languageForSource("tool", `${shebang}\nprint('env split string');\n`),
      pythonLanguage,
      shebang,
    );
  }
  const deeplyNestedSplit = "--split-string=".repeat(20_000);
  for (const command of ["python3", "${CF_VIEW_BIN}/python3"]) {
    assertEquals(
      languageForSource(
        "tool",
        `#!/usr/bin/env -S ${deeplyNestedSplit}${command}\n`,
      ),
      pythonLanguage,
    );
  }
  for (const interpreter of ["deno", "node", "nodejs", "bun"]) {
    assertEquals(
      languageForSource(
        "tool",
        `#!/usr/bin/env ${interpreter}\nconsole.log('selected');\n`,
      ),
      typeScriptLanguage,
      interpreter,
    );
  }
  assertEquals(
    languageForSource(
      "notes.md",
      "#!/usr/bin/env python3\n# Markdown filename wins\n",
    ),
    markdownLanguage,
  );
  assertEquals(
    languageForSource(
      "notes.txt",
      "#!/usr/bin/env python3\nprint('plain-text filename wins');\n",
    ),
    plainTextLanguage,
  );
  assertEquals(
    languageForSource(
      "LICENSE",
      "#!/usr/bin/env python3\nprint('exact filename wins');\n",
    ),
    plainTextLanguage,
  );
  assertEquals(
    languageForSource("tool", "#!/usr/bin/env zsh\necho plain\n"),
    plainTextLanguage,
  );
});

test("languageForSource: a launcher shebang is claimed by its subcommand", () => {
  for (
    const shebang of [
      "#!/usr/bin/env -S uv run --script",
      "#!/usr/bin/env -S uv run",
      "#!/usr/bin/env -S uv run --with rich python",
      "#!/usr/bin/env uv run --script",
      "#!/usr/bin/uv run --script",
      "#!/opt/homebrew/bin/uv run",
    ]
  ) {
    assertEquals(
      languageForSource("tool", `${shebang}\nprint('inline script')\n`),
      pythonLanguage,
      shebang,
    );
  }
  for (
    const shebang of [
      "#!/usr/bin/env -S uv",
      "#!/usr/bin/env -S uv tool run ruff",
      "#!/usr/bin/env -S uv pip install",
      "#!/usr/bin/env -S uvx ruff",
    ]
  ) {
    assertEquals(
      languageForSource("tool", `${shebang}\nnot python\n`),
      plainTextLanguage,
      shebang,
    );
  }
});

test("languageForSource: malformed and option-only shebangs fall back safely", () => {
  assertEquals(languageForSource("tool", "#!   \n"), plainTextLanguage);
  assertEquals(
    languageForSource("tool", "#!/usr/bin/env -- python3\n"),
    pythonLanguage,
  );
  assertEquals(
    languageForSource("tool", "#!/usr/bin/env --\n"),
    plainTextLanguage,
  );
  assertEquals(
    languageForSource("tool", "#!/usr/bin/env\n"),
    plainTextLanguage,
  );
  assertEquals(
    languageForSource("tool", "#!/usr/bin/env -S\n"),
    plainTextLanguage,
  );
  assertEquals(
    languageForSource("tool", "#!/usr/bin/env -S --\n"),
    plainTextLanguage,
  );
  assertEquals(
    languageForSource("tool", "#!/usr/bin/env -u PATH\n"),
    plainTextLanguage,
  );
  for (
    const shebang of [
      '#!/usr/bin/env python3 "unterminated',
      "#!/usr/bin/env python3 argument\\",
    ]
  ) {
    assertEquals(
      languageForSource("tool", `${shebang}\n`),
      pythonLanguage,
      shebang,
    );
  }
  for (
    const shebang of [
      '#!/usr/bin/env "python3"',
      "#!/usr/bin/env py\\thon3",
      "#!/usr/bin/env python3\\x",
      '#!/usr/bin/env "python3\\x"',
      "#!/usr/bin/env python3\\",
      '#!/usr/bin/env "python3',
      "#!/usr/bin/env 'python3",
      '#!/usr/bin/env -S "python3',
      "#!/usr/bin/env -S -u",
      "#!/usr/bin/env -S -S",
      "#!/usr/bin/env -S -vS",
      "#!/usr/bin/env -S -S '\"python3'",
      "#!/usr/bin/env -S py\\thon3",
      '#!/usr/bin/env -S "py\\thon3"',
      "#!/usr/bin/env -S python3\\x",
      '#!/usr/bin/env -S "python3\\c"',
      "#!/usr/bin/env -S # python3",
      "#!/usr/bin/env -S -S#/usr/bin/python3",
      "#!/usr/bin/env -S --split-string=#/usr/bin/python3",
      "#!/usr/bin/env -S $CF_VIEW_BIN/python3",
      "#!/usr/bin/env -S $*/python3",
      "#!/usr/bin/env -S ${}/python3",
      "#!/usr/bin/env -S ${1}/python3",
      "#!/usr/bin/env -S ${A-B}/python3",
      "#!/usr/bin/env -S ${CF_VIEW_BIN/python3",
      '#!/usr/bin/env -S "$CF_VIEW_BIN/python3"',
      "#!/usr/bin/env CF_VIEW_REVIEW=1 -S python3",
      "#!/usr/bin/env -S CF_VIEW_REVIEW=1 -S python3",
      '#!/usr/bin/env -S -S "CF_VIEW_REVIEW=1" -S python3',
    ]
  ) {
    assertEquals(
      languageForSource("tool", `${shebang}\n`),
      plainTextLanguage,
      shebang,
    );
  }
});

describe("languageMatchingSources()", () => {
  it("returns a recognized filename's language without reading any source", () => {
    const read: string[] = [];
    const sources = function* () {
      read.push("first");
      yield "#!/usr/bin/env python3\n";
    };

    expect(languageMatchingSources("tool.ts", sources())).toBe(
      typeScriptLanguage,
    );
    expect(read).toEqual([]);
    expect(languageMatchingSources("tool", sources())).toBe(pythonLanguage);
    expect(read).toEqual(["first"]);
  });

  it("returns the language of the first source that selects one, reading no further", () => {
    const read: string[] = [];
    const sources = function* () {
      read.push("workspace");
      yield "echo unrecognized\n";
      read.push("hunk");
      yield "\uFEFF#!/usr/bin/env python3\n";
      read.push("unused");
      yield "#!/usr/bin/env node\n";
    };

    expect(languageMatchingSources("tool", sources())).toBe(pythonLanguage);
    expect(read).toEqual(["workspace", "hunk"]);
    expect(
      languageMatchingSources("settings.cfg", [
        "SPECIFICATION Spec\n",
        '{"a": 1}\n',
      ]),
    ).toBe(jsonLanguage);
  });

  it("returns `undefined` when neither the filename nor any source selects a language", () => {
    expect(languageMatchingSources("tool", ["echo unrecognized\n"]))
      .toBeUndefined();
    expect(languageMatchingSources(undefined, [])).toBeUndefined();
  });
});

describe("filenameSettlesLanguage()", () => {
  it("returns true for a name a language claims, and false for no name or an unclaimed one", () => {
    expect(filenameSettlesLanguage("deno.jsonc")).toBe(true);
    expect(filenameSettlesLanguage("notes.xyz")).toBe(false);
    expect(filenameSettlesLanguage(undefined)).toBe(false);
  });

  it("returns whether the host's name settles the host under a template suffix", () => {
    expect(filenameSettlesLanguage("tsconfig.json.j2")).toBe(true);
    expect(filenameSettlesLanguage("notes.xyz.j2")).toBe(false);
  });
});

test("renderedLinesFor rejects a renderer that changes line topology", () => {
  assertEquals(
    renderedLinesFor(plainTextLanguage, "plain", "notes.txt"),
    undefined,
  );
  assertThrows(
    () =>
      renderedLinesFor(
        {
          ...markdownLanguage,
          id: "malformed",
          renderLines: () => [],
        },
        "first\nsecond",
        "notes.md",
      ),
    Error,
    "malformed rendered 0 lines for 2 source lines",
  );
});

test("renderedLinesFor rejects malformed display lines", () => {
  const malformed = (renderLines: () => Line[]) => ({
    ...markdownLanguage,
    id: "malformed",
    renderLines,
  });
  assertThrows(
    () =>
      renderedLinesFor(
        malformed(() => [{
          text: "first\nsecond",
          spans: [{ col: 0, text: "first\nsecond", cls: "plain" }],
        }]),
        "source",
      ),
    Error,
    "malformed rendered a line break inside display line 1",
  );
  assertThrows(
    () =>
      renderedLinesFor(
        malformed(() => [{
          text: "visible",
          spans: [{ col: 0, text: "different", cls: "plain" }],
        }]),
        "source",
      ),
    Error,
    "malformed rendered spans that do not reconstruct display line 1",
  );
});

const FILE_TEXT = `export function double(n: number): number {
    return n * 2;
}
export const answer = double(21);
`;

const DIFF = `diff --git a/m.ts b/m.ts
--- a/m.ts
+++ b/m.ts
@@ -1,4 +1,4 @@ export function double
 export function double(n: number): number {
     return n * 2;
 }
-export const answer = 42;
+export const answer = double(21);
`;

function tempWorkspace(): {
  root: string;
  ws: DiffWorkspace;
  done: () => void;
} {
  const root = Deno.makeTempDirSync();
  Deno.writeTextFileSync(join(root, "deno.json"), "{}");
  Deno.writeTextFileSync(join(root, "m.ts"), FILE_TEXT);
  return {
    root,
    ws: {
      resolve: (p) => join(root, p),
      read: (a) => {
        try {
          return Deno.readTextFileSync(a);
        } catch {
          return null;
        }
      },
    },
    done: () => Deno.removeSync(root, { recursive: true }),
  };
}

test("diffSemanticsFor: TypeScript answers over its own files in the diff", () => {
  const { root, ws, done } = tempWorkspace();
  try {
    const model = parseDiff(DIFF)!;
    const { doc, maps } = buildDiffDocument(DIFF, model, ws);

    // TypeScript offers a diff semantic layer and claims m.ts, so the service
    // builds and answers a type query against the workspace.
    assertEquals([...maps.rootFiles.values()], [typeScriptLanguage]);
    const sem = diffSemanticsFor(DIFF, maps, { cwd: root });
    assert(sem, "TypeScript composes a diff service");
    const answer = doc.flatStructure.find((n) => n.name === "answer")!;
    assertEquals(sem!.typeAt(answer.nameOffset!), "number");

    // Languages without a semantic layer contribute none, so a diff of only
    // those resolves to no service.
    const [path] = maps.rootFiles.keys();
    for (
      const language of [
        markdownLanguage,
        jsonLanguage,
        jsonLinesLanguage,
        yamlLanguage,
        pythonLanguage,
        plainTextLanguage,
      ]
    ) {
      assertEquals(
        diffSemanticsFor(
          DIFF,
          { ...maps, rootFiles: new Map([[path, language]]) },
          { cwd: root },
        ),
        undefined,
      );
    }
  } finally {
    done();
  }
});

test("typeScriptLanguage exposes both semantic services", () => {
  const { root, ws, done } = tempWorkspace();
  try {
    // The single-document service: a blob yields a (lazy) service.
    const single = typeScriptLanguage.createSemantics!(
      "const n: number = 1;",
      { cwd: root },
    );
    assert(single, "createSemantics returns a service");
    // The diff service: over the workspace file the diff names.
    const model = parseDiff(DIFF)!;
    const { maps } = buildDiffDocument(DIFF, model, ws);
    const diff = typeScriptLanguage.createDiffSemantics!(DIFF, maps, {
      cwd: root,
    });
    assert(diff, "createDiffSemantics returns a service");
  } finally {
    done();
  }
});

test("typeScriptLanguage identifies edits confined to quoted string contents", () => {
  const highlightLocally = typeScriptLanguage.highlightDiffLineEditLocally!;
  const stringLine = typeScriptLanguage.highlightLines(
    '  "AAHED",',
    "words.ts",
  )[0];
  assert(
    highlightLocally(stringLine, '  "AAHEDS",'),
    "an insertion before the unchanged closing quote stays within one string",
  );
  const contextualBefore = [
    "const value = {",
    '  label: "A", nested: [true],',
    "};",
  ].join("\n");
  const contextualAfter = contextualBefore.replace('"A"', '"A😀"');
  assertEquals(
    highlightLocally(
      typeScriptLanguage.highlightLines(contextualBefore, "object.ts")[1],
      '  label: "A😀", nested: [true],',
    ),
    typeScriptLanguage.highlightLines(contextualAfter, "object.ts")[1],
    "other token classes, bracket depths, and Unicode columns stay unchanged",
  );
  assertEquals(
    highlightLocally(stringLine, '  "AAHED\\S",'),
    null,
    "an escape change can alter how the rest of the line is tokenised",
  );
  const escapedLine = typeScriptLanguage.highlightLines(
    String.raw`const value = "a\"b";`,
    "escaped.ts",
  )[0];
  assertEquals(
    highlightLocally(
      escapedLine,
      String.raw`const value = "ax\"b";`,
    ),
    null,
    "an existing escape can interact with an adjacent edit",
  );

  const templateLine = typeScriptLanguage.highlightLines(
    "const value = `\nbefore\n`;\n",
    "template.ts",
  )[1];
  assertEquals(
    highlightLocally(templateLine, "after"),
    null,
    "template contents retain state from an earlier line",
  );
});

test("diffSemanticsFor: a language with no matching files is skipped", () => {
  // TypeScript offers a service, but the diff's only file is Markdown, so its
  // root-file set is empty and it contributes nothing.
  const maps: DiffMaps = {
    rootFiles: new Map([["/workspace/README.md", markdownLanguage]]),
    toFile: () => null,
    fromFile: () => null,
  };
  assertEquals(
    diffSemanticsFor("diff", maps, { cwd: "/workspace" }),
    undefined,
  );
});
