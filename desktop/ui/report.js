// The saved report: plain text, or a small PNG drawn on a canvas. Both are
// built on this computer from the summary app.js hands over; nothing is sent.
//
// summary: { heading, kicker, value, label, rows: [[label, value]],
//            notes: [string], logTitle, log: [string], footer }

export function reportText(summary) {
  const lines = [summary.heading, ''];
  for (const [k, v] of summary.rows) lines.push(`${k}: ${v}`);
  if (summary.notes.length) lines.push('', ...summary.notes);
  if (summary.log.length) lines.push('', `${summary.logTitle}:`, ...summary.log.map((l) => `  ${l}`));
  lines.push('', summary.footer, '');
  return lines.join('\n');
}

const INK = '#111418';
const INK_2 = '#4A5260';
const LINE = '#C5CBD3';
const ACCENT = '#D92D20';
const FONT = 'Manrope, "PingFang SC", "Microsoft YaHei", system-ui, sans-serif';
const CJK = /[　-鿿＀-￯]/;

// Latin text wraps between words, Chinese between characters.
function wrap(ctx, text, width) {
  const tokens = text.match(/[　-鿿＀-￯]|[^\s　-鿿＀-￯]+|\s+/g) || [];
  const lines = [];
  let line = '';
  for (const token of tokens) {
    if (ctx.measureText(line + token).width > width && line.trim()) {
      lines.push(line.trimEnd());
      line = /^\s+$/.test(token) ? '' : token;
    } else {
      line += token;
    }
  }
  if (line.trim()) lines.push(line.trimEnd());
  return lines;
}

// roundRect is missing from older system web views; square corners are fine there.
function rounded(ctx, x, y, w, h, r) {
  ctx.beginPath();
  if (ctx.roundRect) ctx.roundRect(x, y, w, h, r);
  else ctx.rect(x, y, w, h);
}

function corners(ctx, x, y, w, h, size) {
  ctx.strokeStyle = ACCENT;
  ctx.lineWidth = 3;
  ctx.lineCap = 'butt';
  for (const [cx, cy, dx, dy] of [[x, y, 1, 1], [x + w, y, -1, 1], [x, y + h, 1, -1], [x + w, y + h, -1, -1]]) {
    ctx.beginPath();
    ctx.moveTo(cx + dx * size, cy);
    ctx.lineTo(cx, cy);
    ctx.lineTo(cx, cy + dy * size);
    ctx.stroke();
  }
}

/** Draws the report as a PNG and resolves to a Blob (null if the canvas fails). */
export async function reportPng(summary) {
  if (document.fonts && document.fonts.ready) await document.fonts.ready;
  const W = 1200;
  const PAD = 56;      // page margin around the card
  const IN = 72;       // card padding
  const inner = W - 2 * PAD - 2 * IN;
  const canvas = document.createElement('canvas');
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;

  // Measure first: the height follows the rows and the wrapped notes.
  ctx.font = `400 22px ${FONT}`;
  const notes = summary.notes.flatMap((n) => wrap(ctx, n, inner));
  const hero = summary.value ? 190 : 60;
  const H = PAD + 76 + IN + hero + summary.rows.length * 52 + (notes.length ? 28 + notes.length * 34 : 0) + IN + 64;

  const scale = 2;
  canvas.width = W * scale;
  canvas.height = H * scale;
  ctx.scale(scale, scale);
  ctx.fillStyle = '#EEF1F4';
  ctx.fillRect(0, 0, W, H);

  // Wordmark and badge.
  ctx.textBaseline = 'alphabetic';
  ctx.fillStyle = INK;
  let x = PAD;
  const base = PAD + 34;
  ctx.font = `700 38px ${FONT}`;
  ctx.fillText('R', x, base);
  x += ctx.measureText('R').width + 5;
  ctx.fillStyle = ACCENT;
  ctx.beginPath();
  ctx.arc(x + 5, base - 23, 5.5, 0, Math.PI * 2);
  ctx.fill();
  x += 15;
  ctx.fillStyle = INK;
  ctx.font = `500 38px ${FONT}`;
  ctx.fillText('count', x, base);
  x += ctx.measureText('count').width + 18;
  ctx.font = `700 16px ${FONT}`;
  const badge = 'DESKTOP';
  const bw = ctx.measureText(badge).width + 22;
  ctx.strokeStyle = INK;
  ctx.lineWidth = 2;
  rounded(ctx, x, base - 27, bw, 30, 6);
  ctx.stroke();
  ctx.fillText(badge, x + 11, base - 6);

  // Card.
  const cardY = PAD + 76;
  const cardH = H - cardY - 64;
  ctx.fillStyle = '#FFFFFF';
  rounded(ctx, PAD, cardY, W - 2 * PAD, cardH, 24);
  ctx.fill();
  corners(ctx, PAD + 22, cardY + 22, W - 2 * PAD - 44, cardH - 44, 40);

  let y = cardY + IN;
  ctx.textAlign = 'center';
  ctx.fillStyle = INK_2;
  ctx.font = `400 24px ${FONT}`;
  ctx.fillText(summary.kicker, W / 2, y + 8);
  if (summary.value) {
    ctx.fillStyle = INK;
    ctx.font = `700 120px ${FONT}`;
    ctx.fillText(summary.value, W / 2, y + 126);
    ctx.font = `600 26px ${FONT}`;
    ctx.fillText(summary.label, W / 2, y + 170);
  }
  y += hero;

  ctx.font = `400 22px ${FONT}`;
  for (const [k, v] of summary.rows) {
    ctx.strokeStyle = LINE;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(PAD + IN, y);
    ctx.lineTo(W - PAD - IN, y);
    ctx.stroke();
    ctx.textAlign = 'left';
    ctx.fillStyle = INK_2;
    ctx.font = `400 22px ${FONT}`;
    ctx.fillText(k, PAD + IN, y + 34);
    ctx.textAlign = 'right';
    ctx.fillStyle = INK;
    ctx.font = `${CJK.test(v) ? 500 : 600} 22px ${FONT}`;
    ctx.fillText(v, W - PAD - IN, y + 34);
    y += 52;
  }
  if (notes.length) {
    y += 28;
    ctx.textAlign = 'left';
    ctx.fillStyle = INK_2;
    ctx.font = `400 22px ${FONT}`;
    for (const line of notes) {
      ctx.fillText(line, PAD + IN, y + 22);
      y += 34;
    }
  }

  ctx.textAlign = 'center';
  ctx.fillStyle = INK_2;
  ctx.font = `400 18px ${FONT}`;
  ctx.fillText(summary.footer, W / 2, H - 26);

  return new Promise((resolve) => { canvas.toBlob(resolve, 'image/png'); });
}
