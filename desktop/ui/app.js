// RCount Desktop: the window's one screen. Views, in the order a visit meets
// them: waiting -> found -> reading -> result | error, plus wifi (the steps for
// reading without a cable) and photo (the shared parser reading a CR3/JPEG on
// this computer). No framework. The page itself has no network access.

import { createBackend } from './backend.js';
import { createSessionLog, withLog, problemReport } from './diagnostics.js';
import { initialLang, rememberLang, t, parserText } from './i18n.js';
import { funMessage, ratedCycles } from './messages.js';
import { reportText, reportPng } from './report.js';
import { CAMERA_GROUPS, supportRow } from './support.js';

// Names match the Rust side's fixed list (src-tauri/src/links.rs); the URLs
// here are only shown as text and used by the browser preview.
const LINKS = {
  repo: 'https://github.com/WhiteAvocad0/rcount',
  coffee: 'https://buymeacoffee.com/whiteavocado',
  site: 'https://rcount.app',
  crosscheck: 'https://github.com/WhiteAvocad0/rcount/issues/new?template=cross-check.yml',
  problem: 'https://github.com/WhiteAvocad0/rcount/issues/new?template=desktop-problem.yml',
};
const POLL_MS = 2000;
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

const $ = (id) => document.getElementById(id);
const frame = $('frame');
const view = $('view');
const actions = $('actions');
const fileInput = $('file');

const params = new URLSearchParams(location.search);
const state = {
  lang: initialLang(),
  view: 'waiting',        // waiting | found | wifi | reading | result | error | photoBusy | photo
  cameras: [],
  listError: null,        // why list_cameras failed, when it did
  selectedId: null,
  via: 'usb',             // how the reading in progress or on show is made: usb | wifi
  reading: null,          // the last camera reading
  card: null,             // the newest photo on its card: { info, res, failed }
  phase: null,            // 'card' while that photo is being read
  cardNote: null,         // why there is no photo from the card (the backend's English)
  readAt: null,
  error: null,            // { kind, message }
  photo: null,            // the parser's result for the last photo
};
let backend = null;
// What happened since the app started, for "Report a problem". In memory only.
const sessionLog = createSessionLog();
let appInfo = null;      // app_info's answer: version and system
const happened = { reading: 0, error: 0, photo: 0 }; // when, on the session log's clock
// Model facts from the shared parser: which bodies' photos hold the count.
let models = null;

// ---- small helpers ----
const tr = (key, vars) => t(state.lang, key, vars);
const fmt = (n) => new Intl.NumberFormat(state.lang === 'zh' ? 'zh-Hans' : 'en-US').format(n);
const pad2 = (n) => String(n).padStart(2, '0');

function h(tag, attrs, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k === 'class') el.className = v;
    else if (k === 'text') el.textContent = v;
    else if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
    else el.setAttribute(k, v === true ? '' : v);
  }
  el.append(...kids.flat(Infinity).filter((kid) => kid != null && kid !== false));
  return el;
}

// Display only: keep "EOS R5", "Mark II" and the like on one line.
// "Wi-Fi" must not break at its hyphen either (an invisible word joiner). On screen only.
const wholeWifi = (s) => s.replace(/Wi-Fi/g, 'Wi-\u2060Fi');
const unbroken = (s) => s.replace(/\b(Canon|EOS|PowerShot|Mark|G5|X) (?=\S)/g, '$1 ');
// Canon's USB version string is "3-2.2.1"; the firmware is the part after the dash.
const firmwareOf = (s) => (/^\d+-(\d+(?:\.\d+)+)$/.exec(s || '') || [null, s || ''])[1];
const megabytes = (n) => (n < 1048576 ? `${Math.max(1, Math.round(n / 1024))} KB` : `${(n / 1048576).toFixed(1)} MB`);

