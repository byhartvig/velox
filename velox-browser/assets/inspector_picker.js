((startPicker) => {
  'use strict';

  const handler = globalThis.webkit?.messageHandlers?.veloxInspectorFrame;
  if (!handler) return;

  // This world is separate from the page. Rotate the token when restoring a cached
  // document so a queued command for its previous lifetime cannot arm it.
  let documentToken = null;
  let latestSession = 0;
  let stop = null;
  let candidate = null;

  function send(kind, session) {
    handler.postMessage(JSON.stringify({ kind, document: documentToken, session }));
  }

  function register() {
    if (documentToken !== null) return;
    const bytes = crypto.getRandomValues(new Uint32Array(4));
    documentToken = Array.from(bytes, (n) => n.toString(16).padStart(8, '0')).join('');
    latestSession = 0;
    send('register');
  }

  function stopPicking() {
    stop?.();
    stop = null;
    candidate = null;
  }

  window.addEventListener('pageshow', (event) => {
    if (event.isTrusted) register();
  }, true);
  window.addEventListener('pagehide', (event) => {
    if (!event.isTrusted || documentToken === null) return;
    stopPicking();
    send('unregister');
    documentToken = null;
  }, true);

  globalThis.veloxInspectorPicker = (command, token, session) => {
    if (documentToken === null || token !== documentToken) return null;
    if (session < latestSession) return command === 'arm' ? token : null;

    if (command === 'take') {
      if (session !== latestSession || candidate?.href !== location.href) return null;
      const data = candidate.data;
      candidate = null;
      return data;
    }

    if (command === 'cancel') {
      latestSession = session;
      stopPicking();
      return null;
    }

    if (command === 'arm' && session > latestSession) {
      latestSession = session;
      stopPicking();
      const start = () => {
        if (token !== documentToken || session !== latestSession || !document.documentElement) return;
        const href = location.href;
        stop = startPicker((kind, capture) => {
          stop = null;
          if (kind === 'candidate' && href === location.href) {
            const data = JSON.stringify(capture);
            if (data.length <= 16384) {
              candidate = { href, data };
              send(kind, session);
              return;
            }
          }
          send('cancel', session);
        });
      };
      if (document.documentElement) start();
      else {
        document.addEventListener('DOMContentLoaded', start, { once: true });
        stop = () => document.removeEventListener('DOMContentLoaded', start);
      }
    }
    // A matching registration is acknowledged even if we were already cancelled.
    return token;
  };

  register();
})((report) => {
  'use strict';

  const ALLOWED_STYLE_PROPS = [
    // Layout & box model
    'display',
    'position',
    'box-sizing',
    'width',
    'height',
    'min-width',
    'max-width',
    'min-height',
    'max-height',
    'margin-top',
    'margin-right',
    'margin-bottom',
    'margin-left',
    'padding-top',
    'padding-right',
    'padding-bottom',
    'padding-left',
    'border-top-width',
    'border-right-width',
    'border-bottom-width',
    'border-left-width',
    'border-top-style',
    'border-right-style',
    'border-bottom-style',
    'border-left-style',
    'border-radius',
    'flex-direction',
    'flex-wrap',
    'justify-content',
    'align-items',
    'align-self',
    'gap',
    'row-gap',
    'column-gap',
    'grid-template-columns',
    'grid-template-rows',
    'overflow-x',
    'overflow-y',
    'z-index',
    'opacity',
    'visibility',
    // Typography
    'font-family',
    'font-size',
    'font-weight',
    'font-style',
    'line-height',
    'letter-spacing',
    'text-align',
    'text-transform',
    'text-decoration-line',
    'white-space',
    // Solid colors only (never background-image/content/mask/cursor)
    'color',
    'background-color',
    'border-top-color',
    'border-right-color',
    'border-bottom-color',
    'border-left-color',
  ];

  const UUID_RE = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/i;
  const LONG_HEX_RE = /[0-9a-f]{12,}/i;
  const LONG_DIGITS_RE = /\d{4,}/;
  const UNSAFE_STYLE_VALUE_RE = /url\s*\(|data:|blob:|https?:|file:|javascript:|expression\s*\(|attr\s*\(/i;
  const SAFE_REACT_NAME_RE = /^[A-Za-z_$][A-Za-z0-9_$.()-]{0,79}$/;

  function roundMetric(n) {
    return typeof n === 'number' && Number.isFinite(n) ? Math.round(n * 100) / 100 : 0;
  }

  function safeTagName(el) {
    if (!el || typeof el.tagName !== 'string') return 'unknown';
    const raw = el.tagName.toLowerCase().replace(/[^a-z0-9:-]/g, '');
    return raw || 'unknown';
  }

  function nthOfTypeIndex(el) {
    const parent = el && el.parentElement;
    if (!parent || !parent.children) return 0;
    const tag = safeTagName(el);
    let total = 0;
    let index = 0;
    for (let i = 0; i < parent.children.length; i++) {
      const sibling = parent.children[i];
      if (safeTagName(sibling) === tag) {
        total++;
        if (sibling === el) index = total;
      }
    }
    return total > 1 ? index : 0;
  }

  function buildStructuralSelector(target) {
    const segments = [];
    let el = target;
    let depth = 0;

    while (el && el.nodeType === 1 && depth < 6) {
      const tag = safeTagName(el);
      if (tag === 'html' || tag === 'body') {
        segments.unshift(tag);
        break;
      }

      let seg = tag;
      const nth = nthOfTypeIndex(el);
      if (nth > 0) {
        seg += ':nth-of-type(' + nth + ')';
      }

      segments.unshift(seg);
      el = el.parentElement;
      depth++;
    }

    return segments.join(' > ') || safeTagName(target);
  }

  function readSafeStyles(el) {
    const styles = Object.create(null);
    let cs = null;
    try {
      if (typeof window !== 'undefined' && typeof window.getComputedStyle === 'function') {
        cs = window.getComputedStyle(el);
      }
    } catch (_) {
      cs = null;
    }
    if (!cs) return {};

    const result = {};
    for (let i = 0; i < ALLOWED_STYLE_PROPS.length; i++) {
      const prop = ALLOWED_STYLE_PROPS[i];
      let val = '';
      try {
        val = typeof cs.getPropertyValue === 'function' ? cs.getPropertyValue(prop) : cs[prop];
      } catch (_) {
        val = '';
      }
      if (typeof val !== 'string') continue;
      const trimmed = val.trim();
      if (!trimmed || trimmed.length > 200) continue;
      if (UNSAFE_STYLE_VALUE_RE.test(trimmed)) continue;
      styles[prop] = trimmed;
    }

    const keys = Object.keys(styles);
    for (let i = 0; i < keys.length; i++) {
      result[keys[i]] = styles[keys[i]];
    }
    return result;
  }

  function readReactComponentName(el) {
    // Only reads component displayName/name from a fiber if accessible in the
    // current JS world. Never accesses props, state, hooks, or context.
    // In an isolated WKContentWorld, page JS expandos are absent -> returns null.
    try {
      let cur = el;
      for (let up = 0; cur && up < 4; up++) {
        const keys = Object.keys(cur);
        let fiber = null;
        for (let i = 0; i < keys.length; i++) {
          const k = keys[i];
          if (k.startsWith('__reactFiber$') || k.startsWith('__reactInternalInstance$')) {
            fiber = cur[k];
            break;
          }
        }
        if (fiber && typeof fiber === 'object') {
          let node = fiber;
          for (let hops = 0; node && typeof node === 'object' && hops < 30; hops++) {
            const type = node.type || node.elementType;
            let name = null;
            if (typeof type === 'function') {
              name = typeof type.displayName === 'string' ? type.displayName : type.name;
            } else if (type && typeof type === 'object') {
              if (typeof type.displayName === 'string') {
                name = type.displayName;
              } else if (typeof type.render === 'function') {
                name = typeof type.render.displayName === 'string' ? type.render.displayName : type.render.name;
              } else if (type.type && typeof type.type === 'function') {
                name = typeof type.type.displayName === 'string' ? type.type.displayName : type.type.name;
              }
            }
            if (typeof name === 'string') {
              const cleaned = name.trim();
              if (
                cleaned &&
                cleaned !== 'Anonymous' &&
                SAFE_REACT_NAME_RE.test(cleaned) &&
                !UUID_RE.test(cleaned) &&
                !LONG_HEX_RE.test(cleaned) &&
                !LONG_DIGITS_RE.test(cleaned)
              ) {
                return cleaned;
              }
            }
            node = node.return;
          }
        }
        cur = cur.parentElement;
      }
    } catch (_) {}
    return null;
  }

  function buildCapture(el) {
    let rect = { x: 0, y: 0, width: 0, height: 0 };
    try {
      if (typeof el.getBoundingClientRect === 'function') {
        const r = el.getBoundingClientRect();
        rect = {
          x: roundMetric(typeof r.x === 'number' ? r.x : r.left),
          y: roundMetric(typeof r.y === 'number' ? r.y : r.top),
          width: roundMetric(r.width),
          height: roundMetric(r.height),
        };
      }
    } catch (_) {}

    const vw = roundMetric(
      (typeof window !== 'undefined' && typeof window.innerWidth === 'number' && window.innerWidth) ||
        (document.documentElement && document.documentElement.clientWidth) ||
        0
    );
    const vh = roundMetric(
      (typeof window !== 'undefined' && typeof window.innerHeight === 'number' && window.innerHeight) ||
        (document.documentElement && document.documentElement.clientHeight) ||
        0
    );

    const payload = {
      tag: safeTagName(el),
      selector: buildStructuralSelector(el),
      bounds: rect,
      viewport: { width: vw, height: vh },
      styles: readSafeStyles(el),
    };

    const reactName = readReactComponentName(el);
    if (reactName) {
      payload.reactComponent = reactName;
    }

    return payload;
  }

  // Create isolated non-interactive overlay.
  const overlayHost = document.createElement('div');
  overlayHost.setAttribute('data-velox-inspector-overlay', '1');
  overlayHost.setAttribute('aria-hidden', 'true');
  overlayHost.style.cssText =
    'all:initial!important;position:fixed!important;inset:0!important;width:100vw!important;height:100vh!important;' +
    'pointer-events:none!important;z-index:2147483647!important;margin:0!important;padding:0!important;' +
    'border:0!important;background:transparent!important;display:block!important;';

  let overlayRoot = overlayHost;
  try {
    if (typeof overlayHost.attachShadow === 'function') {
      overlayRoot = overlayHost.attachShadow({ mode: 'closed' });
    }
  } catch (_) {
    overlayRoot = overlayHost;
  }

  const box = document.createElement('div');
  box.style.cssText =
    'position:fixed;left:0;top:0;width:0;height:0;box-sizing:border-box;pointer-events:none;display:none;' +
    'border:1.5px solid #0066FF;background:rgba(0,102,255,0.10);border-radius:3px;';

  const badge = document.createElement('div');
  badge.style.cssText =
    'position:fixed;left:0;top:0;pointer-events:none;display:none;padding:2px 6px;border-radius:5px;' +
    'background:#111113;color:#F4F4F6;font:500 11px/1.4 ui-monospace,SFMono-Regular,Menlo,monospace;' +
    'white-space:nowrap;box-shadow:0 2px 8px rgba(0,0,0,0.22);';

  overlayRoot.appendChild(box);
  overlayRoot.appendChild(badge);

  const mountTarget = document.documentElement || document.body;
  if (mountTarget && typeof mountTarget.appendChild === 'function') {
    mountTarget.appendChild(overlayHost);
  }

  let hoveredEl = null;
  let done = false;

  function isOwnOverlay(node) {
    if (!node) return false;
    if (node === overlayHost) return true;
    try {
      return typeof overlayHost.contains === 'function' && overlayHost.contains(node);
    } catch (_) {
      return false;
    }
  }

  function resolveElementFromEvent(e) {
    let el = null;
    if (
      e &&
      typeof e.clientX === 'number' &&
      typeof e.clientY === 'number' &&
      Number.isFinite(e.clientX) &&
      Number.isFinite(e.clientY) &&
      typeof document.elementFromPoint === 'function'
    ) {
      try {
        el = document.elementFromPoint(e.clientX, e.clientY);
        let depth = 0;
        while (
          el &&
          !isOwnOverlay(el) &&
          el.shadowRoot &&
          typeof el.shadowRoot.elementFromPoint === 'function' &&
          depth < 10
        ) {
          const inner = el.shadowRoot.elementFromPoint(e.clientX, e.clientY);
          if (!inner || inner === el) break;
          el = inner;
          depth++;
        }
      } catch (_) {
        el = null;
      }
    }

    if (!el || isOwnOverlay(el)) {
      el = e && e.target ? e.target : null;
    }
    if (el && el.nodeType === 3) {
      el = el.parentElement;
    }
    if (!el || el.nodeType !== 1 || isOwnOverlay(el)) {
      return null;
    }
    return el;
  }

  function updateHighlight(el) {
    if (!el || el.nodeType !== 1 || isOwnOverlay(el)) {
      box.style.display = 'none';
      badge.style.display = 'none';
      return;
    }
    let rect = null;
    try {
      rect = typeof el.getBoundingClientRect === 'function' ? el.getBoundingClientRect() : null;
    } catch (_) {
      rect = null;
    }
    if (!rect || !Number.isFinite(rect.width) || !Number.isFinite(rect.height)) {
      box.style.display = 'none';
      badge.style.display = 'none';
      return;
    }

    const left = typeof rect.left === 'number' ? rect.left : rect.x || 0;
    const top = typeof rect.top === 'number' ? rect.top : rect.y || 0;
    const width = Math.max(0, rect.width);
    const height = Math.max(0, rect.height);

    box.style.display = 'block';
    box.style.left = left + 'px';
    box.style.top = top + 'px';
    box.style.width = width + 'px';
    box.style.height = height + 'px';

    badge.textContent = safeTagName(el) + ' · ' + Math.round(width) + '×' + Math.round(height);
    badge.style.display = 'block';
    const vh = (typeof window !== 'undefined' && window.innerHeight) || 800;
    const vw = (typeof window !== 'undefined' && window.innerWidth) || 1200;
    const badgeTop = top >= 26 ? top - 24 : Math.min(vh - 24, top + height + 6);
    const badgeLeft = Math.max(4, Math.min(vw - 160, left));
    badge.style.left = badgeLeft + 'px';
    badge.style.top = Math.max(4, badgeTop) + 'px';
  }

  function onPointerMove(e) {
    if (done) return;
    const el = resolveElementFromEvent(e);
    hoveredEl = el;
    updateHighlight(el);
  }

  function onViewportChange() {
    if (done || !hoveredEl) return;
    updateHighlight(hoveredEl);
  }

  function stopEventPropagation(e) {
    if (done || !e.isTrusted) return;
    if (typeof e.stopPropagation === 'function') e.stopPropagation();
    if (typeof e.stopImmediatePropagation === 'function') e.stopImmediatePropagation();
  }

  function onClick(e) {
    if (done) return;
    if (!e || e.isTrusted !== true) {
      return;
    }
    if (typeof e.button === 'number' && e.button !== 0) {
      return;
    }
    if (typeof e.preventDefault === 'function') e.preventDefault();
    if (typeof e.stopPropagation === 'function') e.stopPropagation();
    if (typeof e.stopImmediatePropagation === 'function') e.stopImmediatePropagation();
    const el = resolveElementFromEvent(e);
    if (!el) {
      finish('cancel');
      return;
    }
    const capture = buildCapture(el);
    // Lets the DevTools agent in this world reveal the picked element in its tree.
    try { globalThis.__veloxPicked = new WeakRef(el); } catch (_) {}
    finish('candidate', capture);
  }

  function onContextMenu(e) {
    if (done || !e.isTrusted) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    finish('cancel');
  }

  function onKeyDown(e) {
    if (done || !e.isTrusted) return;
    if (e.key === 'Escape' || e.key === 'Esc' || e.keyCode === 27) {
      if (typeof e.preventDefault === 'function') e.preventDefault();
      if (typeof e.stopPropagation === 'function') e.stopPropagation();
      if (typeof e.stopImmediatePropagation === 'function') e.stopImmediatePropagation();
      finish('cancel');
    }
  }

  function onPointerOut(e) {
    if (e.relatedTarget === null) {
      hoveredEl = null;
      updateHighlight(null);
    }
  }

  const eventTarget = typeof window !== 'undefined' && typeof window.addEventListener === 'function' ? window : document;

  const listeners = [
    [eventTarget, 'pointermove', onPointerMove, { capture: true, passive: true }],
    [eventTarget, 'mousemove', onPointerMove, { capture: true, passive: true }],
    [eventTarget, 'pointerdown', stopEventPropagation, { capture: true, passive: true }],
    [eventTarget, 'mousedown', stopEventPropagation, { capture: true, passive: true }],
    [eventTarget, 'pointerup', stopEventPropagation, { capture: true, passive: true }],
    [eventTarget, 'mouseup', stopEventPropagation, { capture: true, passive: true }],
    [eventTarget, 'click', onClick, { capture: true, passive: false }],
    [eventTarget, 'contextmenu', onContextMenu, { capture: true, passive: false }],
    [eventTarget, 'keydown', onKeyDown, { capture: true, passive: false }],
    [eventTarget, 'scroll', onViewportChange, { capture: true, passive: true }],
    [eventTarget, 'resize', onViewportChange, { capture: false, passive: true }],
    [eventTarget, 'pointerout', onPointerOut, { capture: true, passive: true }],
  ];

  for (let i = 0; i < listeners.length; i++) {
    const [target, type, fn, opts] = listeners[i];
    if (target && typeof target.addEventListener === 'function') {
      target.addEventListener(type, fn, opts);
    }
  }

  function finish(kind, capture) {
    if (done) return;
    done = true;

    for (const [target, type, fn, opts] of listeners) {
      target.removeEventListener(type, fn, opts);
    }
    overlayHost.remove();
    if (kind) report(kind, capture);
  }

  return () => finish();
});
