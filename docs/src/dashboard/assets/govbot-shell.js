/* ==========================================================================
   Govbot shell — shared interactions for every dashboard page.
   Dependency-free. Every hook is optional: a page that lacks an element
   simply skips that behavior. Theme is light by default (a page can make it dark);
   the reader's choice is remembered in localStorage. To avoid a flash, pages also inline the tiny
   pre-paint snippet below in <head>; this file wires the controls.
   ========================================================================== */
(function () {
  "use strict";
  var root = document.documentElement;
  var STORE = "govbot-theme"; // "light" | "dark" | "system" | absent (the page's default)
  // A page picks its default with <html data-gb-default-theme="dark"> (the sites built on
  // Govbot); Govbot's own pages are light by default.
  var DEFAULT = root.getAttribute("data-gb-default-theme") === "dark" ? "dark" : "light";
  // The choice made on this page, in case storage is blocked (Safari's "Block All
  // Cookies", some in-app browsers): the switch still works until the page is left.
  var picked = null;

  /* ---- skip link ---------------------------------------------------- */
  // "Skip to content" as the page's first stop for keyboard and screen-reader
  // users, past the header and its menus. Its target is the page's <main>, else
  // the first block after the header and drawer. The link lives inside the
  // header (a landmark) rather than loose on <body>. Moves focus without touching
  // the address (pages read their own #hash links). A page that already has
  // one (Know Your Ballot's) keeps its own.
  (function () {
    var header = document.querySelector(".gb-header");
    if (!header || document.querySelector(".gb-skip, .kyb-skip")) return;
    var target = document.querySelector("main");
    if (!target) {
      target = header.nextElementSibling;
      while (target && (/^(SCRIPT|STYLE|LINK|TEMPLATE)$/.test(target.tagName) || target.hasAttribute("data-gb-drawer"))) target = target.nextElementSibling;
    }
    if (!target) return;
    if (!target.hasAttribute("tabindex")) target.setAttribute("tabindex", "-1");
    target.classList.add("gb-skip-target");
    var skip = document.createElement("a");
    skip.className = "gb-skip";
    skip.href = target.id ? "#" + target.id : "#";
    skip.textContent = "Skip to content";
    skip.addEventListener("click", function (e) {
      e.preventDefault();
      target.focus({ preventScroll: true });
      target.scrollIntoView();
    });
    // Inside the banner landmark, so no content sits outside a landmark.
    header.insertBefore(skip, header.firstChild);
  })();

  /* ---- theme -------------------------------------------------------- */
  // Light by default. The header's theme menu offers Light, Dark and Match
  // system; the choice is saved under STORE ("dark" | "system"; nothing saved
  // = light). The pre-paint snippet in each page's <head> applies it before
  // the first paint; this keeps it applied and follows the device while
  // "system" is picked.
  var mqDark = window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : null;
  function mode() {
    if (picked) return picked;
    var m = null;
    try { m = localStorage.getItem(STORE); } catch (e) {}
    return m === "light" || m === "dark" || m === "system" ? m : DEFAULT;
  }
  function applyTheme() {
    var m = mode();
    var dark = m === "dark" || (m === "system" && !!mqDark && mqDark.matches);
    root.setAttribute("data-theme", dark ? "dark" : "light");
    document.querySelectorAll("[data-gb-theme]").forEach(function (box) {
      box.querySelectorAll("[data-theme-icon]").forEach(function (svg) {
        svg.toggleAttribute("hidden", svg.getAttribute("data-theme-icon") !== m); // SVG has no .hidden property
      });
      box.querySelectorAll("[data-gb-theme-set]").forEach(function (b) {
        b.setAttribute("aria-checked", String(b.getAttribute("data-gb-theme-set") === m));
      });
      var btn = box.querySelector("[data-gb-theme-toggle]");
      if (btn) btn.setAttribute("aria-label", "Theme: " + (m === "system" ? "match system" : m));
    });
  }
  function setTheme(m) {
    picked = m;
    try { m === DEFAULT ? localStorage.removeItem(STORE) : localStorage.setItem(STORE, m); } catch (e) {}
    applyTheme();
  }
  if (mqDark) {
    var onOsChange = function () { if (mode() === "system") applyTheme(); };
    mqDark.addEventListener ? mqDark.addEventListener("change", onOsChange) : mqDark.addListener(onOsChange);
  }
  document.querySelectorAll("[data-gb-theme]").forEach(function (box) {
    var btn = box.querySelector("[data-gb-theme-toggle]");
    var menu = box.querySelector(".gb-theme-menu");
    if (!btn || !menu) return;
    var items = [].slice.call(menu.querySelectorAll("[data-gb-theme-set]"));
    function open(show, focusItem) {
      menu.hidden = !show;
      btn.setAttribute("aria-expanded", String(show));
      if (show && focusItem) (menu.querySelector('[aria-checked="true"]') || items[0]).focus();
    }
    btn.addEventListener("click", function (e) { e.stopPropagation(); open(menu.hidden, e.detail === 0); });
    btn.addEventListener("keydown", function (e) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); open(true, true); }
    });
    items.forEach(function (it, i) {
      it.addEventListener("click", function (e) {
        e.stopPropagation();
        setTheme(it.getAttribute("data-gb-theme-set"));
        open(false); btn.focus();
      });
      it.addEventListener("keydown", function (e) {
        var n = { ArrowDown: 1, ArrowUp: -1 }[e.key];
        if (n) { e.preventDefault(); items[(i + n + items.length) % items.length].focus(); }
        else if (e.key === "Escape") { e.preventDefault(); open(false); btn.focus(); }
        else if (e.key === "Tab") open(false);
      });
    });
    document.addEventListener("click", function (e) { if (!box.contains(e.target)) open(false); });
    document.addEventListener("keydown", function (e) { if (e.key === "Escape" && !menu.hidden) { open(false); btn.focus(); } });
  });
  // Sites that load this script by full address but carry an older copy of the
  // header (a bare toggle, no menu) keep a working button: it flips light/dark.
  document.querySelectorAll("[data-gb-theme-toggle]").forEach(function (btn) {
    if (btn.closest("[data-gb-theme]")) return;
    btn.addEventListener("click", function () { setTheme(root.getAttribute("data-theme") === "dark" ? "light" : "dark"); });
  });
  // A page with its own theme switch and none of these controls (Know Your Ballot) keeps
  // its own theme: re-applying Govbot's saved one here undid its choice on load.
  if (document.querySelector("[data-gb-theme], [data-gb-theme-toggle]")) applyTheme();

  /* ---- mobile nav drawer -------------------------------------------- */
  var menuBtn = document.querySelector("[data-gb-menu]");
  var drawer = document.querySelector("[data-gb-drawer]");
  if (menuBtn && drawer) {
    var setOpen = function (open) {
      drawer.classList.toggle("open", open);
      menuBtn.setAttribute("aria-expanded", String(open));
      document.body.style.overflow = open ? "hidden" : "";
    };
    menuBtn.setAttribute("aria-expanded", "false");
    menuBtn.addEventListener("click", function () { setOpen(!drawer.classList.contains("open")); });
    // Close on any link tap — including the icon/description spans inside a group item.
    drawer.addEventListener("click", function (e) { if (e.target.closest && e.target.closest("a")) setOpen(false); });
    // Escape closes the drawer and hands focus back to the button that opened it.
    document.addEventListener("keydown", function (e) {
      if (e.key !== "Escape" || e.defaultPrevented || !drawer.classList.contains("open")) return;
      setOpen(false);
      menuBtn.focus();
    });
  }

  /* ---- back to top -------------------------------------------------- */
  var toTop = document.querySelector("[data-gb-to-top]");
  if (toTop) {
    var onScroll = function () { toTop.classList.toggle("show", window.scrollY > 400); };
    window.addEventListener("scroll", onScroll, { passive: true });
    onScroll();
    toTop.addEventListener("click", function () {
      var reduce = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      window.scrollTo({ top: 0, behavior: reduce ? "auto" : "smooth" });
    });
  }

  /* ---- global-nav mega-menu dropdowns ------------------------------- */
  var dropdowns = document.querySelectorAll("[data-gb-dropdown]");
  function closeDropdowns(except) {
    dropdowns.forEach(function (d) {
      if (d === except) return;
      d.classList.remove("open");
      var t = d.querySelector(".gb-nav-trigger");
      if (t) t.setAttribute("aria-expanded", "false");
    });
  }
  var finePointer = window.matchMedia && window.matchMedia("(pointer: fine)").matches;
  dropdowns.forEach(function (item) {
    var trigger = item.querySelector(".gb-nav-trigger");
    if (!trigger) return;
    var setOpen = function (open) {
      if (open) closeDropdowns(item);
      item.classList.toggle("open", open);
      trigger.setAttribute("aria-expanded", String(open));
    };
    trigger.addEventListener("click", function (e) { e.stopPropagation(); setOpen(!item.classList.contains("open")); });
    if (finePointer) {
      item.addEventListener("mouseenter", function () { setOpen(true); });
      item.addEventListener("mouseleave", function () { setOpen(false); });
    }
  });
  if (dropdowns.length) {
    document.addEventListener("click", function () { closeDropdowns(null); });
    // Escape closes an open dropdown; if focus was inside it, focus returns to its button.
    document.addEventListener("keydown", function (e) {
      if (e.key !== "Escape") return;
      var open = Array.prototype.slice.call(dropdowns).filter(function (d) { return d.classList.contains("open"); })[0];
      if (!open) return;
      var t = open.querySelector(".gb-nav-trigger");
      var inside = open.contains(document.activeElement);
      closeDropdowns(null);
      if (inside && t) t.focus();
    });
  }

  /* ---- a clear (×) button in every search box ------------------------- */
  // Desktop browsers draw their own ×; phones (iOS Safari) don't. So one Govbot × replaces it
  // everywhere (govbot.css hides the native one). It's an absolutely placed sibling of the
  // input — no wrapper, so each page's layout is untouched — placed over the input's right edge
  // each time it's shown. Boxes built later (elections' panel/popup search) join on first focus.
  var CLEAR_SVG = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" ' +
    'stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18"/></svg>';
  function isSearch(el) { return el && el.tagName === "INPUT" && el.type === "search"; }
  function clearBtn(input) {
    var b = input._gbClear;
    if (b && b.isConnected) return b;
    b = document.createElement("button");
    b.type = "button"; b.className = "gb-clear"; b.hidden = true;
    b.setAttribute("aria-label", "Clear search");
    b.innerHTML = CLEAR_SVG;
    b.addEventListener("mousedown", function (e) { e.preventDefault(); }); // keep focus in the box
    b.addEventListener("click", function () {
      input.value = "";
      input.dispatchEvent(new Event("input", { bubbles: true }));
      input.dispatchEvent(new Event("keyup", { bubbles: true })); // mdbook's doc search listens to keyup
      input.focus();
      syncClear(input);
    });
    input.insertAdjacentElement("afterend", b);
    input.classList.add("gb-has-clear");
    input._gbClear = b;
    return b;
  }
  function syncClear(input) {
    var b = clearBtn(input);
    b.hidden = !input.value || input.disabled || !input.offsetParent;
    if (b.hidden) return;
    b.style.left = (input.offsetLeft + input.offsetWidth - b.offsetWidth - 6) + "px";
    b.style.top = (input.offsetTop + (input.offsetHeight - b.offsetHeight) / 2) + "px";
  }
  function syncAllClear() { document.querySelectorAll('input[type="search"]').forEach(syncClear); }
  document.addEventListener("input", function (e) { if (isSearch(e.target)) syncClear(e.target); });
  document.addEventListener("focusin", function (e) { if (isSearch(e.target)) syncClear(e.target); });
  window.addEventListener("resize", syncAllClear);
  window.addEventListener("hashchange", function () { setTimeout(syncAllClear, 0); });
  window.addEventListener("load", syncAllClear);
  syncAllClear();

  /* ---- mark the current page in the shared header + drawer ------------- */
  // The header/drawer are one template on every page (docs/theme/header.html), so the active
  // link is found at runtime: a same-site link whose path matches this page (hash links skipped).
  var here = location.pathname.replace(/index\.html$/, "");
  document.querySelectorAll(".gb-nav a[href], .gb-drawer a[href]").forEach(function (a) {
    if (a.target === "_blank" || a.getAttribute("href").indexOf("#") !== -1 || a.getAttribute("role") === "menuitem") return;
    var u = new URL(a.getAttribute("href"), location.href);
    if (u.origin === location.origin && u.pathname.replace(/index\.html$/, "") === here) {
      a.setAttribute("aria-current", "page");
    }
  });
})();
