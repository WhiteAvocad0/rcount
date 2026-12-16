// RCount Desktop's text: English and Chinese have the same keys and the same
// {placeholders}, and every key the interface asks for exists.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { STRINGS } from '../desktop/ui/i18n.js';

const { en, zh } = STRINGS;
assert.deepEqual(Object.keys(zh).sort(), Object.keys(en).sort());
const holes = (s) => [...new Set(s.match(/\{\w+\}/g) || [])].sort();
// A translation may leave a placeholder out, but never use one that is not filled.
for (const key of Object.keys(en)) for (const hole of holes(zh[key])) assert.ok(holes(en[key]).includes(hole), `${key}: ${hole}`);

const read = (name) => readFileSync(new URL(`../desktop/ui/${name}`, import.meta.url), 'utf8');
const asked = [
  ...read('app.js').matchAll(/'((?:common|pill|wait|wifi|found|reading|result|tile|meta|explain|details|report|note|why|check|support|unverified|none|name|fail|err|action|photo|problem|cams|about|link|announce)\.[A-Za-z0-9.]+)'/g),
  ...read('index.html').matchAll(/data-i18n="([^"]+)"/g),
].map((m) => m[1]).filter((key) => key !== 'details.tech'); // a CSS selector
assert.ok(asked.length > 100);
for (const key of asked) assert.ok(key in en, `no text for ${key}`);

// Every way the Wi-Fi connection can fail has its own sentence.
const rust = readFileSync(new URL('../desktop/src-tauri/src/transport/mod.rs', import.meta.url), 'utf8');
const kinds = [...rust.split('pub enum TransportError')[1].split('\n}')[0].matchAll(/^ {4}([A-Z]\w+)/gm)].map((m) => m[1][0].toLowerCase() + m[1].slice(1));
assert.ok(kinds.length > 10);
for (const kind of kinds) if (kind !== 'cancelled') assert.ok(`err.${kind}` in en, `no text for the error ${kind}`);

// app.js recognises an empty camera by this sentence of the Rust side.
assert.match(readFileSync(new URL('../desktop/src-tauri/src/photo.rs', import.meta.url), 'utf8'), /The camera reports no memory card/);
console.log('desktop i18n: ok');
