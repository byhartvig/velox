(() => {
  'use strict';
  const origin = __VELOX_PREVIEW_ORIGIN__;
  const bridge = window.webkit?.messageHandlers?.veloxPreviewErrors;
  if (!bridge || location.origin !== origin || window !== window.top) return;

  // Bridge batches are capped. The native controller keeps a ring per document.
  const documentId = crypto.randomUUID();
  const post = bridge.postMessage.bind(bridge);
  const encode = JSON.stringify.bind(JSON);
  const pending = [];
  let scheduled = false;
  function flush() {
    scheduled = false;
    if (!pending.length) return;
    try { post(encode({ document: documentId, events: pending.splice(0, 3) })); }
    catch (_) { pending.length = 0; }
    if (pending.length) schedule();
  }
  function schedule() {
    if (scheduled) return;
    scheduled = true;
    setTimeout(flush, 120);
  }
  try { post(encode({ document: documentId })); } catch (_) { return; }

  const clip = (value, limit) => typeof value === 'string' ? value.slice(0, limit) : '';
  function frames(stack, source, line, column) {
    const result = [];
    if (source && line) result.push({ source: clip(source, 750), line, column: column || 0 });
    for (const text of clip(stack, 3500).split('\n')) {
      const match = text.match(/(?:^|[@(\s])((?:https?:\/\/|file:\/\/|webpack-internal:\/\/\/|\/)[^\s)]+):(\d+):(\d+)\)?$/);
      if (match) result.push({ source: clip(match[1], 750), line: Number(match[2]), column: Number(match[3]) });
      if (result.length >= 5) break;
    }
    return result;
  }
  function record(event) {
    if (pending.length === 18) pending.shift();
    pending.push(event);
    schedule();
  }
  function request(raw, method, status) {
    try {
      const url = new URL(raw, location.href);
      if (!['http:', 'https:'].includes(url.protocol)) return;
      // Only origin, method and status cross the native bridge.
      record({ kind: 'request', request: { url: url.origin, method: clip(method, 16).toUpperCase(), status } });
    } catch (_) {}
  }

  window.addEventListener('error', (event) => {
    if (event.message) {
      record({
        kind: 'error',
        message: clip(event.message, 700),
        frames: frames(event.error?.stack, event.filename, event.lineno, event.colno)
      });
    } else {
      const element = event.target;
      const source = element?.currentSrc || element?.src || (element instanceof HTMLLinkElement && element.href);
      if (source) request(source, 'GET', null);
    }
  }, true);
  window.addEventListener('unhandledrejection', (event) => {
    const error = event.reason;
    record({
      kind: 'rejection',
      message: clip(typeof error === 'string' ? error : error?.message, 700),
      frames: frames(error?.stack)
    });
  });
  const originalError = console.error;
  console.error = function (...args) {
    try {
      const value = args[0];
      // Avoid serializing arbitrary objects, formatted arguments or DOM state.
      record({
        kind: 'console',
        message: clip(typeof value === 'string' ? value : value?.message, 700),
        frames: frames(value?.stack || new Error().stack)
      });
    } catch (_) {}
    return Reflect.apply(originalError, this, args);
  };

  const originalFetch = window.fetch;
  if (typeof originalFetch === 'function') window.fetch = function (input, init) {
    let source, method;
    try {
      source = typeof input === 'string' || input instanceof URL ? input : input?.url;
      method = init?.method || input?.method || 'GET';
    } catch (_) {}
    const response = Reflect.apply(originalFetch, this, arguments);
    return response.then(result => {
      if (source && result.status >= 400) request(result.url || source, method, result.status);
      return result;
    }, error => {
      if (source && error?.name !== 'AbortError') request(source, method, null);
      throw error;
    });
  };
  const open = XMLHttpRequest.prototype.open;
  const send = XMLHttpRequest.prototype.send;
  const requests = new WeakMap();
  XMLHttpRequest.prototype.open = function (method, url) {
    const result = Reflect.apply(open, this, arguments);
    requests.set(this, { method, url });
    return result;
  };
  XMLHttpRequest.prototype.send = function () {
    const info = requests.get(this);
    if (info) {
      const done = () => {
        if (this.status >= 400) request(this.responseURL || info.url, info.method, this.status);
      };
      const failed = () => request(info.url, info.method, null);
      const clean = () => {
        this.removeEventListener('load', done);
        this.removeEventListener('error', failed);
        this.removeEventListener('timeout', failed);
      };
      this.addEventListener('load', done, { once: true });
      this.addEventListener('error', failed, { once: true });
      this.addEventListener('timeout', failed, { once: true });
      this.addEventListener('loadend', clean, { once: true });
      try { return Reflect.apply(send, this, arguments); }
      catch (error) { clean(); this.removeEventListener('loadend', clean); throw error; }
    }
    return Reflect.apply(send, this, arguments);
  };
})();
