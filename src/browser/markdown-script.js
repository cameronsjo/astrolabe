// browser.markdown "main" scope (FORK(browser)): the script markdown.rs runs
// in the "herdr-markdown" content world, and the bun test runs too. The three
// placeholders are filled from defuddle/index.full.js, markdown-main.js and
// markdown.js; nothing else changes the text.
try {
  const lib = (function () {
    // The UMD wrapper takes the CommonJS branch, so Defuddle leaves no global behind.
    const module = { exports: {} };
    const exports = module.exports;
    const define = undefined;
/*@DEFUDDLE@*/
    ;return module.exports;
  })();
  const builtinConvert = (/*@BUILTIN@*/);
  const builtin = (scope, why) => {
    const r = builtinConvert(scope);
    if (r && !r.error) { r.via = "builtin"; r.why = String(why || ""); }
    return r;
  };
  let r;
  try { r = (/*@MAIN@*/)(lib, builtin); } catch (e) { r = builtin("main", "threw: " + String((e && e.message) || e).slice(0, 200)); }
  const d = new Date();
  r.clipped = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
  return JSON.stringify(r);
} catch (e) {
  return JSON.stringify({ error: String((e && e.message) || e) });
}
