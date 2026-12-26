'use strict';
// The page draws what Python's engine computed (app.py `Api`); it never does set maths itself.
// Behaviour and wording are ported from the design mock-up; design changes need the user's OK.

// Tracklist geometry in px, matching .row / .line / .tracks in app.css: the drag maths and the gutter marks use them.
const ROW = 17, LINE = 22, PAD = 4;
// Startup sequence: a fixed 1.2 s (96 ticks of 12.5 ms) replaying the real log lines, then a 0.5 s hold.
// A real read takes about 0.3 s, so it runs on its own clock instead of the read's.
const BOOT_TICK = 12.5, LOAD_DONE = 96, HOLD = 40, LOG_AT = [4, 10, 16, 22, 88, 92];
const SLOW = 500; // ms: a read slower than this shows progress
const HOT = ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H'].map(l => 'Hot cue ' + l);

const $ = id => document.getElementById(id);
const still = matchMedia('(prefers-reduced-motion: reduce)');
const api = () => window.pywebview.api;
const pad2 = n => String(n).padStart(2, '0');
function fmt(s) { s = Math.round(s); const h = Math.floor(s / 3600), m = Math.floor(s % 3600 / 60), x = s % 60; return h ? h + ':' + pad2(m) + ':' + pad2(x) : m + ':' + pad2(x); }
const plural = (n, one, many) => n + ' ' + (n === 1 ? one : many);
const logLine = (label, value) => label + ' ' + '.'.repeat(Math.max(3, 33 - label.length - String(value).length - 2)) + ' ' + value;

const S = {
  os: 'mac', settings: {}, libs: [], software: '', cueNames: HOT, playlists: [], pid: null,
  view: null, cut: null, // a moved line is saved by Python (`set_line`) and comes back with each read
  hov: null, warnOpen: false, dragging: false, readLibrary: null, seq: 0, prevTotal: undefined,
  setup: null, // null, or {mode: 'setup' | 'settings', step: 'library' | 'cues' | 'tempo', changed: Set}
  picker: { open: false, hl: 0, items: [] }, boot: null, copyTimer: 0, ver: {},
};
const mod = () => S.os === 'mac' ? '⌘' : 'Ctrl+';
// The software as the read named it; before a read (or when it failed), the chosen library's name in Setup.
const chosenLib = () => S.libs.find(l => l.id === S.settings.library?.id) || {};
const libShort = () => (S.software || chosenLib().name || 'rekordbox').replace(/ \d.*$/, '');
const currentPlaylist = () => S.playlists.find(p => p.id === S.pid);
const libKey = () => JSON.stringify(S.settings.library);

// Returns '1' or '2', switching on every change of `val`, so a CSS animation can replay; '' before the first change.
function changed(key, val) {
  const v = S.ver[key] || (S.ver[key] = { prev: val, n: 0 });
  if (v.prev !== val) { v.n++; v.prev = val; }
  return v.n ? String(v.n % 2 + 1) : '';
}
function replay(el, base, n) { el.classList.remove(base + '1', base + '2'); if (n) el.classList.add(base + n); }

// --- screens -------------------------------------------------------------------------------------------------------

function show(screen) {
  $('pocket').hidden = screen === 'setup';
  $('setup').hidden = screen !== 'setup';
  for (const id of ['loading', 'msg', 'set', 'empty']) $(id).hidden = id !== screen;
  $('openSettings').hidden = screen === 'setup' || screen === 'loading';
  $('drivesBtn').hidden = $('openSettings').hidden; closeDrives();
  showResetSize(); // after openSettings: it follows its visibility
  // Setup and Settings put their close button at the strip's end, and Settings has its own Always on top switch
  $('lamp').hidden = $('status').hidden = $('pin').hidden = screen === 'setup';
  if (screen !== 'set') $('stale').hidden = true;
  if (screen !== 'setup') { $('stripTitle').textContent = 'Set-o-meter'; $('closeSettings').hidden = $('stepLabel').hidden = true; }
  pickerDim(screen === 'loading' || screen === 'msg');
}
// Only once the window was resized. The window always opens at the pocket size, so the page's size when pywebview is
// ready (`init`; earlier the window may not have its size yet) is that size on every OS, whatever its title bar.
function showResetSize() {
  const pocket = S.pocketPage || [innerWidth, innerHeight];
  $('resetSize').hidden = $('openSettings').hidden || (innerWidth === pocket[0] && innerHeight === pocket[1]);
}
function setStatus(lamp, text, cls) {
  $('lamp').style.background = lamp; $('status').textContent = text;
  $('lamp').className = 'lamp' + (cls ? ' ' + cls : '');
}
function pickerDim(dim) { $('pickerBtn').style.opacity = dim ? '.4' : ''; }
function setPickerLabel() {
  const p = currentPlaylist();
  $('pickerLabel').textContent = p ? p.path.join(' / ') : 'No playlist';
}

// --- reading a library ---------------------------------------------------------------------------------------------

async function openLibrary() {
  closePicker();
  const sequence = S.settings.startupSequence && !still.matches && await api().first_read();
  show('loading'); setStatus('#8a6cff', 'reading');
  const boot = startLoading(sequence);
  S.software = ''; // the library may have changed since the last read: messages name the chosen one until this read
  let lib;
  try { lib = await api().open_library(); } catch (e) { stopLoading(); return showMsg('libraryFailed', errorText(e)); }
  if (lib.error) { stopLoading(); return showMsg(lib.error, lib.detail); }
  S.software = lib.software; S.cueNames = lib.cueNames; S.playlists = lib.playlists;
  boot.lines = [['library', lib.software]];
  if (!currentPlaylist()) S.pid = (S.playlists.find(p => p.id === lib.lastPlaylist) || S.playlists[0] || {}).id ?? null;
  setPickerLabel();
  if (!S.pid) { stopLoading(); return showMsg('noPlaylists'); }
  let view;
  try { view = await api().read_playlist(S.pid); } catch (e) { stopLoading(); return showMsg('playlistFailed', errorText(e)); }
  if (view.error) { stopLoading(); return showMsg(view.error, view.detail); }
  S.readLibrary = libKey();
  boot.lines = view.log || boot.lines; boot.view = view;
  if (!sequence) { stopLoading(); landOnSet(view, false); }
}

function landOnSet(view, rise) {
  S.prevTotal = undefined; S.warnOpen = false; S.hov = null;
  applyView(view, true);
  setStatus('#f8f5f2', S.software);
  for (const el of document.querySelectorAll('#set [data-rise], #set .r1x')) {
    el.classList.remove('rise', 'r2', 'r3', 'r4', 'r5');
    if (rise) { void el.offsetWidth; el.classList.add('rise', 'r' + (el.dataset.rise || 1)); }
  }
}

// --- the startup sequence and plain loading -------------------------------------------------------------------------

const TASKS = ['decrypt master.db', 'map djmdCue', 'load content', 'beat grids', 'artist tags', 'walk playlists', 'hash pages',
  'replay wal', 'seek index', 'derive kdf', 'cue kinds', 'overlap table', 'tempo table', 'fade spans', 'sort by TrackNo', 'find -----'];
const BAR = 30, TICKS_PER_TASK = 4;
const hx = n => ((Math.imul(n + 1, 2654435761)) >>> 0).toString(16).padStart(8, '0');

