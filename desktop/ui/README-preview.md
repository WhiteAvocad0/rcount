# Previewing the UI in a browser

Without Tauri the page uses canned data (`mock.js`): run `node desktop/scripts/copy-parser.mjs && python3 -m http.server 4173 -d desktop/ui` (or `npx serve desktop/ui`), then open `http://localhost:4173/?mock=r5`, replacing `r5` (= `r5-photo`) with `nocamera`, `r5-nophoto`, `r5-stale`, `r5-other`, `r5ii`, `dslr-exact`, `thousands`, `unverified`, `nocount`, `multi`, `error`, `errorread` or `unsupported`; add `&lang=zh` for Chinese.
