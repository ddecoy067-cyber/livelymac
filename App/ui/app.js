"use strict";

const bridge = window.webkit && window.webkit.messageHandlers
  ? window.webkit.messageHandlers.lively
  : null;

function send(message) {
  if (bridge) bridge.postMessage(message);
}

const state = { items: [], presets: [], catalogues: [], thumbs: {} };
// The search and the sort live in this page only.  Python does not save them.
const view = { query: "", sort: "added" };

// ---------------------------------------------------------------- helpers
const $ = (id) => document.getElementById(id);

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function presetColors(item) {
  const preset = state.presets.find((row) => row.id === item.source);
  return preset ? preset.colors : ["#1b1b1f", "#0b0b0e"];
}

function gradientFor(item) {
  const colors = presetColors(item);
  return `linear-gradient(135deg, ${colors.join(", ")})`;
}

function iconFor(kind) {
  return {
    preset: "✦",
    video: "▶",
    image: "▣",
    web: "◎",
  }[kind] || "▣";
}

// ---------------------------------------------------------------- render
// A card is built once and updated in place.  The old code built every card
// again on each state message, so all previews were decoded again and the
// scroll position jumped.
const cards = new Map();      // item id -> the button node

function makeCard(item) {
  const node = el("button", "card");
  node.type = "button";

  const preview = el("div", "preview");
  const title = el("div", "card-title");
  const label = el("span", "");
  const check = el("span", "check", "●");
  title.append(label, check);
  const sub = el("div", "card-sub");
  node.append(preview, title, sub);

  node.addEventListener("click", () => send({ cmd: "activate", id: node.dataset.id }));

  let remove = null;
  if (!item.isBuiltIn) {
    node.addEventListener("contextmenu", (event) => {
      event.preventDefault();
      askRemove(node);
    });
    // A span, not a button: a button inside a button is not valid HTML.
    // The role and the tab stop make it reachable from the keyboard.
    remove = el("span", "remove", "Remove");
    remove.setAttribute("role", "button");
    remove.tabIndex = 0;
    remove.addEventListener("click", (event) => {
      event.stopPropagation();
      askRemove(node);
    });
    remove.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" && event.key !== " ") return;
      event.preventDefault();
      event.stopPropagation();
      askRemove(node);
    });
    node.appendChild(remove);
  }

  node._parts = { preview, label, check, sub, remove, look: null };
  return node;
}

function updateCard(node, item, active) {
  node.dataset.id = item.id;
  node.title = item.name;
  node.classList.toggle("active", active);
  node.classList.toggle("missing", !!item.missing);
  node.setAttribute("aria-pressed", active ? "true" : "false");

  const parts = node._parts;
  parts.label.textContent = item.name;
  parts.check.hidden = !active;
  parts.sub.textContent = item.missing ? "File missing" : subtitle(item);
  if (parts.remove) parts.remove.setAttribute("aria-label", `Remove ${item.name}`);

  const thumb = (item.thumbKey && state.thumbs[item.thumbKey]) || null;
  const look = thumb
    ? "thumb:" + item.thumbKey
    : item.kind === "preset" ? "preset:" + item.source : "glyph:" + item.kind;
  if (parts.look === look) return;      // the preview did not change
  parts.look = look;

  if (thumb) {
    const image = el("img");
    image.src = thumb;
    image.alt = "";
    parts.preview.style.background = "";
    parts.preview.replaceChildren(image);
  } else if (item.kind === "preset") {
    parts.preview.style.background = gradientFor(item);
    parts.preview.replaceChildren(el("span", "glyph", iconFor("preset")));
  } else {
    parts.preview.style.background = "";
    parts.preview.replaceChildren(el("span", "glyph", iconFor(item.kind)));
  }
}

function renderGrid(host, items, active) {
  const live = new Set();
  const nodes = items.map((item) => {
    live.add(item.id);
    let node = cards.get(item.id);
    if (!node) {
      node = makeCard(item);
      cards.set(item.id, node);
    }
    updateCard(node, item, item.id === active);
    return node;
  });

  for (const id of host._shown || []) {
    if (live.has(id)) continue;
    const node = cards.get(id);
    if (node) node.remove();
    cards.delete(id);
  }
  host._shown = live;
  // Move the nodes only when the order really changed.  A needless move
  // drops the keyboard focus and makes the page work harder.
  const sameOrder = host._order && host._order.length === nodes.length &&
    nodes.every((node, index) => node === host._order[index]);
  host._order = nodes;
  if (!sameOrder) host.replaceChildren(...nodes);
}

function subtitle(item) {
  if (item.kind === "preset") return "Preset";
  return { video: "Video", image: "Picture", web: "Web page" }[item.kind] || "Wallpaper";
}