// Under-the-hood lines are decoration (aria-hidden): solid = done, light = in flight, dotted = still to go.
function taskLine(k, f, head) {
  const x1 = f >= 1 ? BAR : Math.round(BAR * f * 0.8), x2 = f >= 1 ? 0 : Math.min(3, BAR - x1);
  const pc = n => (n / BAR * 100).toFixed(2) + '%', ink = head ? '#c9c4be' : '#85807a';
  const label = TASKS[k % TASKS.length] + (k >= TASKS.length ? ' ' + hx(k).slice(0, 2) : '');
  return `<div class="noise" style="color:${ink}"><span style="overflow:hidden">${label}</span><span class="track">` +
    `<span style="left:0;width:${pc(x1)};background:${ink}"></span><span style="left:${pc(x1)};width:${pc(x2)};background:${ink};opacity:.4"></span>` +
    `<span style="top:3px;bottom:auto;right:0;left:${pc(x1 + x2)};border-top:1px dotted rgba(133,128,122,.6)"></span>` +
    `<span style="inset:0;background:repeating-linear-gradient(90deg,transparent 0 5px,#0a0c10 5px 6px)"></span></span><span>${f >= 1 ? 'done' : ''}</span></div>`;
}

function startLoading(sequence) {
  stopLoading();
  const boot = S.boot = { t: 0, sequence, lines: [], view: null, timer: 0 };
  $('noise').hidden = !sequence; $('plainSpacer').hidden = sequence; $('skip').hidden = !sequence;
  drawLoading(boot);
  if (sequence) {
    boot.timer = setInterval(() => {
      // hold short of done until the real read has answered
      if (boot.t < LOAD_DONE - 1 || boot.view) boot.t++;
      drawLoading(boot);
      if (boot.t >= LOAD_DONE + HOLD) finishSequence();
    }, BOOT_TICK);
  } else {
    // Plain loading appears only when a read really is slow.
    $('loading').style.visibility = 'hidden';
    boot.timer = setTimeout(() => { $('loading').style.visibility = ''; boot.slowTimer = setInterval(() => drawLoading(boot), 50); }, SLOW);
  }
  return boot;
}
function stopLoading() {
  if (!S.boot) return;
  clearInterval(S.boot.timer); clearTimeout(S.boot.timer); clearInterval(S.boot.slowTimer);
  $('loading').style.visibility = ''; S.boot = null;
}
function finishSequence() {
  const boot = S.boot;
  if (!boot || !boot.sequence || !boot.view) return;
  stopLoading(); landOnSet(boot.view, !still.matches);
}

function drawLoading(boot) {
  const t = boot.sequence ? boot.t : 0, view = boot.view, done = boot.sequence ? t >= LOAD_DONE : !!view;
  const n = Math.min(12, Math.max(0, Math.floor((t - 24) / 5) + 1));
  const total = view ? view.total : 0, count = view ? view.count : 0;
  const lt = $('loadTotal');
  lt.textContent = done ? fmt(total) : t < 24 || !view ? '-:--:--' : fmt(total * n / 12);
  lt.style.color = done ? '#f8f5f2' : t < 24 || !view ? '#323844' : '#9a948e';
  const cells = done ? 12 : n;
  $('loadBar').innerHTML = Array.from({ length: 12 }, (_, i) => `<span style="flex:1;background:${i < cells ? '#8a6cff' : '#1b1f27'}"></span>`).join('');
  $('loadStep').textContent = done ? 'done' : t < 24 || !view ? 'opening library' : 'track ' + Math.round(n / 12 * count) + ' of ' + count;
  const lines = boot.lines.filter((_, i) => !boot.sequence || t >= LOG_AT[i]).map(([l, v]) => logLine(l, v));
  if (done && view) lines.push(logLine('total', fmt(view.total)));
  $('loadLog').textContent = lines.slice(-6).join('\n');
  if (boot.sequence) {
    const tt = Math.min(t, LOAD_DONE), cur = Math.floor(tt / TICKS_PER_TASK), f = done ? 1 : (tt % TICKS_PER_TASK + 1) / TICKS_PER_TASK;
    let html = '';
    for (let k = Math.max(0, cur - 24); k < cur; k++) html += taskLine(k, 1, false);
    html += done ? taskLine(0, 1, true).replace(/>decrypt master.db</, '>all<') : taskLine(cur, f, true);
    $('noiseLines').innerHTML = html;
    $('noiseRate').textContent = Math.round(tt * 2 * 4.096) + ' KiB';
  }
}

// --- messages --------------------------------------------------------------------------------------------------------

const MSG = {
  noLibrary: () => ['No DJ library found', 'Set-o-meter reads rekordbox, Serato, Traktor, Engine DJ and Mixxx. If your library lives somewhere else, point to its folder.',
    S.libs.map(l => logLine(l.name.replace(' 6 or 7', ' 6 / 7'), l.found ? 'found' : 'none')).join('\n'),
    [['Look again', 0, openLibrary], ['Choose folder…', 1, () => openSetup('settings')]], ['#ff5f52', 'not found']],
  // Only rekordbox has an XML export to fall back on; the other libraries can be pointed at another file instead.
  dbChanged: detail => [libShort() + ' changed how it stores its library',
    'Your ' + libShort() + ' saved its library in a way this version of Set-o-meter can\'t read yet. An update will fix it.' +
      (S.settings.library?.id === 'rekordbox' ? ' Until then, read an XML export instead.' : ''),
    [logLine('library', 'found'), logLine('read', 'failed'), '', detail || ''].join('\n'),
    [['Check for update', 0, () => api().open_releases()],
      S.settings.library?.id === 'rekordbox' ? ['Use an XML export', 1, useXml] : ['Choose file…', 1, () => openSetup('settings')]],
    ['#ff9e66', "can't read"]],
  gone: () => ['This playlist is gone from ' + libShort(),
    ($('pickerLabel').textContent.split(' / ').pop()) + ' was deleted in ' + libShort() + ' since Set-o-meter last read it. Pick another playlist to carry on.',
    [logLine('playlist', $('pickerLabel').textContent.split(' / ').pop()), logLine('now', 'not in ' + libShort())].join('\n'),
    [['Pick a playlist', 1, openPicker]], ['#ff9e66', 'playlist gone']],
  // A read that broke partway: the call was rejected, unlike the answers above.
  libraryFailed: detail => ['Your library couldn\'t be read',
    'Reading your ' + libShort() + ' library stopped partway. Try again, or check the library in Settings.',
    [logLine('library', 'found'), logLine('read', 'failed'), '', detail].join('\n'),
    [['Settings', 0, () => openSetup('settings')], ['Try again', 1, openLibrary]], ['#ff9e66', "can't read"]],
  playlistFailed: detail => ['This playlist couldn\'t be read',
    'Reading ' + (currentPlaylist()?.path.at(-1) || 'it') + ' stopped partway. Try again, or pick another playlist.',
    [logLine('playlist', 'found'), logLine('read', 'failed'), '', detail].join('\n'),
    [['Try again', 0, () => switchPlaylist(S.pid)], ['Pick a playlist', 1, openPicker]], ['#ff9e66', "can't read"]],
  noPlaylists: () => ['No playlists yet', 'This library has no playlists. Make one in your DJ software, then look again.', '',
    [['Look again', 1, openLibrary]], ['#ff9e66', 'no playlists']],
};
// A rejected call: the window rejects with Rust's text, the preview with an Error.
const errorText = e => String(e?.message ?? e);
function showMsg(kind, detail) {
  const [title, text, log, actions, [lamp, status]] = MSG[kind](detail);
  show('msg'); setStatus(lamp, status);
  $('msgTitle').textContent = title; $('msgText').textContent = text; $('msgLog').textContent = log;
  $('msgActions').replaceChildren(...actions.map(([label, main, act]) => {
    const b = document.createElement('button'); b.className = 'btn ' + (main ? 'main' : 'quiet'); b.textContent = label; b.onclick = act; return b;
  }));
  if (kind === 'gone') { $('pickerLabel').textContent = 'No playlist'; $('pickerBtn').style.boxShadow = 'inset 0 0 0 1px #8a6cff'; pickerDim(false); }
  if (kind === 'playlistFailed') pickerDim(false);
}
async function useXml() {
  const path = await api().choose_file('rekordboxXml');
  if (!path) return;
  await saveSettings({ library: { id: 'rekordboxXml', path } });
  openLibrary();
}

