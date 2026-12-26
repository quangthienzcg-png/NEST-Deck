const { invoke } = window.__TAURI__.core;
const $ = (s) => document.querySelector(s);
const el = (tag, props = {}, ...kids) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) k in e ? (e[k] = v) : e.setAttribute(k, v);
  e.append(...kids);
  return e;
};

const METRICS = {
  'cpu.temp': 'Nhiệt độ CPU', 'cpu.load': 'Tải CPU', 'cpu.clock': 'Xung CPU', 'cpu.power': 'Công suất CPU', 'cpu.fan': 'Quạt CPU',
  'gpu.temp': 'Nhiệt độ GPU', 'gpu.load': 'Tải GPU', 'gpu.clock': 'Xung GPU', 'gpu.power': 'Công suất GPU', 'gpu.fan': 'Quạt GPU', 'gpu.vram': 'VRAM',
  'ram.load': 'RAM (%)', 'ram.used': 'RAM (GB)', 'disk.load': 'Ổ C đã dùng', 'net.down': 'Tải xuống', 'net.up': 'Tải lên',
};
const FONTS = { bahnschrift: 'Bahnschrift', segoe: 'Segoe UI', semibold: 'Segoe UI đậm', mono: 'Consolas', impact: 'Impact', serif: 'Georgia' };
const KINDS = { value: 'Số liệu', ring: 'Vòng đo', bar: 'Thanh', spark: 'Biểu đồ', text: 'Chữ', clock: 'Giờ, ngày' };
const CLOCKS = { 'HH:mm': 'Giờ:phút', 'HH:mm:ss': 'Giờ:phút:giây', date: 'Thứ, ngày/tháng' };
const FRESH = {
  value: { w: 110, h: 44, size: 38, color: '#ffffff', metric: 'cpu.temp' },
  ring: { w: 110, h: 110, size: 10, color: '#ffb02e', track: '#33291a', metric: 'cpu.load' },
  bar: { w: 180, h: 8, color: '#5fd0c5', track: '#1a302d', metric: 'gpu.load' },
  spark: { w: 200, h: 50, color: '#ffb02e', metric: 'cpu.load' },
  text: { w: 110, h: 26, size: 20, color: '#ffffff', text: 'CPU', font: 'semibold' },
  clock: { w: 150, h: 54, size: 50, color: '#ffffff', text: 'HH:mm' },
};
const BASE = { metric: 'cpu.load', text: '', color: '#ffffff', track: '#333333', font: 'bahnschrift', size: 24, align: 'left', heat: true };

let tab = 'home', showing = { theme_id: '', scene: 'normal' };
let settings, themes = [], theme, selected = null, cpuSensor = false, autostart = false, confirmDelete = false;
let undo = [];

let toastTimer;
function toast(msg) {
  $('#toast').textContent = msg;
  $('#toast').classList.add('on');
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => $('#toast').classList.remove('on'), 4500);
}
const call = (cmd, args) => invoke(cmd, args).catch((e) => { toast(String(e)); throw e; });
const newId = () => Date.now().toString(36) + Math.random().toString(36).slice(2, 6);
const clone = (x) => JSON.parse(JSON.stringify(x));

/* ---------- Lưu tự động ---------- */
let applyQueued = false, saveTimer, lastSnap = 0;
function snapshot() {
  // Kéo thanh trượt sinh rất nhiều thay đổi; gộp chúng thành một bước hoàn tác.
  if (Date.now() - lastSnap > 500) {
    undo.push(clone(theme));
    if (undo.length > 60) undo.shift();
    $('#undo').disabled = false;
  }
  lastSnap = Date.now();
}
function changed() {
  if (!applyQueued) {
    applyQueued = true;
    requestAnimationFrame(() => { applyQueued = false; call('apply_theme', { theme }); });
  }
  clearTimeout(saveTimer);
  saveTimer = setTimeout(flush, 600);
}
async function flush() {
  if (!saveTimer) return;
  clearTimeout(saveTimer);
  saveTimer = null;
  const t = clone(theme);
  const i = themes.findIndex((x) => x.id === t.id);
  if (i >= 0) themes[i] = t;
  await call('save_theme', { theme: t });
  drawThumb(t);
}
function edit(fn, redraw = false) {
  snapshot();
  fn();
  changed();
  drawBoxes();
  if (redraw) drawInspector();
}
function doUndo() {
  const t = undo.pop();
  if (!t) return;
  theme = t;
  lastSnap = 0;
  if (!theme.widgets.some((w) => w.id === selected)) selected = null;
  $('#undo').disabled = !undo.length;
  changed(); drawBoxes(); drawInspector();
}

/* ---------- Thư viện ---------- */
const urls = new Map();
async function drawThumb(t) {
  const data = await invoke('thumb', { theme: t }).catch(() => null);
  const img = document.querySelector(`[data-theme="${CSS.escape(t.id)}"] img`);
  if (!data || !img) return;
  URL.revokeObjectURL(urls.get(t.id));
  urls.set(t.id, URL.createObjectURL(new Blob([data], { type: 'image/jpeg' })));
  img.src = urls.get(t.id);
  if (tab === 'auto') drawInspector();
}
function drawLibrary() {
  $('#themes').replaceChildren(...themes.map((t) => {
    const b = el('button', { className: 'theme', ariaPressed: String(t.id === theme.id), onclick: () => pick(t.id) },
      el('img', { alt: '' }), el('span', { textContent: t.name }));
    b.dataset.theme = t.id;
    b.classList.toggle('live', showing.scene !== 'normal' && t.id === showing.theme_id);
    if (urls.has(t.id)) b.firstChild.src = urls.get(t.id);
    return b;
  }));
}
async function pick(id) {
  await flush();
  theme = await call('select_theme', { id });
  settings.theme_id = id;
  selected = null; undo = []; confirmDelete = false;
  $('#undo').disabled = true;
  drawLibrary(); drawBoxes(); drawInspector(); drawHero();
}
async function add(t) {
  await call('save_theme', { theme: t });
  themes.push(t);
  await pick(t.id);
  drawThumb(t);
  document.querySelector(`[data-theme="${CSS.escape(t.id)}"]`)?.scrollIntoView({ block: 'nearest' });
}
const blank = () => ({ id: newId(), name: 'Theme mới', background: { kind: 'color', color: '#0d0c0a', color2: '#24180c', media: '', zoom: 1, x: 0, y: 0, dim: 0 }, widgets: [] });