function mineRows() {
  const all = state.items.filter((row) => !row.isBuiltIn);
  const query = view.query.trim().toLowerCase();
  const found = query
    ? all.filter((row) => row.name.toLowerCase().includes(query))
    : all.slice();

  if (view.sort === "name") {
    found.sort((a, b) => a.name.localeCompare(b.name));
  } else if (view.sort === "kind") {
    found.sort((a, b) =>
      subtitle(a).localeCompare(subtitle(b)) || a.name.localeCompare(b.name));
  }
  return { all, found };
}

function render() {
  const active = state.activeID;
  const current = state.items.find((row) => row.id === active);
  $("now").textContent = current
    ? (state.paused ? `Paused: ${current.name}` : `Now showing ${current.name}`)
    : "No wallpaper selected";
  $("pause").textContent = state.paused ? "Resume" : "Pause";
  $("pause").setAttribute("aria-pressed", state.paused ? "true" : "false");

  renderGrid($("presets"), state.items.filter((row) => row.isBuiltIn), active);

  const mine = mineRows();
  renderGrid($("mine"), mine.found, active);
  $("mine-empty").hidden = mine.all.length > 0;
  $("mine-tools").hidden = mine.all.length === 0;
  $("no-match").hidden = !(mine.all.length > 0 && mine.found.length === 0);

  $("clickThrough").checked = !!state.clickThrough;
  $("muteVideo").checked = !!state.muteVideo;
  $("launchAtLogin").checked = !!state.launchAtLogin;
  $("launchAtLogin").disabled = !!state.loginUnavailable;
  $("span").checked = !!state.span;
  $("pauseFullscreen").checked = state.pauseFullscreen !== false;

  // A web page sets its own size, and a preset fills the screen.
  const fixedSize = !!current && (current.kind === "web" || current.kind === "preset");
  $("fit").disabled = fixedSize;
  $("fit").title = fixedSize
    ? (current.kind === "preset"
      ? "A preset fills the screen."
      : "Scaling changes only videos and pictures.")
    : "";

  $("installSaver").textContent = state.saverInstalled
    ? "Update Screen Saver…"
    : "Install Screen Saver…";

  renderFits();
  renderCatalogues();
}

function renderFits() {
  const rows = state.fits || [];
  const signature = rows.map((row) => row.id + ":" + row.label).join("|");
  const fit = $("fit");
  if (signature !== fit._signature) {
    fit._signature = signature;
    fit.replaceChildren(
      ...rows.map((row) => {
        const option = el("option", "", row.label);
        option.value = row.id;
        return option;
      })
    );
  }
  fit.value = state.fit;
}

function renderCatalogues() {
  const host = $("catalogues");
  const rows = state.catalogues || [];
  const signature = rows.map((row) => row.id + ":" + row.links.length).join("|");
  if (host._signature === signature) return;   // the lists do not change
  host._signature = signature;
  host.replaceChildren(
    ...rows.map((row) => {
      const box = el("div", "catalogue");
      box.appendChild(el("h3", "", row.name));
      box.appendChild(el("p", "", row.summary));

      const rowEl = el("div", "row");
      const open = el("button", "", "Open");
      open.type = "button";
      open.addEventListener("click", () => send({ cmd: "openLink", url: row.browse }));
      rowEl.appendChild(open);

      const select = el("select", "links");
      const placeholder = el("option", "", "Browse…");
      placeholder.value = "";
      select.appendChild(placeholder);
      row.links.forEach((link) => {
        const option = el("option", "", link.title);
        option.value = link.url;
        select.appendChild(option);
      });
      select.addEventListener("change", () => {
        if (select.value) send({ cmd: "openLink", url: select.value });
        select.value = "";
      });
      rowEl.appendChild(select);
      box.appendChild(rowEl);
      return box;
    })
  );
}

// ---------------------------------------------------------------- dialog
let dialogMode = null;
let pendingRemove = null;
let lastFocus = null;

function showDialogError(text) {
  const line = $("dialog-error");
  line.textContent = text;
  line.hidden = !text;
}

function openDialog() {
  dialogMode = "web";
  pendingRemove = null;
  lastFocus = document.activeElement;
  $("dialog-title").textContent = "Add a web wallpaper";
  $("dialog-text").textContent =
    "Paste a full https:// address. The page shows behind your desktop icons.";
  $("dialog-input").value = "";
  $("dialog-input").hidden = false;
  $("dialog-ok").textContent = "Add";
  showDialogError("");
  $("dialog").hidden = false;
  $("dialog-input").focus();
}

function askRemove(node) {
  const item = state.items.find((row) => row.id === node.dataset.id);
  if (!item) return;
  dialogMode = "remove";
  pendingRemove = item.id;
  lastFocus = document.activeElement;
  showDialogError("");
  $("dialog-title").textContent = "Remove wallpaper?";
  $("dialog-text").textContent = `“${item.name}” will be removed from the library.`;
  $("dialog-input").hidden = true;
  $("dialog-ok").textContent = "Remove";
  $("dialog").hidden = false;
  $("dialog-ok").focus();
}

