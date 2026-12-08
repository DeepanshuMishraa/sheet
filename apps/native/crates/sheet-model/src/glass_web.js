// Chromium can use SVG filters on its backdrop. The authored CSS carries the other browsers.
function mountSheetGlass(root = document.documentElement) {
  const doc = root.ownerDocument;
  const browser = doc.defaultView;
  if (!browser) return;
  const view = browser;
  if (!/Chrom(?:e|ium)\//.test(browser.navigator.userAgent) ||
      !CSS.supports("backdrop-filter", "url(#sheet-lens)")) return;

  const svgNS = "http://www.w3.org/2000/svg";
  const svg = doc.createElementNS(svgNS, "svg");
  svg.setAttribute("width", "0");
  svg.setAttribute("height", "0");
  svg.setAttribute("aria-hidden", "true");
  svg.style.position = "absolute";
  const defs = doc.createElementNS(svgNS, "defs");
  svg.append(defs);
  const prefix = "sheet-lens-" + Math.random().toString(36).slice(2) + "-";
  let sequence = 0;
  const filters = new Map();
  const installed = new Map();
  const canvas = doc.createElement("canvas");
  const context = canvas.getContext("2d");
  if (!context) return;
  const painter = context;

  function removeFilter(layer = root.querySelector("*")) {
    if (!(layer instanceof HTMLElement || layer instanceof SVGElement)) return;
    const key = installed.get(layer);
    if (key === undefined) return;
    const filter = filters.get(key);
    if (filter && --filter.uses === 0) {
      filter.el.remove();
      filters.delete(key);
    }
    installed.delete(layer);
    layer.style.removeProperty("--sheet-glass-web-filter");
  }

  function update(layer = root.querySelector("*")) {
    if (!(layer instanceof HTMLElement || layer instanceof SVGElement)) return;
    const css = getComputedStyle(layer);
    if (css.getPropertyValue("--sheet-glass-lens").trim() !== "1") {
      removeFilter(layer);
      return;
    }
    const width = layer.clientWidth;
    const height = layer.clientHeight;
    if (!width || !height) return;
    const radius = css.borderTopLeftRadius.endsWith("%")
      ? Math.min(width, height) * parseFloat(css.borderTopLeftRadius) / 100
      : parseFloat(css.borderTopLeftRadius) || 0;
    const authoredDepth = parseFloat(css.getPropertyValue("--glass-depth"));
    const depth = Number.isFinite(authoredDepth) ? Math.min(40, Math.max(0, authoredDepth)) : 12;
    if (depth === 0) {
      removeFilter(layer);
      return;
    }
    const refraction = Number.parseFloat(css.getPropertyValue("--glass-refraction"));
    const strength = Number.isFinite(refraction) ? Math.max(0, Math.min(1, refraction)) : 0.6;
    const key = [width, height, radius, depth, strength].map(n => Math.round(n * 64)).join("/");
    if (installed.get(layer) === key) return;
    // Shared presets reuse one displacement texture per size and setting.
    removeFilter(layer);
    let filter = filters.get(key);
    if (!filter) {
      const scale = Math.min(1, 128 / Math.max(width, height));
      canvas.width = Math.max(2, Math.ceil(width * scale));
      canvas.height = Math.max(2, Math.ceil(height * scale));
      const data = painter.createImageData(canvas.width, canvas.height);
      const wh = width / 2;
      const hh = height / 2;
      const r = Math.min(wh, hh, radius);
      for (let y = 0; y < canvas.height; y += 1) {
        for (let x = 0; x < canvas.width; x += 1) {
          const px = (x + 0.5) * width / canvas.width - wh;
          const py = (y + 0.5) * height / canvas.height - hh;
          const qx = Math.abs(px) - wh + r;
          const qy = Math.abs(py) - hh + r;
          const dx = Math.max(qx, 0);
          const dy = Math.max(qy, 0);
          const d = Math.hypot(dx, dy) + Math.min(Math.max(qx, qy), 0) - r;
          const edge = Math.min(1, Math.max(0, 1 + d / depth));
          const norm = Math.hypot(dx, dy);
          const nx = (norm ? dx / norm : Number(qx >= qy)) * Math.sign(px);
          const ny = (norm ? dy / norm : Number(qy > qx)) * Math.sign(py);
          const at = (y * canvas.width + x) * 4;
          data.data[at] = 128 - nx * edge * edge * 104;
          data.data[at + 1] = 128 - ny * edge * edge * 104;
          data.data[at + 2] = 128;
          data.data[at + 3] = 255;
        }
      }
      painter.putImageData(data, 0, 0);
      const el = doc.createElementNS(svgNS, "filter");
      el.id = prefix + sequence++;
      for (const [name, value] of Object.entries({ x: "0%", y: "0%", width: "100%", height: "100%", "color-interpolation-filters": "sRGB" })) {
        el.setAttribute(name, value);
      }
      const image = doc.createElementNS(svgNS, "feImage");
      image.setAttribute("href", canvas.toDataURL());
      image.setAttribute("preserveAspectRatio", "none");
      image.setAttribute("result", "lens");
      const map = doc.createElementNS(svgNS, "feDisplacementMap");
      map.setAttribute("in", "SourceGraphic");
      map.setAttribute("in2", "lens");
      map.setAttribute("scale", String(depth * strength * 2));
      map.setAttribute("xChannelSelector", "R");
      map.setAttribute("yChannelSelector", "G");
      el.append(image, map);
      defs.append(el);
      filter = { el, uses: 0 };
      filters.set(key, filter);
    }
    filter.uses += 1;
    installed.set(layer, key);
    layer.style.setProperty("--sheet-glass-web-filter", "url(#" + filter.el.id + ")");
  }

  doc.body.append(svg);
  const observed = new Set();
  const observer = new ResizeObserver(entries => {
    for (const { target } of entries) update(target);
  });
  function refresh() {
    for (const layer of root.querySelectorAll("*")) {
      if (svg.contains(layer)) continue;
      const enabled = getComputedStyle(layer).getPropertyValue("--sheet-glass-lens").trim() === "1";
      if (enabled) {
        if (!observed.has(layer)) {
          observer.observe(layer);
          observed.add(layer);
        }
        update(layer);
      } else if (observed.has(layer)) {
        observer.unobserve(layer);
        observed.delete(layer);
        removeFilter(layer);
      }
    }
    for (const layer of observed) {
      if (!root.contains(layer)) {
        observer.unobserve(layer);
        observed.delete(layer);
        removeFilter(layer);
      }
    }
  }
  let pending = 0;
  function requestRefresh() {
    if (pending) return;
    pending = view.requestAnimationFrame(() => {
      pending = 0;
      refresh();
    });
  }
  const changes = new MutationObserver(records => {
    if (records.some(record => !svg.contains(record.target))) requestRefresh();
  });
  changes.observe(root, { attributes: true, childList: true, subtree: true });
  const lifecycle = new AbortController();
  view.addEventListener("resize", requestRefresh, { signal: lifecycle.signal });
  for (const event of ["pointerover", "pointerout", "pointerdown", "pointerup", "focusin", "focusout", "transitionend", "animationend"]) {
    root.addEventListener(event, requestRefresh, { signal: lifecycle.signal });
  }
  refresh();
  return () => {
    view.cancelAnimationFrame(pending);
    lifecycle.abort();
    changes.disconnect();
    observer.disconnect();
    for (const layer of installed.keys()) removeFilter(layer);
    svg.remove();
  };
}
