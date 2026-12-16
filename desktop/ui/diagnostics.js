// "Report a problem": a session log kept in memory, and the text the user may
// copy into the problem form. Nothing here is written to disk or sent; the
// text leaves the app only through the clipboard, when the user presses Copy.
//
// What never goes in: serial numbers, camera ids (the opaque tokens of
// list_cameras), photo file names and file paths. Model names, firmware,
// counts and a photo's date may.

const LIMIT = 200;
const HIDDEN_LIMIT = 64;

const seconds = (ms) => `+${(ms / 1000).toFixed(1)}s`;
const oneLine = (text) => String(text == null ? '' : text).replace(/\s+/g, ' ').trim();

/** What a rejected or failed call said: a string, an Error or { kind, message }. */
export function failureText(e) {
  if (typeof e === 'string') return oneLine(e);
  if (!e || typeof e !== 'object') return 'unknown error';
  const kind = typeof e.kind === 'string' ? e.kind : '';
  const message = typeof e.message === 'string' ? oneLine(e.message) : '';
  return [kind, message].filter(Boolean).join(': ') || 'unknown error';
}

/**
 * A bounded log of what the app did since it started. An entry that repeats
 * the one before it (the camera list is asked for every two seconds) is
 * counted on that entry and takes no new place.
 */
export function createSessionLog({ limit = LIMIT, now = () => performance.now() } = {}) {
  const entries = [];
  const hidden = [];
  const t0 = now();
  let dropped = 0;
  const elapsed = () => Math.max(0, now() - t0);

  // Values that must not appear in the report even if an error message from
  // the system repeats them: camera ids and the card photo's file name.
  function hide(value) {
    if (typeof value !== 'string' || value.length < 4 || hidden.includes(value)) return;
    hidden.push(value);
    if (hidden.length > HIDDEN_LIMIT) hidden.shift();
  }
  function scrub(text) {
    let out = oneLine(text);
    for (const value of hidden) out = out.split(value).join('[hidden]');
    return out;
  }
  function add(what, outcome, ms = null) {
    const text = scrub(outcome);
    const at = elapsed();
    const last = entries[entries.length - 1];
    if (last && last.what === what && last.text === text) {
      last.n += 1;
      last.lastAt = at;
      last.ms = ms;
      return;
    }
    entries.push({ at, lastAt: at, what, text, ms, n: 1 });
    if (entries.length > limit) { entries.shift(); dropped += 1; }
  }
  function lines() {
    const out = entries.map((e) => {
      const took = Number.isFinite(e.ms) ? ` (${Math.round(e.ms)} ms)` : '';
      const again = e.n > 1 ? ` x${e.n}, last ${seconds(e.lastAt)}` : '';
      return `${seconds(e.at)} ${e.what} ${e.text}${took}${again}`;
    });
    if (dropped) out.unshift(`(older lines dropped: ${dropped})`);
    return out;
  }
  return { add, hide, scrub, lines, elapsed, now };
}

const count = (n) => (Number.isFinite(n) ? String(n) : '-');

function camerasText(list) {
  const cameras = Array.isArray(list) ? list : [];
  if (!cameras.length) return 'ok, no camera';
  const names = cameras.map((c) => oneLine(c && c.name) || 'unnamed').join(', ');
  return `ok, ${cameras.length} camera${cameras.length > 1 ? 's' : ''}: ${names}`;
}

function readText(res) {
  if (!res || res.status !== 'ok' || !res.reading) return `error ${failureText(res)}`;
  const r = res.reading;
  const photo = res.photo ? `${res.photo.format || 'photo'}${res.photo.parseable ? '' : ' (not readable)'}` : 'none';
  return `ok, ${oneLine(r.model) || 'no model'}, precision ${r.precision || '-'}, total ${count(r.total)}, mechanical ${count(r.mechanical)}, card photo ${photo}`;
}

/**
 * The same backend, with every call noted in `log`: command name, outcome and
 * duration. Arguments are never noted as they are: a camera id is not, a range
 * is (two numbers), a link is by its name.
 */