/* ---------- Khung chỉnh trên màn hình ---------- */
const current = () => theme.widgets.find((w) => w.id === selected);
const clamp = (v, a, b) => Math.min(Math.max(v, a), Math.max(a, b));
function drawBoxes() {
  $('#overlay').replaceChildren(...theme.widgets.map((w) => {
    const b = el('div', { className: 'box' + (w.id === selected ? ' on' : '') }, el('b'));
    b.dataset.id = w.id;
    b.style.cssText = `left:${w.x / 3.2}%;top:${w.y / 2.4}%;width:${w.w / 3.2}%;height:${w.h / 2.4}%`;
    return b;
  }));
}
/* Dính vào mép, tâm màn hình và mép các thành phần khác. */
function snap(pos, size, axis, self) {
  const full = axis === 'x' ? 320 : 240, len = axis === 'x' ? 'w' : 'h';
  const lines = [0, full / 2, full, 16, full - 16];
  for (const o of theme.widgets) if (o !== self) lines.push(o[axis], o[axis] + o[len] / 2, o[axis] + o[len]);
  let best = null;
  for (const l of lines) for (const off of [0, size / 2, size]) {
    const d = l - (pos + off);
    if (Math.abs(d) <= 3 && (!best || Math.abs(d) < Math.abs(best.d))) best = { d, l };
  }
  return best ? { pos: pos + best.d, line: best.l } : { pos, line: null };
}
function guides(x, y) {
  $('#overlay').querySelectorAll('.guide').forEach((g) => g.remove());
  if (x != null) $('#overlay').append(el('div', { className: 'guide v', style: `left:min(${x / 3.2}%,calc(100% - 1px))` }));
  if (y != null) $('#overlay').append(el('div', { className: 'guide h', style: `top:min(${y / 2.4}%,calc(100% - 1px))` }));
}
$('#overlay').addEventListener('pointerdown', (e) => {
  const box = e.target.closest('.box');
  document.activeElement?.blur?.();
  selected = box?.dataset.id ?? null;
  if (selected) setTab('theme');
  drawBoxes(); drawInspector();
  const w = current();
  if (!w) return;
  const sizing = e.target.tagName === 'B', k = 320 / $('#screen').clientWidth;
  const from = { ...w }, sx = e.clientX, sy = e.clientY;
  let moved = false, gx = null, gy = null;
  const move = (ev) => {
    const dx = (ev.clientX - sx) * k, dy = (ev.clientY - sy) * k;
    if (!moved && Math.hypot(dx, dy) < 2) return;
    if (!moved) { lastSnap = 0; snapshot(); moved = true; }
    if (sizing) {
      w.w = Math.round(clamp(from.w + dx, 6, 320 - w.x));
      w.h = Math.round(clamp(from.h + dy, 4, 240 - w.y));
    } else {
      // Giữ Alt để đặt tự do.
      const a = ev.altKey ? { pos: from.x + dx, line: null } : snap(from.x + dx, w.w, 'x', w);
      const b = ev.altKey ? { pos: from.y + dy, line: null } : snap(from.y + dy, w.h, 'y', w);
      w.x = Math.round(clamp(a.pos, 0, 320 - w.w));
      w.y = Math.round(clamp(b.pos, 0, 240 - w.h));
      gx = a.line; gy = b.line;
    }
    lastSnap = Date.now();
    changed(); drawBoxes(); guides(gx, gy);
  };
  const up = () => {
    removeEventListener('pointermove', move);
    removeEventListener('pointerup', up);
    guides();
    if (moved) { lastSnap = 0; drawInspector(); }
  };
  addEventListener('pointermove', move);
  addEventListener('pointerup', up);
});
function removeSelected() {
  if (!current()) return;
  edit(() => { theme.widgets = theme.widgets.filter((w) => w.id !== selected); selected = null; }, true);
}
addEventListener('keydown', (e) => {
  if (e.target.matches('input,select') || $('#settings').open) return;
  if (e.ctrlKey && e.key.toLowerCase() === 'z') return doUndo();
  const w = current();
  if (!w) return;
  if (e.key === 'Delete') return removeSelected();
  if (e.key === 'Escape') { selected = null; drawBoxes(); return drawInspector(); }
  const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
  if (!d) return;
  e.preventDefault();
  const n = e.shiftKey ? 10 : 1;
  edit(() => { w.x = clamp(w.x + d[0] * n, 0, 320 - w.w); w.y = clamp(w.y + d[1] * n, 0, 240 - w.h); }, true);
});

/* ---------- Bảng thuộc tính ---------- */
const field = (label, input) => el('label', { className: 'field' }, el('span', { textContent: label }), input);
const select = (opts, value, on) => {
  const s = el('select', { onchange: () => on(s.value) }, ...Object.entries(opts).map(([v, t]) => el('option', { value: v, textContent: t })));
  s.value = value;
  return s;
};
const colour = (value, on) => el('input', { type: 'color', value, oninput: (e) => on(e.target.value) });
const fill = (r) => r.style.setProperty('--p', ((r.value - r.min) / (r.max - r.min)) * 100 + '%');
const range = (value, min, max, step, on) => { const r = el('input', { type: 'range', min, max, step, oninput: () => { fill(r); on(+r.value); } }); r.value = value; fill(r); return r; };
const slider = (label, value, min, max, step, show, on) => {
  const out = el('output', { textContent: show(value) });
  return el('label', { className: 'field' }, el('span', {}, label, out), range(value, min, max, step, (v) => { out.textContent = show(v); on(v); }));
};
const pct = (v) => Math.round(v * 100) + '%', px = (v) => v + ' px';
const toggle = (label, checked, on, disabled = false) => el('label', { className: 'switch' }, el('span', { textContent: label }), check(checked, on, disabled));
const text = (value, on) => el('input', { type: 'text', value, oninput: (e) => on(e.target.value) });
const seg = (opts, value, on) => {
  const s = el('div', { className: 'seg' });
  for (const [v, t] of Object.entries(opts)) s.append(el('button', { type: 'button', textContent: t, ariaPressed: String(v === String(value)), onclick: () => {
    for (const b of s.children) b.ariaPressed = String(b.textContent === t);
    on(v);
  } }));
  return s;
};
const group = (label, node) => el('div', { className: 'field' }, el('span', { textContent: label }), node);

