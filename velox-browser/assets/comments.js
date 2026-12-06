// Velox page comments. Runs in the "Velox Comments" content world: the page's own scripts
// can't call this code or post to its message handler. UI lives in a closed shadow root.
(() => {
  if (window.veloxComments || window.top !== window) return;
  const send = (m) => { try { window.webkit.messageHandlers.veloxComments.postMessage(JSON.stringify(m)); } catch (e) {} };
  let S = { mode: false, comments: [], batches: {}, t3: true, dark: false, accent: '#0066FF' };
  let host = null, root = null, layer = null, tray = null, hover = null, card = null, composer = null;
  let raf = 0, href = location.href;

  // [label, pin class, pin glyph (null = its number)]
  const STATUS = {
    draft: ['Draft', '', null], sending: ['Waiting for Send in T3', 'sent', null], working: ['T3 is working…', 'sent busy', null],
    'needs-you': ['T3 needs your answer', 'you', '?'], done: ['Done', 'sent', '✓'], failed: ['T3 hit a problem', 'sent', '!'],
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
    * { box-sizing: border-box; font: 13px/1.45 -apple-system, BlinkMacSystemFont, system-ui, sans-serif; -webkit-font-smoothing: antialiased; }
    .layer { position: absolute; left: 0; top: 0; width: 0; height: 0; }
    .pin { position: absolute; width: 20px; height: 20px; margin: -10px 0 0 -10px; border-radius: 10px; display: flex; align-items: center; justify-content: center;
      background: var(--accent); color: #fff; font-size: 11px; font-weight: 600; cursor: pointer; pointer-events: auto;
      box-shadow: 0 0 0 1.5px var(--bg), 0 1px 4px rgba(0,0,0,.18); transition: transform .12s ease-out; }
    .pin:hover { transform: scale(1.1); }
    .pin.sent { background: var(--fg); color: var(--bg); }
    .pin.busy { animation: breathe 1.6s ease-in-out infinite; }
    .pin.you { background: var(--bg); color: var(--accent); box-shadow: 0 0 0 1.5px var(--accent), 0 1px 4px rgba(0,0,0,.18); }
    @keyframes breathe { 50% { opacity: .45; } }
    .hover { position: fixed; pointer-events: none; outline: 1.5px solid var(--accent); outline-offset: 1px; border-radius: 3px; }
    .card { position: absolute; width: 264px; padding: 12px 12px 8px; border-radius: 10px; background: var(--bg); color: var(--fg); pointer-events: auto;
      box-shadow: 0 0 0 1px var(--line), 0 8px 28px rgba(0,0,0,.14); }
    .card .txt { white-space: pre-wrap; word-wrap: break-word; }
    .card .meta { color: var(--fg3); font-size: 12px; margin-top: 4px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .card .rep { margin-top: 8px; color: var(--fg2); font-size: 12.5px; max-height: 140px; overflow: auto; white-space: pre-wrap; }
    textarea { display: block; width: 100%; min-height: 54px; resize: none; border: 0; outline: none; padding: 0; background: transparent; color: var(--fg); }
    textarea::placeholder { color: var(--fg3); }
    .row { display: flex; gap: 2px; justify-content: flex-end; margin: 6px -6px 0 0; align-items: center; }
    .row .grow { flex: 1; color: var(--fg3); font-size: 12px; }
    button { all: unset; cursor: pointer; height: 26px; padding: 0 8px; border-radius: 6px; font-size: 12.5px; font-weight: 500; color: var(--fg2); display: inline-flex; align-items: center; white-space: nowrap; }
    button:hover { background: var(--muted); color: var(--fg); }
    button.primary { color: var(--accent); font-weight: 600; }
    button[disabled] { opacity: .4; pointer-events: none; }
    .tray { position: fixed; left: 50%; bottom: 16px; transform: translateX(-50%); display: flex; align-items: center; gap: 4px; height: 36px; padding: 0 6px 0 14px; border-radius: 18px;
      background: var(--bg); color: var(--fg2); pointer-events: auto; box-shadow: 0 0 0 1px var(--line), 0 6px 24px rgba(0,0,0,.12); max-width: calc(100vw - 32px); }
    .tray .msg { font-size: 12.5px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; margin-right: 6px; }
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
    host.style.setProperty('--bg', d ? '#1F1F23' : '#FFFFFF');
    host.style.setProperty('--fg', d ? '#F4F4F6' : '#111113');
    host.style.setProperty('--fg2', d ? '#A1A1AA' : '#63636B');
    host.style.setProperty('--fg3', d ? '#71717A' : '#8E8E96');
    host.style.setProperty('--muted', d ? 'rgba(255,255,255,.06)' : 'rgba(0,0,0,.05)');
    host.style.setProperty('--line', d ? 'rgba(255,255,255,.09)' : 'rgba(0,0,0,.07)');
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
    const w = 264;
    const left = Math.max(scrollX + 10, Math.min(x, scrollX + innerWidth - w - 14));
    card.style.left = left + 'px';
    card.style.top = (y + 16) + 'px';
    layer.append(card);
  }

  function showComment(c, pin) {
    const status = statusOf(c);
    const b = c.batch && S.batches[c.batch];
    const body = el('div', { class: 'card' },
      el('div', { class: 'txt', text: c.text }),
      el('div', { class: 'meta', text: status === 'draft' ? (c.label || c.selector) : STATUS[status][0] }),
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
    cardAt(r.left + scrollX - 120, r.top + scrollY, body);
  }

  // ---- writing a comment --------------------------------------------------------------
  function compose(target, existing) {
    closeCard(); closeComposer();
    const node = existing ? find(existing.selector) : target;
    const r = node ? node.getBoundingClientRect() : { left: innerWidth / 2 - 150, bottom: innerHeight / 3 };
    const area = el('textarea', { placeholder: 'What should change?' });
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
    composer = el('div', { class: 'card' }, area,
      el('div', { class: 'row' }, el('span', { class: 'grow', text: existing ? existing.label : labelFor(target) }), ok));
    const w = 264;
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
    if (!hover) { hover = el('div', { class: 'hover' }); root.append(hover); }
    const r = t.getBoundingClientRect();
    Object.assign(hover.style, { display: '', left: r.left + 'px', top: r.top + 'px', width: r.width + 'px', height: r.height + 'px' });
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
  // One line, at most two actions
  function renderTray() {
    if (tray) { tray.remove(); tray = null; }
    const drafts = S.comments.filter((c) => !c.batch).length;
    const live = Object.values(S.batches).filter((b) => S.comments.some((c) => c.batch === b.id));
    const b = live[live.length - 1];
    const plural = (n) => `${n} comment${n === 1 ? '' : 's'}`;
    const sendBtn = () => el('button', { class: 'primary', onclick: () => send({ kind: 'send' }) }, 'Send to T3');
    let msg = '', acts = [];
    if (S.mode) {
      msg = drafts ? `${plural(drafts)} · click to add more` : 'Click anything to comment · Esc to stop';
      acts = drafts ? [el('button', { onclick: () => send({ kind: 'mode', on: false }) }, 'Done'), sendBtn()] : [];
    } else if (drafts) {
      msg = plural(drafts);
      acts = [el('button', { onclick: () => send({ kind: 'mode', on: true }) }, 'Add'), sendBtn()];
    } else if (b) {
      msg = STATUS[b.status] ? STATUS[b.status][0] : '';
      if (b.status === 'done' || b.status === 'failed') {
        acts = [el('button', { onclick: () => send({ kind: 'reopen', batch: b.id }) }, 'Not yet'),
          el('button', { class: 'primary', onclick: () => send({ kind: 'accept', batch: b.id }) }, 'Looks good')];
      } else if (b.thread) {
        acts = [el('button', { class: b.status === 'needs-you' ? 'primary' : '', onclick: () => send({ kind: 'open-thread', batch: b.id }) }, 'Open in T3')];
      }
    } else return;
    tray = el('div', { class: 'tray' }, el('span', { class: 'msg', text: msg }), acts);
    if (!acts.length) tray.style.paddingRight = '14px';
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
      const [, cls, glyph] = STATUS[statusOf(c)] || STATUS.draft;
      const pin = el('div', { class: 'pin ' + cls, title: c.text, 'data-id': String(c.id) }, glyph || String(i + 1));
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
