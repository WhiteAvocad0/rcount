// Copied from the rcount.app website (site/messages.js) so the desktop app and
// the site use the same lines and the same cited ratings. Keep the two in step.

// The light-hearted line shown under a count, and the "share of Canon's
// rating" line. One table, both languages. Tests: tests/features.mjs.
//
// Tone: friendly, never alarming. A high count is not a fault, and the total
// includes electronic-shutter frames that do not wear the shutter.

// Each tier covers counts from `min` up to (not including) the next tier's `min`.
export const TIERS = [
  { min: 0, en: 'Barely run in. Practically new.', zh: '才刚磨合，几乎全新。' },
  { min: 1000, en: 'Lightly used. Plenty of frames ahead.', zh: '轻度使用，后面的路还长着呢。' },
  { min: 10000, en: 'Well exercised, and nowhere near tired.', zh: '用得不少，离“累”还远着呢。' },
  { min: 50000, en: 'A working camera. It has seen some shoots.', zh: '一台干活的相机，见过些场面。' },
  { min: 100000, en: 'Serious mileage. This one earns its keep.', zh: '里程可观，这台相机没白买。' },
  { min: 200000, en: 'A heavy hitter. Plenty of cameras go further; it’s simply good to know.', zh: '重度选手。不少相机还能走得更远，心里有数就好。' },
  { min: 300000, en: 'Legendary. Consider thanking your shutter.', zh: '传奇级别。记得谢谢你的快门。' },
];

// Shutter ratings Canon has published, for the bodies RCount reads. `model`
// is tested against the EXIF Model string. Sources:
//   EOS R5: Canon U.S.A. product page, "durability rated at approx. 500,000
//     cycles" (https://www.usa.canon.com/shop/p/eos-r5)
//   EOS R6: Canon Europe, "rated for 300,000 actuations"
//     (https://www.canon-europe.com/cameras/eos-r6/handling-and-connectivity/)
//   EOS R6 Mark II: Canon Canada, Full Frame EOS R System comparison chart, 2024
//     (https://www.canon.ca/dam/Campaigns/2024/Phoenix/Full-Frame-EOS-R-System-Comparison-Chart-V2.pdf)
//   EOS R3: Canon Asia product page, "capable of shooting up to 500,000 cycles"
//     (https://asia.canon/en/consumer/eos-r3-body/main/product)
// launch/seo-build.mjs fails if a rated model is not one the site lists.
export const RATED = [
  { name: 'EOS R3', model: /\bEOS R3$/, cycles: 500000 },
  { name: 'EOS R5', model: /\bEOS R5$/, cycles: 500000 },
  { name: 'EOS R6', model: /\bEOS R6$/, cycles: 300000 },
  { name: 'EOS R6 Mark II', model: /\bEOS R6m2$/, cycles: 400000 },
];

const RATING_TEXT = {
  en: {
    share: 'About {pct}% of Canon’s {cycles}-cycle shutter rating.',
    under: 'Under 1% of Canon’s {cycles}-cycle shutter rating.',
    over: 'Past Canon’s {cycles}-cycle shutter rating, which is a test figure and not a limit.',
    caveat: 'The total includes electronic-shutter frames, which don’t wear the shutter, so the real share may be lower.',
  },
  zh: {
    share: '约为佳能 {cycles} 次快门额定寿命的 {pct}%。',
    under: '不到佳能 {cycles} 次快门额定寿命的 1%。',
    over: '已超过佳能 {cycles} 次的快门额定寿命——那只是耐久测试数字，并非上限。',
    caveat: '总数包含电子快门拍摄的张数，电子快门不磨损机械快门，实际占比可能更低。',
  },
};

const langOf = (lang) => (lang === 'zh' ? 'zh' : 'en');
const valid = (count) => Number.isInteger(count) && count >= 0;

/** The tier a count falls in, or null when it is not a whole number ≥ 0. */
export function tierFor(count) {
  if (!valid(count)) return null;
  let hit = TIERS[0];
  for (const tier of TIERS) if (count >= tier.min) hit = tier;
  return hit;
}

/** One short line for a count, in `lang` ('en' or 'zh'); '' when there is none. */
export function funMessage(count, lang) {
  const tier = tierFor(count);
  return tier ? tier[langOf(lang)] : '';
}

/** Canon's published rating for an EXIF Model string, or null when none is cited. */
export function ratedCycles(model) {
  const hit = RATED.find((r) => r.model.test(model || ''));
  return hit ? hit.cycles : null;
}

/**
 * "About 12% of Canon's 500,000-cycle shutter rating. …" for models with a
 * cited rating; '' for every other model.
 */
export function ratingLine(count, model, lang) {
  const cycles = ratedCycles(model);
  if (!cycles || !valid(count)) return '';
  const text = RATING_TEXT[langOf(lang)];
  const pct = Math.round((count / cycles) * 100);
  const first = count > cycles ? text.over : (pct < 1 ? text.under : text.share);
  const figure = cycles.toLocaleString('en-US');
  return `${first.replace('{pct}', String(Math.min(pct, 100))).replace('{cycles}', figure)}${lang === 'zh' ? '' : ' '}${text.caveat}`;
}

export const RATING_KEYS = RATING_TEXT;
