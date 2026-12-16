/* govbot.js 1: the bridge between a dashboard and Govbot Desktop.
   Ship this file unchanged in every dashboard (`govbot dash check` compares it with the app's copy).
   The messages are described in apps/desktop/DASHBOARDS.md section 3; never write them by hand.

   Every call returns a promise. A failed call rejects with an Error that has `.code`
   ("timeout", "no-host", "bad-request", or the host's own: "not-declared", "not-installed",
   "bad-type", ...). No network, no dependencies.

   A busy computer can be slow to answer the first time a dashboard opens, so a request waits 30
   seconds before it gives up ("timeout"). If the data (`hello` or `query`) takes longer than 5
   seconds, the page shows "Still loading..." at the top, so it is never silent; it goes when the
   answers arrive. Style: `.gb-loading` in govbot.css. */
(function (root) {
  "use strict";

  var BRIDGE = 1;

  function create(env) {
    var timeoutMs = env.timeoutMs || 30000;
    var slowMs = env.slowMs || 5000;
    var pending = {};
    var listeners = {};
    var nextId = 0;
    var nextRef = 0;
    var self = { bridge: BRIDGE, info: null };

    function fail(code, message) {
      var e = new Error(message);
      e.code = code;
      return e;
    }

    // "Still loading..." while a data request is slow. One notice for any number of slow requests.
    var slow = 0;
    var note = null;
    function slowOn() {
      var doc = env.document;
      if (!doc || !doc.body || !doc.createElement) return;
      slow++;
      if (note) return;
      // Made empty and filled a moment later: a status that appears with its words already in it is not read out.
      note = doc.createElement("div");
      note.className = "gb-loading";
      note.setAttribute("role", "status");
      doc.body.insertBefore(note, doc.body.firstChild);
      var mine = note;
      env.setTimeout(function () { if (note === mine) mine.textContent = "Still loading\u2026 Govbot is busy getting your data."; }, 50);
    }
    function slowOff() {
      slow--;
      if (slow > 0 || !note) return;
      if (note.parentNode && note.parentNode.removeChild) note.parentNode.removeChild(note);
      note = null;
      slow = 0;
    }

    // Send one request, resolve with the host's result.
    function request(type, fields, ms) {
      return new Promise(function (resolve, reject) {
        var id = "r" + ++nextId;
        var msg = { govbot: BRIDGE, id: id, type: type };
        for (var k in fields) msg[k] = fields[k];
        var counted = false;
        var slowTimer = null;
        // Only the data requests: show, resize and open-sources are quick, and say nothing when they are not.
        if (type === "hello" || type === "query") slowTimer = env.setTimeout(function () { counted = true; slowOn(); }, slowMs);
        function settle() {
          if (slowTimer !== null) env.clearTimeout(slowTimer);
          if (counted) { counted = false; slowOff(); }
        }
        var timer = env.setTimeout(function () {
          delete pending[id];
          settle();
          reject(fail("timeout", "Govbot did not answer '" + type + "' in time."));
        }, ms || timeoutMs);
        pending[id] = { resolve: resolve, reject: reject, timer: timer, settle: settle };
        try {
          env.post(msg);
        } catch (e) {
          env.clearTimeout(timer);
          delete pending[id];
          settle();
          reject(fail("no-host", "This page is not running inside Govbot."));
        }
      });
    }

    function emit(name, data) {
      (listeners[name] || []).slice().forEach(function (fn) {
        try { fn(data); } catch (e) { /* one bad listener must not stop the others */ }
      });
    }

    // Called with every message the page gets. Only the host's own, shaped ones count.
    function receive(source, msg) {
      if (!env.isHost(source) || !msg || typeof msg !== "object" || msg.govbot !== BRIDGE) return;
      if (typeof msg.event === "string") {
        if (msg.event === "theme") applyTheme(msg.data);
        emit(msg.event, msg.data);
        return;
      }
      var p = typeof msg.id === "string" && pending[msg.id];
      if (!p) return; // unknown or already timed out
      env.clearTimeout(p.timer);
      delete pending[msg.id];
      p.settle();
      if (msg.ok === true) p.resolve(msg.result);
      else {
        var er = msg.error || {};
        p.reject(fail(typeof er.code === "string" ? er.code : "error", typeof er.message === "string" ? er.message : "Request failed."));
      }
    }

    function applyTheme(theme) {
      if ((theme === "light" || theme === "dark") && env.document) env.document.documentElement.setAttribute("data-theme", theme);
    }

    self.receive = receive;

    self.on = function (name, fn) {
      (listeners[name] = listeners[name] || []).push(fn);
      return function () {
        listeners[name] = (listeners[name] || []).filter(function (f) { return f !== fn; });
      };
    };

    // hello: who am I, which catalogs are installed, the theme. Done once at load (see `ready`).
    self.hello = function () {
      return request("hello", { bridge: BRIDGE }).then(function (r) {
        self.info = r;
        if (r) applyTheme(r.theme);
        return r;
      });
    };

    self.query = function (catalog, req) {
      if (typeof catalog !== "string" || !catalog) return Promise.reject(fail("bad-request", "query needs a catalog id."));
      if (!req || typeof req !== "object" || typeof req.type !== "string") return Promise.reject(fail("bad-request", "query needs a request with a type."));
      return request("query", { catalog: catalog, request: req });
    };

    self.settings = function () { return request("settings", {}); };

    self.openSources = function (ref) { return request("open-sources", { ref: String(ref) }); };

    self.resize = function (height) {
      var h = typeof height === "number" ? height : env.document ? env.document.documentElement.scrollHeight : 0;
      return request("resize", { height: Math.ceil(h) });
    };

    // Put `value` in `el` and tell the host which rows it came from, so the person can open its
    // sources. `rows` are the row objects a query returned (or their `_id`s). `label` says in
    // words what the point is ("Votes on housing: 41"); it defaults to data-label, then the value.
    self.show = function (el, value, rows, label) {
      var doc = env.document;
      var text = String(value);
      el.textContent = text;
      var ref = el.getAttribute("data-govbot-ref");
      if (!ref) {
        ref = "p" + ++nextRef;
        el.setAttribute("data-govbot-ref", ref);
      }
      var words = label || el.getAttribute("data-label") || text;
      var ids = [];
      (rows || []).forEach(function (r) {
        var id = r && typeof r === "object" ? r._id : r;
        if ((typeof id === "string" || typeof id === "number") && ids.indexOf(id) < 0) ids.push(id);
      });
      var btn = el.nextElementSibling;
      if (!btn || !btn.classList.contains("gb-source") || btn.getAttribute("data-for") !== ref) {
        btn = doc.createElement("button");
        btn.type = "button";
        btn.className = "gb-source";
        btn.setAttribute("data-for", ref);
        btn.textContent = "Source";
        btn.addEventListener("click", function () { self.openSources(ref).catch(function () {}); });
        el.parentNode.insertBefore(btn, el.nextSibling);
      }
      btn.setAttribute("aria-label", "Source for " + words);
      var sent = request("show", { ref: ref, rows: ids, label: words });
      sent.catch(function () {}); // the number stays on screen if the host is away
      return sent;
    };

    // "Check sources" in the tab turns the outlines on and off (css in govbot.css).
    self.on("check", function (d) {
      if (env.document) env.document.documentElement.classList.toggle("gb-check", !!(d && d.on));
    });

    env.listen(receive);
    return self;
  }

  var api = { create: create, BRIDGE: BRIDGE };
  if (typeof module === "object" && module.exports) module.exports = api;

  if (typeof root.addEventListener === "function" && root.document) {
    var g = create({
      document: root.document,
      post: function (m) {
        if (root.parent === root) throw new Error("no host");
        root.parent.postMessage(m, "*"); // the page's origin is opaque; the host checks the sender
      },
      listen: function (fn) { root.addEventListener("message", function (e) { fn(e.source, e.data); }); },
      isHost: function (s) { return s === root.parent && root.parent !== root; },
      setTimeout: function (f, ms) { return root.setTimeout(f, ms); },
      clearTimeout: function (t) { root.clearTimeout(t); }
    });
    g.ready = g.hello();
    g.ready.catch(function () {}); // a missing host is reported by the calls that need it
    root.govbot = g;
  }
})(typeof window !== "undefined" ? window : globalThis);