/* Mỗi trang một tiêu đề; màn hình thật được chuyển giữa Tổng quan và trang sửa. */
const PAGES = {
  home: ['Tổng quan', ''],
  theme: ['Màn hình', 'Kéo các thành phần để sắp xếp. Thay đổi được lưu ngay.'],
  auto: ['Tự động', 'Để máy tự đổi theme, giảm sáng ban đêm và báo khi nóng.'],
  rig: ['Đèn và vỏ', 'Màu đèn cả máy và màn số trên vỏ CH270.'],
  tune: ['Card và quạt', 'Mức công suất của card và tốc độ quạt vỏ.'],
};
function setTab(t) {
  tab = t;
  for (const b of document.querySelectorAll('nav [data-tab]')) b.dataset.tab === t ? b.setAttribute('aria-current', 'page') : b.removeAttribute('aria-current');
  $('#title').textContent = PAGES[t][0];
  $('#lead').textContent = t === 'home' ? leadText() : PAGES[t][1];
  $('#home').hidden = t !== 'home'; $('#edit').hidden = t !== 'theme'; $('#panel').hidden = ['home', 'theme'].includes(t);
  $('#panel').dataset.page = t;
  (t === 'home' ? $('#heroDesk') : $('#editDesk')).append($('#device'));
}
const card = (on, ...kids) => { const c = el('section', { className: 'card' }, ...kids); c.dataset.off = String(!on); return c; };
const col = (...kids) => el('div', { className: 'col' }, ...kids);
function drawInspector() {
  const w = current();
  if (tab === 'home') return drawNow();
  if (tab === 'theme') return $('#inspector').replaceChildren(...(w ? widgetPanel(w) : themePanel()));
  const top = $('#panel').scrollTop;
  $('#panel').replaceChildren(...{ auto: autoPanel, rig: rigPanel, tune: tunePanel }[tab]());
  $('#panel').scrollTop = top;
  if (tab === 'tune') showTune();
}
function widgetPanel(w) {
  const set = (k) => (v) => edit(() => { w[k] = v; });
  const out = [el('h2', { textContent: KINDS[w.kind] })];
  if (w.kind === 'text') out.push(field('Nội dung', text(w.text, set('text'))));
  else if (w.kind === 'clock') out.push(field('Hiển thị', select(CLOCKS, w.text, set('text'))));
  else out.push(field('Nguồn', select(METRICS, w.metric, set('metric'))));
  if (['text', 'value', 'clock'].includes(w.kind)) {
    out.push(field('Phông chữ', select(FONTS, w.font, set('font'))), slider('Cỡ chữ', w.size, 8, 160, 1, px, set('size')),
      group('Canh', seg({ left: 'Trái', center: 'Giữa', right: 'Phải' }, w.align, set('align'))));
  }
  if (w.kind === 'ring') out.push(slider('Độ dày', w.size, 2, 36, 1, px, set('size')));
  const c = field('Màu', colour(w.color, set('color')));
  out.push(['ring', 'bar'].includes(w.kind) ? el('div', { className: 'pair' }, c, field('Màu nền', colour(w.track, set('track')))) : c);
  if (w.metric.endsWith('.temp') && ['value', 'ring', 'bar'].includes(w.kind)) out.push(toggle('Ngả đỏ khi nóng', w.heat, set('heat')));
  out.push(el('div', { className: 'rowbtns' },
    el('button', { textContent: 'Nhân bản', onclick: () => edit(() => {
      const n = { ...w, id: newId(), x: clamp(w.x + 10, 0, 320 - w.w), y: clamp(w.y + 10, 0, 240 - w.h) };
      theme.widgets.push(n); selected = n.id;
    }, true) }),
    el('button', { className: 'danger', textContent: 'Xoá', onclick: removeSelected })));
  return out;
}
function themePanel() {
  const b = theme.background, set = (k) => (v) => edit(() => { b[k] = v; });
  const name = text(theme.name, (v) => edit(() => {
    theme.name = v;
    const s = document.querySelector(`[data-theme="${CSS.escape(theme.id)}"] span`);
    if (s) s.textContent = v;
  }));
  const media = b.kind === 'image' || b.kind === 'video';
  const out = [el('h2', { textContent: 'Nền' }), field('Tên theme', name),
    group('Kiểu nền', seg({ color: 'Màu', gradient: 'Chuyển', media: 'Ảnh, video' }, media ? 'media' : b.kind, (v) => (v === 'media' ? chooseMedia() : edit(() => { b.kind = v; }, true))))];
  if (b.kind === 'color') out.push(field('Màu', colour(b.color, set('color'))));
  if (b.kind === 'gradient') out.push(el('div', { className: 'pair' }, field('Từ', colour(b.color, set('color'))), field('Đến', colour(b.color2, set('color2')))));
  if (media) out.push(el('button', { className: 'wide', textContent: 'Đổi ảnh hoặc video', onclick: chooseMedia }),
    slider('Phóng to', b.zoom, 0.3, 4, 0.01, pct, set('zoom')), slider('Dịch ngang', b.x, -1, 1, 0.01, pct, set('x')),
    slider('Dịch dọc', b.y, -1, 1, 0.01, pct, set('y')), slider('Làm tối', b.dim, 0, 0.9, 0.01, pct, set('dim')));
  out.push(group('Bố cục có sẵn', el('div', { className: 'pair' },
    preset('Dải số liệu', strip()), preset('Giờ ở góc', corner()))));
  if (theme.widgets.length) out.push(el('p', { className: 'note', textContent: 'Bấm vào một thành phần trên màn hình để chỉnh, kéo để di chuyển.' }));
  const del = el('button', { className: 'danger', textContent: confirmDelete ? 'Bấm lần nữa để xoá' : 'Xoá theme', disabled: themes.length < 2, onclick: async () => {
    if (!confirmDelete) { confirmDelete = true; return drawInspector(); }
    clearTimeout(saveTimer); saveTimer = null;
    const id = theme.id;
    await call('delete_theme', { id });
    themes = themes.filter((t) => t.id !== id);
    await pick(themes[0].id);
  } });
  out.push(el('div', { className: 'rowbtns' }, el('button', { textContent: 'Nhân bản', onclick: () => add({ ...clone(theme), id: newId(), name: theme.name + ' (bản sao)' }) }), del));
  return out;
}
const make = (kind, x, y, w, h, o) => ({ ...BASE, id: newId(), kind, x, y, w, h, ...o });
const strip = () => [['CPU', 'cpu.temp', '#ffb02e'], ['GPU', 'gpu.temp', '#5fd0c5'], ['RAM', 'ram.load', '#ff8fa8']].flatMap(([t, m, c], i) => [
  make('text', 16 + i * 100, 188, 88, 16, { text: t, color: c, font: 'semibold', size: 13 }),
  make('value', 16 + i * 100, 204, 88, 26, { metric: m, size: 25 })]);
const corner = () => [make('clock', 176, 12, 128, 36, { text: 'HH:mm', size: 34, align: 'right' }), make('clock', 156, 48, 148, 18, { text: 'date', size: 13, font: 'semibold', align: 'right' })];
const hits = (a, b) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
// Chỉ cho thêm khi chỗ đó còn trống.
const preset = (label, list) => {
  const full = theme.widgets.some((w) => list.some((n) => hits(w, n)));
  return el('button', { className: 'wide', textContent: label, disabled: full, title: full ? 'Chỗ này đã có thành phần khác' : '', onclick: () => addMany(list) });
};
const addMany = (list) => edit(() => { theme.widgets.push(...list); }, true);

