const frameAttribute = "data-sheet-play-frame";
const nodeAttribute = "data-sheet-play-id";
const hotspotsAttribute = "data-sheet-play-hotspots";
const hotspotSelector = "a[href],button,input,textarea,select,summary,[data-sheet-play-hit]";
let showHotspots = false, flash, trail = [];

function post(data) {
  parent.postMessage(data, "*");
}
function parseResize(raw) {
  if (!raw) return null;
  const nums = raw.split(",").map(Number);
  if (nums.length < 4 || nums.some(n => !Number.isFinite(n))) return null;
  return {
    min: [nums[0], nums[1]],
    default: [nums[2], nums[3]],
    max: nums.length >= 6 ? [nums[4], nums[5]] : null,
  };
}
function formatKeyChord(event) {
  if (["Shift", "Control", "Alt", "Meta"].includes(event.key)) return "";
  const parts = [];
  if (event.ctrlKey) parts.push("Ctrl");
  if (event.altKey) parts.push("Alt");
  if (event.shiftKey && (event.key.length > 1 || event.key === " " || event.ctrlKey || event.altKey || event.metaKey)) parts.push("Shift");
  if (event.metaKey) parts.push("Cmd");
  const names = {
    ArrowUp: "↑", ArrowDown: "↓", ArrowLeft: "←", ArrowRight: "→",
    Enter: "↵", Backspace: "⌫", Escape: "Esc", " ": "Space",
  };
  parts.push(names[event.key] || (event.key.length === 1 ? event.key.toUpperCase() : event.key));
  return parts.join("+");
}
function reportFrame(event) {
  if (Array.isArray(event?.detail?.trail)) trail = event.detail.trail.slice(-128);
  const frame = document.querySelector("[" + frameAttribute + "]:not([hidden])");
  if (!frame) return;
  const watchRaw = frame.getAttribute("data-sheet-play-watch");
  const watchRadius = watchRaw !== null ? Number(watchRaw) : null;
  const terminal = frame.getAttribute("data-sheet-play-terminal");
  post({
    type: "sheet-play-frame",
    frame: frame.getAttribute(nodeAttribute),
    trail,
    size: (frame.getAttribute("data-sheet-play-size") || "").split(",").map(Number),
    resize: parseResize(frame.getAttribute("data-sheet-play-resize")),
    watch: Number.isFinite(watchRadius) ? watchRadius : null,
    terminal: terminal || null,
  });
}
function updateHotspots() {
  document.documentElement.toggleAttribute(hotspotsAttribute, showHotspots || flash !== undefined);
}
window.addEventListener("scroll", () => {
  post({ type: "sheet-play-scroll", position: { x: scrollX, y: scrollY } });
}, { passive: true });
document.addEventListener("sheet-play:navigate", reportFrame);
document.addEventListener("keydown", event => {
  const frame = document.querySelector("[" + frameAttribute + "]:not([hidden])");
  if (!frame || !frame.hasAttribute("data-sheet-play-terminal")) return;
  const label = formatKeyChord(event);
  if (label) post({ type: "sheet-play-key", label });
});
document.addEventListener("click", event => {
  if (!(event.target instanceof Element) || !event.target.closest("[" + frameAttribute + "]")
      || event.target.closest(hotspotSelector)) return;
  clearTimeout(flash);
  flash = setTimeout(() => { flash = undefined; updateHotspots(); }, 550);
  updateHotspots();
});
window.addEventListener("message", event => {
  if (event.source !== parent) return;
  if (event.data?.type === "sheet-play-restore") {
    if (typeof event.data.frame === "string") document.dispatchEvent(new CustomEvent("sheet-play:restore-frame", {
      detail: { frame: event.data.frame, trail: event.data.trail },
    }));
    scrollTo(Number(event.data.position?.x) || 0, Number(event.data.position?.y) || 0);
    showHotspots = event.data.hotspots === true;
    updateHotspots();
    reportFrame();
  }
  if (event.data?.type === "sheet-play-hotspots") {
    showHotspots = event.data.show === true;
    updateHotspots();
  }
  if (event.data?.type === "sheet-play-resize") {
    const frame = document.querySelector("[" + frameAttribute + "]:not([hidden])");
    const w = Number(event.data.width), h = Number(event.data.height);
    const expected = typeof event.data.frame === "string" ? event.data.frame : "";
    if (frame instanceof HTMLElement
        && frame.hasAttribute("data-sheet-play-resize")
        && (!expected || frame.getAttribute(nodeAttribute) === expected)
        && w >= 1 && w <= 8192 && h >= 1 && h <= 8192) {
      frame.style.setProperty("width", w + "px", "important");
      frame.style.setProperty("height", h + "px", "important");
    }
  }
  if (event.data?.type === "sheet-play-aod") {
    const frame = document.querySelector("[" + frameAttribute + "]:not([hidden])");
    if (frame instanceof HTMLElement) {
      if (event.data.enabled === true) frame.setAttribute("data-sheet-always-on", "true");
      else frame.removeAttribute("data-sheet-always-on");
    }
  }
  if (event.data?.type === "sheet-play-crown") {
    const frame = document.querySelector("[" + frameAttribute + "]:not([hidden])");
    const dy = Number(event.data.deltaY);
    if (frame && Number.isFinite(dy) && dy !== 0) {
      const hasCrown = node => {
        const raw = node.getAttribute("data-sheet-interactions");
        if (!raw) return false;
        try { return JSON.parse(raw).some(entry => entry?.trigger?.kind === "crown"); } catch { return false; }
      };
      const blocked = '[disabled],[inert],[hidden],[aria-disabled="true"],[data-disabled="true"]';
      let target = null;
      const active = document.activeElement;
      if (active instanceof Element && frame.contains(active)) {
        for (let at = active; at && frame.contains(at); at = at.parentElement) {
          if (!at.closest(blocked) && hasCrown(at)) { target = at; break; }
        }
      }
      if (!target) {
        const candidates = [frame, ...Array.from(frame.querySelectorAll("[data-sheet-interactions]"))];
        target = candidates.find(node => !node.closest(blocked) && hasCrown(node)) || frame;
      }
      const mode = Number(event.data.deltaMode);
      const deltaMode = mode === 1 || mode === 2 ? mode : 0;
      const wheel = new WheelEvent("wheel", { deltaY: dy, deltaMode, bubbles: true, cancelable: true });
      target.dispatchEvent(wheel);
      if (!wheel.defaultPrevented && frame instanceof HTMLElement) {
        frame.scrollBy(0, dy);
      }
    }
  }
  if (event.data?.type === "sheet-play-key-forward") {
    const init = event.data.event;
    if (init && typeof init.key === "string") {
      const frame = document.querySelector("[" + frameAttribute + "]:not([hidden])");
      const active = document.activeElement;
      const target = active instanceof HTMLElement && frame && frame.contains(active) ? active : document;
      target.dispatchEvent(new KeyboardEvent("keydown", {
        key: init.key,
        metaKey: !!init.metaKey,
        ctrlKey: !!init.ctrlKey,
        altKey: !!init.altKey,
        shiftKey: !!init.shiftKey,
        bubbles: true,
        cancelable: true,
      }));
    }
  }
});

// Shader stills load once the layer becomes visible, including after navigation.
const observer = new IntersectionObserver(entries => {
  for (const entry of entries) {
    if (!entry.isIntersecting) continue;
    const host = entry.target;
    const path = host.getAttribute("data-sheet-play-still");
    observer.unobserve(host);
    if (!path) continue;
    if (getComputedStyle(host).position === "static") host.style.position = "relative";
    const image = document.createElement("img");
    image.className = "sheet-play-still";
    image.alt = host.getAttribute("aria-label") || host.getAttribute("data-name") || "";
    image.draggable = false;
    let retries = 0;
    image.addEventListener("error", () => {
      if (++retries <= 2) setTimeout(() => { image.src = path + "&retry=" + retries; }, retries * 350);
    });
    host.prepend(image);
    image.src = path;
  }
});
for (const node of document.querySelectorAll("[data-sheet-play-still]")) observer.observe(node);
post({ type: "sheet-play-ready" });
