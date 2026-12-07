// Velox DevTools page-world helper. Rust wraps this file as
// `const __velox = (() => { <this file> })();` and evaluates it in the page's own world,
// only when the Inspector panel asks (React tree, console, request log, evaluate).
// It is installed once per document under a symbol and reused afterwards.
'use strict';
const KEY = Symbol.for('velox.devtools.page');
const VERSION = 3;
if (window[KEY] && window[KEY].v === VERSION) return window[KEY];

const clip = (s, n) => (s.length > n ? s.slice(0, n) + '…' : s);

// ---------------------------------------------------------------- previews
function preview(value, depth = 1, seen = new Set()) {
  const t = typeof value;
  if (value === null) return 'null';
  if (t === 'undefined') return 'undefined';
  if (t === 'string') return depth < 1 ? JSON.stringify(clip(value, 80)) : (depth === 2 ? clip(value, 4000) : JSON.stringify(clip(value, 200)));
  if (t === 'number' || t === 'boolean') return String(value);
  if (t === 'bigint') return value + 'n';
  if (t === 'symbol') return value.toString();
  if (t === 'function') return 'ƒ ' + (value.name || 'anonymous') + '()';
  if (seen.has(value)) return '[Circular]';
  try {
    if (value instanceof Error) {
      const frames = typeof value.stack === 'string' ? value.stack.split('\n').filter((l) => !/^\s*@?\s*$/.test(l)).slice(0, 6) : [];
      const stack = frames.length ? '\n' + frames.join('\n') : '';
      return clip((value.name || 'Error') + ': ' + value.message + stack, 2000);
    }
    if (typeof Element !== 'undefined' && value instanceof Element) {
      let s = '<' + value.localName;
      if (value.id) s += '#' + value.id;
      if (typeof value.className === 'string' && value.className.trim()) s += '.' + value.className.trim().split(/\s+/).slice(0, 3).join('.');
      return s + '>';
    }
    if (typeof Node !== 'undefined' && value instanceof Node) return value.nodeName;
    if (value instanceof Promise) return 'Promise';
    if (value instanceof Date) return 'Date(' + value.toISOString() + ')';
    if (value instanceof RegExp) return String(value);
    if (value instanceof Map) return 'Map(' + value.size + ')';
    if (value instanceof Set) return 'Set(' + value.size + ')';
    seen.add(value);
    if (Array.isArray(value)) {
      if (depth < 1) return 'Array(' + value.length + ')';
      const items = value.slice(0, 20).map((v) => preview(v, depth - 1, seen));
      return clip('[' + items.join(', ') + (value.length > 20 ? ', …' : '') + ']', 1200);
    }
    if (depth < 1) {
      const name = value.constructor && value.constructor.name;
      return name && name !== 'Object' ? name : '{…}';
    }
    const keys = Object.keys(value);
    const parts = keys.slice(0, 20).map((k) => k + ': ' + preview(value[k], depth - 1, seen));
    const name = value.constructor && value.constructor.name;
    return clip((name && name !== 'Object' ? name + ' ' : '') + '{' + parts.join(', ') + (keys.length > 20 ? ', …' : '') + '}', 1200);
  } catch (_) {
    return '[object]';
  }
}

// ---------------------------------------------------------------- console + requests
const logs = [];
const requests = [];
let seq = 0;
let installed = false;