const RULES = { keep: 'Giữ nguyên', dim: 'Giảm còn một phần tư', off: 'Tắt' };
function autoPanel() {
  const a = settings.auto, set = (k) => (v) => saveSettings({ auto: { ...settings.auto, [k]: v } }, true);
  // Thanh trượt tự hiện số mới; vẽ lại bảng sẽ làm tuột tay đang kéo.
  const slide = (k) => later((v) => saveSettings({ auto: { ...settings.auto, [k]: v } }, null));
  const names = Object.fromEntries([['', 'Giữ nguyên theme'], ...themes.map((t) => [t.id, t.name])]);
  const scene = (label, key) => {
    const id = themes.some((t) => t.id === a[key]) ? a[key] : '';
    return el('div', { className: 'scene' }, el('img', { alt: '', src: urls.get(id || theme.id) ?? '' }), el('span', { textContent: label }), select(names, id, (v) => { set(key)(v); }));
  };
  const hour = (k) => select(Object.fromEntries(Array.from({ length: 24 }, (_, h) => [h, h + ' giờ'])), a[k], (v) => set(k)(+v));
  const first = card(a.enabled,
    toggle('Tự đổi theme', a.enabled, set('enabled')),
    el('p', { className: 'note', textContent: 'Khi cửa sổ NEST-Deck đang được chọn, màn hình giữ nguyên theme của bạn.' }),
    scene('Chơi game, máy nặng tải', 'heavy_theme'),
    slider('Coi là nặng khi GPU từ', a.heavy_load, 20, 95, 1, (v) => v + '%', slide('heavy_load')), scene('Rời khỏi máy', 'away_theme'),
    slider('Coi là rời máy sau', a.away_minutes, 1, 60, 1, (v) => v + ' phút', slide('away_minutes')), field('Đèn khi rời máy', select(RULES, a.away_lights, set('away_lights'))));
  return [first, col(
    card(a.alert, toggle('Báo khi máy nóng', a.alert, set('alert')), slider('Báo từ', a.alert_temp, 60, 105, 1, (v) => v + '°C', slide('alert_temp'))),
    card(a.night, toggle('Giảm sáng ban đêm', a.night, set('night')), el('div', { className: 'pair' }, field('Từ', hour('night_from')), field('Đến', hour('night_to'))),
      slider('Độ sáng màn hình', a.night_brightness, 5, 100, 1, (v) => v + '%', slide('night_brightness')), field('Đèn cả máy', select(RULES, a.night_lights, set('night_lights')))))];
}
const ZONES = { argb1: 'Cổng ARGB 1', argb2: 'Cổng ARGB 2', argb3: 'Cổng ARGB 3', rgb: 'Cổng RGB 12V', chipset: 'Chipset', io: 'Nắp cổng sau', gpu: 'Card đồ hoạ' };
const MODES = { solid: 'Một màu', breathe: 'Thở', cycle: 'Đổi màu dần', wave: 'Sóng cầu vồng', heat: 'Theo nhiệt độ', off: 'Tắt' };
const PART = {
  case: { off: 'Đang tắt', ok: 'Đang hiện số', missing: 'Không thấy màn CH270. Kiểm tra dây USB của vỏ.', error: 'Không gửi được số. Hãy thoát app DeepCool.' },
  lights: { off: 'App này chưa giữ quyền chỉnh đèn', ok: 'Bo mạch và quạt: đang điều khiển', missing: 'Không thấy chip đèn GIGABYTE trên bo mạch.', error: 'Không đổi được đèn. Hãy thoát GIGABYTE Control Center.' },
  gpu: { off: '', ok: 'Card đồ hoạ: đang điều khiển', missing: 'Không thấy chip đèn Colorful trên card.', error: 'Không đổi được đèn card. Đang thử lại.', busy: 'Card đồ hoạ: iGame Center đang giành đèn, màu chọn ở đây chưa có tác dụng.' },
};
let rig = null;
const partLine = (k) => { const p = el('p', { className: 'part', id: 'part-' + k, role: 'status' }); showPart(p, k); return p; };
function showPart(p, k) {
  const s = rig?.[k]?.state || 'off';
  if (p.dataset.state === s) return;
  p.hidden = !PART[k][s];
  p.dataset.state = s; p.textContent = PART[k][s]; p.title = rig?.[k]?.error ?? '';
}
function zoneFields(z, save, redraw) {
  const set = (k) => (v) => { z[k] = v; save(); };
  const out = [field('Kiểu', select(MODES, z.mode, (v) => { z.mode = v; redraw(); }))];
  if (z.mode === 'solid' || z.mode === 'breathe') out.push(field('Màu', colour(z.color, set('color'))));
  if (z.mode === 'heat') out.push(el('p', { className: 'note', textContent: 'Xanh dương khi mát, xanh lá, vàng rồi đỏ khi nóng. Lấy bên nóng hơn giữa CPU và GPU.' }));
  if (z.mode !== 'off') out.push(slider('Độ sáng', z.brightness, 5, 100, 1, (v) => v + '%', set('brightness')));
  if (['breathe', 'cycle', 'wave'].includes(z.mode)) out.push(slider('Tốc độ', z.speed, 0, 9, 1, (v) => v + 1, set('speed')));
  return out;
}
function rigPanel() {
  const c = settings.case_screen, l = settings.lights;
  const send = (redraw) => saveSettings({ case_screen: c, lights: l }, redraw), quiet = later(() => send(null)), now = () => send(true);
  const needCpu = !cpuSensor && c.mode !== 'gpu';
  const first = card(c.enabled,
    toggle('Màn số trên vỏ CH270', c.enabled, (v) => { c.enabled = v; now(); }), partLine('case'),
    group('Hiện', seg({ auto: 'Luân phiên', cpu: 'CPU', gpu: 'GPU' }, c.mode, (v) => { c.mode = v; now(); })));
  if (c.mode === 'auto') first.append(slider('Đổi sau', c.seconds, 3, 30, 1, (v) => v + ' giây', (v) => { c.seconds = v; quiet(); }));
  if (needCpu) first.append(el('p', { className: 'note', textContent: 'Chưa có nhiệt độ CPU nên vỏ mới hiện GPU được.' }), el('button', { className: 'wide', textContent: 'Bật dịch vụ phần cứng', onclick: () => $('#openSettings').click() }));
  const zones = !l.each ? zoneFields(l.all, quiet, now) : [el('div', { className: 'zones' }, ...Object.entries(ZONES).map(([k, t]) =>
    el('section', { className: 'zone' }, el('h3', { textContent: t }), ...zoneFields(l.zones[k] ??= clone(l.all), quiet, now))))];
  return [card(l.enabled,
    toggle('Đèn cả máy', l.enabled, (v) => { l.enabled = v; now(); }), el('div', { className: 'parts' }, partLine('lights'), partLine('gpu')),
    ...(l.enabled && rig?.igame_auto && !rig.igame ? [el('p', { className: 'note', textContent: 'iGame vẫn tự chạy cùng Windows, nên lần khởi động sau nó sẽ giành lại đèn card.' })] : []),
    ...(l.enabled && (rig?.igame || rig?.igame_auto) ? [el('button', { className: 'wide', textContent: rig.igame ? 'Dừng dịch vụ iGame' : 'Không cho iGame tự chạy', title: 'Dừng và không tự chạy cùng Windows nữa. Không gỡ iGame Center.', onclick: async (e) => {
      e.target.disabled = true;
      try { await call('stop_igame'); } finally { e.target.disabled = false; e.target.blur(); }
    } })] : []),
    ...(l.enabled && rig?.rule ? [el('p', { className: 'note', textContent: `Đèn đang được ${settings.auto[rig.rule + '_lights'] === 'off' ? 'tắt' : 'giảm'} ${rig.rule === 'night' ? 'vì đang là giờ ban đêm' : 'vì bạn đang rời máy'}. Đổi luật ở tab Tự động.` })] : []),
    group('Chỉnh', seg({ all: 'Đồng bộ', each: 'Từng nơi' }, l.each ? 'each' : 'all', (v) => {
      l.each = v === 'each';
      if (l.each) for (const k in ZONES) l.zones[k] ??= clone(l.all);
      now();
    })), ...zones), first];
}
/* Hiệu năng: card và quạt vỏ, chạy qua dịch vụ phần cứng */
let tune = null, tuneKey = '', custom = null, wantCustom = false;
const signed = (v) => (v > 0 ? '+' : '') + v;
const PROFILES = {
  quiet: ['Êm', (r) => ({ power: r[0], core: 0, mem: 0, fan: 0 })],
  stock: ['Cân bằng', (r) => ({ power: r[2], core: 0, mem: 0, fan: 0 })],
  fast: ['Hiệu năng', (r) => ({ power: r[1], core: 100, mem: 500, fan: 0 })],
};
const spec = (l) => l.power + ' W' + (l.core || l.mem ? `, xung ${signed(l.core)}/${signed(l.mem)}` : '');
const NOTICE = {
  reverted: 'Hết 20 giây mà chưa bấm giữ, nên card đã về mức trước.',
  crashed: 'Lần trước máy tắt ngang khi đang ép xung, nên mức đó đã bị bỏ. Hãy chọn mức nhẹ hơn.',
  lost: 'Driver card vừa đặt lại xung, thường là do ép quá sức. Card đã về mặc định.',
  error: 'Card không nhận mức này nên đã về mặc định.',
};
const FAN = { none: 'Không thấy chip quạt quen thuộc trên bo mạch.', auto: 'Bo mạch đang tự lo quạt', manual: '', busy: 'App khác đang giành quạt, nên đã trả cho bo mạch. Hãy thoát GIGABYTE Control Center rồi tắt bật lại.', stalled: 'Có quạt đứng lại, nên đã trả cho bo mạch.', notemp: 'Không đọc được nhiệt độ, nên đã trả cho bo mạch.' };
const FANS = { 1: 'Quạt vỏ 1', 2: 'Quạt vỏ 2', 3: 'Quạt vỏ 3', 5: 'Quạt vỏ 4', 0: 'Quạt CPU', 4: 'Quạt CPU phụ' };
const keyOf = (t) => JSON.stringify([t.online, t.saved, t.trying, t.gpu, t.notice, t.power_range]);
/* Đường quạt: trục ngang là nhiệt độ, chấm đen là mức đang chạy thật. */
const CURVES = { quiet: [40, 45, 65, 100], balanced: [45, 60, 80, 100], cool: [60, 75, 90, 100] };
const TEMPS = [40, 60, 75, 88], fx = (t) => 34 + (clamp(t, 30, 95) - 30) * 5.6, fy = (p) => 128 - (p - 30) * 1.6;
function plot(c) {
  const pts = [[30, c[0]], ...TEMPS.map((t, i) => [t, c[i]]), [90, 100], [95, 100]].map(([t, p]) => [fx(t).toFixed(1), fy(p).toFixed(1)]);
  const line = pts.map((p) => p.join(' ')).join('L');
  const box = el('div');
  box.innerHTML = `<svg class="plot" viewBox="0 0 404 150" role="img" aria-label="Đường quạt: ${TEMPS.map((t, i) => `${t} độ chạy ${c[i]} phần trăm`).join(', ')}">
    ${[40, 70, 100].map((p) => `<path class="grid" d="M34 ${fy(p)}H398"/><text x="28" y="${fy(p) + 4}" text-anchor="end">${p}%</text>`).join('')}
    ${TEMPS.map((t) => `<text x="${fx(t)}" y="146" text-anchor="middle">${t}°</text>`).join('')}
    <path class="fill" d="M${line}V128H34Z"/><path class="curve" d="M${line}"/>
    ${TEMPS.map((t, i) => `<circle class="pt" cx="${fx(t)}" cy="${fy(c[i])}" r="3.5"/>`).join('')}<circle id="fanDot" r="6" visibility="hidden"/></svg>`;
  return box.firstChild;
}
function tunePanel() {
  if (!tune?.online) {
    return [card(true, el('h2', { textContent: 'Chưa có dịch vụ phần cứng' }),
      el('p', { className: 'note', textContent: cpuSensor ? 'Đang chờ dịch vụ phần cứng trả lời.' : 'Chỉnh card và quạt cần dịch vụ phần cứng. Dịch vụ tự trả mọi thứ về mặc định khi app này tắt.' }),
      ...(cpuSensor ? [] : [el('button', { className: 'wide', textContent: 'Bật dịch vụ phần cứng', onclick: () => $('#openSettings').click() })]))];
  }
  const r = tune.power_range, now = tune.trying ?? tune.saved, f = settings.fans;
  const go = async (profile, level) => { custom = null; wantCustom = false; await call('try_gpu', { tune: { profile, level } }).catch(() => {}); };
  const open = wantCustom || now.profile === 'custom';
  const pressed = open ? 'custom' : now.profile;
  const row = (k, name, note, on) => el('button', { type: 'button', ariaPressed: String(k === pressed), disabled: !!tune.trying, onclick: on }, el('b', { textContent: name }), el('span', { textContent: note }));
  const gpu = tune.gpu === 'none' ? [el('p', { className: 'note', textContent: 'Không thấy card NVIDIA.' })] : [
    el('div', { className: 'choices' },
      ...Object.entries(PROFILES).map(([k, [name, level]]) => row(k, name, spec(level(r)), () => go(k, level(r)))),
      row('custom', 'Tự chỉnh', now.profile === 'custom' ? spec(now.level) : '', () => { wantCustom = true; drawInspector(); }))];
  if (tune.notice) gpu.unshift(el('p', { className: 'note bad', role: 'status', textContent: NOTICE[tune.notice] }));
  if (tune.trying) {
    gpu.push(el('div', { className: 'trial', role: 'status' },
      el('p', {}, 'Đang chạy thử. Hình có bị nháy, sọc hay treo không? Không bấm gì thì ', el('output', { id: 'trialLeft' }), ' nữa card tự về mức cũ.'),
      el('progress', { id: 'trialBar', max: 20, value: 20 }),
      el('div', { className: 'rowbtns' },
        el('button', { className: 'primary', textContent: 'Giữ mức này', onclick: () => call('settle_gpu', { keep: true }) }),
        el('button', { textContent: 'Về mức cũ', onclick: () => call('settle_gpu', { keep: false }) }))));
  } else if (open && tune.gpu !== 'none') {
    const c = custom ??= clone(now.profile === 'custom' ? now.level : (PROFILES[now.profile] ?? PROFILES.stock)[1](r));
    const set = (k) => (v) => { c[k] = v; };
    gpu.push(slider('Công suất', c.power, r[0], r[1], 5, (v) => v + ' W', set('power')),
      slider('Xung nhân', c.core, -300, 300, 5, (v) => signed(v) + ' MHz', set('core')),
      slider('Xung bộ nhớ', c.mem, -1000, 2000, 50, (v) => signed(v) + ' MHz', set('mem')),
      toggle('Quạt card tự động', c.fan === 0, (v) => { c.fan = v ? 0 : 50; drawInspector(); }));
    if (c.fan) gpu.push(slider('Quạt card', c.fan, 30, 100, 1, (v) => v + '%', set('fan')), el('p', { className: 'note', textContent: 'Card nóng từ 84°C thì quạt tự về tự động.' }));
    gpu.push(el('button', { className: 'wide', textContent: 'Áp dụng', onclick: () => go('custom', c) }));
  }
  const send = (patch, redraw = true) => saveSettings({ fans: { ...settings.fans, ...patch } }, redraw);
  const quiet = later((curve) => send({ curve }, null));
  const fans = card(f.enabled, toggle('Quạt vỏ theo nhiệt độ', f.enabled, (v) => send({ enabled: v }), tune.fan === 'none'),
    el('p', { className: 'part', id: 'fanLine', role: 'status' }), el('dl', { className: 'rpm', id: 'rpm' }),
    group('Kiểu', seg({ quiet: 'Êm', balanced: 'Vừa', cool: 'Mát', custom: 'Tự chỉnh' }, f.mode, (v) => send({ mode: v }))));
  fans.append(plot(CURVES[f.mode] ?? f.curve));
  if (f.mode === 'custom') [40, 60, 75, 88].forEach((t, i) => fans.append(slider(`Ở ${t}°C`, f.curve[i], 40, 100, 1, (v) => v + '%', (v) => { settings.fans.curve[i] = v; $('.plot')?.replaceWith(plot(settings.fans.curve)); showTune(); quiet(settings.fans.curve); })));
  fans.append(el('p', { className: 'note', textContent: 'Theo số nóng hơn giữa CPU và card. Thấp nhất 40%, từ 90°C chạy hết cỡ. Quạt CPU luôn do bo mạch tự lo.' }));
  return [card(true, el('h2', { textContent: 'Card đồ hoạ' }), ...gpu, el('p', { className: 'note', textContent: 'Mức card và quạt chỉ giữ khi NEST-Deck đang chạy.' })), fans];
}
function showTune() {
  if (!tune?.online) return;
  const left = $('#trialLeft');
  if (left) { left.textContent = (tune.trial || 20) + ' giây'; $('#trialBar').value = tune.trial || 20; }
  const p = $('#fanLine'), d = $('#rpm');
  if (!p) return;
  const s = tune.fan, line = s === 'manual' ? `App đang giữ quạt vỏ ở ${tune.percent}%` : FAN[s];
  if (p.textContent !== line) p.textContent = line;
  const dot = $('#fanDot'), heat = Math.max(stats['cpu.temp'] ?? 0, stats['gpu.temp'] ?? 0);
  if (dot) { dot.setAttribute('visibility', s === 'manual' ? 'visible' : 'hidden'); dot.setAttribute('cx', fx(heat)); dot.setAttribute('cy', fy(Math.max(tune.percent, 30))); }
  p.dataset.state = s === 'manual' ? 'ok' : s === 'auto' ? 'off' : 'error';
  d.replaceChildren(...[1, 2, 3, 5, 0, 4].filter((i) => tune.rpm[i]).flatMap((i) => [el('dt', { textContent: FANS[i] }), el('dd', { textContent: tune.rpm[i].toLocaleString('vi') + ' vòng/phút' })]));
}

