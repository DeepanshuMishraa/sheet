let modelViewer;
let splatRenderer;
const cameraKeys = ["orbit-x", "orbit-y", "distance", "fov"];
const cameraDefaults = [25, 15, 3.5, 35];
let cameraSheet;

function prepareCamera(layer, params) {
  if (!cameraSheet) {
    cameraSheet = document.createElement("style");
    const registrations = cameraKeys.map((key, i) =>
      `@property --3d-${key}{syntax:"<number>";inherits:true;initial-value:${cameraDefaults[i]}}`
    );
    const defaults = cameraKeys.map((key, i) =>
      `--3d-${key}:var(--sheet-3d-base-${key},${cameraDefaults[i]})`
    );
    cameraSheet.textContent = registrations.join("") + `:where([data-3d]){${defaults.join(";")}}`;
    // The authored selectors and inline properties retain their cascade priority.
    document.head.prepend(cameraSheet);
  }
  const camera = params.camera || {};
  const supplied = [camera.orbit?.[0], camera.orbit?.[1], camera.distance, camera.fov];
  const base = supplied.map((value, i) => Number.isFinite(value) ? value : cameraDefaults[i]);
  const limits = [[-360, 360], [-89, 89], [0.1, 100], [10, 110]];
  cameraKeys.forEach((key, i) => layer.style.setProperty(`--sheet-3d-base-${key}`, base[i]));
  return () => {
    const style = getComputedStyle(layer);
    return cameraKeys.map((key, i) => {
      const raw = style.getPropertyValue(`--3d-${key}`).trim();
      const number = raw === "" ? base[i] : Number(raw);
      return Math.max(limits[i][0], Math.min(limits[i][1], Number.isFinite(number) ? number : base[i]));
    });
  };
}

function trackCamera(layer, read, update) {
  let old;
  let frame = 0;
  function tick() {
    const values = read();
    if (!old || values.some((value, i) => value !== old[i])) {
      old = values;
      update(values);
    }
    frame = requestAnimationFrame(tick);
  }
  const observer = new IntersectionObserver(([entry]) => {
    cancelAnimationFrame(frame);
    if (entry.isIntersecting) {
      old = undefined;
      tick();
    }
  });
  observer.observe(layer);
  return () => { cancelAnimationFrame(frame); observer.disconnect(); };
}

function mountSheetScenes(root = document, base = location.href) {
  const layers = root.querySelectorAll("[data-3d][data-3d-src]");
  const cleanup = [];
  let mounted = true;
  for (const layer of layers) {
    const src = layer.dataset["3dSrc"];
    if (!src) continue;
    let url;
    try {
      url = new URL(src, base);
    } catch {
      continue;
    }
    if (url.protocol !== "https:" && url.protocol !== "http:" && url.protocol !== "file:") continue;

    let params;
    try {
      params = JSON.parse(layer.dataset["3dParams"] || "{}");
    } catch {
      params = {};
    }
    const render = layer.dataset["3d"] === "model" ? renderModel : renderSplat;
    render(layer, url, params || {}, () => mounted).then(dispose => {
      if (mounted) cleanup.push(dispose);
      else dispose?.();
    }).catch(() => {
      if (!mounted) return;
      const message = document.createElement("span");
      message.textContent = "3D asset unavailable";
      layer.prepend(message);
      cleanup.push(() => message.remove());
    });
  }
  return () => {
    mounted = false;
    for (const dispose of cleanup) dispose?.();
  };
}

function surface(layer, name) {
  const el = document.createElement(name);
  Object.assign(el.style, {
    position: "absolute", inset: "0", width: "100%", height: "100%",
    borderRadius: "inherit", display: "block",
  });
  if (getComputedStyle(layer).position === "static") layer.style.position = "relative";
  return el;
}

