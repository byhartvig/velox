// Velox "#" tab picker for the T3 Code composer. Runs in the isolated "Velox T3 Tabs"
// content world inside the embedded T3 panel: T3's own scripts can neither see nor call it.
// Typing "#" in the composer opens a small dropdown of Velox tabs; choosing one inserts a
// reference the agent can use with the Velox browser MCP (tab_id), and choosing "New tab"
// (the default) asks the agent to open a fresh tab.
(() => {
  'use strict';
  if (window.__veloxTabPicker) return;
  window.__veloxTabPicker = true;
  const handler = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.veloxTabs;
  if (!handler) return;

  let host = null, root = null, list = null, query = '', items = [], hl = 0, open = false, anchor = null, tabs = [];

  const css = `
    :host { all: initial; }
    .menu { position: fixed; z-index: 2147483647; width: 340px; max-height: 320px; display: flex; flex-direction: column;
      padding: 6px; border-radius: 14px; background: rgba(28,28,32,.94); color: #F4F4F6;
      border: 1px solid rgba(255,255,255,.08); box-shadow: 0 18px 50px rgba(0,0,0,.5);
      -webkit-backdrop-filter: blur(30px) saturate(1.6); backdrop-filter: blur(30px) saturate(1.6);
      font: 13px/1.4 -apple-system, BlinkMacSystemFont, "Inter", system-ui, sans-serif; -webkit-font-smoothing: antialiased;
      animation: in .16s cubic-bezier(.2,.8,.2,1); }
    @keyframes in { from { opacity: 0; transform: translateY(4px) scale(.98); } }
    .head { padding: 6px 10px 6px; color: #8E8E96; font-size: 12px; display: flex; gap: 6px; }
    .head b { color: #F4F4F6; font-weight: 500; }
    .list { overflow: auto; }
    .row { display: flex; align-items: center; gap: 10px; padding: 7px 10px; border-radius: 8px; cursor: pointer; }
    .row.hl { background: rgba(255,255,255,.09); }
    .ico { width: 18px; height: 18px; flex: none; display: flex; align-items: center; justify-content: center; color: #A1A1AA; }
    .ico img { width: 16px; height: 16px; border-radius: 4px; }
    .ico svg { width: 17px; height: 17px; stroke: currentColor; fill: none; stroke-width: 1.75; stroke-linecap: round; stroke-linejoin: round; }
    .row.hl .ico { color: #fff; }
    .meta { flex: 1; min-width: 0; }
    .t { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .s { color: #8E8E96; font-size: 12px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .tag { color: #8E8E96; font-size: 11.5px; flex: none; }
    .sec { padding: 8px 10px 4px; color: #71717A; font-size: 12px; }
    .foot { display: flex; gap: 12px; padding: 6px 10px 2px; color: #71717A; font-size: 11.5px; border-top: 1px solid rgba(255,255,255,.06); margin-top: 4px; }
    .foot b { color: #A1A1AA; font-weight: 500; }
    .none { padding: 10px; color: #8E8E96; }
    @media (prefers-color-scheme: light) {
      .menu { background: rgba(255,255,255,.95); color: #111113; border-color: rgba(0,0,0,.08); box-shadow: 0 18px 50px rgba(0,0,0,.14); }
      .row.hl { background: rgba(0,0,0,.06); } .row.hl .ico { color: #111113; } .head b { color: #111113; }
    }
    @media (prefers-reduced-motion: reduce) { .menu { animation: none; } }
  `;
  // Lucide plus / globe / app-window
  const ICON = {
    plus: '<path d="M5 12h14"/><path d="M12 5v14"/>',
    globe: '<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/>',
  };
  function svg(name) {
    const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    s.setAttribute('viewBox', '0 0 24 24');
    // Static, trusted markup from this script only.
    s.innerHTML = ICON[name];
    return s;
  }
  function el(tag, cls, text) { const n = document.createElement(tag); if (cls) n.className = cls; if (text != null) n.textContent = text; return n; }

  function composerOf(node) {
    const e = node && (node.nodeType === 1 ? node : node.parentElement);
    return e && e.closest('[contenteditable="true"]') && e.closest('[data-chat-composer-form], .composer-tiptap, [data-slot="composer-host"]')
      ? e.closest('[contenteditable="true"]') : null;
  }

  // Text between the last "#" and the caret, if the caret is right after "#query".
  function currentQuery() {
    const sel = window.getSelection();
    if (!sel || !sel.rangeCount || !sel.isCollapsed) return null;
    const node = sel.anchorNode;
    if (!node || node.nodeType !== 3 || !composerOf(node)) return null;
    const before = node.data.slice(0, sel.anchorOffset);
    const m = before.match(/(^|\s)#([^\s#]{0,40})$/);
    if (!m) return null;
    return { node, end: sel.anchorOffset, start: sel.anchorOffset - m[2].length - 1, text: m[2] };
  }

  function ensureHost() {
    if (host && host.isConnected) return;
    host = document.createElement('div');
    host.setAttribute('data-velox-tab-picker', '');
    root = host.attachShadow({ mode: 'closed' });
    const style = document.createElement('style');
    style.textContent = css;
    root.appendChild(style);
    document.documentElement.appendChild(host);
  }

  function filtered() {
    const q = query.toLowerCase();
    const match = tabs.filter((t) => !q || (t.title + ' ' + t.host + ' ' + t.workspace).toLowerCase().includes(q));
    return [{ kind: 'new', title: q ? 'New tab: ' + query : 'New tab', sub: 'Isolated session · no existing logins' }].concat(
      match.slice(0, 40).map((t) => ({ kind: 'tab', tab: t, title: t.title || t.host, sub: (t.controlled ? 'In use · ' : '') + t.access + ' · ' + t.host + (t.workspace ? ' · ' + t.workspace : '') })),
    );
  }

  function render() {
    ensureHost();
    const old = root.querySelector('.menu');
    if (old) old.remove();
    const menu = el('div', 'menu');
    const head = el('div', 'head');
    head.appendChild(document.createTextNode('Choose a browser tab'));
    if (query) { head.appendChild(document.createTextNode('·')); head.appendChild(el('b', '', query)); }
    menu.appendChild(head);
    list = el('div', 'list');
    items = filtered();
    hl = Math.min(hl, items.length - 1);
    let section = null;
    items.forEach((it, i) => {
      const sec = it.kind === 'new' ? '' : (it.tab.current ? 'This workspace' : 'Other workspaces');
      if (sec && sec !== section) { list.appendChild(el('div', 'sec', sec)); section = sec; }
      const row = el('div', 'row' + (i === hl ? ' hl' : ''));
      const ico = el('div', 'ico');
      if (it.kind === 'new') ico.appendChild(svg('plus'));
      else ico.appendChild(svg('globe'));
      row.appendChild(ico);
      const meta = el('div', 'meta');
      meta.appendChild(el('div', 't', it.title));
      meta.appendChild(el('div', 's', it.sub));
      row.appendChild(meta);
      if (it.kind === 'tab' && it.tab.active) row.appendChild(el('span', 'tag', 'Active'));
      row.addEventListener('mousedown', (e) => { e.preventDefault(); choose(i); });
      row.addEventListener('mousemove', () => { if (hl !== i) { hl = i; paint(); } });
      list.appendChild(row);
    });
    if (items.length === 1 && query) list.appendChild(el('div', 'none', 'No tab matches. Return opens a new one.'));
    menu.appendChild(list);
    const foot = el('div', 'foot');
    [['↑↓', 'Navigate'], ['↵', 'Insert'], ['esc', 'Close']].forEach(([k, t]) => { const s = el('span'); s.appendChild(el('b', '', k)); s.appendChild(document.createTextNode(' ' + t)); foot.appendChild(s); });
    menu.appendChild(foot);
    root.appendChild(menu);
    place(menu);
    open = true;
  }

  function paint() {
    const rows = list ? list.querySelectorAll('.row') : [];
    rows.forEach((r, i) => r.classList.toggle('hl', i === hl));
    if (rows[hl]) rows[hl].scrollIntoView({ block: 'nearest' });
  }

  function place(menu) {
    const sel = window.getSelection();
    let rect = null;
    if (sel && sel.rangeCount) rect = sel.getRangeAt(0).getBoundingClientRect();
    if (!rect || (!rect.width && !rect.height && !rect.top)) {
      const c = anchor && composerOf(anchor.node);
      rect = c ? c.getBoundingClientRect() : { left: 20, top: innerHeight - 40, bottom: innerHeight - 20 };
    }
    const h = Math.min(320, menu.offsetHeight || 320);
    const above = rect.top - h - 8 > 8;
    menu.style.left = Math.max(8, Math.min(rect.left, innerWidth - 348)) + 'px';
    menu.style.top = (above ? rect.top - h - 8 : rect.bottom + 8) + 'px';
  }

  function close() {
    open = false;
    if (root) { const m = root.querySelector('.menu'); if (m) m.remove(); }
  }

  function choose(i) {
    const it = items[i];
    const q = currentQuery() || anchor;
    if (!it || !q) { close(); return; }
    let text;
    if (it.kind === 'new') {
      text = '[Velox: open a new tab' + (query ? ' for "' + query + '"' : '') + ' with the Velox browser MCP and use it] ';
    } else {
      const t = it.tab;
      text = '[Velox tab ' + t.id + ': ' + (t.title || t.host) + ' — ' + t.url + '] ';
    }
    // Select the "#query" text and replace it through the editor's own input path.
    const range = document.createRange();
    range.setStart(q.node, Math.max(0, q.start));
    range.setEnd(q.node, Math.min(q.node.data.length, q.end));
    const sel = window.getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
    document.execCommand('insertText', false, text);
    close();
  }

  function refresh() {
    const q = currentQuery();
    if (!q) { if (open) close(); return; }
    anchor = q;
    if (!open) { hl = 0; handler.postMessage(JSON.stringify({ kind: 'tabs' })); }
    query = q.text;
    hl = 0;
    render();
  }

  window.veloxChooseBrowser = () => {
    const editor = Array.from(document.querySelectorAll('[contenteditable="true"]')).find(e=>composerOf(e) && e.getClientRects().length);
    if (!editor) return;
    editor.focus();
    const selection = window.getSelection();
    const range = document.createRange();
    range.selectNodeContents(editor);
    range.collapse(false);
    selection.removeAllRanges();
    selection.addRange(range);
    document.execCommand('insertText', false, /\S$/.test(editor.innerText) ? ' #' : '#');
    refresh();
  };
  // Rust answers with the tab list.
  window.veloxTabsReply = (json) => {
    try { tabs = JSON.parse(json).tabs || []; } catch (_) { tabs = []; }
    if (open) render();
  };

  document.addEventListener('input', (e) => { if (composerOf(e.target)) refresh(); }, true);
  document.addEventListener('selectionchange', () => { if (open && !currentQuery()) close(); });
  document.addEventListener('keydown', (e) => {
    if (!open) return;
    if (e.key === 'ArrowDown') { hl = Math.min(items.length - 1, hl + 1); paint(); }
    else if (e.key === 'ArrowUp') { hl = Math.max(0, hl - 1); paint(); }
    else if (e.key === 'Enter' || e.key === 'Tab') { choose(hl); }
    else if (e.key === 'Escape') { close(); }
    else return;
    e.preventDefault();
    e.stopImmediatePropagation();
  }, true);
  document.addEventListener('mousedown', (e) => { if (open && e.target !== host) close(); }, true);
})();