let laterTimer;
const later = (fn) => (v) => { clearTimeout(laterTimer); laterTimer = setTimeout(() => fn(v), 250); };

async function chooseMedia() {
  const path = await window.__TAURI__.dialog.open({ filters: [{ name: 'Ảnh, video', extensions: ['png', 'jpg', 'jpeg', 'webp', 'bmp', 'gif', 'mp4', 'mov', 'mkv', 'webm', 'avi', 'wmv'] }] });
  if (!path) return drawInspector();
  const id = theme.id;
  toast('Đang xử lý file, video dài có thể mất vài chục giây');
  try {
    const [kind, media] = await call('import_media', { path });
    if (theme.id !== id) return toast('Đã đổi theme nên file vừa chọn không được áp dụng');
    edit(() => Object.assign(theme.background, { kind, media, zoom: 1, x: 0, y: 0 }));
    toast('Đã đặt làm nền');
  } finally { drawInspector(); }
}

/* ---------- Số liệu và ảnh trực tiếp ---------- */
const STATUS = {
  searching: () => 'Chưa thấy màn hình',
  busy: (s) => `${s.port} đang bị app khác dùng`,
  error: (s) => s.error,
  connected: (s) => `${s.port}, ${s.fps} hình/giây`,
};
const WHY = { heavy: 'vì máy đang nặng tải', away: 'vì bạn đang rời máy' };
/* ---------- Tổng quan ---------- */
let stats = {}, link = { state: 'searching' };
const past = { 'cpu.temp': [], 'gpu.temp': [] };
const has = (v) => v != null, int = (v, u = '') => (has(v) ? Math.round(v).toLocaleString('vi') + u : '');
const deg = (v) => (has(v) ? Math.round(settings.fahrenheit ? v * 1.8 + 32 : v) + '°' : '--');
const hotAt = (v) => has(v) && v >= settings.auto.alert_temp;
function leadText() {
  if (hotAt(stats['cpu.temp']) || hotAt(stats['gpu.temp'])) return `${hotAt(stats['cpu.temp']) ? 'CPU' : 'Card đồ hoạ'} đang nóng hơn mức báo ${deg(settings.auto.alert_temp)}.`;
  return has(stats['cpu.temp']) ? `CPU và card đều dưới mức báo nóng ${deg(settings.auto.alert_temp)}.` : 'Bật dịch vụ phần cứng trong Cài đặt để xem nhiệt độ CPU.';
}
function drawMeter(id, temp, load) {
  const m = $(id), v = stats[temp], h = past[temp];
  m.children[1].textContent = deg(v);
  m.classList.toggle('hot', hotAt(v));
  m.children[2].textContent = has(stats[load]) ? `Đang tải ${int(stats[load], '%')}` : '';
  // Khung cố định 30 đến 95 độ, để đường không nhảy theo từng độ.
  const d = h.map((t, i) => `${(240 - (h.length - 1 - i) * 4.07).toFixed(1)} ${(54 - ((clamp(t, 30, 95) - 30) / 65) * 50).toFixed(1)}`).join('L');
  const [area, line] = m.querySelectorAll('path');
  if (h.length > 1) { line.setAttribute('d', 'M' + d); area.setAttribute('d', `M${d}V56H${(240 - (h.length - 1) * 4.07).toFixed(1)}Z`); }
}
function drawHome() {
  if (tab !== 'home') return;
  $('#lead').textContent = leadText();
  drawMeter('#mCpu', 'cpu.temp', 'cpu.load'); drawMeter('#mGpu', 'gpu.temp', 'gpu.load');
  const rpm = (v) => (has(v) ? (v ? int(v) : 'Đang nghỉ') : '');
  const clock = (v) => (has(v) ? (v / 1000).toLocaleString('vi', { maximumFractionDigits: 1, minimumFractionDigits: 1 }) + ' GHz' : '');
  const S = stats, rows = [
    ['CPU', clock(S['cpu.clock']), deg(S['cpu.temp']), int(S['cpu.load'], '%'), int(S['cpu.power'], ' W'), rpm(S['cpu.fan']), hotAt(S['cpu.temp'])],
    ['Card đồ hoạ', has(S['gpu.vram']) ? `Bộ nhớ dùng ${int(S['gpu.vram'], '%')}` : '', deg(S['gpu.temp']), int(S['gpu.load'], '%'), int(S['gpu.power'], ' W'), rpm(S['gpu.fan']), hotAt(S['gpu.temp'])],
    ['RAM', has(S['ram.used']) ? `Đang dùng ${S['ram.used'].toLocaleString('vi', { maximumFractionDigits: 1 })} GB` : '', '', int(S['ram.load'], '%'), '', ''],
  ];
  $('#hw').replaceChildren(...rows.map(([n, note, t, l, p, f, hot]) => el('tr', {}, el('td', {}, el('b', { textContent: n }), el('small', { textContent: note })),
    el('td', { textContent: t, className: hot ? 'hot' : '' }), el('td', { textContent: l }), el('td', { textContent: p }), el('td', {}, f, ...(/\d/.test(f) ? [el('small', { textContent: 'vòng/phút' })] : [])))));
}
/* Cột phải: các mức đang đặt, bấm vào để tới trang chỉnh. */
let nowKey = '';
function drawNow() {
  const g = tune?.trying ?? tune?.saved, f = settings.fans, l = settings.lights, a = settings.auto;
  const zone = l.each ? l.zones.gpu ?? l.all : l.all;
  const list = [
    ['tune', 'Card đồ hoạ', !tune?.online ? 'Chưa bật dịch vụ' : `${PROFILES[g.profile]?.[0] ?? 'Tự chỉnh'}, ${(g.profile === 'stock' ? tune.power_range[2] : g.level.power)} W`],
    ['tune', 'Quạt vỏ', tune?.fan === 'manual' ? `Theo nhiệt độ, ${tune.percent}%` : 'Bo mạch tự lo'],
    ['rig', 'Đèn cả máy', !l.enabled ? 'Đang tắt điều khiển' : l.each ? 'Chỉnh từng nơi' : MODES[zone.mode], l.enabled && ['solid', 'breathe'].includes(zone.mode) ? zone.color : ''],
    ['auto', 'Tự đổi theme', a.enabled ? 'Đang bật' : 'Đang tắt'],
  ];
  const k = JSON.stringify(list);
  if (k === nowKey) return;
  nowKey = k;
  $('#now').replaceChildren(el('h2', { textContent: 'Đang đặt' }), ...list.map(([t, name, value, color]) => {
    const b = el('button', { onclick: () => { setTab(t); drawInspector(); } }, el('span', { textContent: name }), el('b', { textContent: value }));
    if (color) b.append(el('i', { style: 'background:' + color }));
    return b;
  }));
}
function drawHero() {
  const other = showing.scene !== 'normal', t = other ? themes.find((x) => x.id === showing.theme_id) : theme;
  $('#heroName').textContent = t?.name ?? '';
  $('#heroWhy').textContent = link.state !== 'connected' ? 'Màn hình chưa kết nối' : other ? `Đang hiện ${WHY[showing.scene]}` : 'Đang hiện trên màn hình';
}
function drawShowing(next) {
  const other = next.scene !== 'normal';
  if (next.theme_id !== showing.theme_id || next.scene !== showing.scene) {
    showing = next;
    for (const b of document.querySelectorAll('.theme')) b.classList.toggle('live', other && b.dataset.theme === next.theme_id);
  }
  $('#overlay').classList.toggle('off', other);
  $('#why').hidden = !other;
  drawHero();
  if (other) $('#why').textContent = `Đang hiện "${themes.find((t) => t.id === next.theme_id)?.name ?? ''}" ${WHY[next.scene]}. Bấm vào app để chỉnh tiếp.`;
}
let lastState = '';
async function pollLive() {
  try {
    const l = await invoke('live'), s = l.status;
    $('#status').dataset.state = s.state;
    $('#status span').textContent = STATUS[s.state](s);
    link = s; stats = l.stats;
    for (const k in past) if (has(stats[k])) { past[k].push(stats[k]); if (past[k].length > 60) past[k].shift(); }
    $('#status').title = s.state === 'busy' ? 'Thoát app Jungle Leopard cũ (chuột phải biểu tượng ở khay hệ thống). App này sẽ tự kết nối.' : [s.model, s.version && 'firmware ' + s.version].filter(Boolean).join(', ');
    if (s.state === 'busy' && lastState !== 'busy') toast('Hãy thoát app Jungle Leopard cũ, màn hình sẽ tự kết nối');
    lastState = s.state;
    drawShowing(l.showing);
    if ((rig?.rule !== l.rig.rule || rig.gpu.state !== l.rig.gpu.state || rig.igame_auto !== l.rig.igame_auto) && tab === 'rig' && !$('#panel').contains(document.activeElement)) { rig = l.rig; drawInspector(); }
    tune = l.tune;
    if (tune.online && !cpuSensor) { cpuSensor = true; sensorError = ''; drawSettings(); }
    if (tab === 'tune') {
      const k = keyOf(tune);
      if (k !== tuneKey && document.activeElement?.type !== 'range') { tuneKey = k; drawInspector(); } else showTune();
    }
    drawHome();
    if (tab === 'home') drawNow();
    rig = l.rig;
    for (const k in PART) { const p = $('#part-' + k); if (p) showPart(p, k); }
  } catch {}
  setTimeout(pollLive, 1000);
}
const ctx = $('#canvas').getContext('2d');
let seen = 0;
async function pollFrame() {
  let wait = 40;
  try {
    if (document.hidden) wait = 500;
    else {
      const buf = await invoke('preview', { seen });
      seen = Number(new DataView(buf).getBigUint64(0, true));
      if (buf.byteLength > 8) {
        const bmp = await createImageBitmap(new Blob([new Uint8Array(buf, 8)], { type: 'image/jpeg' }));
        if (ctx.canvas.width !== bmp.width || ctx.canvas.height !== bmp.height) Object.assign(ctx.canvas, { width: bmp.width, height: bmp.height });
        ctx.drawImage(bmp, 0, 0);
        bmp.close();
      }
    }
  } catch { wait = 500; }
  setTimeout(pollFrame, wait);
}