function dateTime(d) {
  const hm = `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
  return state.lang === 'zh'
    ? `${d.getFullYear()}年${d.getMonth() + 1}月${d.getDate()}日 ${hm}`
    : `${d.getDate()} ${MONTHS[d.getMonth()]} ${d.getFullYear()}, ${hm}`;
}
// "2026-12-02 10:11:12" -> "2 Dec 2026" (or "2026年12月2日")
function shortDate(s) {
  const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(s || '');
  if (!m || !MONTHS[m[2] - 1]) return null;
  return state.lang === 'zh' ? `${m[1]}年${Number(m[2])}月${Number(m[3])}日` : `${Number(m[3])} ${MONTHS[m[2] - 1]} ${m[1]}`;
}

// The share of the rating used; '≤' when the count behind it is rounded up.
function usedText(count, cycles, roundedUp = false) {
  const pct = Math.round((count / cycles) * 100);
  if (pct < 1) return tr('tile.usedUnder');
  return `${roundedUp ? '≤ ' : ''}${pct}%`;
}

const photoSupport = (model) => (models ? models.photoCountSupport(model) : { status: 'unknown' });
// messages.js matches the Exif spelling; USB names spell "Mark II" out.
const ratingFor = (model) => ratedCycles(String(model || '').replace(/\bEOS R6 Mark II$/, 'EOS R6m2'));
// A value rounded up to the next 1,000 stands for this range.
const rangeOf = (v) => ({ lo: fmt(Math.max(0, v - 999)), hi: fmt(v) });

const selected = () => state.cameras.find((c) => c.id === state.selectedId) || null;
const cameraName = (c) => (c && c.name) || tr('name.camera');
const idleView = () => (state.cameras.length ? 'found' : 'waiting');

const overWifi = () => state.via === 'wifi';
const isMac = () => (appInfo ? appInfo.os === 'macos' : /Mac/.test(navigator.userAgent));
const sourceText = (r) => tr(r.via === 'wifi' ? 'details.sourceWifi' : 'details.sourceUsb', { source: r.source });

// What a camera reading can be shown as.
function readingKind(r) {
  if (r.total == null && r.mechanical == null) return r.rawWords.length ? 'unverified' : 'none';
  return r.precision === 'exact' || r.precision === 'thousands' ? r.precision : 'unverified';
}

// Everything the result view and the report say about a camera reading: the
// USB counters, the newest photo on the card, and how the two compare.
function facts() {
  const r = state.reading;
  const kind = readingKind(r);
  const card = state.card;
  const photo = card && card.res && card.res.supported ? card.res : null;
  // USB rounds up to the next 1,000, so an honest photo count sits in (total - 1000, total].
  let check = null;
  if (photo && kind === 'thousands' && r.total != null) {
    if (photo.shutterCount > r.total) check = 'over';
    else check = photo.shutterCount >= r.total - 999 ? 'match' : 'stale';
  } else if (photo && kind === 'none') {
    check = 'only';
  }
  const fromPhoto = check === 'match' || check === 'only';
  const rounded = kind === 'thousands';
  const total = fromPhoto ? photo.shutterCount : r.total;
  const hero = total != null ? total : r.mechanical;
  const heroIsMech = total == null;
  let heroLabel = 'result.total';
  if (heroIsMech) heroLabel = rounded ? 'result.mechRounded' : 'result.mechanical';
  else if (rounded && !fromPhoto) heroLabel = 'result.totalRounded';
  const photoDate = photo ? shortDate(photo.dateTimeOriginal) : null;
  const photoName = (card && card.info.name) || tr('name.thisFile');
  return {
    r, kind, card, photo, check, fromPhoto, rounded, hero, heroLabel,
    heroRounded: rounded && !fromPhoto,
    mech: heroIsMech ? null : r.mechanical,                     // shown beside the total
    wear: r.mechanical != null ? r.mechanical : hero,           // what the rating share uses
    wearIsMech: r.mechanical != null,
    wearRounded: rounded && (r.mechanical != null || !fromPhoto),
    cycles: ratingFor(r.model),
    support: photoSupport(r.model),
    photoDate,
    // On screen only: the report leaves the file name out.
    photoFile: photoDate ? tr('result.photoFile', { name: photoName, date: photoDate }) : photoName,
    metaLabel: fromPhoto ? tr('meta.exactPhoto') : (kind === 'none' ? '' : tr(`meta.${kind}`)),
  };
}

// The camera listed its card slots and all were empty (photo.rs says so in English).
const noCard = () => /no memory card/i.test(state.cardNote || '');

// Whether the exact number can come from this model's photos, for a reading
// that is not already exact from one. Null when there is nothing to add.
function supportText(f) {
  const { status, code, reason } = f.support;
  if (f.fromPhoto || f.check) return null;
  if (status === 'yes') return f.kind === 'exact' ? null : tr('support.yes') + tr(noCard() ? 'support.noCard' : 'support.takePhoto');
  if (status === 'no') {
    if (f.kind === 'exact') return null;
    const why = parserText(state.lang, 'reason', code, reason);
    return f.kind === 'none' ? why : tr('support.noRounded', { reason: why });
  }
  return f.kind === 'exact' ? null : tr('support.unknown');
}

async function copyText(text, statusEl, source) {
  try {
    await navigator.clipboard.writeText(text);
    statusEl.textContent = tr('common.copied');
  } catch {
    // No clipboard access: leave the text selected for Ctrl+C / ⌘C.
    if (source && source.select) { source.focus(); source.select(); }
    else if (source) getSelection().selectAllChildren(source);
    statusEl.textContent = tr('common.copyFailed');
  }
}

// Opens one of RCount's own pages in the default browser. Only a name crosses
// to the app; it maps names to a fixed list of URLs.
async function openLink(name, statusEl) {
  try {
    await backend.openLink(name, LINKS[name]);
  } catch {
    if (statusEl) statusEl.textContent = tr('link.failed');
  }
}

// A page label that opens in the browser, its address as selectable text, and Copy.
function linkRow(label, name, statusEl) {
  const url = LINKS[name];
  const address = h('span', { class: 'url', text: url });
  return h('li', { class: 'link-row' },
    h('button', { type: 'button', class: 'link-button link-label', text: label, onclick: () => openLink(name, statusEl) }),
    address,
    h('button', { type: 'button', class: 'chip', text: tr('common.copy'), 'aria-label': `${tr('common.copy')}: ${label}`, onclick: () => copyText(url, statusEl, address) }));
}

// ---- pieces of a view ----
const title = (text, cls = 'frame-title') => h('h2', { class: cls, id: 'view-title', text });

function tiles(pairs) {
  const shown = pairs.filter(Boolean);
  if (!shown.length) return null;
  return h('dl', { class: 'tiles', 'data-n': String(shown.length) },
    shown.map(([label, value]) => h('div', { class: 'tile' }, h('dt', { text: label }), h('dd', { text: value }))));
}

function detailRows(pairs) {
  return h('dl', { class: 'result-details' },
    pairs.filter(([, v]) => v).map(([k, v]) => h('div', null, h('dt', { text: k }), h('dd', { text: v }))));
}

// The quiet way into "Report a problem", at the end of every "Technical details".
const problemLink = () => h('button', { type: 'button', class: 'link-button', text: tr('problem.open'), onclick: openProblem });

function techDetails(rows, log, note) {
  return h('details', { class: 'tech' },
    h('summary', { text: tr('details.summary') }),
    note ? h('p', { class: 'fine tech-note', text: note }) : null,
    detailRows(rows),
    log && log.length ? [
      h('p', { class: 'tech-h', text: tr('details.log') }),
      h('ol', { class: 'log' }, log.map((e) => h('li', null,
        h('code', { text: e.operation }), h('span', { text: `${e.code} → ${e.response}` })))),
      h('p', { class: 'fine', text: tr('details.logNote') }),
    ] : null,
    problemLink());
}

function usbTechRows(r) {
  const card = state.card;
  const rows = [
    [tr('details.source'), r.source ? sourceText(r) : null],
    [tr('details.raw'), r.rawWords.length ? r.rawWords.join(', ') : null],
    [tr('details.firmware'), firmwareOf(r.firmware)],
    [tr('details.cameraNote'), r.reason],
  ];
  if (card) {
    const i = card.info;
    let outcome = tr(i.parseable ? 'fail.generic' : 'details.cardOtherFormat');
    if (card.res) outcome = card.res.supported ? fmt(card.res.shutterCount) : parserText(state.lang, 'reason', card.res.reasonCode, card.res.reason, card.res.reasonArgs);
    const whole = Number.isInteger(i.examined) && Number.isInteger(i.objects);
    rows.push(
      [tr('details.card'), [i.name, i.format, Number.isFinite(i.size) ? megabytes(i.size) : null, Number.isInteger(i.slot) ? tr('details.cardSlot', { n: i.slot }) : null].filter(Boolean).join(' · ')],
      [tr('details.cardExamined'), whole ? tr('details.cardExaminedValue', { examined: fmt(i.examined), objects: fmt(i.objects) }) : null],
      [tr('details.cardResult'), outcome]);
  } else {
    rows.push([tr('details.card'), state.cardNote]);
  }
  return rows;
}

// ---- views ----
// "Which cameras give an exact count?": three groups. The middle one is the
// parser's own tested list, so it cannot drift from what the photo route reads.
function explainer() {
  const names = models ? models.testedModels().map((m) => m.name).join(', ') : 'EOS R5, R6, R8';
  const group = (key, vars) => h('div', null, h('dt', { text: tr(`${key}.h`) }), h('dd', { text: tr(key, vars) }));
  return h('details', { class: 'tech explain' },
    h('summary', { text: tr('explain.summary') }),
    h('dl', { class: 'groups' }, group('explain.usb'), group('explain.photo', { models: names }), group('explain.rounded')),
    h('button', { type: 'button', class: 'link-button', text: tr('cams.seeAll'), onclick: openCameras }));
}

// ---- supported cameras ----
function camerasTable() {
  const badge = (cls, text, note) => h('span', { class: `cam-badge cam-${cls}` }, text, note ? h('span', { class: 'cam-note', text: note }) : null);
  const status = (tested) => tr(tested ? 'cams.tested' : 'cams.expected');
  const table = h('table', { class: 'cams' },
    h('thead', null, h('tr', null, ...['camera', 'usb', 'photo', 'best'].map((c) => h('th', { scope: 'col', text: tr(`cams.col.${c}`) })))));
  for (const g of CAMERA_GROUPS) {
    const body = h('tbody', null, h('tr', { class: 'cam-group' }, h('th', { scope: 'colgroup', colspan: '4', text: tr(`cams.group.${g.key}`) })));
    for (const raw of g.rows) {
      const r = supportRow(raw, models);
      const usb = r.usb === 'none' ? badge('none', tr('cams.usb.none')) : badge(r.usb, tr(`cams.usb.${r.usb}`), status(r.usbTested));
      const photo = r.photo === 'yes' ? badge('exact', tr('cams.photo.yes'), status(r.photoTested)) : badge(r.photo === 'no' ? 'none' : 'unknown', tr(`cams.photo.${r.photo}`));
      body.append(h('tr', null,
        h('th', { scope: 'row', text: r.labelKey ? tr(r.labelKey) : r.name }),
        h('td', null, usb), h('td', null, photo), h('td', null, badge(r.best, tr(`cams.best.${r.best}`)))));
    }
    table.append(body);
  }
  return table;
}
function openCameras() {
  $('cameras-table').replaceChildren(camerasTable());
  showDialog($('cameras'));
}

function viewWaiting() {
  const steps = ['wait.step1', 'wait.step2', 'wait.step3', 'wait.step4'];
  return {
    body: [
      title(tr('wait.title')),
      h('ol', { class: 'steps' }, steps.map((key, i) => h('li', null,
        h('span', { class: 'step-n', 'aria-hidden': 'true', text: pad2(i + 1) }), h('span', { text: tr(key) })))),
      state.listError
        ? h('p', { class: 'callout', text: tr('wait.unavailable', { message: state.listError }) })
        : h('p', { class: 'looking' }, h('span', { class: 'pulse', 'aria-hidden': 'true' }), tr('wait.looking')),
      explainer(),
    ],
    actions: [['wifi', tr('wifi.open'), () => go('wifi'), 'quiet'], ['photo', tr('action.photo'), choosePhoto, 'quiet']],
  };
}

// Reading without a cable: what to do on the camera and here before Connect.
// The app does nothing on the network until that button is pressed.
function viewWifi() {
  return {
    body: [
      title(tr('wifi.title')),
      h('ol', { class: 'steps' }, ['wifi.step1', 'wifi.step2', 'wifi.step3', 'wifi.step4'].map((key, i) => h('li', null,
        h('span', { class: 'step-n', 'aria-hidden': 'true', text: pad2(i + 1) }), h('span', { text: wholeWifi(tr(key)) })))),
      h('p', { class: 'result-note', text: wholeWifi(tr('wifi.note')) }),
    ],
    actions: [['connect', tr('wifi.connect'), readWifi, 'primary'], ['back', tr('wifi.back'), () => go(idleView()), 'quiet']],
  };
}

function viewFound() {
  const many = state.cameras.length > 1;
  const body = many
    ? [
      title(tr('found.pickTitle')),
      h('p', { class: 'frame-hint', text: tr('found.pickHint') }),
      h('div', { class: 'picker', role: 'radiogroup', 'aria-labelledby': 'view-title' },
        state.cameras.map((c) => h('label', { class: 'pick' },
          h('input', {
            type: 'radio', name: 'camera', value: c.id, checked: c.id === state.selectedId,
            onchange: () => { state.selectedId = c.id; render(); },
          }),
          h('span', { text: unbroken(cameraName(c)) })))),
    ]
    : [
      h('p', { class: 'result-kicker', text: tr('found.kicker') }),
      title(unbroken(cameraName(state.cameras[0])), 'frame-title frame-title-big'),
      h('p', { class: 'frame-hint', text: tr('found.hint') }),
    ];
  return {
    body,
    actions: [
      ['read', tr('found.read'), readCamera, selected() ? 'primary' : 'disabled'],
      ['photo', tr('action.photo'), choosePhoto, 'quiet'],
    ],
  };
}

function viewReading() {
  if (overWifi() && state.phase !== 'card') {
    return {
      announce: tr('announce.wifi'),
      body: [
        title(tr('wifi.connecting')),
        h('p', { class: 'result-message', text: tr('wifi.connectingHint') }),
        isMac() ? h('p', { class: 'frame-hint', text: tr('wifi.connectingMac') }) : null,
      ],
      actions: [['cancel', tr('wifi.cancel'), () => { backend.cancelWifi().catch(() => {}); }, 'quiet']],
    };
  }
  return {
    body: [
      title(state.phase === 'card' ? tr('reading.card') : tr('reading.title', { name: unbroken(cameraName(selected())) })),
      h('p', { class: 'frame-hint', text: tr(overWifi() ? 'wifi.hint' : 'reading.hint') }),
    ],
    actions: [['read', tr('reading.button'), null, 'disabled']],
  };
}

function viewPhotoBusy() {
  return {
    body: [title(tr('photo.readingTitle')), h('p', { class: 'frame-hint', text: tr('photo.reading') })],
    actions: [['photo', tr('reading.button'), null, 'disabled']],
  };
}

// Buy Me a Coffee: offered only once a count is on screen, beside the photo button.
const coffeeAction = () => ['coffee', tr('action.coffee'), () => openLink('coffee'), 'coffee'];

function viewResult() {
  const f = facts();
  const { r, kind } = f;
  const name = unbroken(r.model || tr('name.camera'));
  const firmware = firmwareOf(r.firmware);
  const meta = (label) => [label, firmware && tr('meta.firmware', { firmware }), tr('meta.read', { date: dateTime(state.readAt) })].filter(Boolean).join(' · ');
  const resultActions = (save) => [
    // With the camera unplugged (or several to pick from) there is nothing to
    // read again: offer the way back to the connection view instead.
    overWifi() ? ['wifi', tr('action.again'), () => go('wifi'), 'primary']
      : selected() ? ['read', tr('action.again'), readCamera, 'primary'] : ['back', tr('action.back'), () => go(idleView()), 'primary'],
    save ? ['save', tr('action.save'), openReport, 'quiet'] : null,
    ['photo', tr('action.photo'), choosePhoto, 'quiet'],
    save ? coffeeAction() : null,
  ];
  const support = supportText(f);
  const rejoin = overWifi() ? h('p', { class: 'callout', text: tr('wifi.done') }) : null;
  const status = h('p', { class: 'fine', role: 'status' });
  const crosscheck = () => [h('ul', { class: 'links' }, linkRow(tr('unverified.link'), 'crosscheck', status)), status];
  const supportBlock = support ? [
    h('p', { class: 'callout', text: support }),
    f.support.status === 'unknown' ? crosscheck() : null,
  ] : null;

  if (kind === 'none' && !f.fromPhoto) {
    return {
      body: [
        h('p', { class: 'result-kicker', text: tr('none.kicker', { name }) }),
        title(tr('none.title'), 'result-message'),
        h('p', { class: 'result-note', text: tr('none.generic') }),
        supportBlock,
        rejoin,
        techDetails(usbTechRows(r), r.log),
      ],
      actions: resultActions(false),
    };
  }

  if (kind === 'unverified') {
    return {
      body: [
        h('p', { class: 'result-kicker', text: tr('result.kickerUsb', { name }) }),
        title(tr('unverified.title'), 'result-message'),
        tiles([
          r.total != null && [tr('tile.higher'), fmt(r.total)],
          r.mechanical != null && [tr('tile.lower'), fmt(r.mechanical)],
          f.photo && [tr('tile.cardPhoto'), fmt(f.photo.shutterCount)],
        ]),
        h('p', { class: 'raw' }, tr('unverified.raw', { source: r.source || 'USB' }), ' ', h('code', { text: r.rawWords.join(', ') || '—' })),
        h('p', { class: 'result-note', text: tr('unverified.body') }),
        crosscheck(),
        h('p', { class: 'result-meta', text: meta(f.metaLabel) }),
        rejoin,
        techDetails(usbTechRows(r), r.log),
      ],
      actions: resultActions(true),
    };
  }

  // A count on show: exact over USB, rounded over USB, or exact from the card's newest photo.
  // One box for what must be read: why the number is rounded, what the card's
  // photo said, and whether a photo can give the exact number.
  const box = [];
  if (f.heroRounded) {
    box.push(h('p', null, h('strong', { text: tr('why.total', rangeOf(f.hero)) })));
  }
  if (f.check === 'stale' || f.check === 'over') {
    box.push(h('p', { text: tr(`check.${f.check}`, { count: fmt(f.photo.shutterCount) }) }));
  }
  if (support) box.push(h('p', { text: support }));
  const ratingNote = f.cycles ? tr(f.wearIsMech ? 'note.usedMech' : 'note.usedTotal') : null;
  return {
    locked: true,
    announce: tr('announce.result', { label: tr(f.heroLabel), count: fmt(f.hero) }),
    body: [
      h('p', { class: 'result-kicker', text: tr('result.kickerUsb', { name }) }),
      h('p', { class: 'result-count', id: 'view-title', text: fmt(f.hero) }),
      h('p', { class: 'result-label', text: tr(f.heroLabel) }),
      f.fromPhoto ? h('p', { class: 'result-meta' }, f.photoFile,
        f.check === 'match' ? [' · ', h('span', { class: 'ok', text: tr('check.match') })] : null) : null,
      tiles([
        f.mech != null && [tr('result.mechanical'), (f.rounded ? '≤ ' : '') + fmt(f.mech)],
        (f.check === 'stale' || f.check === 'over') && [tr('tile.cardPhoto'), fmt(f.photo.shutterCount)],
        f.cycles && [tr('tile.rating'), fmt(f.cycles)],
        f.cycles && [tr('tile.used'), usedText(f.wear, f.cycles, f.wearRounded)],
      ]),
      h('p', { class: 'result-fun', text: funMessage(f.hero, state.lang) }),
      h('p', { class: 'result-meta', text: meta(f.metaLabel) }),
      box.length ? h('div', { class: f.check === 'over' ? 'callout callout-warn' : 'callout' }, box) : null,
      support && f.support.status === 'unknown' ? crosscheck() : null,
      rejoin,
      // With the exact total on show, only the mechanical number is still rounded.
      f.fromPhoto && f.rounded && f.mech != null ? h('p', { class: 'result-note', text: tr('why.mech', rangeOf(f.mech)) }) : null,
      techDetails(usbTechRows(r), r.log, ratingNote),
    ],
    actions: resultActions(true),
  };
}

function viewPhoto() {
  const p = state.photo;
  const date = shortDate(p.dateTimeOriginal);
  const name = unbroken(p.model || (p.fileType ? tr('name.file', { type: p.fileType }) : tr('name.thisFile')));
  const rows = [
    [tr('details.source'), p.fileType ? tr('details.sourcePhoto', { type: p.fileType }) : null],
    [tr('details.firmware'), p.firmware],
    [tr('details.date'), p.dateTimeOriginal],
    [tr('details.mode'), parserText(state.lang, 'mode', p.shutterMode, p.shutterMode)],
    [tr('details.readBytes'), p.bytesRead != null ? tr('details.readValue', { read: megabytes(p.bytesRead), size: megabytes(p.fileSize) }) : null],
  ];
  const back = ['back', tr('action.back'), () => go(idleView()), 'quiet'];

  if (!p.supported) {
    const reason = p.reason ? parserText(state.lang, 'reason', p.reasonCode, p.reason, p.reasonArgs) : tr('fail.generic');
    return {
      body: [
        h('p', { class: 'result-kicker', text: p.model ? tr('none.kickerPhoto', { name }) : tr('none.kickerPhotoBare') }),
        title(unbroken(reason), 'result-message'),
        h('p', { class: 'result-meta', text: [date && tr('meta.taken', { date }), tr('meta.local')].filter(Boolean).join(' · ') }),
        techDetails(rows, null),
      ],
      actions: [['photo', tr('action.photoAgain'), choosePhoto, 'primary'], back],
    };
  }

  const cycles = ratingFor(p.model);
  return {
    locked: true,
    announce: tr('announce.result', { label: tr('result.total'), count: fmt(p.shutterCount) }),
    body: [
      h('p', { class: 'result-kicker', text: tr('result.kickerPhoto', { name }) }),
      h('p', { class: 'result-count', id: 'view-title', text: fmt(p.shutterCount) }),
      h('p', { class: 'result-label', text: tr('result.total') }),
      tiles([
        cycles && [tr('tile.rating'), fmt(cycles)],
        cycles && [tr('tile.used'), usedText(p.shutterCount, cycles)],
      ]),
      h('p', { class: 'result-fun', text: funMessage(p.shutterCount, state.lang) }),
      h('p', { class: 'result-meta', text: [tr('meta.exact'), p.firmware && tr('meta.firmware', { firmware: p.firmware }), date && tr('meta.taken', { date }), tr('meta.local')].filter(Boolean).join(' · ') }),
      h('p', { class: 'result-note', text: tr('note.photo', { counts: parserText(state.lang, 'counts', p.countsCode, p.counts) }) + (p.confidence === 'medium' ? tr('note.photoMedium') : '') }),
      techDetails(rows, null, cycles ? tr('note.usedTotal') : null),
    ],
    actions: [['photo', tr('action.photoAgain'), choosePhoto, 'primary'], ['save', tr('action.save'), openReport, 'quiet'], back, coffeeAction()],
  };
}

const ERROR_KINDS = ['noCamera', 'busy', 'disconnected', 'timeout', 'os', 'unsupported', 'noDeviceInfo', 'notCanon', 'internal',
  'noWifi', 'noAnswer', 'notWaiting', 'blocked', 'notApproved', 'refused', 'protocol'];

function viewError() {
  const e = state.error;
  const known = ERROR_KINDS.includes(e.kind);
  const wifi = overWifi();
  const tips = wifi
    ? [e.kind === 'blocked' && isMac() ? 'err.wifiTipMac' : null, 'err.wifiTip1', 'err.wifiTip2', 'err.wifiTip3', 'err.wifiTip4'].filter(Boolean)
    : ['err.tip1', 'err.tip2', 'err.tip3', 'err.tip4'];
  return {
    announce: tr('announce.error'),
    body: [
      h('p', { class: 'result-kicker', text: tr('err.title') }),
      title(tr(known ? `err.${e.kind}` : 'err.generic'), 'result-message'),
      h('div', { class: 'tips' },
        h('p', { class: 'tips-h', text: tr('err.tipsTitle') }),
        h('ul', null, tips.map((key) => h('li', { text: wholeWifi(tr(key)) })))),
      e.message ? h('details', { class: 'tech' },
        h('summary', { text: tr('err.detail') }),
        h('p', { class: 'raw' }, h('code', { text: e.message }))) : null,
    ],
    actions: [
      wifi ? ['wifi', tr('err.retry'), () => go('wifi'), 'primary']
        : ['read', tr('err.retry'), () => (selected() ? readCamera() : go(idleView())), 'primary'],
      ['photo', tr('action.photo'), choosePhoto, 'quiet'],
      ['problem', tr('problem.open'), openProblem, 'quiet'],
    ],
  };
}

const VIEWS = {
  waiting: viewWaiting, found: viewFound, wifi: viewWifi, reading: viewReading, result: viewResult,
  error: viewError, photoBusy: viewPhotoBusy, photo: viewPhoto,
};

// ---- rendering ----
function renderPill() {
  const pill = $('pill');
  let tone = 'idle';
  let text = tr('pill.none');
  if (state.view === 'reading') { tone = 'busy'; text = overWifi() ? tr('wifi.pill') : tr('pill.reading', { name: cameraName(selected()) }); }
  else if (state.listError) { tone = 'off'; text = tr('pill.unavailable'); }
  else if (state.cameras.length === 1) { tone = 'on'; text = tr('pill.one', { name: cameraName(state.cameras[0]) }); }
  else if (state.cameras.length > 1) { tone = 'on'; text = tr('pill.many', { n: state.cameras.length }); }
  if (backend && backend.preview) text = `${text} · ${tr('pill.preview')}`;
  pill.dataset.tone = tone;
  $('pill-text').textContent = text;
}

function renderStatic() {
  document.documentElement.lang = state.lang === 'zh' ? 'zh-Hans' : 'en';
  for (const el of document.querySelectorAll('[data-i18n]')) el.textContent = tr(el.dataset.i18n);
  for (const b of document.querySelectorAll('[data-set-lang]')) b.setAttribute('aria-pressed', String(b.dataset.setLang === state.lang));
  const status = $('about-status');
  $('about-links').replaceChildren(
    linkRow(tr('about.link.repo'), 'repo', status),
    linkRow(tr('about.link.support'), 'coffee', status),
    linkRow(tr('about.link.site'), 'site', status),
    linkRow(tr('unverified.link'), 'crosscheck', status),
    // Not a page to open straight away: the dialog shows the report first.
    h('li', { class: 'link-row' }, h('button', {
      type: 'button', class: 'link-button link-label', text: tr('problem.open'),
      onclick: () => { $('about').close(); openProblem(); },
    })));
}

let announced = '';
function render({ focus = false } = {}) {
  const held = document.activeElement && actions.contains(document.activeElement) ? document.activeElement.dataset.action : null;
  const open = view.querySelector('details.tech') && view.querySelector('details.tech').open;
  const v = VIEWS[state.view]();
  frame.dataset.view = state.view;
  frame.classList.toggle('has-count', Boolean(v.locked));
  frame.classList.toggle('is-busy', state.view === 'reading' || state.view === 'photoBusy');
  view.replaceChildren(...v.body.flat(Infinity).filter(Boolean));
  if (open && view.querySelector('details.tech')) view.querySelector('details.tech').open = true;
  actions.replaceChildren(...v.actions.filter(Boolean).map(([id, label, run, style]) => {
    const b = h('button', {
      type: 'button', 'data-action': id, text: label, disabled: style === 'disabled',
      class: style === 'quiet' ? 'button button-quiet' : style === 'coffee' ? 'coffee-button' : 'button', onclick: run,
    });
    // A drawn cup, not the ☕ emoji: Windows' button font has no colour emoji.
    if (style === 'coffee') b.prepend(h('img', { src: 'coffee.svg', alt: '', class: 'coffee-icon', width: '18', height: '18' }));
    return b;
  }));
  renderPill();

  const target = focus ? actions.querySelector('button:not([disabled])') : (held && actions.querySelector(`[data-action="${held}"]`));
  if (target) target.focus({ preventScroll: true });

  const say = v.announce
    || (state.view === 'found' && state.cameras.length === 1 ? tr('announce.found', { name: cameraName(state.cameras[0]) }) : '')
    || (state.view === 'waiting' ? tr('announce.waiting') : '');
  if (say !== announced) { announced = say; $('announce').textContent = say; }
}

function setView(next) {
  if (next !== state.view) sessionLog.add('view', `${state.view} -> ${next}`);
  state.view = next;
}
function go(next, opts = { focus: true }) {
  setView(next);
  render(opts);
  $('main').scrollTop = 0;
}

// Focus-lock: the corners jump in, flash and settle, like a camera confirming focus.
let armTimer = 0;
function playFocusLock() {
  frame.classList.remove('is-arming');
  void frame.offsetWidth; // restart the animation
  frame.classList.add('is-arming');
  clearTimeout(armTimer);
  armTimer = setTimeout(() => frame.classList.remove('is-arming'), 700);
}

// ---- camera ----
let lastList = '';
async function poll() {
  if (readLock || document.hidden) return;
  let cameras = [];
  let listError = null;
  try {
    const found = await backend.listCameras();
    if (Array.isArray(found)) cameras = found.filter((c) => c && typeof c.id === 'string');
  } catch (e) {
    listError = typeof e === 'string' ? e : (e && e.message) || 'unknown error';
  }
  if (readLock) return; // a read started while the list was on its way
  const signature = JSON.stringify([cameras, listError]);
  if (signature === lastList) return;
  lastList = signature;
  state.cameras = cameras;
  state.listError = listError;
  if (!cameras.some((c) => c.id === state.selectedId)) state.selectedId = cameras.length === 1 ? cameras[0].id : null;
  if (state.view === 'waiting' || state.view === 'found') setView(idleView());
  render(); // the pill, and the view's own buttons
  // Browser preview only: ?mock=…&auto=1 reads straight away, for screenshots.
  if (backend.preview && state.view === 'found' && params.has('auto')) readCamera();
}

// One read at a time. The lock is held from the click until the card's photo
// has been parsed and close_camera has resolved, so a second read_camera can
// never be queued ahead of a range read that belongs to this one.
let readLock = false;
// Counts card-photo sessions; a range request from a session that has ended
// (finished, failed or timed out) is refused here and never reaches the backend.
let cardRun = 0;

function readCamera() {
  const camera = selected();
  return camera ? startRead('usb', () => backend.readCamera(camera.id)) : undefined;
}
// Over the camera's own Wi-Fi: the same reading, after the user's OK on the camera.
const readWifi = () => startRead('wifi', () => backend.readWifiCamera());

async function startRead(via, request) {
  if (readLock || state.view === 'photoBusy') return;
  readLock = true;
  state.via = via;
  go('reading', { focus: false });
  try {
    await readOnce(request);
  } finally {
    readLock = false;
    lastList = ''; // the next poll redraws the connection whatever happened meanwhile
  }
  if (backend.preview && params.has('auto')) previewOpen();
}

async function readOnce(request) {
  const started = Date.now();
  let res;
  try {
    res = await request();
  } catch (e) {
    res = { status: 'error', kind: 'internal', message: typeof e === 'string' ? e : (e && e.message) || '' };
  }
  const ok = res && res.status === 'ok' && res.reading;
  if (!ok && res && res.kind === 'cancelled') { go('wifi'); return; }
  // Let the corners hunt for a moment even when the camera answers at once.
  const rest = 600 - (Date.now() - started);
  if (rest > 0) await new Promise((resolve) => { setTimeout(resolve, rest); });
  const info = (ok && res.photo) || null;
  let card = info ? { info, res: null, failed: false } : null;
  if (info && info.parseable) {
    // The backend kept the session open for this photo: read it, then always close.
    state.phase = 'card';
    render();
    const run = ++cardRun;
    const began = sessionLog.now();
    try {
      card.res = await readCardPhoto(info, () => run === cardRun);
      sessionLog.add('card_photo', photoOutcome(card.res), sessionLog.now() - began);
    } catch (e) {
      console.error('RCount: card photo read failed:', e instanceof Error ? e.name : 'unknown error');
      sessionLog.add('card_photo', `error ${failName(e)}`, sessionLog.now() - began);
      card.failed = true;
    } finally {
      cardRun += 1; // no more range requests from this session
      try { await backend.closeCamera(); } catch { /* nothing more to do: the backend owns the session */ }
      state.phase = null;
    }
  }
  if (ok) {
    state.reading = { ...res.reading, via: state.via, rawWords: res.reading.rawWords || [], log: res.reading.log || [] };
    state.readAt = new Date();
    state.card = card;
    state.cardNote = typeof res.photoNote === 'string' ? res.photoNote : null;
    happened.reading = sessionLog.elapsed();
    go('result');
    if (frame.classList.contains('has-count')) playFocusLock();
  } else {
    state.error = { kind: (res && res.kind) || '', message: (res && res.message) || '' };
    happened.error = sessionLog.elapsed();
    go('error');
  }
}

// For the session log: what a photo gave, and why a read failed. Never the
// file's name or anything else read from it.
const photoOutcome = (res) => (res.supported ? `ok, ${res.fileType || 'photo'}, count ${res.shutterCount}` : `no count (${res.reasonCode || 'no reason given'})`);
const failName = (e) => (e instanceof Error ? (e.message === 'timeout' ? 'timeout' : e.name) : 'unknown error');

// The newest photo on the camera's card, read through the backend in the
// ranges the shared parser asks for (a head block, then for a CR3 one more).
function toBuffer(bytes) {
  if (bytes instanceof ArrayBuffer) return bytes;
  if (ArrayBuffer.isView(bytes)) return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return Uint8Array.from(bytes).buffer;
}
async function readCardPhoto(info, live) {
  const { readShutterCount } = await import('./parser/index.js');
  const source = {
    size: info.size,
    slice: (start, end) => ({
      arrayBuffer: async () => {
        if (!live()) throw new Error('the camera session has ended');
        return toBuffer(await backend.readPhotoRange(start, Math.min(end, info.size) - start));
      },
    }),
  };
  const reading = readShutterCount(source);
  reading.catch(() => {}); // a late failure after the timeout below is already handled
  let timer;
  try {
    return await Promise.race([reading, new Promise((_, reject) => { timer = setTimeout(() => reject(new Error('timeout')), 30000); })]);
  } finally {
    clearTimeout(timer);
  }
}

// ---- photo ----
function choosePhoto() {
  fileInput.value = '';
  fileInput.click();
}

let job = 0;
async function handlePhoto(file) {
  if (!file || readLock) return;
  const mine = ++job;
  go('photoBusy', { focus: false });
  let res;
  let timer;
  let outcome;
  const began = sessionLog.now();
  try {
    const { readShutterCount } = await import('./parser/index.js');
    // A file that is not fully on this computer (a cloud placeholder, a card
    // that was pulled) can stall the read forever; give up after 15 s.
    res = await Promise.race([
      readShutterCount(file),
      new Promise((_, reject) => { timer = setTimeout(() => reject(new Error('timeout')), 15000); }),
    ]);
    outcome = photoOutcome(res);
  } catch (e) {
    // Name only: never the file's name or anything read from it.
    console.error('RCount: read failed:', e instanceof Error ? e.name : 'unknown error');
    outcome = `error ${failName(e)}`;
    res = { supported: false, reason: tr('fail.read'), fileType: null };
  }
  clearTimeout(timer);
  sessionLog.add('photo_file', outcome, sessionLog.now() - began);
  if (mine !== job) return;
  state.photo = res;
  happened.photo = sessionLog.elapsed();
  go('photo');
  if (res.supported) playFocusLock();
}

fileInput.addEventListener('change', () => handlePhoto(fileInput.files[0]));

// A file dropped anywhere in the window is read; it must never make the web
// view navigate to it.
const hasFiles = (e) => e.dataTransfer && Array.from(e.dataTransfer.types || []).includes('Files');
window.addEventListener('dragover', (e) => {
  if (!hasFiles(e)) return;
  e.preventDefault();
  const ready = !readLock;
  e.dataTransfer.dropEffect = ready ? 'copy' : 'none';
  frame.classList.toggle('is-over', ready);
});
window.addEventListener('dragleave', (e) => { if (!e.relatedTarget) frame.classList.remove('is-over'); });
window.addEventListener('drop', (e) => {
  if (!hasFiles(e)) return;
  e.preventDefault();
  frame.classList.remove('is-over');
  for (const d of document.querySelectorAll('dialog[open]')) d.close();
  handlePhoto(e.dataTransfer.files[0]);
});

// ---- report ----
function summary(includeSerial) {
  const usb = state.view !== 'photo';
  const rows = [];
  const notes = [];
  let kicker;
  let value = '';
  let label = '';
  let log = [];
  if (usb) {
    const f = facts();
    const { r } = f;
    const ranged = (v) => tr('report.range', rangeOf(v));
    kicker = tr('result.kickerUsb', { name: r.model || tr('name.camera') });
    rows.push([tr('report.camera'), r.model], [tr('details.firmware'), firmwareOf(r.firmware)]);
    if (r.serialHint) rows.push([tr('report.serialLabel'), includeSerial ? tr('report.serialEnds', { digits: r.serialHint }) : tr('report.serialHidden')]);
    if (f.kind === 'unverified') {
      if (r.total != null) rows.push([tr('tile.higher'), fmt(r.total)]);
      if (r.mechanical != null) rows.push([tr('tile.lower'), fmt(r.mechanical)]);
      rows.push([tr('details.raw'), r.rawWords.join(', ')]);
      notes.push(tr('unverified.title'));
    } else {
      value = fmt(f.hero);
      label = tr(f.heroLabel);
      // The photo's file name stays out of the report; its date is enough.
      if (f.fromPhoto) rows.push([tr('report.exactPhoto'), fmt(f.hero)], [tr('report.taken'), f.photoDate]);
      if (f.rounded) {
        if (r.total != null && !f.fromPhoto) rows.push([tr('result.totalRounded'), ranged(r.total)]);
        if (r.mechanical != null) rows.push([tr('result.mechRounded'), ranged(r.mechanical)]);
      } else if (!f.fromPhoto) {
        if (r.total != null) rows.push([tr('result.total'), fmt(r.total)]);
        if (r.mechanical != null) rows.push([tr('result.mechanical'), fmt(r.mechanical)]);
      }
      if (f.check === 'stale' || f.check === 'over') rows.push([tr('report.cardPhoto'), fmt(f.photo.shutterCount)]);
      if (f.cycles) rows.push([tr('tile.rating'), tr('report.ratingValue', { cycles: fmt(f.cycles), pct: usedText(f.wear, f.cycles, f.wearRounded) })]);
      if (f.check === 'match') notes.push(tr('check.match'));
      if (f.check === 'stale' || f.check === 'over') notes.push(tr(`check.${f.check}`, { count: fmt(f.photo.shutterCount) }));
      if (f.cycles) notes.push(tr(f.wearIsMech ? 'note.usedMech' : 'note.usedTotal'));
    }
    rows.push([tr('report.precision'), f.metaLabel]);
    if (r.source) rows.push([tr('details.source'), sourceText(r)]);
    rows.push([tr('report.readAt'), dateTime(state.readAt)]);
    log = r.log.map((e) => `${e.operation} ${e.code} -> ${e.response}`);
  } else {
    const p = state.photo;
    const cycles = ratingFor(p.model);
    kicker = tr('result.kickerPhoto', { name: p.model || tr('name.thisFile') });
    value = fmt(p.shutterCount);
    label = tr('result.total');
    rows.push([tr('report.camera'), p.model], [tr('details.firmware'), p.firmware], [tr('result.total'), value]);
    if (cycles) rows.push([tr('tile.rating'), tr('report.ratingValue', { cycles: fmt(cycles), pct: usedText(p.shutterCount, cycles) })]);
    rows.push([tr('report.precision'), tr('meta.exact')], [tr('details.source'), p.fileType ? tr('details.sourcePhoto', { type: p.fileType }) : null], [tr('report.taken'), p.dateTimeOriginal]);
    notes.push(tr('note.photo', { counts: parserText(state.lang, 'counts', p.countsCode, p.counts) }));
  }
  return {
    heading: tr('report.heading'),
    kicker, value, label,
    rows: rows.filter(([, v]) => v),
    notes,
    logTitle: tr('report.commands'),
    log,
    footer: tr('report.footer'),
  };
}

const report = $('report');
const reportSerial = $('report-serial');
const hasReport = () => (state.view === 'result' && state.reading && (readingKind(state.reading) !== 'none' || facts().fromPhoto)) || (state.view === 'photo' && state.photo && state.photo.supported);
const currentSummary = () => summary(reportSerial.checked);

function refreshReport() {
  if (!hasReport()) { if (report.open) report.close(); return; }
  $('report-serial-row').hidden = !(state.view === 'result' && state.reading.serialHint);
  const preview = $('report-preview');
  preview.value = reportText(currentSummary());
  preview.scrollTop = 0;
}
function openReport() {
  if (!hasReport()) return;
  reportSerial.checked = false; // the serial stays out unless asked for, every time
  $('report-status').textContent = '';
  refreshReport();
  showDialog(report);
}
reportSerial.addEventListener('change', refreshReport);

// The report leaves the app through the clipboard only. The app has no
// file-system or download access, so it never claims to have saved a file.
$('report-copy').addEventListener('click', () => copyText($('report-preview').value, $('report-status'), $('report-preview')));
$('report-png').addEventListener('click', async () => {
  const status = $('report-status');
  try {
    // The image is handed over as a promise so the clipboard call itself
    // happens inside the click (WebKit requires that).
    const image = reportPng(currentSummary()).then((blob) => blob || Promise.reject(new Error('no image')));
    await navigator.clipboard.write([new ClipboardItem({ 'image/png': image })]);
    status.textContent = tr('report.imageCopied');
  } catch {
    status.textContent = tr('report.imageFailed');
  }
});

// ---- report a problem ----
// The diagnostic text is shown first and leaves only through the clipboard,
// when the user presses Copy. The form is a page in their browser; the app
// sends nothing to it.
function problemText() {
  return problemReport({
    app: appInfo,
    userAgent: navigator.userAgent,
    lang: state.lang,
    systemLang: navigator.language,
    view: state.view,
    reading: state.reading,
    readingAt: happened.reading,
    card: state.reading ? state.card : null,
    cardNote: state.cardNote,
    photo: state.photo,
    photoAt: happened.photo,
    error: state.error,
    errorAt: happened.error,
    log: sessionLog,
  });
}
function openProblem() {
  const preview = $('problem-preview');
  preview.value = problemText();
  $('problem-url').textContent = LINKS.problem;
  $('problem-status').textContent = '';
  showDialog($('problem'));
  preview.scrollTop = 0;
}
$('problem-copy').addEventListener('click', () => copyText($('problem-preview').value, $('problem-status'), $('problem-preview')));
$('problem-form').addEventListener('click', () => openLink('problem', $('problem-status')));

// ---- dialogs ----
// A dialog remembers what opened it. The buttons under the card are rebuilt
// whenever the camera list changes, so focus goes back by action name when
// the very element is gone.
const openers = new WeakMap();
function showDialog(d) {
  if (d.open) return;
  const from = document.activeElement;
  openers.set(d, from && from !== document.body ? { el: from, action: from.dataset.action } : null);
  d.showModal();
}
for (const d of document.querySelectorAll('dialog')) {
  d.addEventListener('click', (e) => {
    // The close buttons, and a click on the backdrop (the dialog element itself).
    if (e.target === d || e.target.closest('[data-close]')) d.close();
  });
  d.addEventListener('close', () => {
    const from = openers.get(d);
    if (!from) return;
    const back = from.el.isConnected ? from.el : (from.action && actions.querySelector(`[data-action="${from.action}"]:not([disabled])`));
    if (back) back.focus({ preventScroll: true });
  });
}
$('cameras-open').addEventListener('click', openCameras);
$('about-open').addEventListener('click', () => {
  $('about-status').textContent = '';
  showDialog($('about'));
});

// ---- language ----
for (const b of document.querySelectorAll('[data-set-lang]')) {
  b.addEventListener('click', () => {
    state.lang = b.dataset.setLang === 'zh' ? 'zh' : 'en';
    rememberLang(state.lang);
    renderStatic();
    render();
    refreshReport();
    if ($('cameras').open) $('cameras-table').replaceChildren(camerasTable());
  });
}

// ---- start ----
// Preview only: ?open=cameras shows the supported-cameras list, ?open=problem
// the problem report (with &auto=1, once the read is over).
function previewOpen() {
  if (!backend.preview) return;
  if (params.get('open') === 'cameras') openCameras();
  if (params.get('open') === 'problem') openProblem();
}

async function start() {
  backend = withLog(await createBackend(), sessionLog);
  try { appInfo = await backend.appInfo(); } catch { /* the report says "unknown" */ }
  try { models = await import('./parser/models.js'); } catch { /* parser copy missing: photo facts stay unknown */ }
  // Preview only: ?lang=zh picks the language without remembering it.
  if (backend.preview && ['en', 'zh'].includes(params.get('lang'))) state.lang = params.get('lang');
  renderStatic();
  render();
  await poll();
  if (!params.has('auto')) previewOpen();
  setInterval(poll, POLL_MS);
  document.addEventListener('visibilitychange', () => { if (!document.hidden) poll(); });
}
start();