export function withLog(backend, log) {
  const noted = (name, fn, describe) => async (...args) => {
    const started = log.now();
    try {
      const res = await fn(...args);
      log.add(name, describe(res, args), log.now() - started);
      return res;
    } catch (e) {
      log.add(name, `error ${failureText(e)}`, log.now() - started);
      throw e;
    }
  };
  return {
    ...backend,
    listCameras: noted('list_cameras', backend.listCameras, (list) => {
      for (const c of Array.isArray(list) ? list : []) log.hide(c && c.id);
      return camerasText(list);
    }),
    readCamera: noted('read_camera', backend.readCamera, (res) => {
      log.hide(res && res.photo && res.photo.name);
      return readText(res);
    }),
    readWifiCamera: noted('read_wifi_camera', backend.readWifiCamera, (res) => {
      log.hide(res && res.photo && res.photo.name);
      return readText(res);
    }),
    cancelWifi: noted('cancel_wifi', backend.cancelWifi, () => 'ok'),
    readPhotoRange: noted('read_photo_range', backend.readPhotoRange, (bytes, [offset, length]) => `ok, offset ${offset}, length ${length}, got ${bytes && bytes.byteLength != null ? bytes.byteLength : '?'} bytes`),
    closeCamera: noted('close_camera', backend.closeCamera, () => 'ok'),
    openLink: noted('open_link', backend.openLink, (_, [name]) => `ok, ${name}`),
    appInfo: noted('app_info', backend.appInfo, () => 'ok'),
  };
}

function section(lines, heading, rows) {
  lines.push('', heading);
  for (const [k, v] of rows) if (v != null && v !== '') lines.push(`  ${k}: ${v}`);
}

/**
 * The text of a problem report. Always English, so the person who reads the
 * form can. `d`: { app, userAgent, lang, systemLang, view, reading, readingAt,
 * card, cardNote, photo, photoAt, error, errorAt, log }.
 */
export function problemReport(d) {
  const { log } = d;
  const clean = (text) => log.scrub(text);
  const app = d.app || {};
  const lines = [
    'RCount Desktop problem report',
    'This report has no serial number and no file names.',
  ];
  section(lines, 'App', [
    ['Version', app.version ? `RCount Desktop ${app.version}` : 'unknown'],
    ['System', [app.os, app.arch, app.osVersion].filter(Boolean).join(', ') || 'unknown'],
    ['Web view', oneLine(d.userAgent)],
    ['Language', [d.lang, d.systemLang && `system ${d.systemLang}`].filter(Boolean).join(', ')],
    ['Showing', d.view],
    ['Running for', `${Math.round(log.elapsed() / 1000)} s`],
  ]);

  const r = d.reading;
  if (r) {
    const rows = [
      ['Model', oneLine(r.model)],
      ['Firmware', oneLine(r.firmware)],
      ['Connection', r.via === 'wifi' ? 'Wi-Fi' : 'USB'],
      ['Precision', r.precision || 'none'],
      ['Source', r.source || 'none'],
      ['Total', count(r.total)],
      ['Mechanical', count(r.mechanical)],
      ['Raw words', (r.rawWords || []).join(', ') || 'none'],
      ['Camera note', clean(r.reason)],
    ];
    const card = d.card;
    if (card) {
      const i = card.info;
      rows.push(['Card photo', [
        i.format, Number.isFinite(i.size) ? `${i.size} bytes` : null, Number.isInteger(i.slot) ? `slot ${i.slot}` : null,
        i.captured ? `taken ${i.captured}` : null,
        Number.isInteger(i.examined) && Number.isInteger(i.objects) ? `checked ${i.examined} of ${i.objects} files` : null,
      ].filter(Boolean).join(', ')]);
      let result = i.parseable ? 'could not be read' : 'not a CR3 or JPEG';
      if (card.res) result = card.res.supported ? `count ${count(card.res.shutterCount)}` : `no count (${card.res.reasonCode || 'no reason given'})`;
      rows.push(['Card photo result', result], ['Photo note', clean(i.note)]);
    } else {
      rows.push(['Card photo', 'none'], ['Photo note', clean(d.cardNote)]);
    }
    section(lines, `Last camera reading (${seconds(d.readingAt || 0)})`, rows);
    if (r.log && r.log.length) {
      lines.push('  Commands sent to the camera (read-only):');
      for (const e of r.log) lines.push(`    ${clean(e.operation)} ${e.code} -> ${e.response}`);
    }
  } else {
    lines.push('', 'Last camera reading: none');
  }

  const p = d.photo;
  if (p) {
    section(lines, `Last photo file (${seconds(d.photoAt || 0)})`, [
      ['Type', p.fileType || 'unknown'],
      ['Model', oneLine(p.model)],
      ['Firmware', oneLine(p.firmware)],
      ['Taken', p.dateTimeOriginal],
      ['Shutter mode', p.shutterMode],
      ['Result', p.supported ? `count ${count(p.shutterCount)}` : `no count (${p.reasonCode || 'could not be read'})`],
    ]);
  }

  const e = d.error;
  if (e) {
    section(lines, `Last error (${seconds(d.errorAt || 0)})`, [['Kind', e.kind || 'none given'], ['Message', clean(e.message) || 'none given']]);
  } else {
    lines.push('', 'Last error: none');
  }

  const logLines = log.lines();
  lines.push('', `Session log (${logLines.length} lines, newest last)`, ...logLines.map((l) => `  ${l}`), '');
  return lines.join('\n');
}