// --- the set ---------------------------------------------------------------------------------------------------------

async function saveSettings(changes) { S.settings = await api().save_settings(changes); }
// The top bar's pin and Settings' "Always on top" switch are one setting.
function renderPin() { $('pin').setAttribute('aria-pressed', String(!!S.settings.onTop)); }
async function toggleOnTop() {
  await saveSettings({ onTop: !S.settings.onTop });
  renderPin();
  if (S.setup) { S.setup.changed.add('onTop'); renderSetup(); }
}

async function requestView(cut) {
  const seq = ++S.seq, view = await api().view(cut);
  if (seq === S.seq) applyView(view, false); // a drag fires many requests: only the newest counts
}

function applyView(view, fresh) {
  S.view = view; S.cut = view.cut;
  if (fresh) {
    $('updatedNote').hidden = true;
    $('notice').hidden = !view.lineReset;
    if (view.lineReset) $('noticeText').innerHTML = lineResetText(view.lineReset, view.hasMarker);
  }
  if (view.cut === 0 && view.count > 0) { show('empty'); renderEmpty(); return; }
  show('set');
  if (fresh) buildRows();
  renderSet();
}

function renderEmpty() {
  const v = S.view;
  $('emptyCount').textContent = '0 of ' + v.count;
  $('emptyRows').innerHTML = v.rows.slice(0, 3).map(r => esc(fmt(r.start) + '  ' + r.name)).join('<br>') + (v.count > 3 ? '<br>…' + (v.count - 3) + ' more' : '');
}
const lineResetText = (name, hasMarker) => 'The track your set ended after, ' + esc(name) + ', was removed from the playlist. The line went back to ' +
  (hasMarker ? 'the <span class="m">-----</span> track.' : 'the end.');
const esc = s => s.replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);

// "+27", "−1"; a step that rounds to nothing is ±0
const fmtStep = s => { const n = Math.round(s); return n === 0 ? '±0' : (n > 0 ? '+' : '−') + Math.abs(n); };

function buildRows() {
  $('rows').innerHTML = S.view.rows.map((r, i) => {
    const mix = r.mixIn == null ? '' : Math.round(r.mixIn) ? 'Mixes in over ' + fmt(r.mixIn) : 'No overlap with the track before';
    // a track without a BPM may still be timed by its cues
    const title = [r.why && (r.note === 'noBpm' ? 'Timing note: ' : 'Timed without cues: ') + r.why, mix, r.jump].filter(Boolean).join('\n');
    return `<div class="row" data-i="${i}" title="${esc(title)}"><span class="dot"></span><span class="num"></span><span class="time"></span><span class="name">${esc(r.name)}</span>` +
      `<span class="r ${r.keyJump || ''}">${esc(r.key || '—')}</span><span class="r">${r.bpm ? Math.round(r.bpm) : '—'}</span><span class="r ${r.tempoJump || ''}"></span></div>`;
  }).join('');
}

function renderSet() {
  const v = S.view, cut = S.cut, rows = v.rows, moved = cut !== v.defaultCut;
  // the big number: changes at once, "+5:34" / "−10:46" beside it says what the change was worth, then fades
  $('total').textContent = fmt(v.total);
  $('total').style.color = '';
  // A view that was hidden restarts its CSS animations when shown again: clear an old delta so it can't replay.
  if (S.prevTotal === undefined) { replay($('delta'), 'd', ''); $('delta').style.opacity = '0'; }
  if (S.prevTotal !== undefined && Math.round(S.prevTotal) !== Math.round(v.total)) {
    const d = v.total - S.prevTotal, delta = $('delta');
    delta.textContent = (d > 0 ? '+' : '−') + fmt(Math.abs(d));
    delta.style.color = d > 0 ? '#8a6cff' : '#9a948e'; delta.style.opacity = '';
    S.deltaFlip = S.deltaFlip === '1' ? '2' : '1'; // not changed(): that skips the first change, leaving it unfaded
    replay(delta, 'd', S.deltaFlip);
  }
  S.prevTotal = v.total;
  $('subtitle').textContent = cut === v.count ? 'All ' + cut + ' tracks, fades overlapped' : cut + ' of ' + v.count + ' tracks, fades overlapped';
  $('upper').textContent = fmt(v.upper); $('per').textContent = fmt(v.per);
  renderBar(); renderTarget(); renderWarns(); updateRows();
  $('srcLabel').textContent = moved ? 'Moved, remembered for this playlist' : !v.hasMarker ? 'Drag the line to end the set earlier' : 'Placed by the ----- track';
  $('srcLabel').style.color = moved ? '#8a6cff' : '#85807a';
  $('reset').hidden = !moved;
  $('tip').hidden = !(moved || S.dragging || !v.hasMarker);
  $('tipBefore').textContent = moved || S.dragging ? 'To keep this end in ' + libShort() + ' too, add a track named ' : 'Add a track named ';
  $('tipAfter').textContent = moved || S.dragging ? ' here in the playlist. The line will start at it every time.' : ' to the playlist in ' + libShort() + ', and the set ends there by itself.';
  if (!S.copyTimer) $('copyLabel').textContent = 'Copy tracklist';
  $('numLamp').style.background = S.settings.numbered ? '#fff' : '#323844';
  $('numbered').style.cssText = S.settings.numbered ? 'background:#470ff4;color:#fff' : '';
}

function span() { const v = S.view; return Math.max(v.total + v.more * v.per, v.target * 60) * 1.04; }

function renderBar() {
  const v = S.view, bar = $('bar'), tick = $('tick'), sp = span(), inSet = v.rows.slice(0, v.cut);
  const want = inSet.length + v.more;
  let blocks = [...bar.querySelectorAll('span:not(.tick)')];
  while (blocks.length > want) blocks.pop().remove();
  while (blocks.length < want) { const b = document.createElement('span'); bar.insertBefore(b, tick); blocks.push(b); }
  blocks.forEach((b, i) => {
    const ghost = i >= inSet.length, r = inSet[i];
    const width = ghost ? v.per : r.end - r.start;
    b.style.flex = '0 0 calc(' + (width / sp * 100).toFixed(2) + '% - 1px)';
    b.className = ghost ? 'ghost' + (b.classList.contains('ghost') ? '' : ' in') + (S.hov === i ? ' hov' : '') : '';
    b.style.background = ghost ? '' : r.why ? '#ff9e66' : S.hov === i ? '#9a948e' : i % 2 ? '#3d4452' : '#323844';
    b.style.boxShadow = S.hov === i ? 'inset 0 -2px 0 #8a6cff' : '';
    b.onpointerenter = () => setHov(i); b.onpointerleave = () => setHov(null);
  });
  tick.style.left = (v.target * 60 / sp * 100).toFixed(2) + '%';
  replay(tick, 'p', changed('hit', v.crossesAt != null));
  renderHover();
}

