// Velox DevTools agent — runs in the isolated "Velox Inspector Picker" content world,
// main frame only. It shares the DOM with the page but none of its JavaScript, so page
// scripts cannot call it. Rust invokes `globalThis.veloxDevtools(op, args)` on behalf of
// the Inspector panel and hands the JSON result back to the panel.
(() => {
  'use strict';
  if (globalThis.veloxDevtools) return;

  // ---------------------------------------------------------------- performance
  try { performance.setResourceTimingBufferSize(2000); } catch (_) {}
  const vitals = { lcp: null, cls: 0, longTasks: 0, longTaskTime: 0 };
  function observe(type, fn) {
    try {
      new PerformanceObserver((list) => list.getEntries().forEach(fn)).observe({ type, buffered: true });
    } catch (_) {}
  }
  observe('largest-contentful-paint', (e) => { vitals.lcp = Math.round(e.startTime); });
  observe('layout-shift', (e) => { if (!e.hadRecentInput) vitals.cls += e.value; });
  observe('longtask', (e) => { vitals.longTasks++; vitals.longTaskTime += e.duration; });

  // ---------------------------------------------------------------- node registry
  let nextId = 1;
  const ids = new WeakMap();
  const refs = new Map();
  function idOf(node) {
    let id = ids.get(node);
    if (!id) {
      id = nextId++;
      ids.set(node, id);
      refs.set(id, new WeakRef(node));
    }
    return id;
  }
  function nodeOf(id) {
    const ref = refs.get(id);
    const node = ref && ref.deref();
    if (!node) refs.delete(id);
    return node || null;
  }
  function elementOf(id) {
    const node = nodeOf(id);
    if (!node || node.nodeType !== 1) throw new Error('Node is no longer in the page.');
    return node;
  }

  const OVERLAY_ATTR = 'data-velox-inspector-overlay';
  function isOwn(node) {
    return node && node.nodeType === 1 && node.hasAttribute && node.hasAttribute(OVERLAY_ATTR);
  }

  const clip = (s, n) => (s.length > n ? s.slice(0, n) + '…' : s);
  const tagOf = (el) => (el.localName || el.nodeName || '').toLowerCase();

  function visibleChildren(node) {
    const out = [];
    if (node.shadowRoot) out.push(node.shadowRoot);
    const list = node.nodeType === 1 && tagOf(node) === 'template' && node.content ? node.content.childNodes : node.childNodes;
    for (let i = 0; i < list.length; i++) {
      const child = list[i];
      if (isOwn(child)) continue;
      if (child.nodeType === 3 && !child.data.trim()) continue;
      if (child.nodeType === 1 || child.nodeType === 3 || child.nodeType === 8 || child.nodeType === 10 || child.nodeType === 11) out.push(child);
    }
    return out;
  }

  function describe(node) {
    const id = idOf(node);
    switch (node.nodeType) {
      case 1: {
        const attrs = [];
        for (let i = 0; i < node.attributes.length && i < 40; i++) {
          const a = node.attributes[i];
          attrs.push([a.name, clip(a.value, 400)]);
        }
        const kids = visibleChildren(node);
        const d = { id, t: 1, tag: tagOf(node), attrs, n: kids.length };
        if (kids.length === 1 && kids[0].nodeType === 3 && kids[0].data.trim().length <= 80) {
          d.inline = kids[0].data.trim();
          d.n = 0;
        }
        return d;
      }
      case 3: return { id, t: 3, text: clip(node.data.replace(/\s+/g, ' ').trim(), 300) };
      case 8: return { id, t: 8, text: clip(node.data.trim(), 200) };
      case 10: return { id, t: 10, text: '<!DOCTYPE ' + (node.name || 'html') + '>' };
      case 11: return { id, t: 11, text: '#shadow-root (' + (node.mode || 'open') + ')', n: visibleChildren(node).length };
      default: return { id, t: node.nodeType, text: node.nodeName };
    }
  }

  function childrenOf(node, limit = 400) {
    const kids = visibleChildren(node);
    const out = kids.slice(0, limit).map(describe);
    return { children: out, more: Math.max(0, kids.length - limit) };
  }

  function parentOf(node) {
    if (node.parentNode && node.parentNode.nodeType === 11 && node.parentNode.host) return node.parentNode;
    if (node.nodeType === 11 && node.host) return node.host;
    return node.parentNode;
  }

  // Ancestors from <html> to node, each with its described children, so the panel can
  // expand the tree down to the node.
  function pathTo(node) {
    const chain = [];
    let cur = node;
    while (cur && cur !== document) {
      chain.unshift(cur);
      cur = parentOf(cur);
    }
    return {
      target: idOf(node),
      ancestors: chain.slice(0, -1).map((n) => ({ id: idOf(n), ...childrenOf(n) })),
    };
  }

  // ---------------------------------------------------------------- overlay
  let overlay = null;
  function ensureOverlay() {
    if (overlay && overlay.host.isConnected) return overlay;
    const host = document.createElement('div');
    host.setAttribute(OVERLAY_ATTR, 'devtools');
    host.setAttribute('aria-hidden', 'true');
    host.style.cssText = 'all:initial!important;position:fixed!important;inset:0!important;pointer-events:none!important;z-index:2147483647!important;display:block!important;';
    const root = host.attachShadow({ mode: 'closed' });
    const mk = (css) => { const d = document.createElement('div'); d.style.cssText = 'position:fixed;pointer-events:none;box-sizing:border-box;display:none;' + css; root.appendChild(d); return d; };
    const margin = mk('background:rgba(246,178,107,.32);');
    const padding = mk('background:rgba(147,196,125,.38);');
    const content = mk('background:rgba(0,102,255,.22);outline:1px solid rgba(0,102,255,.7);');
    const badge = mk('padding:3px 7px;border-radius:6px;background:#111113;color:#F4F4F6;font:500 11px/1.4 ui-monospace,SFMono-Regular,Menlo,monospace;white-space:nowrap;box-shadow:0 4px 14px rgba(0,0,0,.2);');
    (document.documentElement || document).appendChild(host);
    overlay = { host, margin, padding, content, badge };
    return overlay;
  }
  function place(div, x, y, w, h) {
    div.style.display = 'block';
    div.style.left = x + 'px'; div.style.top = y + 'px';
    div.style.width = Math.max(0, w) + 'px'; div.style.height = Math.max(0, h) + 'px';
  }
  function showBadge(o, text, r) {
    o.badge.textContent = text;
    o.badge.style.display = 'block';
    const top = r.top >= 28 ? r.top - 26 : Math.min(innerHeight - 24, r.bottom + 6);
    o.badge.style.left = Math.max(4, Math.min(innerWidth - 220, r.left)) + 'px';
    o.badge.style.top = Math.max(4, top) + 'px';
  }
  function highlightElement(el) {
    const o = ensureOverlay();
    const r = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    const n = (p) => parseFloat(cs.getPropertyValue(p)) || 0;
    const m = { t: n('margin-top'), r: n('margin-right'), b: n('margin-bottom'), l: n('margin-left') };
    const b = { t: n('border-top-width'), r: n('border-right-width'), b: n('border-bottom-width'), l: n('border-left-width') };
    const p = { t: n('padding-top'), r: n('padding-right'), b: n('padding-bottom'), l: n('padding-left') };
    place(o.margin, r.left - m.l, r.top - m.t, r.width + m.l + m.r, r.height + m.t + m.b);
    place(o.padding, r.left + b.l, r.top + b.t, r.width - b.l - b.r, r.height - b.t - b.b);
    place(o.content, r.left + b.l + p.l, r.top + b.t + p.t, r.width - b.l - b.r - p.l - p.r, r.height - b.t - b.b - p.t - p.b);
    let label = tagOf(el);
    if (el.id) label += '#' + el.id;
    if (typeof el.className === 'string' && el.className.trim()) label += '.' + el.className.trim().split(/\s+/).slice(0, 2).join('.');
    showBadge(o, clip(label, 40) + '  ' + Math.round(r.width) + ' × ' + Math.round(r.height), r);
  }
  function highlightRect(rect, label) {
    const o = ensureOverlay();
    o.margin.style.display = 'none';
    o.padding.style.display = 'none';
    place(o.content, rect.x, rect.y, rect.width, rect.height);
    showBadge(o, clip(String(label || ''), 48) + '  ' + Math.round(rect.width) + ' × ' + Math.round(rect.height),
      { top: rect.y, left: rect.x, bottom: rect.y + rect.height });
  }
  function unhighlight() {
    if (overlay) overlay.host.remove();
    overlay = null;
  }

  // ---------------------------------------------------------------- styles
  function sheetList() {
    const list = Array.from(document.styleSheets);
    try { for (const s of document.adoptedStyleSheets || []) list.push(s); } catch (_) {}
    return list;
  }
  function sheetLabel(sheet, index) {
    if (sheet.href) {
      try {
        const u = new URL(sheet.href);
        return (u.pathname.split('/').filter(Boolean).pop() || u.host);
      } catch (_) { return clip(sheet.href, 40); }
    }
    if (sheet.ownerNode && sheet.ownerNode.nodeType === 1) return '<style>';
    return 'constructed #' + index;
  }

  function splitSelectors(text) {
    const parts = [];
    let depth = 0, start = 0, quote = null;
    for (let i = 0; i < text.length; i++) {
      const c = text[i];
      if (quote) { if (c === quote && text[i - 1] !== '\\') quote = null; continue; }
      if (c === '"' || c === "'") quote = c;
      else if (c === '(' || c === '[') depth++;
      else if (c === ')' || c === ']') depth--;
      else if (c === ',' && depth === 0) { parts.push(text.slice(start, i).trim()); start = i + 1; }
    }
    parts.push(text.slice(start).trim());
    return parts.filter(Boolean);
  }
  function specificity(sel) {
    let s = sel.replace(/"[^"]*"|'[^']*'/g, '').replace(/:(not|is|has)\(/g, '(').replace(/:where\([^)]*\)/g, '');
    const a = (s.match(/#[\w-]+/g) || []).length;
    const b = (s.match(/\.[\w-]+|\[[^\]]+\]|:(?!:)[\w-]+/g) || []).length;
    const c = (s.replace(/#[\w-]+|\.[\w-]+|\[[^\]]+\]|:+[\w-]+/g, ' ').match(/(^|[\s>+~(])[a-zA-Z][\w-]*/g) || []).length
      + (s.match(/::[\w-]+/g) || []).length;
    return [a, b, c];
  }
  function parseDecls(cssText) {
    const out = [];
    let depth = 0, start = 0, quote = null;
    const push = (chunk) => {
      const idx = chunk.indexOf(':');
      if (idx <= 0) return;
      const name = chunk.slice(0, idx).trim();
      let value = chunk.slice(idx + 1).trim();
      let important = false;
      if (/!\s*important\s*$/i.test(value)) { important = true; value = value.replace(/!\s*important\s*$/i, '').trim(); }
      if (name && !name.includes('{')) out.push({ name, value: clip(value, 600), important });
    };
    for (let i = 0; i < cssText.length; i++) {
      const c = cssText[i];
      if (quote) { if (c === quote) quote = null; continue; }
      if (c === '"' || c === "'") quote = c;
      else if (c === '(') depth++;
      else if (c === ')') depth--;
      else if (c === ';' && depth === 0) { push(cssText.slice(start, i)); start = i + 1; }
    }
    push(cssText.slice(start));
    return out;
  }
  function ruleBody(rule) {
    // Nested rules make cssText include child rules; style.cssText is declarations only.
    return rule.style ? rule.style.cssText : '';
  }

  function matchedRules(el) {
    const matched = [];
    const blocked = [];
    let order = 0;
    const sheets = sheetList();
    const walk = (rules, path, conds, sheet, si) => {
      for (let i = 0; i < rules.length; i++) {
        const r = rules[i];
        const p = path.concat(i);
        const kind = r.constructor && r.constructor.name;
        if (r.selectorText !== undefined && r.style) {
          order++;
          let best = null;
          for (const sel of splitSelectors(r.selectorText)) {
            let ok = false;
            try { ok = el.matches(sel); } catch (_) {}
            if (ok) {
              const spec = specificity(sel);
              if (!best || cmpSpec(spec, best.spec) > 0) best = { sel, spec };
            }
          }
          if (best) {
            matched.push({
              selector: clip(r.selectorText, 400), matchedSelector: best.sel, spec: best.spec, order,
              source: sheetLabel(sheet, si), href: sheet.href ? clip(sheet.href, 300) : null,
              conditions: conds, ref: p, props: parseDecls(ruleBody(r)),
            });
          }
          if (r.cssRules && r.cssRules.length) walk(r.cssRules, p, conds, sheet, si);
        } else if (r.media && r.cssRules && kind !== 'CSSImportRule') {
          let ok = false;
          try { ok = matchMedia(r.media.mediaText).matches; } catch (_) {}
          if (ok) walk(r.cssRules, p, conds.concat('@media ' + r.media.mediaText), sheet, si);
        } else if (kind === 'CSSSupportsRule') {
          let ok = false;
          try { ok = CSS.supports(r.conditionText); } catch (_) {}
          if (ok) walk(r.cssRules, p, conds.concat('@supports ' + r.conditionText), sheet, si);
        } else if (kind === 'CSSImportRule') {
          try { if (r.styleSheet && r.styleSheet.cssRules) walk(r.styleSheet.cssRules, p, conds, r.styleSheet, si); } catch (_) {}
        } else if (r.cssRules) {
          const label = kind === 'CSSLayerBlockRule' ? '@layer ' + (r.name || '') : kind === 'CSSContainerRule' ? '@container ' + (r.conditionText || '') : '';
          try { walk(r.cssRules, p, label ? conds.concat(label) : conds, sheet, si); } catch (_) {}
        }
      }
    };
    sheets.forEach((sheet, si) => {
      let rules = null;
      try { rules = sheet.cssRules; } catch (_) {}
      if (!rules) { if (sheet.href) blocked.push(clip(sheet.href, 200)); return; }
      walk(rules, [si], [], sheet, si);
    });
    matched.sort((x, y) => cmpSpec(y.spec, x.spec) || y.order - x.order);
    return { matched, blocked };
  }
  function cmpSpec(a, b) {
    for (let i = 0; i < 3; i++) if (a[i] !== b[i]) return a[i] - b[i];
    return 0;
  }
  function resolveRule(ref) {
    let rule = sheetList()[ref[0]];
    let list = rule && rule.cssRules;
    for (let i = 1; i < ref.length; i++) {
      if (!list) return null;
      rule = list[ref[i]];
      if (rule && rule.constructor && rule.constructor.name === 'CSSImportRule') list = rule.styleSheet && rule.styleSheet.cssRules;
      else list = rule && rule.cssRules;
    }
    return rule && rule.style ? rule : null;
  }

  const INHERITED = new Set(['color', 'font', 'font-family', 'font-size', 'font-weight', 'font-style', 'line-height', 'letter-spacing', 'text-align', 'text-transform', 'white-space', 'word-spacing', 'visibility', 'cursor', 'direction', 'list-style', 'text-indent', '-webkit-font-smoothing']);

  function stylesFor(el) {
    const inline = el.getAttribute('style') !== null ? parseDecls(el.style.cssText) : [];
    const { matched, blocked } = matchedRules(el);
    const blocks = [{ selector: 'element.style', source: '', ref: null, conditions: [], props: inline }].concat(matched);
    // Mark overridden declarations (highest priority first; !important wins).
    const seen = new Map();
    for (const pass of [true, false]) {
      for (const block of blocks) {
        for (const p of block.props) {
          if (p.important !== pass) continue;
          if (seen.has(p.name)) p.overridden = true;
          else seen.set(p.name, true);
        }
      }
    }
    // Inherited declarations from ancestors (Chrome's "Inherited from …").
    const inherited = [];
    let parent = el.parentElement;
    for (let depth = 0; parent && depth < 6; depth++, parent = parent.parentElement) {
      const rules = matchedRules(parent).matched;
      const ownInline = parent.getAttribute('style') !== null ? parseDecls(parent.style.cssText) : [];
      const list = [{ selector: 'style attribute', source: '', props: ownInline, ref: null, conditions: [] }].concat(rules);
      const props = [];
      for (const block of list) {
        const keep = block.props.filter((p) => INHERITED.has(p.name));
        if (!keep.length) continue;
        for (const p of keep) {
          if (seen.has(p.name)) p.overridden = true; else seen.set(p.name, true);
        }
        props.push({ selector: block.selector, source: block.source, conditions: block.conditions || [], props: keep });
      }
      if (props.length) inherited.push({ from: shortLabel(parent), id: idOf(parent), blocks: props });
    }
    return { blocks, inherited, blocked };
  }

  function shortLabel(el) {
    let s = tagOf(el);
    if (el.id) s += '#' + el.id;
    if (typeof el.className === 'string' && el.className.trim()) s += '.' + el.className.trim().split(/\s+/).slice(0, 2).join('.');
    return clip(s, 60);
  }

  function boxModel(el) {
    const cs = getComputedStyle(el);
    const r = el.getBoundingClientRect();
    const n = (p) => Math.round((parseFloat(cs.getPropertyValue(p)) || 0) * 100) / 100;
    const sides = (pre, post = '') => ({ t: n(pre + '-top' + post), r: n(pre + '-right' + post), b: n(pre + '-bottom' + post), l: n(pre + '-left' + post) });
    const margin = sides('margin');
    const border = sides('border', '-width');
    const padding = sides('padding');
    const w = r.width - border.l - border.r - padding.l - padding.r;
    const h = r.height - border.t - border.b - padding.t - padding.b;
    return {
      margin, border, padding,
      content: { w: Math.round(w * 100) / 100, h: Math.round(h * 100) / 100 },
      rect: { x: Math.round(r.x * 100) / 100, y: Math.round(r.y * 100) / 100, width: Math.round(r.width * 100) / 100, height: Math.round(r.height * 100) / 100 },
      position: cs.position, display: cs.display, boxSizing: cs.boxSizing,
    };
  }

  function layoutInfo(el) {
    const cs = getComputedStyle(el);
    const info = { display: cs.display };
    if (/flex/.test(cs.display)) {
      Object.assign(info, { kind: 'flex', direction: cs.flexDirection, wrap: cs.flexWrap, justify: cs.justifyContent, align: cs.alignItems, gap: cs.gap });
    } else if (/grid/.test(cs.display)) {
      Object.assign(info, { kind: 'grid', columns: clip(cs.gridTemplateColumns, 200), rows: clip(cs.gridTemplateRows, 200), gap: cs.gap, autoFlow: cs.gridAutoFlow });
    }
    const parent = el.parentElement;
    if (parent) {
      const pd = getComputedStyle(parent).display;
      if (/flex|grid/.test(pd)) info.child = { of: /flex/.test(pd) ? 'flex' : 'grid', grow: cs.flexGrow, shrink: cs.flexShrink, basis: cs.flexBasis, alignSelf: cs.alignSelf, area: cs.gridArea };
    }
    // Responsive hints: horizontal overflow beyond the viewport.
    const r = el.getBoundingClientRect();
    info.overflowsViewport = r.right > document.documentElement.clientWidth + 0.5 || r.left < -0.5;
    info.scrollOverflow = el.scrollWidth > el.clientWidth + 1 && /auto|scroll|hidden/.test(cs.overflowX) ? el.scrollWidth - el.clientWidth : 0;
    return info;
  }

  function accessibility(el) {
    const role = el.getAttribute('role') || implicitRole(el);
    let name = el.getAttribute('aria-label') || '';
    if (!name) {
      const by = el.getAttribute('aria-labelledby');
      if (by) name = by.split(/\s+/).map((id) => (document.getElementById(id) || {}).textContent || '').join(' ');
    }
    if (!name && el.labels && el.labels.length) name = el.labels[0].textContent || '';
    if (!name && (tagOf(el) === 'img' || tagOf(el) === 'area')) name = el.getAttribute('alt') || '';
    if (!name && /^(button|link|heading|tab|menuitem|option)$/.test(role)) name = el.textContent || '';
    return {
      role: role || 'generic',
      name: clip(name.replace(/\s+/g, ' ').trim(), 120),
      focusable: el.tabIndex >= 0,
      hidden: el.getAttribute('aria-hidden') === 'true',
    };
  }
  function implicitRole(el) {
    const t = tagOf(el);
    const map = { a: el.hasAttribute('href') ? 'link' : '', button: 'button', nav: 'navigation', main: 'main', header: 'banner', footer: 'contentinfo', aside: 'complementary', form: 'form', img: 'img', ul: 'list', ol: 'list', li: 'listitem', table: 'table', select: 'combobox', textarea: 'textbox', dialog: 'dialog', section: 'region' };
    if (/^h[1-6]$/.test(t)) return 'heading';
    if (t === 'input') return ({ checkbox: 'checkbox', radio: 'radio', range: 'slider', button: 'button', submit: 'button' })[el.type] || 'textbox';
    return map[t] || '';
  }

  function computedFor(el) {
    const cs = getComputedStyle(el);
    const out = [];
    for (let i = 0; i < cs.length; i++) {
      const name = cs[i];
      out.push([name, clip(cs.getPropertyValue(name), 300)]);
    }
    out.sort((a, b) => (a[0].startsWith('-') - b[0].startsWith('-')) || (a[0] < b[0] ? -1 : 1));
    return out;
  }

  function selectorFor(el) {
    const parts = [];
    let cur = el;
    for (let depth = 0; cur && cur.nodeType === 1 && depth < 8; depth++) {
      let seg = tagOf(cur);
      if (cur.id && /^[A-Za-z][\w-]*$/.test(cur.id)) { parts.unshift(seg + '#' + cur.id); break; }
      const parent = cur.parentElement;
      if (parent) {
        const same = Array.from(parent.children).filter((c) => tagOf(c) === tagOf(cur));
        if (same.length > 1) seg += ':nth-of-type(' + (same.indexOf(cur) + 1) + ')';
      }
      parts.unshift(seg);
      if (seg === 'body' || seg === 'html') break;
      cur = parent;
    }
    return parts.join(' > ');
  }

  function details(el) {
    return {
      node: describe(el),
      selector: selectorFor(el),
      label: shortLabel(el),
      styles: stylesFor(el),
      box: boxModel(el),
      layout: layoutInfo(el),
      a11y: accessibility(el),
      viewport: { width: document.documentElement.clientWidth, height: innerHeight, dpr: devicePixelRatio },
    };
  }

  // Same shape as the picker capture; Rust validates and redacts it before any handoff.
  const CAPTURE_PROPS = ['display', 'position', 'box-sizing', 'width', 'height', 'min-width', 'max-width', 'min-height', 'max-height',
    'margin-top', 'margin-right', 'margin-bottom', 'margin-left', 'padding-top', 'padding-right', 'padding-bottom', 'padding-left',
    'border-radius', 'flex-direction', 'flex-wrap', 'justify-content', 'align-items', 'align-self', 'gap', 'row-gap', 'column-gap',
    'grid-template-columns', 'grid-template-rows', 'overflow-x', 'overflow-y', 'z-index', 'opacity', 'visibility',
    'font-family', 'font-size', 'font-weight', 'line-height', 'letter-spacing', 'text-align', 'text-transform', 'color', 'background-color'];
  function structuralSelector(el) {
    const parts = [];
    let cur = el;
    for (let depth = 0; cur && cur.nodeType === 1 && depth < 6; depth++) {
      const t = tagOf(cur).replace(/[^a-z0-9-]/g, '') || 'unknown';
      if (t === 'html' || t === 'body') { parts.unshift(t); break; }
      let seg = t;
      const parent = cur.parentElement;
      if (parent) {
        const same = Array.from(parent.children).filter((c) => tagOf(c) === tagOf(cur));
        if (same.length > 1) seg += ':nth-of-type(' + (same.indexOf(cur) + 1) + ')';
      }
      parts.unshift(seg);
      cur = parent;
    }
    return parts.join(' > ');
  }
  function capture(el) {
    const r = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    const styles = {};
    for (const p of CAPTURE_PROPS) {
      const v = cs.getPropertyValue(p).trim();
      if (v && v.length <= 150 && !/url\s*\(|data:|blob:|https?:|javascript:/i.test(v)) styles[p] = v;
    }
    const round = (n) => Math.round(n * 100) / 100;
    return {
      tag: tagOf(el).replace(/[^a-z0-9-]/g, '') || 'unknown',
      selector: structuralSelector(el),
      bounds: { x: round(r.x), y: round(r.y), width: round(r.width), height: round(r.height) },
      viewport: { width: document.documentElement.clientWidth || innerWidth, height: innerHeight },
      styles,
    };
  }

  // ---------------------------------------------------------------- responsive
  function breakpoints() {
    const found = new Map();
    const add = (kind, px, text) => {
      if (!Number.isFinite(px) || px <= 0 || px > 10000) return;
      const key = kind + ':' + px;
      const cur = found.get(key) || { kind, px, count: 0, sample: text };
      cur.count++;
      found.set(key, cur);
    };
    const parse = (text) => {
      const re = /(min|max)-width\s*:\s*([\d.]+)(px|em|rem)?|width\s*(>=|<=|>|<)\s*([\d.]+)(px|em|rem)?/g;
      let m;
      while ((m = re.exec(text))) {
        if (m[1]) {
          const px = parseFloat(m[2]) * (m[3] === 'em' || m[3] === 'rem' ? 16 : 1);
          add(m[1], Math.round(px * 100) / 100, text);
        } else {
          const px = parseFloat(m[5]) * (m[6] === 'em' || m[6] === 'rem' ? 16 : 1);
          add(m[4].startsWith('>') ? 'min' : 'max', Math.round(px * 100) / 100, text);
        }
      }
    };
    const walk = (rules) => {
      for (let i = 0; i < rules.length; i++) {
        const r = rules[i];
        if (r.media && r.cssRules) parse(r.media.mediaText);
        if (r.constructor && r.constructor.name === 'CSSContainerRule') continue;
        try { if (r.cssRules) walk(r.cssRules); } catch (_) {}
        try { if (r.styleSheet && r.styleSheet.cssRules) walk(r.styleSheet.cssRules); } catch (_) {}
      }
    };
    let blocked = 0;
    for (const sheet of sheetList()) {
      try { walk(sheet.cssRules); } catch (_) { blocked++; }
    }
    return {
      breakpoints: Array.from(found.values()).sort((a, b) => a.px - b.px).slice(0, 60).map((b) => ({ ...b, sample: clip(b.sample, 120) })),
      blocked,
      width: document.documentElement.clientWidth,
      height: innerHeight,
      dpr: devicePixelRatio,
      overflowX: Math.max(0, document.documentElement.scrollWidth - document.documentElement.clientWidth),
    };
  }

  // Elements wider than the viewport, the most common responsive bug.
  function overflowing() {
    const vw = document.documentElement.clientWidth;
    const hits = [];
    const all = document.body ? document.body.getElementsByTagName('*') : [];
    for (let i = 0; i < all.length && i < 8000 && hits.length < 25; i++) {
      const el = all[i];
      if (isOwn(el)) continue;
      const r = el.getBoundingClientRect();
      if (r.width === 0 || r.height === 0) continue;
      if (r.right > vw + 1 || r.left < -1) {
        // Report only the outermost offender of a subtree.
        if (hits.some((h) => h.el.contains(el))) continue;
        hits.push({ el, by: Math.round(Math.max(r.right - vw, -r.left)) });
      }
    }
    return hits.map((h) => ({ id: idOf(h.el), label: shortLabel(h.el), by: h.by }));
  }

  // ---------------------------------------------------------------- network
  function network() {
    const round = (n) => (Number.isFinite(n) ? Math.round(n * 10) / 10 : null);
    const entry = (e) => {
      const has = (a, b) => (e[a] > 0 && e[b] > 0 ? round(e[b] - e[a]) : 0);
      return {
        name: clip(e.name, 600),
        type: e.initiatorType || (e.entryType === 'navigation' ? 'document' : 'other'),
        start: round(e.startTime),
        duration: round(e.duration),
        end: round(e.responseEnd || e.startTime + e.duration),
        phases: {
          redirect: has('redirectStart', 'redirectEnd'),
          dns: has('domainLookupStart', 'domainLookupEnd'),
          connect: has('connectStart', 'connectEnd'),
          tls: e.secureConnectionStart > 0 ? round(e.connectEnd - e.secureConnectionStart) : 0,
          wait: has('requestStart', 'responseStart'),
          download: has('responseStart', 'responseEnd'),
          queue: e.requestStart > 0 ? round(Math.max(0, (e.domainLookupStart || e.requestStart) - e.startTime)) : 0,
        },
        transfer: e.transferSize || 0,
        encoded: e.encodedBodySize || 0,
        decoded: e.decodedBodySize || 0,
        protocol: e.nextHopProtocol || '',
        status: e.responseStatus || 0,
        blocking: e.renderBlockingStatus || '',
        cached: e.transferSize === 0 && e.decodedBodySize > 0,
      };
    };
    const nav = performance.getEntriesByType('navigation')[0];
    const paints = {};
    for (const p of performance.getEntriesByType('paint')) paints[p.name] = Math.round(p.startTime);
    return {
      url: clip(location.origin + location.pathname, 400),
      navigation: nav ? {
        ...entry(nav),
        domInteractive: round(nav.domInteractive),
        dcl: round(nav.domContentLoadedEventEnd),
        load: round(nav.loadEventEnd),
        type: nav.type,
      } : null,
      resources: performance.getEntriesByType('resource').slice(-1500).map(entry),
      paints,
      vitals: { lcp: vitals.lcp, cls: Math.round(vitals.cls * 1000) / 1000, longTasks: vitals.longTasks, longTaskTime: Math.round(vitals.longTaskTime) },
      now: round(performance.now()),
    };
  }

  // ---------------------------------------------------------------- search
  function search(q) {
    q = String(q || '').trim();
    if (!q) return { ids: [] };
    let found = [];
    try { found = Array.from(document.querySelectorAll(q)); } catch (_) {
      const lower = q.toLowerCase();
      const all = document.getElementsByTagName('*');
      for (let i = 0; i < all.length && found.length < 200; i++) {
        const el = all[i];
        if (isOwn(el)) continue;
        if (el.outerHTML.slice(0, 400).toLowerCase().includes(lower)) found.push(el);
      }
      // Prefer the innermost matches.
      found = found.filter((el) => !found.some((o) => o !== el && el.contains(o)));
    }
    return { ids: found.filter((el) => !isOwn(el)).slice(0, 200).map(idOf), total: found.length };
  }

  // ---------------------------------------------------------------- dispatcher
  const ops = {
    root() {
      const html = document.documentElement;
      if (!html) return { nodes: [] };
      const top = [];
      if (document.doctype) top.push(describe(document.doctype));
      top.push(describe(html));
      const expand = [{ id: idOf(html), ...childrenOf(html) }];
      if (document.body) expand.push({ id: idOf(document.body), ...childrenOf(document.body) });
      return { nodes: top, expand, title: clip(document.title || '', 200) };
    },
    children({ id }) {
      const node = nodeOf(id);
      if (!node) throw new Error('Node is no longer in the page.');
      return { id, ...childrenOf(node, 2000) };
    },
    reveal({ id }) { const n = nodeOf(id); if (!n) throw new Error('Node is no longer in the page.'); return pathTo(n); },
    'reveal-picked'() {
      const ref = globalThis.__veloxPicked;
      const el = ref && ref.deref ? ref.deref() : null;
      if (!el || !el.isConnected) return null;
      return pathTo(el);
    },
    'reveal-marked'() {
      const el = document.querySelector('[data-velox-reveal]');
      if (!el) return null;
      el.removeAttribute('data-velox-reveal');
      return pathTo(el);
    },
    highlight({ id, rect, label, scroll }) {
      if (rect) { highlightRect(rect, label); return true; }
      const n = nodeOf(id);
      const el = n && (n.nodeType === 1 ? n : n.parentElement);
      if (!el || !el.isConnected) { unhighlight(); return false; }
      if (scroll) {
        const r = el.getBoundingClientRect();
        if (r.bottom < 0 || r.top > innerHeight) el.scrollIntoView({ block: 'center', behavior: 'instant' });
      }
      highlightElement(el);
      return true;
    },
    unhighlight() { unhighlight(); return true; },
    select({ id }) { return details(elementOf(id)); },
    styles({ id }) { return stylesFor(elementOf(id)); },
    computed({ id }) { return computedFor(elementOf(id)); },
    capture({ id }) { return capture(elementOf(id)); },
    'set-style'({ id, ref, name, value, important }) {
      const el = elementOf(id);
      name = String(name || '').trim();
      if (!/^-{0,2}[a-zA-Z][\w-]*$/.test(name)) throw new Error('Invalid property name.');
      const style = ref ? (resolveRule(ref) || {}).style : el.style;
      if (!style) throw new Error('This rule can no longer be edited.');
      if (value === null || value === '') style.removeProperty(name);
      else style.setProperty(name, String(value), important ? 'important' : '');
      return details(el);
    },
    'set-attr'({ id, name, value }) {
      const el = elementOf(id);
      if (value === null) el.removeAttribute(name);
      else el.setAttribute(String(name), String(value));
      return describe(el);
    },
    'set-text'({ id, text }) {
      const node = nodeOf(id);
      if (!node || node.nodeType !== 3) throw new Error('Text node not found.');
      node.data = String(text);
      return describe(node);
    },
    'remove-node'({ id }) {
      const node = nodeOf(id);
      if (!node || node === document.documentElement || node === document.body) throw new Error('This node cannot be removed.');
      const parent = parentOf(node);
      node.remove();
      return parent ? { parent: idOf(parent) } : {};
    },
    'toggle-hidden'({ id }) {
      const el = elementOf(id);
      if (el.style.getPropertyValue('visibility') === 'hidden') el.style.removeProperty('visibility');
      else el.style.setProperty('visibility', 'hidden', 'important');
      return true;
    },
    'scroll-into-view'({ id }) { elementOf(id).scrollIntoView({ block: 'center', behavior: 'smooth' }); return true; },
    'mark-selected'({ id }) {
      const prev = document.querySelector('[data-velox-sel]');
      if (prev) prev.removeAttribute('data-velox-sel');
      const n = id ? nodeOf(id) : null;
      if (n && n.nodeType === 1) n.setAttribute('data-velox-sel', '');
      return true;
    },
    'outer-html'({ id }) { return clip(elementOf(id).outerHTML, 200000); },
    search({ q }) { return search(q); },
    responsive() { return { ...breakpoints(), overflowing: overflowing() }; },
    network() { return network(); },
  };

  globalThis.veloxDevtools = (op, args) => {
    const fn = Object.prototype.hasOwnProperty.call(ops, op) ? ops[op] : null;
    if (!fn) return { error: 'Unknown operation.' };
    try {
      return { ok: fn(args || {}) };
    } catch (e) {
      return { error: String((e && e.message) || e) };
    }
  };
})();