async function renderModel(layer, url, params, mounted) {
  modelViewer ??= import("@google/model-viewer");
  await modelViewer;
  if (!mounted()) return;
  const view = surface(layer, "model-viewer");
  const readCamera = prepareCamera(layer, params);
  view.setAttribute("src", url.href);
  view.setAttribute("camera-controls", "");
  view.setAttribute("autoplay", "");
  view.setAttribute("alt", layer.dataset.name || "3D model");
  if (params.autorotate) {
    view.setAttribute("auto-rotate", "");
    view.setAttribute("auto-rotate-delay", "0");
    view.setAttribute("rotation-per-second", `${-params.autorotate * 360}deg`);
  }
  layer.prepend(view);
  function update([yaw, pitch, distance, fov]) {
    const size = view.getDimensions();
    const radius = Math.max(size.x, size.y, size.z) / 2;
    const orbitDistance = radius > 0 ? `${distance * radius}m` : `${distance / 3.5 * 100}%`;
    view.setAttribute("camera-orbit", `${yaw}deg ${90 - pitch}deg ${orbitDistance}`);
    view.setAttribute("field-of-view", `${fov}deg`);
    view.jumpCameraToGoal();
  }
  view.setAttribute("min-field-of-view", "10deg");
  view.setAttribute("max-field-of-view", "110deg");
  view.setAttribute("min-camera-orbit", "auto 1deg 0m");
  view.setAttribute("max-camera-orbit", "auto 179deg 100000000m");
  view.addEventListener("load", () => update(readCamera()), { once: true });
  update(readCamera());
  const stopCamera = trackCamera(layer, readCamera, update);
  return () => { stopCamera(); view.remove(); };
}

async function renderSplat(layer, url, params, mounted) {
  splatRenderer ??= Promise.all([import("three"), import("@sparkjsdev/spark")]);
  const [THREE, { SplatMesh, SparkRenderer }] = await splatRenderer;
  if (!mounted()) return;
  const canvas = surface(layer, "canvas");
  canvas.setAttribute("aria-label", layer.dataset.name || "Gaussian splat");
  const renderer = new THREE.WebGLRenderer({ canvas, alpha: true, antialias: true });
  const scene = new THREE.Scene();
  let wake = () => {};
  const spark = new SparkRenderer({ renderer, onDirty: () => wake() });
  scene.add(spark);
  const format = url.pathname.split(".").pop();
  const mesh = new SplatMesh({ url: url.href, fileType: ["ply", "splat", "spz"].includes(format) ? format : undefined });
  function dispose() {
    spark.dispose();
    mesh.dispose();
    renderer.dispose();
    canvas.remove();
  }
  try {
    await mesh.initialized;
  } catch (err) {
    dispose();
    throw err;
  }
  if (!mounted()) {
    dispose();
    return;
  }
  const bounds = mesh.getBoundingBox();
  const center = bounds.getCenter(new THREE.Vector3());
  const size = bounds.getSize(new THREE.Vector3());
  const extent = Math.max(size.x, size.y, size.z) / 2 || 1;
  mesh.scale.setScalar(1 / extent);
  mesh.position.copy(center).multiplyScalar(-1 / extent);
  scene.add(mesh);
  layer.prepend(canvas);

  const readCamera = prepareCamera(layer, params);
  let cameraValues = readCamera();
  const camera = new THREE.PerspectiveCamera(cameraValues[3], 1, 0.03, 200);
  renderer.setPixelRatio(Math.min(2, devicePixelRatio));
  const start = performance.now();
  function draw(now) {
    const [azimuth, elevation, distance, fov] = cameraValues;
    const pitch = elevation * Math.PI / 180;
    const yaw = azimuth * Math.PI / 180 + (now - start) * (params.autorotate || 0) * Math.PI / 500;
    if (fov !== camera.fov) {
      camera.fov = fov;
      camera.updateProjectionMatrix();
    }
    camera.position.set(Math.sin(yaw) * Math.cos(pitch), Math.sin(pitch), Math.cos(yaw) * Math.cos(pitch)).multiplyScalar(distance);
    camera.lookAt(0, 0, 0);
    renderer.render(scene, camera);
  }
  const resize = new ResizeObserver(([{ contentRect }]) => {
    const width = Math.max(1, contentRect.width);
    const height = Math.max(1, contentRect.height);
    renderer.setSize(width, height, false);
    camera.aspect = width / height;
    camera.updateProjectionMatrix();
    draw(performance.now());
  });
  let visible = false;
  let queued = false;
  wake = () => {
    if (!visible || queued) return;
    queued = true;
    requestAnimationFrame(now => {
      queued = false;
      if (visible) draw(now);
      if (params.autorotate) wake();
    });
  };
  resize.observe(layer);
  const visibility = new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting;
    wake();
  });
  visibility.observe(layer);
  const stopCamera = trackCamera(layer, readCamera, values => {
    cameraValues = values;
    wake();
  });
  return () => {
    visible = false;
    visibility.disconnect();
    resize.disconnect();
    stopCamera();
    dispose();
  };
}
