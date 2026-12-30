// FORK(test-harness): upstream's script tests evaluate a shipped mod's main.js
// with `new Function` after stripping its import lines up to `;`. The fork's
// mods also import their own fork files (`import * as fork from "./fork.js"`,
// `import { fontRows } from "./fork-font-list.js"`), which `new Function`
// cannot parse and which stripping would leave unbound. This puts each local
// `./x.js` file in place of its import line as a scoped module object. A
// local file may import other local files (a fork file reusing upstream's
// `./sidebar.js`): every file is evaluated once, before the files that import
// it, so they share one copy. Package imports (gpui-kit, herdr, ...) are
// stripped like main.js's and resolve to the same parameters.
import { readFile } from "node:fs/promises";

const SHARED_DIR = new URL("../../defaults/shared/", import.meta.url);
const LOCAL_OR_SHARED_IMPORT = /^import (?:\* as (\w+)|\{([^}]*)\}|(\w+)) from "(?:\.\/([\w./-]+\.js)|astrolabe\/([\w./-]+?)(?:\.js)?)";[^\n]*\n/gm;
const ANY_RELATIVE_IMPORT = /^import (?:[^\n]* from )?"\.\.?\//m;
const NAMED_EXPORT = /^export (?:async )?(?:const|let|function\*?|class) (\w+)/gm;

type Import = { line: string; ns?: string; named?: string; def?: string; url: URL };

function importsOf(source: string, dir: URL, file: string): Import[] {
  const found = [...source.matchAll(LOCAL_OR_SHARED_IMPORT)].map(([line, ns, named, def, relPath, sharedName]) => ({
    line,
    ns,
    named,
    def,
    url: relPath ? new URL(relPath, dir) : new URL(`${sharedName}.js`, SHARED_DIR),
  }));
  const left = source.replace(LOCAL_OR_SHARED_IMPORT, "");
  if (ANY_RELATIVE_IMPORT.test(left)) throw new Error(`${file} has a local import form scripts/fork/inline-fork-imports.ts cannot carry (only \`* as x\`, \`{ a, b as c }\` or a default name, from a \`./\` or \`astrolabe/\` path; no side-effect or \`../\` import)`);
  return found;
}

function binding(imp: Import, moduleVar: string): string {
  if (imp.ns) return `const ${imp.ns} = ${moduleVar};\n`;
  if (imp.named !== undefined) {
    const names = imp.named.split(",").map((s) => s.trim()).filter(Boolean).map((s) => s.replace(/^(\w+) as (\w+)$/, "$1: $2"));
    return `const { ${names.join(", ")} } = ${moduleVar};\n`;
  }
  return `const ${imp.def} = ${moduleVar}.default;\n`;
}

/** main.js's source with each local import bound to its file, inlined once and in dependency order. `dir` is main.js's folder URL. */
export async function inlineForkImports(main: string, dir: URL): Promise<string> {
  const modules = new Map<string, string>(); // file URL -> its module variable, once emitted
  const visiting = new Set<string>();
  let prelude = "";

  async function emit(url: URL): Promise<string> {
    const key = url.href;
    const done = modules.get(key);
    if (done) return done;
    if (visiting.has(key)) throw new Error(`${url.pathname} is part of an import cycle; scripts/fork/inline-fork-imports.ts cannot order it`);
    visiting.add(key);
    const raw = await readFile(url, "utf8");
    const imports = importsOf(raw, new URL(".", url), url.pathname);
    let bindings = "";
    for (const imp of imports) bindings += binding(imp, await emit(imp.url));
    const names = [...raw.matchAll(NAMED_EXPORT)].map((m) => m[1]);
    const hasDefault = /^export default /m.test(raw);
    if (names.length + (hasDefault ? 1 : 0) !== (raw.match(/^export /gm)?.length ?? 0)) {
      throw new Error(`${url.pathname} has an export form scripts/fork/inline-fork-imports.ts cannot carry (only export const|let|function|class and export default)`);
    }
    const body = raw
      .replace(LOCAL_OR_SHARED_IMPORT, "")
      .replace(/^import .*;[^\n]*\n/gm, "")
      .replace(/^export default /m, "const __default = ")
      .replace(/^export /gm, "");
    const fields = [...names, ...(hasDefault ? ["default: __default"] : [])].join(", ");
    const moduleVar = `__fork_module_${modules.size}`;
    prelude += `const ${moduleVar} = (() => {\n${bindings}${body}\nreturn { ${fields} };\n})();\n`;
    visiting.delete(key);
    modules.set(key, moduleVar);
    return moduleVar;
  }

  const imports = importsOf(main, dir, "main.js");
  let bindings = "";
  for (const imp of imports) bindings += binding(imp, await emit(imp.url));
  // The prelude goes where the first local import was, so main.js's package
  // imports above it are still stripped by the caller's own regex.
  let placed = false;
  return main.replace(LOCAL_OR_SHARED_IMPORT, () => {
    if (placed) return "";
    placed = true;
    return prelude + bindings;
  });
}