function renderHover() {
  const v = S.view, h = S.hov, row = h != null && h < v.cut ? v.rows[h] : null, ghost = h != null && h >= v.cut && h < v.cut + v.more;
  $('underTarget').hidden = !!(row || ghost); $('underHover').hidden = !(row || ghost);
  if (row) { $('hovNum').textContent = h + 1; $('hovName').textContent = row.name; $('hovNote').textContent = row.why ? row.short : ''; $('hovSpan').textContent = fmt(row.start) + '–' + fmt(row.end) + ' · ' + fmt(row.end - row.start) + (row.end - row.start < 3600 ? ' min' : ' h'); }
  if (ghost) { $('hovNum').textContent = '~' + (h + 1); $('hovName').textContent = 'A track you still need to add'; $('hovNote').textContent = ''; $('hovSpan').textContent = '~' + fmt(v.per); }
}

function setHov(i) {
  if (S.hov === i) return;
  S.hov = i; renderBar(); updateRows();
}

function renderTarget() {
  const v = S.view, target = S.settings.target;
  $('targetMin').textContent = target;
  if (document.activeElement !== $('targetInput')) $('targetInput').value = target;
  $('presets').replaceChildren(...[30, 45, 60, 90, 120].map(m => {
    const b = document.createElement('button'); b.className = 'btn'; b.textContent = m; b.setAttribute('aria-pressed', String(m === target));
    b.onclick = () => setTarget(m); return b;
  }));
  let need, why;
  if (v.crossesAt != null) { need = String(v.need); why = 'crosses at ' + fmt(v.crossesAt); }
  else if (v.need == null) { need = '–'; why = ''; }
  else {
    // The total needed, then the gap to the set as it is now (user, 2026-12-04: not "drag the line down N tracks").
    need = '~' + v.need;
    why = '~' + v.more + ' more needed';
  }
  $('need').textContent = need; $('needWhy').textContent = why;
  // Moves the line for them, when the playlist holds enough tracks; hidden once the line is there.
  $('fill').hidden = v.fill == null || v.fill === v.cut;
  $('fill').textContent = 'End after track ' + v.fill;
  replay($('need'), 'f', changed('need', need));
}
async function setTarget(m) {
  m = Math.min(600, Math.max(1, Math.round(m)));
  if (!Number.isFinite(m)) return;
  await saveSettings({ target: m });
  requestView(S.cut);
}

function renderWarns() {
  const notes = S.view.notes;
  $('warnBox').hidden = !notes.length; $('noWarn').hidden = !!notes.length;
  if (!notes.length) return;
  const cueOnly = notes.every(w => w.note === 'noCues' || w.note === 'noEnd');
  $('warnSummary').textContent = cueOnly ? plural(notes.length, 'track', 'tracks') + ' timed without cues' : plural(notes.length, 'timing note', 'timing notes');
  // A note about a track is a button to its row; the ignored second ----- has no row, so no number either.
  $('warns').innerHTML = notes.map(w => {
    const tag = +w.num ? 'button' : 'div', row = +w.num ? ` data-i="${w.num - 1}"` : '';
    return `<${tag} class="warn"${row} title="${esc(w.why)}"><span class="m" style="font-size:11px;color:#85807a;text-align:right">${esc(w.num)}</span><span class="ellipsis" style="color:#c9c4be">${esc(w.name)}</span><span style="font-size:11px;color:#ff9e66;white-space:nowrap">${esc(w.short)}</span></${tag}>`;
  }).join('');
  $('fold').classList.toggle('open', S.warnOpen); $('fold').inert = !S.warnOpen; // inert: no tabbing into a closed fold
  $('warnBtn').setAttribute('aria-expanded', String(S.warnOpen));
  $('chev').style.transform = S.warnOpen ? 'rotate(180deg)' : '';
}

function updateRows() {
  const v = S.view, cut = S.cut, numbered = !!S.settings.numbered;
  $('rows').classList.toggle('numbered', numbered); $('cols').classList.toggle('numbered', numbered);
  $('rows').classList.toggle('plain', !S.settings.showKeyBpm); $('cols').hidden = !S.settings.showKeyBpm;
  $('rows').querySelectorAll('.row').forEach((el, i) => {
    const r = v.rows[i], inSet = i < cut;
    el.classList.toggle('out', !inSet); el.classList.toggle('flag', inSet && !!r.why);
    el.classList.toggle('gap', i === cut); el.classList.toggle('hov', inSet && S.hov === i);
    el.children[1].textContent = numbered ? i + 1 + '.' : '';
    el.children[2].textContent = inSet ? fmt(r.start) : '';
    // past the line nothing is mixed in, so no step; the key and BPM stay, uncoloured (.row.out)
    el.children[6].textContent = inSet && r.tempoStep != null ? fmtStep(r.tempoStep) : '';
  });
  const line = $('line');
  line.style.top = PAD + cut * ROW + 'px';
  $('lineLabel').textContent = S.dragging ? 'Release to end after ' + cut : 'Set ends here';
  $('lineCount').textContent = cut + ' of ' + v.count;
  line.classList.toggle('dragging', S.dragging);
  // gutter marks sit where the scrollbar maps each row: purple for the set end, orange for timing notes
  const H = PAD * 2 + v.count * ROW + LINE, at = y => (y / H * 100).toFixed(2) + '%';
  $('marks').innerHTML = v.rows.slice(0, cut).map((r, i) => r.why ? `<span style="position:absolute;right:2px;width:6px;height:2px;background:#ff9e66;top:${at(PAD + i * ROW + ROW / 2)}"></span>` : '').join('') +
    `<span style="position:absolute;right:0;width:10px;height:2px;background:#8a6cff;top:${at(PAD + cut * ROW + LINE / 2)}"></span>`;
  checkLine();
}

// --- the set-end line ------------------------------------------------------------------------------------------------