/* ---------- Cài đặt ---------- */
async function saveSettings(patch, panel = false) {
  try { settings = await call('set_settings', { settings: { ...settings, ...patch } }); } finally { if (panel) drawInspector(); else if (panel !== null) drawSettings(); }
}
const opt = (title, note, node) => el('label', { className: 'opt' }, el('span', { textContent: title }), el('small', { textContent: note }), node);
const check = (checked, on, disabled = false) => el('input', { type: 'checkbox', checked, disabled, onchange: (e) => on(e.target.checked) });
const LOOKS = { light: 'Sáng', dark: 'Tối', auto: 'Theo Windows' };
const night = matchMedia('(prefers-color-scheme: dark)');
function setLook(v) {
  if (v) localStorage.setItem('look', v);
  const look = localStorage.getItem('look') ?? 'light';
  document.documentElement.dataset.look = look === 'auto' ? (night.matches ? 'dark' : 'light') : look;
}
night.addEventListener('change', () => setLook());
setLook();
let sensorError = '';
function drawSettings() {
  $('#settingsBody').replaceChildren(
    ...(sensorError ? [el('p', { className: 'note bad', role: 'alert', textContent: sensorError + ' Hãy bật lại và bấm Yes ở hộp của Windows; hộp đó có khi nằm dưới thanh taskbar.' })] : []),
    opt('Dịch vụ phần cứng', 'Đọc nhiệt độ CPU, chỉnh card và quạt vỏ. Khi app tắt, dịch vụ trả card và quạt về mặc định. Windows hỏi quyền quản trị một lần khi bật, một lần khi tắt.', check(cpuSensor, async (on) => {
      for (const i of document.querySelectorAll('#settingsBody input')) i.disabled = true;
      sensorError = '';
      try { cpuSensor = await call('set_cpu_sensor', { on }); } catch (e) { sensorError = String(e); } finally { drawSettings(); if (tab === 'rig' || tab === 'tune') drawInspector(); }
    })),
    opt('Mở cùng Windows', 'Chạy ẩn ở khay hệ thống.', check(autostart, async (on) => { try { autostart = await call('set_autostart', { on }); } finally { drawSettings(); } })),
    opt('Giao diện', 'Màu của cửa sổ này.', seg(LOOKS, localStorage.getItem('look') ?? 'light', setLook)),
    opt('Độ F', 'Đổi nhiệt độ sang Fahrenheit.', check(settings.fahrenheit, (v) => saveSettings({ fahrenheit: v }))),
    opt('Xoay hình', 'Dùng khi màn hình lắp ngược hoặc lắp dọc.', seg({ 0: '0°', 90: '90°', 180: '180°', 270: '270°' }, settings.rotate, (v) => saveSettings({ rotate: +v }))),
  );
}

