// Velox page comments. Runs in the "Velox Comments" content world: the page's own scripts
// can't call this code or post to its message handler. UI lives in a closed shadow root.
(() => {
  if (window.veloxComments || window.top !== window) return;
  const send = (m) => { try { window.webkit.messageHandlers.veloxComments.postMessage(JSON.stringify(m)); } catch (e) {} };
  let S = { mode: false, comments: [], batches: {}, t3: true, dark: false, accent: '#0066FF' };
  let host = null, root = null, layer = null, tray = null, hover = null, card = null, composer = null;
  let raf = 0, href = location.href;

  const STATUS = {
    draft: ['Draft', ''], sending: ['Waiting for Send in T3', 'sending'], working: ['T3 is working', 'working'],
    'needs-you': ['T3 needs you', 'needs'], done: ['Done — check it', 'done'], failed: ['T3 hit a problem', 'failed'],
  };
  const statusOf = (c) => (c.batch && S.batches[c.batch]) ? S.batches[c.batch].status : 'draft';

  const el = (tag, props, ...kids) => {
    const n = document.createElement(tag);
    for (const k in props || {}) {
      if (k === 'class') n.className = props[k];
      else if (k.startsWith('on')) n.addEventListener(k.slice(2), props[k]);
      else if (k === 'text') n.textContent = props[k];
      else n.setAttribute(k, props[k]);
    }
    for (const c of kids.flat()) if (c != null && c !== false) n.append(c.nodeType ? c : String(c));
    return n;
  };

  const STYLE = `
    :host { all: initial; }
    * { box-sizing: border-box; font: 13px/1.45 -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif; letter-spacing: -.003em; }
    .layer { position: absolute; left: 0; top: 0; width: 0; height: 0; }
    .pin { position: absolute; width: 26px; height: 26px; margin: -13px 0 0 -13px; border-radius: 13px 13px 13px 3px; display: flex; align-items: center; justify-content: center;
      background: var(--accent); color: #fff; font-weight: 700; font-size: 12px; cursor: pointer; pointer-events: auto; box-shadow: 0 2px 8px rgba(0,0,0,.25), 0 0 0 2px #fff; transition: transform .12s; }
    .pin:hover { transform: scale(1.12); }
    .pin.sending { background: #64748B; } .pin.working { background: #2563EB; animation: pulse 1.4s infinite; }
    .pin.needs { background: #EA580C; } .pin.done { background: #059669; } .pin.failed { background: #DC2626; }
    @keyframes pulse { 50% { box-shadow: 0 2px 8px rgba(0,0,0,.25), 0 0 0 2px #fff, 0 0 0 7px rgba(37,99,235,.25); } }
    .hover { position: fixed; pointer-events: none; border: 2px solid var(--accent); border-radius: 4px; background: color-mix(in srgb, var(--accent) 10%, transparent); transition: all .06s; }
    .hover b { position: absolute; left: -2px; top: -22px; padding: 1px 6px; border-radius: 5px; background: var(--accent); color: #fff; font-size: 11px; font-weight: 600; white-space: nowrap; max-width: 320px; overflow: hidden; text-overflow: ellipsis; }
    .card { position: absolute; width: 300px; padding: 12px; border-radius: 14px; background: var(--bg); color: var(--fg); pointer-events: auto;
      box-shadow: 0 12px 40px rgba(0,0,0,.22), 0 0 0 1px var(--line); }
    .card .on { color: var(--fg3); font-size: 11.5px; margin-bottom: 6px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .card .txt { white-space: pre-wrap; word-wrap: break-word; }
    .card .st { display: inline-flex; margin-top: 10px; padding: 2px 8px; border-radius: 9px; font-size: 11.5px; font-weight: 600; background: var(--muted); color: var(--fg2); }
    .card .st.working { color: #2563EB; } .card .st.needs { color: #EA580C; } .card .st.done { color: #059669; } .card .st.failed { color: #DC2626; }
    .card .rep { margin-top: 8px; padding: 8px 10px; border-radius: 9px; background: var(--muted); color: var(--fg2); font-size: 12.5px; max-height: 160px; overflow: auto; white-space: pre-wrap; }
    textarea { width: 100%; min-height: 64px; resize: none; border: 0; outline: none; border-radius: 9px; padding: 8px 10px; background: var(--muted); color: var(--fg); }
    textarea:focus { box-shadow: 0 0 0 2px color-mix(in srgb, var(--accent) 35%, transparent); }
    .row { display: flex; gap: 6px; justify-content: flex-end; margin-top: 10px; align-items: center; }
    .row .grow { flex: 1; color: var(--fg3); font-size: 11.5px; }
    button { all: unset; cursor: pointer; height: 28px; padding: 0 12px; border-radius: 8px; font-weight: 600; font-size: 12.5px; background: var(--muted); color: var(--fg); display: inline-flex; align-items: center; gap: 6px; white-space: nowrap; }
    button:hover { filter: brightness(.95); }
    button.primary { background: var(--accent); color: #fff; }
    button[disabled] { opacity: .45; pointer-events: none; }
    .tray { position: fixed; left: 50%; bottom: 18px; transform: translateX(-50%); display: flex; align-items: center; gap: 10px; padding: 6px 6px 6px 14px; border-radius: 14px;
      background: var(--bg); color: var(--fg); pointer-events: auto; box-shadow: 0 10px 34px rgba(0,0,0,.22), 0 0 0 1px var(--line); max-width: calc(100vw - 40px); }
    .tray .msg { color: var(--fg2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .tray .msg b { color: var(--fg); }
    .dot { width: 8px; height: 8px; border-radius: 4px; background: var(--accent); flex: none; }
    .dot.working { background: #2563EB; animation: blink 1.2s infinite; } .dot.needs { background: #EA580C; } .dot.done { background: #059669; } .dot.failed { background: #DC2626; } .dot.sending { background: #64748B; }
    @keyframes blink { 50% { opacity: .35; } }
  `;

  function ensure() {
    if (host && host.isConnected) return;
    hover = null; card = null; composer = null; tray = null;
    host = document.createElement('velox-comments');
    host.style.cssText = 'all:initial;position:absolute;left:0;top:0;width:0;height:0;z-index:2147483647;pointer-events:none;';
    root = host.attachShadow({ mode: 'closed' });
    root.append(el('style', { text: STYLE }));
    layer = el('div', { class: 'layer' });
    root.append(layer);
    (document.documentElement || document.body).append(host);
  }

  function theme() {
    const d = S.dark;
    host.style.setProperty('--accent', S.accent || '#0066FF');
    host.style.setProperty('--bg', d ? '#1C1C1E' : '#FFFFFF');
    host.style.setProperty('--fg', d ? '#F5F5F7' : '#111114');
    host.style.setProperty('--fg2', d ? '#C7C7CC' : '#3A3A40');
    host.style.setProperty('--fg3', d ? '#8E8E93' : '#7A7A82');
    host.style.setProperty('--muted', d ? '#2C2C2E' : '#F1F1F4');
    host.style.setProperty('--line', d ? 'rgba(255,255,255,.08)' : 'rgba(0,0,0,.06)');
  }

  // ---- describing an element --------------------------------------------------------
  const esc = (s) => (window.CSS && window.CSS.escape) ? window.CSS.escape(s) : s.replace(/[^a-zA-Z0-9_-]/g, '\\$&');
  function selectorFor(node) {
    if (!(node instanceof Element)) return '';
    const parts = [];
    for (let n = node; n && n.nodeType === 1 && n !== document.documentElement; n = n.parentElement) {
      const test = n.getAttribute('data-testid') || n.getAttribute('data-test');
      if (test) { parts.unshift(`[data-testid="${test.replace(/"/g, '\\"')}"]`); if (n.getAttribute('data-testid')) break; }
      if (n.id && !/\d{3,}|^[a-f0-9-]{8,}$|^:r/.test(n.id) && document.querySelectorAll('#' + esc(n.id)).length === 1) { parts.unshift('#' + esc(n.id)); break; }
      let part = n.localName;
      const p = n.parentElement;
      if (p) {
        const same = Array.from(p.children).filter((c) => c.localName === n.localName);
        if (same.length > 1) part += `:nth-of-type(${same.indexOf(n) + 1})`;
      }
      parts.unshift(part);
      if (parts.length > 12) break;
    }
    return parts.join(' > ').slice(0, 500);
  }
  function labelFor(node) {
    const tag = node.localName;
    const text = (node.getAttribute('aria-label') || node.getAttribute('alt') || node.getAttribute('placeholder') || node.innerText || '')
      .replace(/\s+/g, ' ').trim().slice(0, 60);
    return text ? `${tag} “${text}”` : tag;
  }
  function find(sel) {
    if (!sel) return null;
    try { return document.querySelector(sel); } catch (e) { return null; }
  }

  // ---- pins ---------------------------------------------------------------------------
  function place() {
    raf = 0;
    if (!layer) return;
    if (!host) return;
    for (const pin of layer.querySelectorAll('.pin')) {
      const c = S.comments.find((x) => String(x.id) === pin.dataset.id);
      const node = c && find(c.selector);
      const r = node && node.getBoundingClientRect();
      if (!r || (r.width === 0 && r.height === 0)) { pin.style.display = 'none'; continue; }
      pin.style.display = '';
      pin.style.left = (r.right + scrollX - 4) + 'px';
      pin.style.top = (r.top + scrollY + 4) + 'px';
    }
  }
  const schedule = () => { if (!raf) raf = requestAnimationFrame(place); };

  function closeCard() { if (card) { card.remove(); card = null; } }
  function closeComposer() { if (composer) { composer.remove(); composer = null; } }

  function cardAt(x, y, node) {
    closeCard();
    card = node;
    const w = 300;
    const left = Math.max(scrollX + 10, Math.min(x, scrollX + innerWidth - w - 14));
    card.style.left = left + 'px';
    card.style.top = (y + 16) + 'px';
    layer.append(card);
  }

  function showComment(c, pin) {
    const status = statusOf(c);
    const [label, cls] = STATUS[status] || STATUS.draft;
    const b = c.batch && S.batches[c.batch];
    const body = el('div', { class: 'card' },
      el('div', { class: 'on', text: c.label || c.selector }),
      el('div', { class: 'txt', text: c.text }),
      status !== 'draft' ? el('div', { class: 'st ' + cls, text: label }) : null,
      b && b.report ? el('div', { class: 'rep', text: b.report }) : null);
    const row = el('div', { class: 'row' });
    if (status === 'draft') {
      row.append(el('button', { onclick: () => { closeCard(); send({ kind: 'remove', id: c.id }); } }, 'Delete'),
        el('button', { onclick: () => { closeCard(); compose(null, c); } }, 'Edit'));
    } else {
      if (b && b.thread) row.append(el('button', { onclick: () => send({ kind: 'open-thread', batch: c.batch }) }, 'Open in T3'));
      if (status === 'done' || status === 'failed') {
        row.append(el('button', { onclick: () => { closeCard(); send({ kind: 'reopen', batch: c.batch }); } }, 'Not yet'),
          el('button', { class: 'primary', onclick: () => { closeCard(); send({ kind: 'accept', batch: c.batch }); } }, 'Looks good'));
      }
    }
    if (row.childNodes.length) body.append(row);
    const r = pin.getBoundingClientRect();
    cardAt(r.left + scrollX - 140, r.top + scrollY, body);
  }

  // ---- writing a comment --------------------------------------------------------------
  function compose(target, existing) {
    closeCard(); closeComposer();
    const node = existing ? find(existing.selector) : target;
    const r = node ? node.getBoundingClientRect() : { left: innerWidth / 2 - 150, bottom: innerHeight / 3 };
    const area = el('textarea', { placeholder: 'What should change here?' });
    area.value = existing ? existing.text : '';
    const ok = el('button', { class: 'primary' }, existing ? 'Save' : 'Comment');
    const submit = () => {
      const text = area.value.trim();
      if (!text) return;
      if (existing) send({ kind: 'edit', id: existing.id, text });
      else send({ kind: 'add', selector: selectorFor(target), label: labelFor(target), text });
      closeComposer();
    };
    const sync = () => { ok.disabled = !area.value.trim(); };
    area.addEventListener('input', sync); sync();
    area.addEventListener('keydown', (e) => {
      e.stopPropagation();
      if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); submit(); }
      if (e.key === 'Escape') { e.preventDefault(); closeComposer(); }
    });
    for (const t of ['keyup', 'keypress', 'input']) area.addEventListener(t, (e) => e.stopPropagation());
    ok.addEventListener('click', submit);
    composer = el('div', { class: 'card' },
      el('div', { class: 'on', text: existing ? existing.label : labelFor(target) }), area,
      el('div', { class: 'row' }, el('span', { class: 'grow', text: '↩ to save · ⇧↩ new line' }), el('button', { onclick: closeComposer }, 'Cancel'), ok));
    const w = 300;
    composer.style.left = Math.max(scrollX + 10, Math.min(r.left + scrollX, scrollX + innerWidth - w - 14)) + 'px';
    composer.style.top = (Math.min(r.bottom, innerHeight - 200) + scrollY + 6) + 'px';
    layer.append(composer);
    area.focus();
  }

  // ---- comment mode (click anything) --------------------------------------------------
  const ours = (e) => !!host && e.composedPath().includes(host);
  function onMove(e) {
    if (!S.mode || ours(e) || composer) { if (hover) hover.style.display = 'none'; return; }
    const t = e.target instanceof Element ? e.target : null;
    if (!t || t === document.documentElement || t === document.body) { if (hover) hover.style.display = 'none'; return; }
    if (!root) return;
    if (!hover) { hover = el('div', { class: 'hover' }, el('b')); root.append(hover); }
    const r = t.getBoundingClientRect();
    Object.assign(hover.style, { display: '', left: r.left - 2 + 'px', top: r.top - 2 + 'px', width: r.width + 4 + 'px', height: r.height + 4 + 'px' });
    hover.firstChild.textContent = labelFor(t);
  }
  function swallow(e) {
    if (!S.mode || ours(e) || !e.isTrusted) return;
    e.preventDefault(); e.stopPropagation(); e.stopImmediatePropagation();
  }
  function onClick(e) {
    if (!S.mode || ours(e) || !e.isTrusted) return;
    swallow(e);
    if (composer) { closeComposer(); return; }
    const t = e.target instanceof Element ? e.target : null;
    if (t && t !== document.documentElement) compose(t, null);
  }
  function onKey(e) {
    if (!e.isTrusted) return;
    if (e.key === 'Escape' && S.mode && !composer) { e.preventDefault(); send({ kind: 'mode', on: false }); }
  }
  for (const t of ['pointerdown', 'mousedown', 'mouseup', 'pointerup', 'auxclick', 'dblclick', 'submit']) window.addEventListener(t, swallow, true);
  window.addEventListener('click', onClick, true);
  window.addEventListener('mousemove', onMove, true);
  window.addEventListener('keydown', onKey, true);
  window.addEventListener('scroll', schedule, true);
  window.addEventListener('resize', schedule);
  document.addEventListener('click', (e) => { if (card && !ours(e)) closeCard(); }, true);
  // Only watch layout while pins are shown
  const mo = new MutationObserver(schedule);
  const observe = (on) => { mo.disconnect(); if (on) mo.observe(document.documentElement, { childList: true, subtree: true, attributes: true }); };
  setInterval(() => { if (location.href !== href) { href = location.href; send({ kind: 'ready' }); } }, 800);

  // ---- the tray -----------------------------------------------------------------------
  function renderTray() {
    if (tray) { tray.remove(); tray = null; }
    const drafts = S.comments.filter((c) => !c.batch);
    const live = Object.values(S.batches).filter((b) => S.comments.some((c) => c.batch === b.id));
    if (!S.mode && !drafts.length && !live.length) return;
    const parts = [];
    const sendBtn = el('button', { class: 'primary', title: S.t3 ? 'Opens a T3 draft with every comment on this page' : 'Connect T3 in the workspace home first',
      onclick: () => send({ kind: 'send' }) }, `Send ${drafts.length || ''} to T3`.replace('  ', ' '));
    sendBtn.disabled = !drafts.length;
    if (live.length) {
      const b = live[live.length - 1];
      const [label, cls] = STATUS[b.status] || STATUS.sending;
      parts.push(el('span', { class: 'dot ' + cls }), el('span', { class: 'msg' }, el('b', { text: label })));
      if (b.thread) parts.push(el('button', { onclick: () => send({ kind: 'open-thread', batch: b.id }) }, 'Open in T3'));
      if (b.status === 'done' || b.status === 'failed') {
        parts.push(el('button', { onclick: () => send({ kind: 'reopen', batch: b.id }) }, 'Not yet'),
          el('button', { class: 'primary', onclick: () => send({ kind: 'accept', batch: b.id }) }, 'Looks good'));
      }
    }
    if (S.mode) {
      parts.push(el('span', { class: 'dot' }), el('span', { class: 'msg' }, el('b', { text: 'Click anything to comment' }),
        drafts.length ? ` · ${drafts.length} draft${drafts.length === 1 ? '' : 's'}` : ' · Esc to stop'));
      parts.push(sendBtn, el('button', { onclick: () => send({ kind: 'mode', on: false }) }, 'Done'));
    } else if (drafts.length) {
      parts.push(el('span', { class: 'dot' }), el('span', { class: 'msg' }, el('b', { text: `${drafts.length} comment${drafts.length === 1 ? '' : 's'}` }), ' on this page'));
      parts.push(el('button', { onclick: () => send({ kind: 'mode', on: true }) }, 'Add'), sendBtn);
    }
    tray = el('div', { class: 'tray' }, parts);
    root.append(tray);
  }

  function render(state) {
    S = Object.assign(S, state || {});
    // Nothing to show: leave the page's DOM untouched (sites can't tell Velox is here)
    if (!S.mode && !S.comments.length) {
      document.documentElement.style.cursor = '';
      observe(false);
      if (host) { host.remove(); host = null; hover = null; card = null; composer = null; tray = null; }
      return;
    }
    ensure(); theme();
    for (const p of layer.querySelectorAll('.pin')) p.remove();
    S.comments.forEach((c, i) => {
      const status = statusOf(c);
      const pin = el('div', { class: 'pin ' + ((STATUS[status] || STATUS.draft)[1]), title: c.text, 'data-id': String(c.id) }, String(i + 1));
      pin.addEventListener('click', (e) => { e.stopPropagation(); showComment(c, pin); });
      layer.append(pin);
    });
    if (!S.mode) { closeComposer(); if (hover) hover.style.display = 'none'; }
    document.documentElement.style.cursor = S.mode ? 'crosshair' : '';
    observe(S.comments.length > 0);
    renderTray();
    place();
  }

  window.veloxComments = { render };
  send({ kind: 'ready' });
})();