function setCut(c, follow) {
  const v = S.view;
  c = Math.min(v.count, Math.max(1, c));
  if (c === S.cut) return;
  S.cut = c;
  updateRows();
  if (follow) scrollToLine(false);
  requestView(c).then(rememberCut);
}
function rememberCut() {
  if (!S.dragging) api().set_line(S.cut === S.view.defaultCut ? null : S.cut);
}
function checkLine() {
  const w = $('tracks'), top = PAD + S.cut * ROW;
  const where = top < w.scrollTop ? 'up' : top + LINE > w.scrollTop + w.clientHeight ? 'down' : '';
  $('jumpUp').hidden = where !== 'up'; $('jumpDown').hidden = where !== 'down';
  for (const el of document.querySelectorAll('.jumpText')) el.textContent = 'Set ends after track ' + S.cut;
}
function scrollToLine(center) {
  const w = $('tracks'), top = PAD + S.cut * ROW;
  if (center) w.scrollTop = top - w.clientHeight / 2;
  else if (top < w.scrollTop) w.scrollTop = top;
  else if (top + LINE > w.scrollTop + w.clientHeight) w.scrollTop = top + LINE - w.clientHeight;
}
// A timing note's row: it sits above the line (notes are for tracks in the set), so its place is i rows down.
function goToRow(i) {
  const w = $('tracks');
  w.scrollTop = PAD + i * ROW + ROW / 2 - w.clientHeight / 2;
  S.flip = S.flip === '1' ? '2' : '1'; // as in showUpdated, so the glow replays
  $('rows').querySelectorAll('.row').forEach((el, j) => replay(el, 'band', j === i ? S.flip : ''));
}
// Runs on every pointer move and on a timer, so holding the pointer at an edge keeps scrolling.
function dragTick() {
  const w = $('tracks');
  if (!S.dragging || S.lastY == null) return;
  const r = w.getBoundingClientRect();
  if (S.lastY < r.top + 24) w.scrollTop -= 8; else if (S.lastY > r.bottom - 24) w.scrollTop += 8;
  const y = S.lastY - r.top + w.scrollTop - PAD - LINE / 2;
  setCut(Math.round(y / ROW));
}
function endDrag(e) {
  clearInterval(S.dragTimer); S.lastY = null;
  if (e.currentTarget.hasPointerCapture?.(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
  if (!S.dragging) return;
  S.dragging = false; updateRows(); renderSet(); rememberCut();
}

// --- copy --------------------------------------------------------------------------------------------------------------

async function copy() {
  if ($('set').hidden) return;
  const n = await api().copy_tracklist(S.cut);
  clearTimeout(S.copyTimer); clearTimeout(S.scanTimer);
  $('copyLabel').textContent = 'Copied ' + plural(n, 'line', 'lines'); $('copiedTick').hidden = false;
  if (!still.matches) {
    const w = $('tracks'), top = Math.max(0, PAD - w.scrollTop), bottom = Math.min(w.clientHeight, PAD + S.cut * ROW - w.scrollTop);
    const box = $('scanBox');
    box.style.top = 1 + top + 'px'; box.style.height = Math.max(0, bottom - top) + 'px';
    box.innerHTML = '<span class="scan"></span>'; box.hidden = false;
    S.scanTimer = setTimeout(() => { box.hidden = true; }, 320);
  }
  S.copyTimer = setTimeout(() => { S.copyTimer = 0; $('copyLabel').textContent = 'Copy tracklist'; $('copiedTick').hidden = true; }, 1500);
}

// --- playlists ---------------------------------------------------------------------------------------------------------

// --- drives ------------------------------------------------------------------------------------------------------------

// Listed each time it opens, so a stick plugged in meanwhile is there; the ejecting and its dialogs are Rust's.
async function openDrives() {
  closePicker();
  renderDrives(await api().drives());
}
function renderDrives(list) {
  S.drives = list;
  $('drives').innerHTML = list.map((d, i) => `<div class="mi" data-i="${i}"><span class="ellipsis">Eject “${esc(d.name)}”</span></div>`).join('')
    || '<div class="mi" style="color:#9a948e">No drives</div>';
  $('drives').hidden = false; $('drivesBtn').setAttribute('aria-expanded', 'true');
}
function closeDrives() { $('drives').hidden = true; $('drivesBtn').setAttribute('aria-expanded', 'false'); }

function openPicker() {
  if (!S.playlists.length) return;
  closeDrives();
  S.picker.open = true; $('picker').hidden = false; $('pickerBtn').setAttribute('aria-expanded', 'true');
  $('pickerBtn').style.background = '#252a34'; $('pickerBtn').style.color = '#f8f5f2';
  $('search').value = ''; renderPicker(); $('search').focus();
}
function closePicker() {
  S.picker.open = false; $('picker').hidden = true; $('pickerBtn').setAttribute('aria-expanded', 'false');
  $('pickerBtn').style.background = $('pickerBtn').style.color = '';
}
// Python lists playlists by name; the other orders come from the fields each reader fills in.
function sortedPlaylists() {
  const sort = S.settings.playlistSort, list = [...S.playlists];
  if (sort === 'library') list.sort((a, b) => a.order - b.order);
  if (sort === 'recent' && list.some(p => p.changed != null)) list.sort((a, b) => (b.changed ?? -Infinity) - (a.changed ?? -Infinity));
  return list;
}
function renderPicker() {
  const q = $('search').value.trim().toLowerCase();
  const items = sortedPlaylists().filter(p => !q || p.path.join(' / ').toLowerCase().includes(q));
  // Newest first mixes folders, so each row names its folder instead of sitting under a folder heading.
  const flat = S.settings.playlistSort === 'recent' && items.some(p => p.changed != null);
  S.picker.items = items;
  const cur = items.findIndex(p => p.id === S.pid);
  if (S.picker.hl >= items.length || S.picker.hl < 0) S.picker.hl = Math.max(0, cur);
  let html = '', group = null;
  items.forEach((p, i) => {
    const folder = p.path.slice(0, -1).join(' / ');
    if (!flat && folder !== group) {
      if (group !== null) html += '<div style="height:1px;margin:4px 0;background:rgba(248,245,242,.06)"></div>';
      group = folder; if (folder) html += `<div class="h" style="padding:4px 12px">${esc(folder)}</div>`;
    }
    html += `<div class="mi${i === S.picker.hl ? ' on' : ''}" data-i="${i}"><span style="width:22px;display:flex;justify-content:center">${p.id === S.pid ? '<svg width="10" height="8" viewBox="0 0 10 8" aria-hidden="true"><path d="M1 4.2 3.8 7 9 1" fill="none" stroke="#8a6cff" stroke-width="1.4"/></svg>' : ''}</span><span class="ellipsis" style="flex:1">${flat && folder ? `<span style="color:#9a948e">${esc(folder)} / </span>` : ''}${esc(p.path[p.path.length - 1])}</span><span class="m" style="font-size:11px;color:#85807a">${p.count}</span></div>`;
  });
  $('lists').innerHTML = html || '<div class="mi" style="color:#9a948e;padding-left:12px">No playlist matches</div>';
  $('lists').querySelector('.mi.on')?.scrollIntoView({ block: 'nearest' });
}

// `updated`: a reload the app did by itself on focus, which says what changed instead of only redrawing.
async function switchPlaylist(pid, updated) {
  closePicker();
  $('pickerBtn').style.boxShadow = ''; $('stale').hidden = true;
  const same = pid === S.pid;
  S.pid = pid; setPickerLabel();
  if (!same) S.warnOpen = false; // the timing-notes fold-out starts closed on another playlist
  if (!$('set').hidden && !updated) $('total').style.color = '#9a948e'; // the old number dims while it reads
  const slow = setTimeout(() => {
    $('sweep').hidden = false;
    if (!$('set').hidden) $('subtitle').textContent = 'Reading ' + currentPlaylist().path.at(-1) + '…';
  }, SLOW);
  let view;
  try { view = await api().read_playlist(pid); } catch (e) { view = { error: 'playlistFailed', detail: errorText(e) }; }
  clearTimeout(slow); $('sweep').hidden = true;
  if (view.error) return showMsg(view.error, view.detail);
  S.playlists = view.playlists; setPickerLabel();
  setStatus('#f8f5f2', S.software);
  if ($('set').hidden) S.prevTotal = undefined; // a delta only beside a number that was on screen
  applyView(view, true);
  if (updated && !$('set').hidden) showUpdated(view);
}
async function reload() {
  if (S.pid && (!$('set').hidden || !$('empty').hidden)) switchPlaylist(S.pid);
  else if (!$('msg').hidden) openLibrary();
}

const now = () => { const d = new Date(); return pad2(d.getHours()) + ':' + pad2(d.getMinutes()); };
const trackList = ns => ns.length === 1 ? 'track ' + ns[0] : 'tracks ' + ns.slice(0, -1).join(', ') + ' and ' + ns.at(-1);
function showUpdated(view) {
  const at = now(), changed = view.changed.map(i => i + 1), added = view.added.map(i => i + 1);
  const gone = view.removed, left = gone.length === 1 ? gone[0] : gone.length + ' tracks'; // several names wouldn't fit
  const what = [changed.length && 'new cues on ' + trackList(changed), added.length && trackList(added) + ' added', gone.length && left + ' removed']
    .filter(Boolean).join(', ') || (view.reordered && 'order changed');
  $('updatedNote').textContent = 'Updated from ' + libShort() + ' at ' + at + (what ? ': ' + what + '.' : '.');
  $('updatedNote').hidden = false;
  S.flip = S.flip === '1' ? '2' : '1'; // a different animation name each time, so the blink and glow replay
  setStatus('#f8f5f2', 'updated ' + at, 'blink' + S.flip);
  $('rows').querySelectorAll('.row').forEach((el, i) => replay(el, 'band', view.changed.includes(i) || view.added.includes(i) ? S.flip : ''));
}

// The watcher found a write that changed what this window shows. With the window in front the user may be mid-drag,
// so it only offers a reload. In the background no drag can be under way, so it reloads by itself, as focus would:
// a window kept on top over the DJ software follows its edits live (user, 2026-12-05).
// Python's check already found the change, so the background reload skips onFocus's second check.
window.libraryChanged = () => {
  if (!document.hasFocus()) { if (canReload()) switchPlaylist(S.pid, true); return; }
  if ($('set').hidden || S.dragging) return;
  $('stale').hidden = false; document.querySelector('#stale .libShort').textContent = libShort();
  setStatus('#ff9e66', 'changed'); $('total').style.color = '#9a948e';
};
const canReload = () => !(S.setup || S.boot || S.dragging || !S.pid || ($('set').hidden && $('empty').hidden));
async function onFocus() {
  if (!canReload()) return;
  const found = await api().check();
  if (found.playlists) { S.playlists = found.playlists; if (S.picker.open) renderPicker(); }
  if (found.changed && !S.dragging && !S.setup) switchPlaylist(S.pid, true); // a drag may have started while it read
}

// --- Setup and Settings ------------------------------------------------------------------------------------------------

const Q = {
  library: ['Which DJ software do you use?', 'Pick the library to read. You can change it later in Settings.'],
  cues: ['How do you mark your mixes?', 'Set-o-meter works out each overlap from your cues. If you use cues for drops or vocals instead, pick No cues.'],
  tempo: ['How fast do you play?', 'Track lengths change with tempo. Pick what fits most of your sets; you can change it per session.'],
};
const MODES = [
  ['fade', 'Fade cues', 'Four cues per track: where each fade in and fade out starts and ends.', 'M2 26 L14 4 L42 4 L54 26', 'M2 4v22M14 4v22M42 4v22M54 4v22'],
  ['startEnd', 'Start and end cues', 'Two cues per track. Every fade uses one length you set.', 'M2 26 L12 4 L44 4 L54 26', 'M2 4v22M54 4v22'],
  ['none', 'No cues', 'Whole tracks. Every transition overlaps by one length you set.', 'M2 26 L12 4 L44 4 L54 26', ''],
];
const TEMPO = {
  original: ['', '', '', 'Tracks play as long as their files. Right if you rarely change tempo.'],
  fixed: ['Every track plays at', 'fixedBpm', 'BPM', 'A 124 BPM track at 128 runs about 3% shorter; about 2 minutes over an hour.'],
  shift: ['Every track shifts by', 'shiftPercent', '%', 'Use this if you push everything by the same amount.'],
};
const STEPS = ['library', 'cues', 'tempo'];

async function openSetup(mode) {
  closePicker();
  S.setup = { mode, step: 'library', changed: new Set() };
  S.libs = await api().libraries();
  if (!S.settings.library) {
    const found = S.libs.find(l => l.ready && l.found) || S.libs.find(l => l.ready);
    await saveSettings({ library: { id: found.id, path: null } });
  }
  show('setup'); renderSetup();
}
function renderSetup() {
  const { mode, step } = S.setup, settings = mode === 'settings', s = S.settings;
  $('stripTitle').textContent = settings ? 'Settings' : 'Set-o-meter';
  $('closeSettings').hidden = !settings; $('stepLabel').hidden = settings;
  $('stepLabel').textContent = 'Setup ' + (STEPS.indexOf(step) + 1) + ' of 3';
  $('question').hidden = settings;
  if (!settings) { $('qTitle').textContent = Q[step][0]; $('qHelp').textContent = Q[step][1]; }
  const sec = (id, visible) => { const el = $(id); el.hidden = !visible; el.style.cssText = settings ? 'gap:6px;padding-bottom:12px;border-bottom:1px solid rgba(248,245,242,.06)' : 'gap:6px'; };
  sec('libSec', settings || step === 'library'); sec('cueSec', settings || step === 'cues');
  sec('tempoSec', settings || step === 'tempo'); sec('fallbackSec', settings || step === 'tempo');
  $('animSec').hidden = !settings; $('onTopSec').hidden = !settings; $('versionSec').hidden = !settings; sec('sortSec', settings); sec('keySec', settings);
  $('libHead').hidden = !settings; $('cueHead').hidden = !settings; $('tempoHead').hidden = !settings;
  $('modeSeg').hidden = !settings; $('modes').hidden = settings;

  const chosen = s.library || {};
  $('libs').replaceChildren(...S.libs.map(l => {
    const b = document.createElement('button');
    b.className = 'opt'; b.disabled = !l.ready; b.setAttribute('aria-pressed', String(l.id === chosen.id));
    b.innerHTML = `<span style="flex:1;display:flex;flex-direction:column;gap:2px"><span style="font-weight:500;color:#f8f5f2">${esc(l.name)}</span><span style="font-size:11px;color:#9a948e">${esc(l.sub)}</span></span>` +
      `<span style="display:inline-flex;align-items:center;gap:6px"><span class="lamp" style="background:${l.found ? '#f8f5f2' : 'transparent'}"></span><span class="m" style="font-size:10px;color:#9a948e">${esc(l.status)}</span></span>`;
    b.onclick = () => pickLibrary(l.id);
    return b;
  }));
  $('libPath').textContent = (S.libs.find(l => l.id === chosen.id) || {}).path || '';

  const seg = (el, opts, current, pick) => el.replaceChildren(...opts.map(([id, label]) => {
    const b = document.createElement('button'); b.className = 'btn'; b.textContent = label; b.setAttribute('aria-pressed', String(id === current)); b.onclick = () => pick(id); return b;
  }));
  seg($('modeSeg'), MODES.map(([id, name]) => [id, name.replace(' cues', '')]), s.mode, id => change({ mode: id }));
  $('modes').replaceChildren(...MODES.map(([id, name, sub, env, ticks]) => {
    const b = document.createElement('button'); b.className = 'opt'; b.setAttribute('aria-pressed', String(id === s.mode));
    b.innerHTML = `<svg width="56" height="28" viewBox="0 0 56 28" aria-hidden="true" style="flex:none"><path d="${env}" fill="rgba(138,108,255,.18)" stroke="#8a6cff" stroke-width="1.2"/><path d="${ticks}" stroke="#f8f5f2" stroke-width="1.2"/></svg>` +
      `<span style="flex:1;display:flex;flex-direction:column;gap:2px"><span style="font-weight:500;color:#f8f5f2">${name}</span><span style="font-size:11px;color:#9a948e;line-height:1.4">${sub}</span></span>`;
    b.onclick = () => change({ mode: id }); return b;
  }));
  const map = s.cueMap, rows = s.mode === 'fade'
    ? [['Fade in starts', 0], ['Fade in done', 1], ['Fade out starts', 2], ['Fade out done', 3]]
    : s.mode === 'startEnd' ? [['Track starts', 0], ['Track ends', 3], ['Each fade lasts', 'fadeBars']] : [['Each transition overlaps', 'overlapBars']];
  $('maps').replaceChildren(...rows.map(([label, slot]) => {
    const row = document.createElement('div'); row.style.cssText = 'display:flex;align-items:center;gap:8px';
    row.innerHTML = `<span style="flex:1;color:#c9c4be">${label}</span>`;
    if (typeof slot === 'number') {
      const sel = document.createElement('select'); sel.className = 'btn'; sel.setAttribute('aria-label', label);
      sel.innerHTML = (chosenLib().cueNames || S.cueNames).map(n => `<option${n === map[slot] ? ' selected' : ''}>${esc(n)}</option>`).join('');
      sel.onchange = () => { const m = [...map]; m[slot] = sel.value; change({ cueMap: m }); };
      row.append(sel);
    } else row.append(numberField(slot, 'bars', label));
    return row;
  }));
  seg($('tempoSeg'), [['original', 'Original'], ['fixed', 'Fixed BPM'], ['shift', 'Shift %']], s.tempo, id => change({ tempo: id }));
  const [tl, key, unit, help] = TEMPO[s.tempo];
  $('tempoRow').hidden = !key; $('tempoLabel').textContent = tl; $('tempoHelp').textContent = help;
  if (key) { $('tempoValue').value = s[key]; $('tempoValue').dataset.key = key; $('tempoUnit').textContent = unit; }
  $('fallback').value = s.fallbackFade;
  seg($('sortSeg'), [['recent', 'Recently changed'], ['name', 'Name'], ['library', 'As in ' + libShort()]], s.playlistSort, id => change({ playlistSort: id }));
  $('sortHelp').textContent = s.playlistSort === 'recent'
    ? 'Newest first, by when tracks were last added or moved. rekordbox XML and Traktor keep no dates, so they fall back to Name.'
    : s.playlistSort === 'library' ? 'The order of your sidebar in ' + libShort() + '.' : 'By folder, then name.';
  $('keyBpm').setAttribute('aria-checked', String(!!s.showKeyBpm)); $('keyBpmLabel').textContent = s.showKeyBpm ? 'On' : 'Off';
  $('notationSeg').hidden = !s.showKeyBpm;
  seg($('notationSeg'), [['camelot', 'Camelot · 8A'], ['musical', 'Musical · Am']], s.keyNotation, id => change({ keyNotation: id }));
  $('keyHelp').textContent = s.showKeyBpm
    ? 'From ' + libShort() + '. The key and the BPM change (±) are coloured by how each track follows the one before it: green mixes smoothly, yellow is a stretch, red clashes.'
    : 'Off: the tracklist shows only times and names.';
  $('anim').setAttribute('aria-checked', String(!!s.startupSequence)); $('animLabel').textContent = s.startupSequence ? 'On' : 'Off';
  $('onTop').setAttribute('aria-checked', String(!!s.onTop)); $('onTopLabel').textContent = s.onTop ? 'On' : 'Off';
  renderPin();

  $('back').hidden = settings; $('rerun').hidden = !settings;
  $('back').disabled = step === 'library';
  $('nextLabel').textContent = settings ? 'Done' : step === 'tempo' ? 'Read my library' : 'Next';
}
function numberField(key, unit, label) {
  const f = document.createElement('label'); f.className = 'field';
  f.innerHTML = `<input inputmode="decimal" aria-label="${label}" value="${S.settings[key]}"><span>${unit}</span>`;
  const input = f.firstChild;
  input.onchange = () => commitNumber(key, input);
  return f;
}
function commitNumber(key, input) {
  const v = parseFloat(input.value.replace(',', '.').replace(/^\+/, ''));
  if (Number.isFinite(v) && (key === 'shiftPercent' ? v > -100 : v > 0)) change({ [key]: v }); else input.value = S.settings[key];
}
async function change(changes) {
  await saveSettings(changes);
  for (const k of Object.keys(changes)) S.setup.changed.add(k);
  renderSetup();
}
async function pickLibrary(id) {
  const lib = S.libs.find(l => l.id === id);
  let path = null;
  if (lib.picked && !lib.found) { path = await api().choose_file(id); if (!path) return; }
  else if (lib.picked) path = S.settings.library?.path;
  await change({ library: { id, path } });
  S.libs = await api().libraries(); renderSetup();
}
async function changeLibraryPath() {
  const id = S.settings.library?.id;
  const path = await api().choose_file(id);
  if (!path) return;
  await change({ library: { id, path } });
  S.libs = await api().libraries(); renderSetup();
}
async function setupNext() {
  const { mode, step, changed: ch } = S.setup;
  if (mode === 'setup' && step !== 'tempo') { S.setup.step = STEPS[STEPS.indexOf(step) + 1]; return renderSetup(); }
  S.setup = null;
  if (!S.settings.setupDone) await saveSettings({ setupDone: true });
  if (ch.has('library') || !S.readLibrary || $('set').hidden && $('empty').hidden) return openLibrary();
  show('set'); setStatus('#f8f5f2', S.software);
  if ([...ch].some(k => !['startupSequence', 'playlistSort', 'onTop'].includes(k))) switchPlaylist(S.pid);
}

// --- wiring ------------------------------------------------------------------------------------------------------------

function wire() {
  $('openSettings').onclick = () => openSetup('settings');
  $('drivesBtn').onclick = () => $('drives').hidden ? openDrives() : closeDrives();
  $('drives').onclick = e => {
    const el = e.target.closest('.mi[data-i]');
    if (el) { closeDrives(); api().eject_drive(S.drives[+el.dataset.i].path); }
  };
  document.addEventListener('pointerdown', e => { if (!e.target.closest('#drives, #drivesBtn')) closeDrives(); });
  $('resetSize').onclick = () => api().reset_window_size();
  $('closeSettings').onclick = setupNext;
  $('next').onclick = setupNext;
  $('back').onclick = () => { S.setup.step = STEPS[Math.max(0, STEPS.indexOf(S.setup.step) - 1)]; renderSetup(); };
  $('rerun').onclick = () => { S.setup.mode = 'setup'; S.setup.step = 'library'; renderSetup(); };
  $('lookAgain').onclick = async () => { S.libs = await api().libraries(); renderSetup(); };
  $('changeLib').onclick = changeLibraryPath;
  $('seeReleases').onclick = () => api().open_releases();
  $('anim').onclick = () => change({ startupSequence: !S.settings.startupSequence });
  $('keyBpm').onclick = () => change({ showKeyBpm: !S.settings.showKeyBpm });
  $('onTop').onclick = $('pin').onclick = toggleOnTop;
  $('tempoValue').onchange = e => commitNumber(e.target.dataset.key, e.target);
  $('fallback').onchange = e => commitNumber('fallbackFade', e.target);

  $('pickerBtn').onclick = () => S.picker.open ? closePicker() : openPicker();
  $('search').oninput = () => { S.picker.hl = 0; renderPicker(); };
  // The mouse moves the keyboard highlight, like a native menu: one highlighted row, whichever was used last.
  $('lists').onpointermove = e => {
    const el = e.target.closest('.mi[data-i]');
    if (!el || +el.dataset.i === S.picker.hl) return;
    S.picker.hl = +el.dataset.i;
    for (const mi of $('lists').querySelectorAll('.mi[data-i]')) mi.classList.toggle('on', mi === el);
  };
  $('lists').onclick = e => { const el = e.target.closest('.mi[data-i]'); if (el) switchPlaylist(S.picker.items[+el.dataset.i].id); };
  $('search').onkeydown = e => {
    const n = S.picker.items.length;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); S.picker.hl = (S.picker.hl + (e.key === 'ArrowDown' ? 1 : n - 1)) % Math.max(1, n); renderPicker(); }
    if (e.key === 'Enter' && n) switchPlaylist(S.picker.items[S.picker.hl].id);
  };
  document.addEventListener('pointerdown', e => { if (S.picker.open && !e.target.closest('#picker, #pickerBtn')) closePicker(); });

  $('less').onclick = () => setTarget(Math.max(15, S.settings.target - 5));
  $('more').onclick = () => setTarget(Math.min(180, S.settings.target + 5));
  $('fill').onclick = () => setCut(S.view.fill, true);
  // Typing keeps a draft; it becomes the target on Enter or leaving the field, Esc puts the old value back.
  $('targetInput').onblur = e => { const v = parseInt(e.target.value, 10); if (Number.isFinite(v)) setTarget(v); else e.target.value = S.settings.target; };
  $('targetInput').onkeydown = e => {
    if (e.key === 'Enter') e.target.blur();
    if (e.key === 'Escape') { e.target.value = S.settings.target; e.target.blur(); }
  };
  $('warnBtn').onclick = () => { S.warnOpen = !S.warnOpen; renderWarns(); };
  // Pointing at a note (or tabbing to it) marks its row and bar block, like hovering either; a click scrolls to the row.
  const warns = $('warns'), noteRow = e => { const el = e.target.closest('.warn[data-i]'); return el ? +el.dataset.i : null; };
  warns.onclick = e => { const i = noteRow(e); if (i != null) goToRow(i); };
  warns.onpointerover = e => setHov(noteRow(e)); warns.onpointerleave = () => setHov(null);
  warns.addEventListener('focusin', e => setHov(noteRow(e))); warns.addEventListener('focusout', () => setHov(null));
  $('reset').onclick = () => { api().set_line(null); requestView(null); };
  $('numbered').onclick = async () => { await saveSettings({ numbered: !S.settings.numbered }); renderSet(); };
  $('copy').onclick = copy;
  $('noticeOk').onclick = () => { $('notice').hidden = true; };
  $('reloadStale').onclick = reload;

  const rows = $('rows');
  rows.onpointerover = e => { const el = e.target.closest('.row'); if (el && +el.dataset.i < S.cut) setHov(+el.dataset.i); };
  rows.onpointerleave = () => setHov(null);
  $('tracks').onscroll = checkLine;
  $('jumpUp').onclick = $('jumpDown').onclick = () => scrollToLine(true);
  const line = $('line');
  line.onpointerdown = e => {
    line.setPointerCapture(e.pointerId); S.lastY = e.clientY; S.dragging = true;
    clearInterval(S.dragTimer); S.dragTimer = setInterval(dragTick, 30); updateRows(); renderSet();
  };
  line.onpointermove = e => { S.lastY = e.clientY; dragTick(); };
  line.onpointerup = line.onpointercancel = endDrag;
  line.onkeydown = e => { const d = e.key === 'ArrowUp' ? -1 : e.key === 'ArrowDown' ? 1 : 0; if (d) { e.preventDefault(); setCut(S.cut + d, true); } };
  // From the empty state the line can only go down: one step brings the set view back.
  $('emptyLine').onclick = () => requestView(1).then(() => api().set_line(1));
  $('emptyLine').onkeydown = e => { if (e.key === 'ArrowDown') { e.preventDefault(); $('emptyLine').click(); } };

  $('skip').onclick = finishSequence;
  document.addEventListener('pointerdown', () => { if (S.boot?.sequence) finishSequence(); }, true);
  document.addEventListener('keydown', onKey);
  window.addEventListener('focus', onFocus);
  window.addEventListener('resize', showResetSize);
}