function closeDialog() {
  $("dialog").hidden = true;
  dialogMode = null;
  pendingRemove = null;
  showDialogError("");
  // The button that opened the dialog may be gone, for example after Remove.
  if (lastFocus && lastFocus.isConnected && lastFocus.focus) lastFocus.focus();
  lastFocus = null;
}

function acceptDialog() {
  if (dialogMode === "remove" && pendingRemove) {
    send({ cmd: "remove", id: pendingRemove });
  } else if (dialogMode === "web") {
    const value = $("dialog-input").value.trim();
    if (!/^https:\/\/[^\s/]+(\/\S*)?$/i.test(value)) {
      showDialogError("Use a full address that starts with https://");
      $("dialog-input").focus();
      return;
    }
    send({ cmd: "addWeb", url: value });
  }
  closeDialog();
}

// Tab must not leave an open dialog.
function trapFocus(event) {
  if (event.key !== "Tab") return;
  const items = [...$("dialog").querySelectorAll("button, input")].filter(
    (node) => !node.hidden && node.offsetParent !== null
  );
  if (!items.length) return;
  const first = items[0];
  const last = items[items.length - 1];
  if (event.shiftKey && document.activeElement === first) {
    event.preventDefault();
    last.focus();
  } else if (!event.shiftKey && document.activeElement === last) {
    event.preventDefault();
    first.focus();
  }
}

// ---------------------------------------------------------------- toast
let toastTimer = null;

function hideToast() {
  clearTimeout(toastTimer);
  toastTimer = null;
  $("toast").hidden = true;
}

function toast(text) {
  $("toast-text").textContent = text;
  $("toast").hidden = false;
  clearTimeout(toastTimer);
  // Longer text needs more time to read.
  toastTimer = setTimeout(hideToast, 6000 + text.length * 30);
}

// ---------------------------------------------------------------- wiring
$("pause").addEventListener("click", () => send({ cmd: "pause" }));
$("next").addEventListener("click", () => send({ cmd: "next" }));

// Add File… and Add Web Page… live in the footer, so they are always shown.
$("addFile2").addEventListener("click", () => send({ cmd: "addFile" }));
$("addWeb2").addEventListener("click", openDialog);
$("installPack").addEventListener("click", () =>
  send({ cmd: "importPack", mode: "files" }));
$("installFolder").addEventListener("click", () =>
  send({ cmd: "importPack", mode: "folders" }));
$("installSaver").addEventListener("click", () => send({ cmd: "installSaver" }));

$("clickThrough").addEventListener("change", (event) =>
  send({ cmd: "setting", name: "click_through", value: event.target.checked }));
$("muteVideo").addEventListener("change", (event) =>
  send({ cmd: "setting", name: "mute_video", value: event.target.checked }));
$("launchAtLogin").addEventListener("change", (event) =>
  send({ cmd: "setting", name: "launch_at_login", value: event.target.checked }));
$("fit").addEventListener("change", (event) =>
  send({ cmd: "setting", name: "fit", value: event.target.value }));
$("span").addEventListener("change", (event) =>
  send({ cmd: "setting", name: "span", value: event.target.checked }));
$("pauseFullscreen").addEventListener("change", (event) =>
  send({ cmd: "setting", name: "pause_fullscreen", value: event.target.checked }));

$("search").addEventListener("input", (event) => {
  view.query = event.target.value;
  render();
});
$("sort").addEventListener("change", (event) => {
  view.sort = event.target.value;
  render();
});

$("dialog-cancel").addEventListener("click", closeDialog);
$("dialog-ok").addEventListener("click", acceptDialog);
$("dialog").addEventListener("keydown", trapFocus);
$("dialog-input").addEventListener("keydown", (event) => {
  if (event.key === "Enter") acceptDialog();
  if (event.key === "Escape") closeDialog();
});

$("toast-close").addEventListener("click", hideToast);
$("toast-text").addEventListener("click", hideToast);

window.lively = {
  receive(next) {
    // Previews arrive once per file; merge them, do not replace them.
    // Drop the ones whose file left the library, so memory stays small.
    const live = new Set(
      (next.items || []).map((row) => row.thumbKey).filter(Boolean)
    );
    const thumbs = {};
    for (const [key, value] of Object.entries(state.thumbs)) {
      if (live.has(key)) thumbs[key] = value;
    }
    Object.assign(thumbs, next.thumbs || {});
    Object.assign(state, next);
    state.thumbs = thumbs;
    render();
  },
  toast,
};

// Arrow keys move between cards.  Escape closes the dialog.
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && !$("dialog").hidden) {
    closeDialog();
    return;
  }
  const card = event.target.closest && event.target.closest(".card");
  if (!card) return;
  const step = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 }[event.key];
  if (step === undefined) return;
  const list = [...document.querySelectorAll(".grid .card")];
  const index = list.indexOf(card);
  if (index < 0) return;
  event.preventDefault();
  list[(index + step + list.length) % list.length].focus();
});

send({ cmd: "ready" });
