const frameAttribute = "data-sheet-play-frame";
const nodeAttribute = "data-sheet-play-id";
const hotspotsAttribute = "data-sheet-play-hotspots";
const hotspotSelector = "a[href],button,input,textarea,select,summary,[data-sheet-play-hit],[data-sheet-play-orbit]";
let showHotspots = false, flash, trail = [];

function post(data) {
  parent.postMessage(data, "*");
}
function reportFrame(event) {
  if (Array.isArray(event?.detail?.trail)) trail = event.detail.trail.slice(-128);
  const frame = document.querySelector("[" + frameAttribute + "]:not([hidden])");
  if (!frame) return;
  post({
    type: "sheet-play-frame",
    frame: frame.getAttribute(nodeAttribute),
    trail,
    size: (frame.getAttribute("data-sheet-play-size") || "").split(",").map(Number),
  });
}
function updateHotspots() {
  document.documentElement.toggleAttribute(hotspotsAttribute, showHotspots || flash !== undefined);
}
window.addEventListener("scroll", () => {
  post({ type: "sheet-play-scroll", position: { x: scrollX, y: scrollY } });
}, { passive: true });
document.addEventListener("sheet-play:navigate", reportFrame);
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
});

function orbitOnDrag(host, defaultOrbit, repaint) {
  const css = getComputedStyle(host);
  let orbit = defaultOrbit.split(",").map(Number);
  for (const [index, name] of ["--3d-orbit-x", "--3d-orbit-y"].entries()) {
    const value = parseFloat(css.getPropertyValue(name));
    if (Number.isFinite(value)) orbit[index] = value;
  }
  if (!orbit.every(Number.isFinite)) return;
  let drag, suppressClick = false;
  host.addEventListener("click", event => {
    if (suppressClick) {
      event.preventDefault();
      event.stopImmediatePropagation();
      suppressClick = false;
    }
  }, { capture: true });
  host.style.cursor = "grab";
  host.addEventListener("pointerdown", event => {
    if (!event.isPrimary || event.button !== 0) return;
    suppressClick = false;
    drag = { id: event.pointerId, x: event.clientX, y: event.clientY };
    host.setPointerCapture(event.pointerId);
    host.style.cursor = "grabbing";
  });
  host.addEventListener("pointercancel", () => {
    drag = undefined;
    host.style.cursor = "grab";
  });
  host.addEventListener("pointerup", event => {
    if (drag?.id !== event.pointerId) return;
    const dx = event.clientX - drag.x, dy = event.clientY - drag.y;
    drag = undefined;
    host.style.cursor = "grab";
    if (Math.hypot(dx, dy) <= 5) return;
    suppressClick = true;
    orbit = [
      ((orbit[0] - dx * .35) % 360 + 540) % 360 - 180,
      Math.min(89, Math.max(-89, orbit[1] - dy * .35)),
    ];
    repaint(orbit);
  });
}

// Scene and shader stills load once the layer becomes visible, including after navigation.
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
    let retries = 0, source = path;
    image.addEventListener("error", () => {
      if (++retries <= 2) setTimeout(() => { image.src = source + "&retry=" + retries; }, retries * 350);
    });
    host.prepend(image);
    image.src = source;
    const orbit = host.getAttribute("data-sheet-play-orbit");
    if (orbit) orbitOnDrag(host, orbit, ([yaw, pitch]) => {
      retries = 0;
      source = path + "&yaw=" + yaw.toFixed(2) + "&pitch=" + pitch.toFixed(2);
      image.src = source;
    });
  }
});
for (const node of document.querySelectorAll("[data-sheet-play-still]")) observer.observe(node);
post({ type: "sheet-play-ready" });