function onKey(e) {
  if (S.boot?.sequence) { e.preventDefault(); return finishSequence(); }
  const k = e.key.toLowerCase(), modDown = S.os === 'mac' ? e.metaKey : e.ctrlKey;
  const typing = e.target.matches('input, select');
  if (modDown && k === 'r') { e.preventDefault(); return reload(); }
  if (modDown && k === 'f' && !$('pocket').hidden) { e.preventDefault(); return openPicker(); }
  if (modDown && k === 'c' && !typing && !String(getSelection())) { e.preventDefault(); return copy(); }
  if (e.key === 'Escape' && S.picker.open) { closePicker(); return $('pickerBtn').focus(); }
  if (e.key === 'Escape' && !$('drives').hidden) return closeDrives();
  if (e.key === 'Escape' && S.setup?.mode === 'settings') return setupNext();
  if (e.key === 'Enter' && S.setup && !typing && !e.target.matches('button')) return setupNext();
}

// The preview server (python -m set_o_meter.preview) can force a state the design shows, for screenshots.
const FORCE = {
  stale: () => { $('stale').hidden = false; document.querySelector('#stale .libShort').textContent = libShort(); setStatus('#ff9e66', 'changed'); $('total').style.color = '#9a948e'; },
  updated: () => showUpdated({ changed: [4, 6], added: [], removed: ['Osk - Low Orbit'], reordered: false }),
  lineReset: () => { $('notice').hidden = false; $('noticeText').innerHTML = lineResetText('Driftwerk', true); },
  gone: () => showMsg('gone'), dbChanged: () => showMsg('dbChanged'), noLibrary: () => showMsg('noLibrary'),
  libraryFailed: () => showMsg('libraryFailed', 'database is locked'), playlistFailed: () => showMsg('playlistFailed', 'a playlist entry without its track'),
  picker: () => openPicker(), drives: () => renderDrives([{ name: 'DJ STICK', path: '' }, { name: 'Backup', path: '' }]), notesOpen: () => { S.warnOpen = true; renderWarns(); }, settings: () => openSetup('settings'),
  setup: () => openSetup('setup'), hover: () => setHov(2), drag: () => { S.dragging = true; setCut(S.cut + 1); },
};

async function init() {
  S.pocketPage = [innerWidth, innerHeight];
  wire();
  const st = await api().start();
  S.os = st.os; S.settings = st.settings; S.libs = st.libraries; $('version').textContent = st.version;
  renderPin();
  for (const el of document.querySelectorAll('.mod')) el.textContent = mod() + el.textContent;
  if (S.settings.setupDone && S.settings.library) await openLibrary(); else await openSetup('setup');
  const force = new URLSearchParams(location.search).get('force');
  if (force && FORCE[force]) setTimeout(FORCE[force], S.boot ? 2000 : 50); // after the startup sequence
}
if (window.pywebview?.api) init(); else window.addEventListener('pywebviewready', init, { once: true });