function callerSite() {
  try {
    const lines = String(new Error().stack || '').split('\n');
    for (const line of lines.slice(3)) {
      const m = line.match(/(https?:\/\/[^\s)]+):(\d+):(\d+)/);
      if (m) return clip(m[1].replace(/[?#].*$/, ''), 300) + ':' + m[2];
    }
  } catch (_) {}
  return '';
}

function push(level, args, extra) {
  logs.push({ seq: ++seq, level, time: Math.round(performance.now()), text: args.map((a, i) => (i === 0 && typeof a === 'string' ? clip(a, 4000) : preview(a, 2))).join(' '), ...extra });
  if (logs.length > 1500) logs.splice(0, logs.length - 1500);
}

function install() {
  if (installed) return;
  installed = true;
  for (const level of ['log', 'info', 'warn', 'error', 'debug', 'trace', 'table', 'dir']) {
    const original = console[level];
    if (typeof original !== 'function') continue;
    console[level] = function (...args) {
      try {
        push(level === 'trace' || level === 'table' || level === 'dir' ? 'log' : level, args,
          level === 'warn' || level === 'error' ? { site: callerSite() } : undefined);
      } catch (_) {}
      return original.apply(this, args);
    };
  }
  window.addEventListener('error', (e) => {
    // Opaque cross-origin errors and failed console input carry no information.
    if (!e.message || (e.message === 'Script error.' && !e.filename)) return;
    push('error', [e.error || e.message], { site: e.filename ? clip(e.filename.replace(/[?#].*$/, ''), 300) + ':' + e.lineno : '', uncaught: true });
  }, true);
  window.addEventListener('unhandledrejection', (e) => {
    push('error', ['Unhandled promise rejection:', e.reason], { uncaught: true });
  });

  // Request log: method and status are missing from Resource Timing.
  const record = (url, method) => {
    const r = { url: clip(String(url), 600), method: String(method || 'GET').toUpperCase(), start: Math.round(performance.now() * 10) / 10, status: 0, end: 0 };
    requests.push(r);
    if (requests.length > 800) requests.shift();
    return r;
  };
  const origFetch = window.fetch;
  if (typeof origFetch === 'function') {
    window.fetch = function (input, init) {
      let r = null;
      try {
        const url = typeof input === 'string' ? input : input && input.url ? input.url : String(input);
        r = record(new URL(url, location.href).href, (init && init.method) || (input && input.method));
      } catch (_) {}
      const p = origFetch.apply(this, arguments);
      if (r) {
        p.then((res) => { r.status = res.status; r.end = Math.round(performance.now() * 10) / 10; },
          () => { r.status = -1; r.end = Math.round(performance.now() * 10) / 10; });
      }
      return p;
    };
  }
  const XHR = window.XMLHttpRequest && window.XMLHttpRequest.prototype;
  if (XHR) {
    const open = XHR.open;
    const send = XHR.send;
    XHR.open = function (method, url) {
      try { this.__veloxReq = { method, url: new URL(url, location.href).href }; } catch (_) {}
      return open.apply(this, arguments);
    };
    XHR.send = function () {
      const info = this.__veloxReq;
      if (info) {
        const r = record(info.url, info.method);
        this.addEventListener('loadend', () => { r.status = this.status || -1; r.end = Math.round(performance.now() * 10) / 10; });
      }
      return send.apply(this, arguments);
    };
  }
}

// ---------------------------------------------------------------- React
const fibers = new Map();
let fiberSeq = 0;
const SAFE_NAME = /^[\w$.()\-: ]{1,100}$/;

function fiberKey(el, prefix) {
  for (const k of Object.keys(el)) if (k.startsWith(prefix)) return k;
  return null;
}

function nameOf(fiber) {
  const type = fiber.type || fiber.elementType;
  let name = null;
  if (typeof type === 'function') name = type.displayName || type.name;
  else if (type && typeof type === 'object') {
    if (type.displayName) name = type.displayName;
    else if (type.render) name = type.render.displayName || type.render.name;
    else if (type.type) name = type.type.displayName || type.type.name;
    else if (type._context) name = (type._context.displayName || 'Context') + (fiber.tag === 10 ? '.Provider' : '.Consumer');
    else if (type.$$typeof && String(type.$$typeof).includes('context')) name = (type.displayName || 'Context') + '.Provider';
  }
  if (fiber.tag === 13) name = 'Suspense';
  if (fiber.tag === 3) name = 'Root';
  if (!name) name = fiber.tag === 11 ? 'ForwardRef' : fiber.tag === 14 || fiber.tag === 15 ? 'Memo' : 'Anonymous';
  name = String(name);
  return SAFE_NAME.test(name) ? name : clip(name.replace(/[^\w$.()\-: ]/g, ''), 100) || 'Anonymous';
}

const COMPONENT_TAGS = new Set([0, 1, 2, 3, 10, 11, 13, 14, 15, 16]);

function findRoots() {
  const roots = new Set();
  const addFromContainer = (el) => {
    const k = fiberKey(el, '__reactContainer$');
    if (k && el[k]) {
      const f = el[k];
      roots.add(f.stateNode && f.stateNode.current ? f.stateNode.current : f);
    }
    if (el._reactRootContainer) {
      const r = el._reactRootContainer._internalRoot || el._reactRootContainer;
      if (r && r.current) roots.add(r.current);
    }
  };
  const candidates = [document.getElementById('root'), document.getElementById('__next'), document.getElementById('app'), document.body, document.documentElement];
  candidates.forEach((el) => el && addFromContainer(el));
  if (!roots.size && document.body) {
    const all = document.body.getElementsByTagName('*');
    for (let i = 0; i < all.length && i < 4000; i++) {
      const el = all[i];
      addFromContainer(el);
      if (roots.size) break;
      const k = fiberKey(el, '__reactFiber$') || fiberKey(el, '__reactInternalInstance$');
      if (k) {
        let f = el[k];
        while (f && f.return) f = f.return;
        if (f && f.stateNode && f.stateNode.current) roots.add(f.stateNode.current);
        break;
      }
    }
  }
  return Array.from(roots);
}

function reactInfo() {
  const info = { framework: '', router: '', dev: false, version: '' };
  try {
    if (window.next && window.next.version) { info.framework = 'Next.js ' + window.next.version; }
    else if (window.__NEXT_DATA__ || document.getElementById('__next')) info.framework = 'Next.js';
    if (info.framework) info.router = self.__next_f ? 'App Router' : window.__NEXT_DATA__ ? 'Pages Router' : '';
    if (!info.framework && window.__remixContext) info.framework = 'Remix';
    if (!info.framework && document.querySelector('script[type="module"][src*="/@vite/client"]')) info.framework = 'Vite';
    const hook = window.__REACT_DEVTOOLS_GLOBAL_HOOK__;
    if (hook && hook.renderers && hook.renderers.size) {
      for (const r of hook.renderers.values()) { if (r && r.version) { info.version = r.version; break; } }
    }
  } catch (_) {}
  return info;
}

function reactTree() {
  fibers.clear();
  fiberSeq = 0;
  const roots = findRoots();
  const nodes = [];
  let suspense = 0, suspended = 0, dev = false;
  for (const root of roots) {
    const stack = [[root, 0, 0]];
    while (stack.length && nodes.length < 6000) {
      const [fiber, depth, parent] = stack.pop();
      let id = parent;
      let nextDepth = depth;
      if (COMPONENT_TAGS.has(fiber.tag)) {
        id = ++fiberSeq;
        fibers.set(id, fiber);
        const node = { id, parent, depth, name: nameOf(fiber), tag: fiber.tag };
        if (fiber.key != null) node.key = clip(String(fiber.key), 60);
        if (fiber.tag === 13) { suspense++; if (fiber.memoizedState !== null) { suspended++; node.suspended = true; } }
        if (fiber._debugOwner || fiber._debugSource || fiber._debugStack) dev = true;
        nodes.push(node);
        nextDepth = depth + 1;
      }
      // Push children in reverse so the first child is visited first.
      const kids = [];
      for (let c = fiber.child; c; c = c.sibling) kids.push(c);
      for (let i = kids.length - 1; i >= 0; i--) stack.push([kids[i], nextDepth, id]);
    }
  }
  return { found: roots.length > 0, nodes, truncated: nodes.length >= 6000, suspense, suspended, ...reactInfo(), dev };
}

function hostNodes(fiber, limit = 30) {
  const out = [];
  const walk = (f) => {
    for (let c = f.child; c && out.length < limit; c = c.sibling) {
      if (c.tag === 5 && c.stateNode && c.stateNode.nodeType === 1) out.push(c.stateNode);
      else walk(c);
    }
  };
  if (fiber.tag === 5 && fiber.stateNode) out.push(fiber.stateNode);
  else walk(fiber);
  return out;
}

function rectOf(fiber) {
  const els = hostNodes(fiber);
  let x1 = Infinity, y1 = Infinity, x2 = -Infinity, y2 = -Infinity;
  for (const el of els) {
    const r = el.getBoundingClientRect();
    if (!r.width && !r.height) continue;
    x1 = Math.min(x1, r.left); y1 = Math.min(y1, r.top); x2 = Math.max(x2, r.right); y2 = Math.max(y2, r.bottom);
  }
  return Number.isFinite(x1) ? { x: x1, y: y1, width: x2 - x1, height: y2 - y1 } : null;
}

function sourceOf(fiber) {
  const s = fiber._debugSource;
  if (s && s.fileName) return clip(String(s.fileName), 300) + ':' + s.lineNumber;
  const stack = fiber._debugStack && fiber._debugStack.stack;
  if (typeof stack === 'string') {
    for (const line of stack.split('\n').slice(1)) {
      if (/react-dom|react\.development|react-jsx|node_modules/.test(line)) continue;
      const m = line.match(/((?:https?|file|webpack[^:]*):\/\/[^\s)]+):(\d+):\d+/);
      if (m) return clip(m[1].replace(/[?#].*$/, ''), 300) + ':' + m[2];
    }
  }
  return '';
}

function hooksOf(fiber) {
  const hooks = [];
  let h = fiber.memoizedState;
  for (let i = 0; h && typeof h === 'object' && i < 60; i++, h = h.next) {
    const ms = h.memoizedState;
    let kind = 'Hook';
    let value = ms;
    if (h.queue && typeof h.queue === 'object' && 'dispatch' in h.queue) kind = h.queue.lastRenderedReducer && h.queue.lastRenderedReducer.name === 'basicStateReducer' ? 'State' : 'Reducer';
    else if (ms && typeof ms === 'object' && 'create' in ms && 'deps' in ms) { kind = 'Effect'; value = ms.deps; }
    else if (ms && typeof ms === 'object' && !Array.isArray(ms) && Object.keys(ms).length === 1 && 'current' in ms) { kind = 'Ref'; value = ms.current; }
    else if (Array.isArray(ms) && ms.length === 2 && (Array.isArray(ms[1]) || ms[1] === null)) { kind = typeof ms[0] === 'function' ? 'Callback' : 'Memo'; value = ms[0]; }
    hooks.push({ kind, value: preview(value, 1) });
  }
  return hooks;
}

function reactInspect(id) {
  const fiber = fibers.get(id);
  if (!fiber) throw new Error('Refresh the component tree.');
  const live = fiber.alternate && fiber.alternate.memoizedProps && fiber.alternate.actualStartTime > (fiber.actualStartTime || 0) ? fiber.alternate : fiber;
  const props = [];
  const mp = live.memoizedProps;
  if (mp && typeof mp === 'object') {
    for (const k of Object.keys(mp).slice(0, 60)) props.push([k, preview(mp[k], 1)]);
  }
  const owners = [];
  for (let o = live._debugOwner, i = 0; o && i < 12; o = o._debugOwner, i++) {
    if (typeof o.tag === 'number') owners.push(nameOf(o));
    else if (o.name) owners.push(String(o.name));
  }
  const state = live.tag === 1 && live.memoizedState && typeof live.memoizedState === 'object'
    ? Object.keys(live.memoizedState).slice(0, 40).map((k) => [k, preview(live.memoizedState[k], 1)])
    : [];
  return {
    id,
    name: nameOf(live),
    key: live.key == null ? null : clip(String(live.key), 80),
    kind: ({ 0: 'Function', 1: 'Class', 3: 'Root', 10: 'Context', 11: 'ForwardRef', 13: 'Suspense', 14: 'Memo', 15: 'Memo', 16: 'Lazy' })[live.tag] || 'Component',
    props,
    hooks: live.tag === 0 || live.tag === 11 || live.tag === 15 ? hooksOf(live) : [],
    state,
    owners,
    source: sourceOf(live),
    renderTime: typeof live.actualDuration === 'number' ? Math.round(live.actualDuration * 100) / 100 : null,
    suspended: live.tag === 13 ? live.memoizedState !== null : undefined,
    rect: rectOf(live),
  };
}

const api = {
  v: VERSION,
  preview,
  run(op, args) {
    switch (op) {
      case 'console-install': install(); return { installed: true };
      case 'console-drain': {
        install();
        const after = Number(args.after) || 0;
        return { logs: logs.filter((l) => l.seq > after).slice(-500), requests: requests.slice(-800) };
      }
      case 'console-clear': logs.length = 0; return true;
      case 'react-tree': return reactTree();
      case 'react-inspect': return reactInspect(Number(args.id));
      case 'react-rect': {
        const f = fibers.get(Number(args.id));
        return f ? { rect: rectOf(f), name: nameOf(f) } : null;
      }
      case 'react-mark': {
        const f = fibers.get(Number(args.id));
        const el = f && hostNodes(f, 1)[0];
        if (!el) return false;
        el.setAttribute('data-velox-reveal', '');
        return true;
      }
      default: throw new Error('Unknown operation.');
    }
  },
};
Object.defineProperty(window, KEY, { value: api, configurable: true });
return api;
