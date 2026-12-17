// The page side of the WebKit shim (plan B2): DOM node ids, the raw facts of the accessibility tree, hit tests and
// boxes, the console and network events, HTML5 drag and drop. Installed at document start in every frame, and run
// again before each DOM method (it keeps the first copy). It never reads a password field's value.
(() => {
  const KEY = Symbol.for('tjommie.dom');
  if (globalThis[KEY]) return;
  const handler = globalThis.webkit && webkit.messageHandlers && webkit.messageHandlers.tjBinding;
  const post = handler ? handler.postMessage.bind(handler) : () => {};
  const send = (event, params) => {
    try { post(JSON.stringify({event, params})); } catch (_) {}
  };

  // Node ids: a page-lifetime number for each node, held weakly both ways.
  const ids = new WeakMap();
  const nodes = new Map();
  let next = 1;
  const id = (node) => {
    let known = ids.get(node);
    if (!known) {
      known = next++;
      ids.set(node, known);
      nodes.set(known, new WeakRef(node));
    }
    return known;
  };
  const node = (known) => {
    const found = nodes.get(Number(known));
    const value = found && found.deref();
    if (!value) throw new Error('No node with given id found');
    return value;
  };

  const SKIP = new Set(['script', 'style', 'template', 'noscript', 'head', 'meta', 'link', 'title', 'base']);
  const hidden = (element) => {
    if (element.hidden || element.getAttribute('aria-hidden') === 'true') return true;
    const style = getComputedStyle(element);
    return style.display === 'none' || style.visibility === 'hidden' || style.visibility === 'collapse';
  };
  const clean = (text) => String(text || '').replace(/\s+/g, ' ').trim().slice(0, 1000);
  const text = (element) => {
    if (element.localName === 'input' && element.type === 'password') return '';
    return clean(element.innerText !== undefined ? element.innerText : element.textContent);
  };
  const byIds = (list) => clean(list.split(/\s+/).map((ref) => {
    const target = document.getElementById(ref);
    return target ? text(target) : '';
  }).join(' '));
  // Roles whose name comes from their content (a subset of ARIA's "name from content").
  const CONTENT = new Set(['a', 'button', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'option', 'summary', 'legend', 'th', 'td',
    'li', 'label', 'caption', 'figcaption', 'dt', 'dd']);
  const name = (element) => {
    const labelledby = element.getAttribute('aria-labelledby');
    if (labelledby) {
      const named = byIds(labelledby);
      if (named) return named;
    }
    const aria = clean(element.getAttribute('aria-label'));
    if (aria) return aria;
    if (element.labels && element.labels.length) {
      const labelled = clean([...element.labels].map(text).join(' '));
      if (labelled) return labelled;
    }
    const tag = element.localName;
    if (tag === 'img' || (tag === 'input' && element.type === 'image') || tag === 'area') {
      const alt = clean(element.getAttribute('alt'));
      if (alt) return alt;
    }
    if (tag === 'input' && ['button', 'submit', 'reset'].includes(element.type)) {
      return clean(element.value) || (element.type === 'submit' ? 'Submit' : element.type === 'reset' ? 'Reset' : '');
    }
    if (tag === 'fieldset') {
      const legend = element.querySelector(':scope > legend');
      if (legend) return text(legend);
    }
    if (tag === 'table') {
      const caption = element.querySelector(':scope > caption');
      if (caption) return text(caption);
    }
    if (CONTENT.has(tag) || ['button', 'link', 'tab', 'menuitem', 'option', 'heading'].includes(element.getAttribute('role'))) {
      const content = text(element);
      if (content) return content;
    }
    const title = clean(element.getAttribute('title'));
    if (title) return title;
    return clean(element.getAttribute('placeholder'));
  };

  // The tree's raw facts; Rust gives each its role (`dom_shim.rs`). `depth` bounds how deep it goes.
  const ax = (depth, limit) => {
    const out = [];
    const walk = (current, level) => {
      if (out.length >= limit) return null;
      if (current.nodeType === Node.TEXT_NODE) {
        const words = clean(current.data);
        if (!words) return null;
        const fact = {id: id(current), tag: '#text', name: words, children: []};
        out.push(fact);
        return fact.id;
      }
      if (current.nodeType !== Node.ELEMENT_NODE) return null;
      const tag = current.localName;
      if (SKIP.has(tag) || hidden(current)) return null;
      if (tag === 'input' && current.type === 'hidden') return null;
      const fact = {id: id(current), tag, name: '', children: []};
      out.push(fact);
      const role = current.getAttribute('role');
      if (role) fact.role = role.trim().split(/\s+/)[0];
      fact.name = name(current);
      if (tag === 'input') fact.type = (current.type || 'text').toLowerCase();
      if (tag === 'a' && current.hasAttribute('href')) fact.href = true;
      if (/^h[1-6]$/.test(tag)) fact.level = Number(tag[1]);
      const ariaLevel = current.getAttribute('aria-level');
      if (ariaLevel) fact.level = Number(ariaLevel);
      if (tag === 'select') {
        fact.multiple = current.multiple;
        fact.size = current.size || 0;
        const chosen = current.selectedOptions && current.selectedOptions[0];
        if (chosen) fact.value = clean(chosen.label || chosen.text);
      } else if (fact.type === 'password') {
        fact.password = true;
      } else if (tag === 'textarea' || (tag === 'input' && !['checkbox', 'radio', 'button', 'submit', 'reset', 'image', 'file'].includes(fact.type))) {
        fact.value = String(current.value).slice(0, 1000);
      } else if (current.isContentEditable && current.getAttribute('contenteditable') !== null) {
        fact.editable = true;
      }
      if (tag === 'input' && (fact.type === 'checkbox' || fact.type === 'radio')) fact.checked = current.indeterminate ? 'mixed' : current.checked;
      const checked = current.getAttribute('aria-checked');
      if (checked) fact.checked = checked === 'mixed' ? 'mixed' : checked === 'true';
      if (current.disabled || current.getAttribute('aria-disabled') === 'true') fact.disabled = true;
      const expanded = current.getAttribute('aria-expanded');
      if (expanded) fact.expanded = expanded === 'true';
      if (tag === 'details') fact.expanded = current.open;
      if (tag === 'option') fact.selected = current.selected;
      const selected = current.getAttribute('aria-selected');
      if (selected) fact.selected = selected === 'true';
      if (current.readOnly || current.getAttribute('aria-readonly') === 'true') fact.readonly = true;
      if (current.required || current.getAttribute('aria-required') === 'true') fact.required = true;
      if (level < depth) {
        const children = current.shadowRoot ? [...current.shadowRoot.childNodes] : [];
        const slotted = tag === 'slot' ? current.assignedNodes({flatten: true}) : [];
        for (const child of [...children, ...slotted, ...(current.shadowRoot ? [] : current.childNodes)]) {
          const childId = walk(child, level + 1);
          if (childId) fact.children.push(childId);
        }
      }
      return fact.id;
    };
    const root = {id: id(document), tag: '#document', name: clean(document.title), children: []};
    out.push(root);
    const top = document.body || document.documentElement;
    if (top) {
      const childId = walk(top, 1);
      if (childId) root.children.push(childId);
    }
    return out;
  };

  // The deepest element at a point of the page (`DOM.getNodeForLocation` takes page coordinates).
  const hit = (pageX, pageY) => {
    let found = document.elementFromPoint(pageX - scrollX, pageY - scrollY);
    while (found && found.shadowRoot) {
      const inner = found.shadowRoot.elementFromPoint(pageX - scrollX, pageY - scrollY);
      if (!inner || inner === found) break;
      found = inner;
    }
    return found ? id(found) : null;
  };

  // The content box of an element, as a quad in the viewport's coordinates (`DOM.getBoxModel`).
  const box = (element) => {
    if (!element.getBoundingClientRect) return null;
    const rect = element.getBoundingClientRect();
    if (!rect.width && !rect.height && !element.getClientRects().length) return null;
    const style = getComputedStyle(element);
    const px = (value) => parseFloat(value) || 0;
    const left = rect.left + px(style.borderLeftWidth) + px(style.paddingLeft);
    const top = rect.top + px(style.borderTopWidth) + px(style.paddingTop);
    const right = rect.right - px(style.borderRightWidth) - px(style.paddingRight);
    const bottom = rect.bottom - px(style.borderBottomWidth) - px(style.paddingBottom);
    return [left, top, right, top, right, bottom, left, bottom];
  };

  // The file input the page last opened a chooser for (WebKit's open panel names no element).
  let lastFile = null;
  addEventListener('click', (event) => {
    const target = event.composedPath ? event.composedPath()[0] : event.target;
    if (target && target.localName === 'input' && target.type === 'file') lastFile = new WeakRef(target);
  }, true);
  const fileInput = () => {
    const input = lastFile && lastFile.deref();
    return input ? id(input) : null;
  };

  // Console and errors, as `Runtime.consoleAPICalled` and `Runtime.exceptionThrown`.
  const describe = (value) => {
    const type = typeof value;
    if (value === null) return {type: 'object', subtype: 'null', value: null};
    if (type === 'string' || type === 'number' || type === 'boolean') return {type, value};
    if (type === 'undefined') return {type};
    try {
      if (value instanceof Error) return {type: 'object', subtype: 'error', description: String(value.stack || value)};
      return {type, description: type === 'object' ? JSON.stringify(value).slice(0, 2000) : String(value)};
    } catch (_) {
      return {type, description: Object.prototype.toString.call(value)};
    }
  };
  const KINDS = {log: 'log', info: 'info', warn: 'warning', error: 'error', debug: 'debug'};
  for (const [method, kind] of Object.entries(KINDS)) {
    const original = console[method];
    if (typeof original !== 'function') continue;
    console[method] = function (...args) {
      send('Runtime.consoleAPICalled', {type: kind, args: args.map(describe), timestamp: Date.now()});
      return original.apply(this, args);
    };
  }
  const thrown = (message, error) => send('Runtime.exceptionThrown', {
    timestamp: Date.now(),
    exceptionDetails: {text: 'Uncaught', exception: {description: String(error && error.stack ? error.stack : error || message)}},
  });
  addEventListener('error', (event) => {
    if (event.target === window || event.target === undefined) thrown(event.message, event.error);
  });
  addEventListener('unhandledrejection', (event) => thrown('Uncaught (in promise)', event.reason));

  // Network: the document and subresources from Resource Timing; fetch and XHR from wrappers, with text bodies.
  // Subresource bodies other than fetch and XHR, and their headers, are not available (plan §2, owner Q3).
  const BODY_LIMIT = 1000000;
  const bodies = new Map();
  let request = 1;
  const keepBody = (requestId, body) => {
    bodies.set(requestId, String(body).slice(0, BODY_LIMIT));
    while (bodies.size > 100) bodies.delete(bodies.keys().next().value);
  };
  const headerObject = (headers) => {
    const out = {};
    try { new Headers(headers || {}).forEach((value, key) => { out[key] = value; }); } catch (_) {}
    return out;
  };
  const begin = (type, url, method, headers) => {
    const requestId = 'tj-' + request++;
    send('Network.requestWillBeSent', {requestId, type, request: {url: String(url), method: method || 'GET', headers: headerObject(headers)}});
    return requestId;
  };
  const answer = (requestId, status, headers) => send('Network.responseReceived', {requestId, response: {status, headers}});
  if (typeof fetch === 'function') {
    const original = fetch;
    globalThis.fetch = function (input, init) {
      let url = input;
      let method = init && init.method;
      let headers = init && init.headers;
      try {
        if (input instanceof Request) {
          url = input.url;
          method = method || input.method;
          headers = headers || input.headers;
        }
        url = new URL(String(url), location.href).href;
      } catch (_) {}
      const requestId = begin('Fetch', url, method, headers);
      return original.apply(this, arguments).then((response) => {
        answer(requestId, response.status, headerObject(response.headers));
        response.clone().text().then((body) => keepBody(requestId, body), () => {});
        return response;
      });
    };
  }
  if (typeof XMLHttpRequest === 'function') {
    const open = XMLHttpRequest.prototype.open;
    const sendRequest = XMLHttpRequest.prototype.send;
    const setHeader = XMLHttpRequest.prototype.setRequestHeader;
    const facts = new WeakMap();
    XMLHttpRequest.prototype.open = function (method, url) {
      let full = url;
      try { full = new URL(String(url), location.href).href; } catch (_) {}
      facts.set(this, {method, url: full, headers: {}});
      return open.apply(this, arguments);
    };
    XMLHttpRequest.prototype.setRequestHeader = function (key, value) {
      const known = facts.get(this);
      if (known) known.headers[key] = value;
      return setHeader.apply(this, arguments);
    };
    XMLHttpRequest.prototype.send = function () {
      const known = facts.get(this);
      if (known) {
        const requestId = begin('XHR', known.url, known.method, known.headers);
        this.addEventListener('loadend', () => {
          const headers = {};
          for (const line of (this.getAllResponseHeaders() || '').trim().split(/[\r\n]+/)) {
            const at = line.indexOf(':');
            if (at > 0) headers[line.slice(0, at).trim()] = line.slice(at + 1).trim();
          }
          answer(requestId, this.status, headers);
          if (this.responseType === '' || this.responseType === 'text') keepBody(requestId, this.responseText);
        });
      }
      return sendRequest.apply(this, arguments);
    };
  }
  const TYPES = {img: 'Image', image: 'Image', script: 'Script', link: 'Stylesheet', css: 'Stylesheet', iframe: 'Document',
    font: 'Font', video: 'Media', audio: 'Media', beacon: 'Ping'};
  const timing = (entry) => {
    if (entry.initiatorType === 'fetch' || entry.initiatorType === 'xmlhttprequest') return;
    const document = entry.entryType === 'navigation';
    const requestId = document ? 'tj-document' : begin(TYPES[entry.initiatorType] || 'Other', entry.name, 'GET');
    if (document) send('Network.requestWillBeSent', {requestId, type: 'Document', request: {url: entry.name, method: 'GET', headers: {}}});
    answer(requestId, entry.responseStatus || 200, {});
  };
  if (typeof PerformanceObserver === 'function' && window === top) {
    try {
      new PerformanceObserver((list) => list.getEntries().forEach(timing)).observe({type: 'resource', buffered: true});
      new PerformanceObserver((list) => list.getEntries().forEach(timing)).observe({type: 'navigation', buffered: true});
    } catch (_) {}
  }
  const body = (requestId) => {
    if (requestId === 'tj-document') return document.documentElement ? document.documentElement.outerHTML.slice(0, BODY_LIMIT) : '';
    if (!bodies.has(requestId)) throw new Error('No resource with given identifier found');
    return bodies.get(requestId);
  };

  // HTML5 drag and drop at a viewport point, with one DataTransfer for the whole gesture (untrusted events).
  let carried = null;
  const drag = (type, x, y, items, files) => {
    const target = document.elementFromPoint(x, y);
    if (!target) return false;
    if (type === 'dragEnter' || !carried) {
      carried = new DataTransfer();
      for (const item of items || []) carried.setData(item.mimeType, item.data);
      for (const file of files || []) {
        const bytes = Uint8Array.from(atob(file.data), (c) => c.charCodeAt(0));
        carried.items.add(new File([bytes], file.name, {type: file.type || ''}));
      }
    }
    const event = new DragEvent(type === 'dragEnter' ? 'dragenter' : type === 'dragOver' ? 'dragover' : 'drop', {
      bubbles: true, cancelable: true, composed: true, clientX: x, clientY: y, dataTransfer: carried,
    });
    if (!event.dataTransfer) Object.defineProperty(event, 'dataTransfer', {value: carried});
    target.dispatchEvent(event);
    if (type === 'drop') carried = null;
    return true;
  };

  // HTML5 drag and drop from a mouse drag (`down`, `move`, `up` at viewport points). The helper blocks WebKit's native
  // drag session, so the drag events are made here: `dragstart` on the draggable under the press, then `dragenter`,
  // `dragover`, `dragleave` as the pointer moves, `drop` where it is released if the target accepted it, `dragend`.
  // If WebKit already fired a trusted `dragstart`, the data the page put in it is carried over.
  let pointer = null;
  let native = null;
  addEventListener('dragstart', (event) => {
    if (!event.isTrusted || !pointer || !event.dataTransfer) return;
    native = new DataTransfer();
    for (const type of event.dataTransfer.types) {
      if (type !== 'Files') native.setData(type, event.dataTransfer.getData(type));
    }
  });
  const fire = (target, type, x, y, data) => {
    const event = new DragEvent(type, {
      bubbles: true, cancelable: type !== 'dragleave' && type !== 'dragend', composed: true,
      clientX: x, clientY: y, dataTransfer: data,
    });
    if (!event.dataTransfer) Object.defineProperty(event, 'dataTransfer', {value: data});
    return target.dispatchEvent(event);
  };
  const pointerDrag = (phase, x, y) => {
    if (phase === 'down') {
      pointer = {x, y, started: false};
      native = null;
      return false;
    }
    if (!pointer) return false;
    const at = document.elementFromPoint(x, y);
    if (phase === 'move') {
      if (!pointer.started) {
        if (Math.hypot(x - pointer.x, y - pointer.y) < 3) return false;
        const under = document.elementFromPoint(pointer.x, pointer.y);
        const source = under && under.closest('[draggable="true"], a[href], img');
        if (!source || source.getAttribute('draggable') === 'false') {
          pointer = null;
          return false;
        }
        pointer.source = source;
        pointer.started = true;
        if (native) {
          pointer.data = native;
        } else {
          pointer.data = new DataTransfer();
          if (source.localName === 'a') {
            pointer.data.setData('text/uri-list', source.href);
            pointer.data.setData('text/plain', source.href);
          } else if (source.localName === 'img' && source.src) {
            pointer.data.setData('text/uri-list', source.src);
          }
          if (!fire(source, 'dragstart', pointer.x, pointer.y, pointer.data)) {
            pointer = null;
            return false;
          }
        }
      }
      fire(pointer.source, 'drag', x, y, pointer.data);
      if (at !== pointer.over) {
        if (at) pointer.accepted = !fire(at, 'dragenter', x, y, pointer.data);
        if (pointer.over) fire(pointer.over, 'dragleave', x, y, pointer.data);
        pointer.over = at;
      }
      if (at) pointer.accepted = !fire(at, 'dragover', x, y, pointer.data);
      return true;
    }
    const held = pointer;
    pointer = null;
    native = null;
    if (!held.started) return false;
    if (at && held.accepted && at === held.over) {
      fire(at, 'drop', x, y, held.data);
    } else if (held.over) {
      fire(held.over, 'dragleave', x, y, held.data);
    }
    fire(held.source, 'dragend', x, y, held.data);
    return true;
  };

  Object.defineProperty(globalThis, KEY, {
    value: Object.freeze({id, node, ax, hit, box, fileInput, body, drag, pointerDrag}),
    configurable: false, enumerable: false, writable: false,
  });
})();
