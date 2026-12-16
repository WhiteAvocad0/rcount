// RCount Desktop's December look (desktop/ui/festive.js): on from 1 to 31
// December by the computer's own date, off otherwise, and nothing left behind
// when it goes off. Runs the real file against a minimal stand-in for the page.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const ui = new URL('../desktop/ui/', import.meta.url);
const source = readFileSync(new URL('festive.js', ui), 'utf8');

function node(tag) {
  const el = {
    tag, className: '', kids: [], attrs: {}, parent: null,
    style: { setProperty() {} },
    append(...kids) { for (const k of kids) { k.parent = el; el.kids.push(k); } },
    remove() { el.parent.kids.splice(el.parent.kids.indexOf(el), 1); },
    setAttribute(k, v) { assert.notEqual(k, 'style', 'the CSP refuses style attributes'); el.attrs[k] = v; },
    querySelector: (sel) => el.kids.find((k) => `.${k.className}` === sel) || null,
  };
  return el;
}

/** Loads festive.js at `date`; returns what it did and a way to move the clock. */
function open(date, href = 'tauri://localhost/') {
  let now = date;
  const classes = new Set();
  const stage = node('div');
  const later = [];
  const url = new URL(href);
  vm.runInNewContext(source, {
    Date: class extends Date { constructor() { super(now); } },
    URLSearchParams,
    location: { search: url.search, protocol: url.protocol, hostname: url.hostname },
    document: {
      documentElement: { classList: { toggle: (c, on) => (on ? classes.add(c) : classes.delete(c)) } },
      createElement: node, createElementNS: (_, tag) => node(tag),
      querySelector: (sel) => (sel === '.stage' ? stage : null),
      addEventListener: (_, run) => later.push(run),
    },
    setInterval: (run) => later.push(run),
  });
  const tick = (d) => { now = d; later.forEach((run) => run()); };
  return { on: () => [classes.has('festive'), stage.kids.length], stage, tick };
}

const ON = [true, 1];
const OFF = [false, 0];
for (const [when, want] of [
  ['2026-11-30T23:59:59', OFF], ['2026-12-01T00:00:00', ON], ['2026-12-25T12:00:00', ON],
  ['2026-12-31T23:59:59', ON], ['2027-01-01T00:00:00', OFF], ['2027-06-15T12:00:00', OFF], ['2031-12-01T00:00:00', ON],
]) assert.deepEqual(open(when).on(), want, when);

// A window left open over the turn of the month, and never two scenes.
const w = open('2026-11-30T23:59:59');
w.tick('2026-12-01T00:00:30');
w.tick('2026-12-01T00:01:30');
assert.deepEqual(w.on(), ON);
assert.equal(w.stage.kids[0].attrs['aria-hidden'], 'true');
w.tick('2027-01-01T00:00:10');
assert.deepEqual(w.on(), OFF);

// ?festive= works in the localhost preview only, never in the app.
assert.deepEqual(open('2026-07-01T12:00:00', 'http://localhost:4173/?mock=r5&festive=1').on(), ON);
assert.deepEqual(open('2026-12-25T12:00:00', 'http://localhost:4173/?mock=r5&festive=0').on(), OFF);
assert.deepEqual(open('2026-07-01T12:00:00', 'tauri://localhost/?mock=r5&festive=1').on(), OFF);

// Off means off: every rule of festive.css needs the class or the scene.
const css = readFileSync(new URL('festive.css', ui), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
const scene = /^\.(festive|fx|glows|lights|wire|tree|t[1-6]|spruce|is-lit|led|halo|flakes|ground|has-count ~ \.fx)\b/;
for (const [, selectors] of css.matchAll(/(?:^|[{};])\s*([^{};@]+)\{/g)) {
  for (const s of selectors.split(/,(?![^(]*\))/).map((x) => x.trim())) {
    if (/^(from|to|[\d.]+%)$/.test(s)) continue;
    assert.match(s, scene, `festive.css: "${s}" could change the normal look`);
  }
}
console.log('desktop festive: all checks passed');
