// Shared mock game state + helpers for the table-layout demos.
// Mirrors what the GPUI client gets from GameView: players, battlefields, stack, hand, prompt.

const IMG = n => `img/${n.replace(/[^A-Za-z]/g, '')}.jpg`;

const STATE = {
  turn: 7, active: 'rustbot', step: 'Declare blockers',
  steps: ['Untap', 'Upkeep', 'Draw', 'Main 1', 'Begin combat', 'Attackers', 'Blockers', 'Damage', 'End combat', 'Main 2', 'End', 'Cleanup'],
  stepIndex: 6,
  prompt: { text: 'Play instants and activated abilities', sub: 'Computer 2 cast Giant Growth targeting Llanowar Elves', ok: 'OK', cancel: 'Pass' },
  me: {
    name: 'rustbot', life: 17, library: 41, graveyard: 6, exile: 0, handCount: 7, avatar: '🦊', mana: { R: 1, W: 0 },
    graveTop: 'Ball Lightning', exileTop: null,
    lands: [['Mountain'], ['Mountain', 'tapped'], ['Mountain', 'tapped'], ['Plains'], ['Plains', 'tapped']],
    creatures: [['Serra Angel', 'tapped attacking', '4/4'], ['White Knight', '', '3/2'], ['Goblin Piker', 'sick', '2/1'], ['Prodigal Pyromancer', '', '1/1']],
    other: [['Honor of the Pure']],
  },
  opp: {
    name: 'Computer 2', life: 14, library: 44, graveyard: 3, exile: 1, handCount: 4, avatar: '🤖',
    graveTop: 'Rampant Growth', exileTop: 'Silvercoat Lion',
    lands: [['Forest', 'tapped'], ['Forest', 'tapped'], ['Forest'], ['Forest'], ['Swamp']],
    creatures: [['Llanowar Elves', 'blocking target', '1/1'], ['Elvish Archdruid', '', '2/2'], ['Craw Wurm', 'pacified', '6/4']],
    other: [['Pacifism', 'attached']],
  },
  stack: [
    { name: 'Giant Growth', who: 'Computer 2', text: 'Llanowar Elves gets +3/+3 until end of turn.', target: 'Llanowar Elves' },
    { name: 'Lightning Bolt', who: 'rustbot', text: 'Deal 3 damage to any target.', target: 'Llanowar Elves' },
  ],
  hand: [
    ['Lightning Bolt', 'playable'], ['Fireball', 'playable'], ['Baneslayer Angel', ''], ['Mountain', ''],
    ['Glorious Charge', 'playable'], ['Silvercoat Lion', ''], ['Divine Verdict', 'playable'],
  ],
  log: [
    ['game', 'TURN 7 for rustbot (17 - 14)'],
    ['game', 'rustbot plays Mountain'],
    ['game', 'rustbot attacks Computer 2 with Serra Angel'],
    ['chat', 'Computer 2: gl hf'],
    ['game', 'Computer 2 blocks Serra Angel with Llanowar Elves'],
    ['game', 'Computer 2 casts Giant Growth targeting Llanowar Elves'],
    ['chat', 'rustbot: nice block'],
  ],
};

function cardEl(name, flags = '', pt = '', size = 'm') {
  const d = document.createElement('div');
  d.className = `card ${size} ${flags}`;
  d.dataset.name = name;
  d.innerHTML = `<img src="${IMG(name)}" alt="${name}" onerror="this.remove()"><span class="fallback">${name}</span>` +
    (pt ? `<span class="pt">${pt}</span>` : '') +
    (flags.includes('sick') ? '<span class="badge">sick</span>' : '') +
    (flags.includes('attacking') ? '<span class="badge atk">⚔</span>' : '') +
    (flags.includes('blocking') ? '<span class="badge blk">🛡</span>' : '');
  d.addEventListener('click', () => { d.classList.toggle('tapped'); toast(`click → sendPlayerUUID(${name})`); });
  return d;
}

function backEl(size = 's') {
  const d = document.createElement('div');
  d.className = `card back ${size}`;
  return d;
}

function fill(sel, cards, size = 'm') {
  const root = typeof sel === 'string' ? document.querySelector(sel) : sel;
  if (!root) return;
  root.innerHTML = '';
  for (const [n, f = '', pt = ''] of cards) root.appendChild(cardEl(n, f, pt, size));
}

function fillBacks(sel, n, size = 's') {
  const root = document.querySelector(sel);
  if (!root) return;
  root.innerHTML = '';
  for (let i = 0; i < n; i++) root.appendChild(backEl(size));
}

function fillStack(sel, size = 's') {
  const root = document.querySelector(sel);
  if (!root) return;
  root.innerHTML = '';
  // Top of stack first.
  [...STATE.stack].reverse().forEach((s, i) => {
    const row = document.createElement('div');
    row.className = 'stack-item' + (i === 0 ? ' top' : '') + (s.who === STATE.me.name ? ' mine' : ' theirs');
    row.appendChild(cardEl(s.name, '', '', size));
    const t = document.createElement('div');
    t.className = 'stack-text';
    t.innerHTML = `<b>${s.name}</b><small>${s.who} → ${s.target}</small><span>${s.text}</span>`;
    row.appendChild(t);
    root.appendChild(row);
  });
}

function fillLog(sel) {
  const root = document.querySelector(sel);
  if (!root) return;
  root.innerHTML = STATE.log.map(([k, t]) => `<div class="log-${k}">${t}</div>`).join('');
}

