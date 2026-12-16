// The December look ("Focus pull", as on rcount.app): string lights and two lit
// trees that are out of focus until a count is on show, then pull into focus.
//
// It is on from 1 to 31 December by this computer's own date, and off the rest
// of the year, so an installed copy needs no update to lose it. Decoration
// only: it sets one class on <html> and adds one aria-hidden element. The look
// itself is festive.css, which does nothing without that class.
//
// A classic script in <head>, not a module, so the class is there before the
// first paint and the window does not flash from light to dark.
(() => {
  const SVG = 'http://www.w3.org/2000/svg';
  const HUES = ['#FFC868', '#FF6B57', '#FFF0CF', '#8FD3B0', '#FFC868', '#FFF0CF'];
  // Repeatable "random" numbers, the same ones the website uses.
  const rnd = (i) => { const v = Math.sin(i * 127.1 + 11.7) * 43758.5453; return v - Math.floor(v); };

  const isFestive = (date) => date.getMonth() === 11;

  // Browser preview only: ?mock=...&festive=1 (or 0) shows it on any date.
  function forced() {
    const p = new URLSearchParams(location.search);
    const preview = location.protocol === 'http:' && ['localhost', '127.0.0.1'].includes(location.hostname) && p.has('mock');
    return preview && p.has('festive') ? p.get('festive') !== '0' : null;
  }

  // Positions are set through CSSOM (element.style), which the content security
  // policy allows; a style attribute in markup would be refused.
  function el(tag, cls, vars, ...kids) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    for (const [k, v] of Object.entries(vars || {})) e.style.setProperty(k, v);
    e.append(...kids);
    return e;
  }
  function svg(tag, attrs, ...kids) {
    const e = document.createElementNS(SVG, tag);
    for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
    e.append(...kids);
    return e;
  }

  // Swags of wire as [x0, y0, x1, y1, dip]: x in percent, y in px.
  const SPANS = [[-2, 8, 34, 4, 58], [34, 4, 67, 6, 50], [67, 6, 102, 2, 60]];
  const PER_SPAN = 9;
  function lights() {
    let d = '';
    const bulbs = [];
    SPANS.forEach(([x0, y0, x1, y1, dip], s) => {
      const cx = (x0 + x1) / 2;
      const cy = (y0 + y1) / 2 + dip;
      d += `${s ? 'L' : 'M'}${x0} ${y0}Q${cx} ${cy} ${x1} ${y1}`;
      for (let j = 0; j < PER_SPAN; j++) {
        const a = (j + 0.5) / PER_SPAN;
        const b = 1 - a;
        const i = bulbs.length;
        bulbs.push(el('i', '', {
          left: `${b * b * x0 + 2 * b * a * cx + a * a * x1}%`,
          top: `${b * b * y0 + 2 * b * a * cy + a * a * y1 + 6}px`,
          color: HUES[i % 6],
          '--blur': 5.2 * (0.7 + rnd(i + 40) * 0.7),
          '--dim': 0.2 + rnd(i) * 0.26,
          'transition-delay': `${rnd(i + 9) * 0.22}s`,
        }));
      }
    });
    return el('div', 'lights', null, svg('svg', { class: 'wire', viewBox: '0 0 100 160', preserveAspectRatio: 'none' }, svg('path', { d })), ...bulbs);
  }

  function spruce(width, tiers) {
    let right = '';
    let left = '';
    for (let i = 1; i <= tiers; i++) {
      const y = 4 + i * (310 / tiers);
      const half = 10 + (width / 2 - 10) * (i / tiers);
      right += `L${100 + half} ${y}L${100 + half * 0.58} ${y - 5}`;
      left = `L${100 - half * 0.58} ${y - 5}L${100 - half} ${y}${left}`;
    }
    return `M100 4${right}L108 314V340H92V314${left}Z`;
  }

  // Lights on a tree, in its 200 x 340 box; the first is the one at the top and
  // never blinks. The others each get their own pattern, speed and start.
  const SPOTS = [[100, 14], [88, 78], [114, 112], [78, 146], [106, 176], [134, 206], [64, 222], [94, 250], [128, 274], [52, 290], [152, 296]];
  const TREES = [['t1', 150, 7], ['t2', 176, 8, true], ['t3', 150, 6], ['t4', 180, 8, true], ['t5', 150, 7], ['t6', 170, 8]];
  function tree([cls, width, tiers, lit], t) {
    const shape = svg('svg', { class: 'spruce', viewBox: '0 0 200 340' }, svg('path', { d: spruce(width, tiers) }));
    if (!lit) return el('div', `tree ${cls}`, null, shape);
    const leds = SPOTS.map(([x, y], i) => {
      const q = i + t * 31;
      const hue = (i + t * 5) % 6;
      const r = i ? 3.4 : 5.4;
      const led = svg('g', { class: i ? `led blink-${'abc'[Math.floor(rnd(q + 200) * 3)]}` : 'led' },
        svg('circle', { class: 'halo', r: r * 3.6, fill: `url(#fx-glow-${hue})` }), svg('circle', { r }));
      led.style.setProperty('--blur', 4.6 * (0.7 + rnd(q + 40) * 0.7));
      led.style.setProperty('--dim', 0.22 + rnd(q) * 0.26);
      led.style.setProperty('--speed', `${3.4 + rnd(q + 300) * 4.2}s`);
      led.style.setProperty('--start', `${1.8 + rnd(q + 400) * 3.5}s`);
      return svg('g', { transform: `translate(${x} ${y})`, fill: HUES[hue] }, led);
    });
    return el('div', `tree ${cls} is-lit`, null, shape, svg('svg', { class: 'leds', viewBox: '0 0 200 340' }, ...leds));
  }

  function flakes() {
    return el('div', 'flakes', null, ...Array.from({ length: 22 }, (_, i) => {
      const size = `${3 + rnd(i + 70) * 4}px`;
      return el('i', '', {
        // At the sides only, clear of the text.
        left: `${rnd(i + 3) * 14 + (i % 2) * 86}%`,
        width: size, height: size,
        opacity: 0.45 + rnd(i) * 0.4,
        'animation-duration': `${12 + rnd(i + 20) * 10}s`,
        'animation-delay': `-${rnd(i + 5) * 22}s`,
      });
    }));
  }

  function scene() {
    const glows = svg('svg', { class: 'glows', width: 0, height: 0 }, svg('defs', {}, ...HUES.map((c, i) => svg('radialGradient', { id: `fx-glow-${i}` },
      svg('stop', { offset: '.2', 'stop-color': c, 'stop-opacity': '.55' }), svg('stop', { offset: '1', 'stop-color': c, 'stop-opacity': '0' })))));
    const fx = el('div', 'fx', null, glows, lights(), ...TREES.map(tree), flakes(), el('div', 'ground'));
    fx.setAttribute('aria-hidden', 'true');
    return fx;
  }

  // The scene follows the frame in the stage, so festive.css can tell from the
  // frame's own class (has-count) whether there is a count to focus on.
  function apply() {
    const on = forced() ?? isFestive(new Date());
    document.documentElement.classList.toggle('festive', on);
    const stage = document.querySelector('.stage');
    if (!stage) return;
    const fx = stage.querySelector('.fx');
    if (on && !fx) stage.append(scene());
    else if (!on && fx) fx.remove();
  }

  apply();
  document.addEventListener('DOMContentLoaded', apply);
  setInterval(apply, 60000); // a window left open over the turn of the month
})();