/* ---------- Khởi động ---------- */
const win = window.__TAURI__.window.getCurrentWindow();
$('#min').onclick = () => win.minimize();
$('#close').onclick = async () => { await flush().catch(() => {}); win.close(); };
$('#undo').onclick = doUndo;
$('#newTheme').onclick = async () => { await add(blank()); setTab('theme'); drawInspector(); };
$('#openSettings').onclick = () => { drawSettings(); $('#settings').showModal(); };
$('#brightness').oninput = (e) => { fill(e.target); $('#brightnessOut').textContent = e.target.value + '%'; };
$('#brightness').onchange = (e) => saveSettings({ brightness: +e.target.value }, null);
const goTo = (t) => { setTab(t); selected = null; nowKey = ''; drawBoxes(); drawInspector(); drawHome(); };
for (const b of document.querySelectorAll('nav [data-tab]')) b.onclick = () => goTo(b.dataset.tab);
$('#heroEdit').onclick = () => goTo('theme');
function addWidget(kind, extra = {}) {
  setTab('theme');
  const w = { ...BASE, ...FRESH[kind], ...extra, kind, id: newId() };
  w.x = Math.round((320 - w.w) / 2); w.y = Math.round((240 - w.h) / 2);
  edit(() => { theme.widgets.push(w); selected = w.id; }, true);
}
$('.tools').addEventListener('click', (e) => {
  const kind = e.target.closest('[data-add]')?.dataset.add;
  if (kind) addWidget(kind);
});
$('#legacy').onclick = async (e) => {
  e.target.disabled = true;
  toast('Đang chuyển video từ app cũ, có thể mất vài chục giây');
  try {
    const added = await call('import_legacy');
    themes.push(...added);
    drawLibrary();
    added.forEach(drawThumb);
    e.target.hidden = true;
    toast(added.length ? `Đã thêm ${added.length} theme` : 'Theme cũ đã có sẵn trong thư viện');
  } finally { e.target.disabled = false; }
};

const b = await call('boot');
({ settings, themes, theme, autostart } = b);
cpuSensor = b.cpu_sensor;
$('#legacy').hidden = !b.legacy_found || themes.some((t) => t.id.startsWith('cu-'));
$('#brightness').value = settings.brightness;
fill($('#brightness'));
$('#brightnessOut').textContent = settings.brightness + '%';
setTab('home');
drawLibrary(); drawBoxes(); drawInspector(); drawHero();
themes.forEach(drawThumb);
document.querySelector('.theme[aria-pressed=true]')?.scrollIntoView({ block: 'nearest' });
pollLive(); pollFrame();