function playerChip(p, extra = '') {
  return `<div class="pchip ${extra} ${STATE.active === p.name ? 'active' : ''}">
    <div class="avatar">${p.avatar}</div>
    <div class="pinfo"><b>${p.name}</b>
      <span class="counts">📚 ${p.library} · ✋ ${p.handCount} · ⚰ ${p.graveyard} · ✦ ${p.exile}</span></div>
    <div class="life">${p.life}</div>
  </div>`;
}

// Tangible zone piles: library (stack of backs), graveyard (top card face up), exile (top card, tinted).
function piles(p, size = 's') {
  const depth = n => Math.min(5, Math.ceil(n / 8));
  const stackShadow = n => Array.from({ length: depth(n) }, (_, i) => `${i + 1}px ${i + 1}px 0 -0px rgba(0,0,0,.45)`).join(',') || 'none';
  const face = (name, cls) => name
    ? `<div class="card ${size} ${cls}" data-name="${name}"><img src="${IMG(name)}" onerror="this.remove()"></div>`
    : `<div class="card ${size} empty ${cls}"></div>`;
  return `<div class="piles">
    <div class="pile" title="Library" onclick="toast('Library: ${p.library} cards')"><div class="card back ${size}" style="box-shadow:${stackShadow(p.library)}"></div><span class="pc">${p.library}</span><small>Library</small></div>
    <div class="pile" title="Graveyard" onclick="toast('Graveyard: ${p.graveyard} cards (click opens the zone)')"><div style="box-shadow:${stackShadow(p.graveyard)};border-radius:5px">${face(p.graveTop, 'grave')}</div><span class="pc">${p.graveyard}</span><small>Graveyard</small></div>
    <div class="pile" title="Exile" onclick="toast('Exile: ${p.exile} cards')">${face(p.exileTop, 'exiled')}<span class="pc">${p.exile}</span><small>Exile</small></div>
  </div>`;
}

function phaseBar(sel, vertical = false) {
  const root = document.querySelector(sel);
  if (!root) return;
  root.className += vertical ? ' phases vertical' : ' phases';
  root.innerHTML = STATE.steps.map((s, i) =>
    `<span class="${i === STATE.stepIndex ? 'on' : ''} ${i < STATE.stepIndex ? 'past' : ''}">${s}</span>`).join('');
}

function passButtons(sel, cls = '') {
  const root = document.querySelector(sel);
  if (!root) return;
  root.innerHTML = `<div class="passes ${cls}">
    <button title="F4">End step <kbd>F4</kbd></button>
    <button title="F9">Next turn <kbd>F9</kbd></button>
    <button title="F10">Resolve stack <kbd>F10</kbd></button>
    <label class="autoskip"><input type="checkbox" checked> Auto-skip when I can't act</label>
  </div>`;
}

function promptBar(sel) {
  const root = document.querySelector(sel);
  if (!root) return;
  const p = STATE.prompt;
  root.innerHTML = `<div class="prompt"><div class="ptext"><b>${p.text}</b><small>${p.sub}</small></div>
    <button class="primary">${p.ok}</button><button>${p.cancel}</button></div>`;
}

// Big preview on hover, anywhere.
function installPreview() {
  const pv = document.createElement('div');
  pv.id = 'preview';
  document.body.appendChild(pv);
  document.addEventListener('mouseover', e => {
    const c = e.target.closest('.card:not(.back)');
    if (!c) { pv.style.display = 'none'; return; }
    pv.innerHTML = `<img src="${IMG(c.dataset.name)}" onerror="this.remove()"><span>${c.dataset.name}</span>`;
    pv.style.display = 'block';
  });
  document.addEventListener('mousemove', e => {
    const w = 250, h = 350;
    let x = e.clientX + 24, y = e.clientY - h / 2;
    if (x + w > innerWidth) x = e.clientX - w - 24;
    y = Math.max(8, Math.min(innerHeight - h - 8, y));
    pv.style.left = x + 'px'; pv.style.top = y + 'px';
  });
}

let toastTimer;
function toast(msg) {
  let t = document.getElementById('toast');
  if (!t) { t = document.createElement('div'); t.id = 'toast'; document.body.appendChild(t); }
  t.textContent = msg; t.style.opacity = 1;
  clearTimeout(toastTimer); toastTimer = setTimeout(() => t.style.opacity = 0, 1400);
}

// Collapsible log panel with an unread-chat pill (chat only, not log lines).
function installLogToggle(panelSel, pillSel) {
  const panel = document.querySelector(panelSel), pill = document.querySelector(pillSel);
  if (!panel || !pill) return;
  let unread = 0;
  const sync = () => {
    pill.querySelector('.n').textContent = unread;
    pill.classList.toggle('has', unread > 0);
  };
  pill.addEventListener('click', () => { document.body.classList.toggle('log-collapsed'); unread = 0; sync(); });
  panel.querySelector('.collapse')?.addEventListener('click', () => document.body.classList.add('log-collapsed'));
  // Fake an incoming chat message every few seconds while collapsed.
  setInterval(() => {
    if (document.body.classList.contains('log-collapsed')) { unread++; sync(); }
  }, 4000);
  sync();
}

function themeSwitcher() {
  const themes = ['dark', 'midnight', 'forest', 'arena', 'contrast', 'light', 'parchment'];
  const s = document.createElement('select');
  s.id = 'themepick';
  s.innerHTML = themes.map(t => `<option>${t}</option>`).join('');
  s.onchange = () => document.documentElement.dataset.theme = s.value;
  document.body.appendChild(s);
}

function boot() {
  installPreview();
  themeSwitcher();
}
