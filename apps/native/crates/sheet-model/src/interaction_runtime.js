function mountSheetPrototype(
  find = (selector = "") => document.querySelectorAll(selector),
  theme = document.documentElement,
) {
  const attr = "data-sheet-interactions", id = "data-sheet-play-id";
  const items = Array.from(find("[" + id + "]"));
  const nodes = new Map(items.map(node => [node.getAttribute(id), node]));
  const frames = items.filter(node => node.hasAttribute("data-sheet-play-frame"));
  const history = items.slice(0, 0);
  const abort = new AbortController(), options = { signal: abort.signal };
  const actions = new Map();
  let current = frames.find(node => !node.hasAttribute("hidden"));
  let scheduleDelayed = () => {};
  let mode = "";
  const observer = new IntersectionObserver(entries => {
    for (const entry of entries) if (entry.isIntersecting) fire(entry.target, "scrollInto");
  });

  function select(frame = nodes.get(""), transition = "instant") {
    if (!frame) return;
    if (!frames.includes(frame)) {
      frame.scrollIntoView({ block: "nearest" });
      return;
    }
    for (const item of frames) item.toggleAttribute("hidden", item !== frame);
    current = frame;
    if (mode) current.setAttribute("data-theme", mode);
    window.scrollTo(0, 0);
    scheduleDelayed();
    document.dispatchEvent(new CustomEvent("sheet-play:navigate", {
      detail: { frame: frame.getAttribute(id), trail: history.slice(-128).map(item => item.getAttribute(id)) },
    }));
    if (transition !== "instant" && !matchMedia("(prefers-reduced-motion: reduce)").matches) {
      const from = transition === "dissolve" ? { opacity: 0 } : { transform: "translateX(16%)", opacity: .4 };
      frame.animate([from, { transform: "translateX(0)", opacity: 1 }], { duration: 220, easing: "ease-out" });
    }
  }

  function run(action = { kind: "", target: "", frame: "", transition: "instant", name: "", value: "",
    class: "", mode: "", url: "", instance: "", prop: "" }, source = items[0], event = new Event("")) {
    const node = nodes.get(action.target);
    switch (action.kind) {
      case "navigate": {
        const frame = nodes.get(action.frame);
        let from = current ?? source;
        while (!current && from.parentElement?.hasAttribute(id)) from = from.parentElement;
        if (frame && from !== frame) history.push(from);
        select(frame, action.transition);
        break;
      }
      case "back": select(history.pop()); break;
      case "setAttribute": {
        const key = action.name.toLowerCase();
        if (!/^(?:(?:data|aria)-[a-z0-9_-]+|open|hidden|checked|disabled|value)$/.test(key) || key.startsWith("data-sheet-")) break;
        if (node instanceof HTMLInputElement && key === "checked") node.checked = action.value !== null;
        if ((node instanceof HTMLInputElement || node instanceof HTMLTextAreaElement) && key === "value") node.value = action.value ?? "";
        if (action.value === null) node?.removeAttribute(key);
        else node?.setAttribute(key, action.value);
        break;
      }
      case "setVariant": {
        const prop = action.prop.replace(/[A-Z]/g, letter => "-" + letter.toLowerCase());
        if (/^[a-z][a-z0-9_-]*$/.test(prop) && !prop.startsWith("sheet-")) {
          nodes.get(action.instance)?.setAttribute("data-" + prop, action.value);
        }
        break;
      }
      case "toggleClass": if (/^\S+$/.test(action.class)) node?.classList.toggle(action.class); break;
      case "setVariableMode":
        mode = action.mode;
        (current ?? theme).setAttribute("data-theme", mode);
        break;
      case "playAnimation":
        if (node instanceof HTMLElement || node instanceof SVGElement) {
          node.style.animationName = "none";
          void node.getBoundingClientRect();
          node.style.animationName = action.name;
        }
        break;
      case "openUrl":
        if (event.isTrusted && /^(?:https?:\/\/|mailto:)\S+$/.test(action.url)) open(action.url, "_blank", "noopener,noreferrer");
        break;
      case "scrollTo": node?.scrollIntoView({ block: "nearest" }); break;
    }
  }

  function fire(source = items[0], kind = "", event = new Event("")) {
    for (const interaction of actions.get(source) || []) {
      const trigger = interaction.trigger;
      if (trigger.kind === kind && (kind !== "keyDown" || (event instanceof KeyboardEvent && trigger.key === event.key))) {
        if (kind === "click" && /^(navigate|back|openUrl)$/.test(interaction.action.kind)) event.preventDefault();
        run(interaction.action, source, event);
      }
    }
  }

  document.addEventListener("sheet-play:restore-frame", event => {
    if (event instanceof CustomEvent) {
      const frame = nodes.get(event.detail?.frame);
      const trail = event.detail?.trail;
      if (Array.isArray(trail)) {
        history.length = 0;
        for (const key of trail.slice(-128)) {
          const previous = nodes.get(key);
          if (previous && frames.includes(previous)) history.push(previous);
        }
      }
      if (frame && frames.includes(frame)) select(frame);
    }
  }, options);
  const events = new Map([
    ["click", "click"], ["hoverIn", "pointerenter"], ["hoverOut", "pointerleave"],
    ["press", "pointerdown"], ["release", "pointerup"], ["focus", "focus"], ["blur", "blur"], ["keyDown", "keydown"],
  ]);
  for (const node of items) {
    const raw = node.getAttribute(attr);
    if (raw === null) continue;
    let interactions;
    try { interactions = JSON.parse(raw); } catch { continue; }
    if (!Array.isArray(interactions)) continue;
    interactions = interactions.filter(entry => entry?.trigger && entry?.action);
    actions.set(node, interactions);
    if (interactions.some(entry => entry.trigger.kind === "click")
        && !node.matches("a[href],button,input,textarea,select,summary")) {
      if (!node.hasAttribute("tabindex")) node.setAttribute("tabindex", "0");
      if (!node.hasAttribute("role")) node.setAttribute("role", "button");
      node.addEventListener("keydown", event => {
        if (event.target === node && event instanceof KeyboardEvent && !event.repeat && (event.key === "Enter" || event.key === " ")) {
          event.preventDefault();
          fire(node, "click", event);
        }
      }, options);
    }
    for (const kind of new Set(interactions.map(entry => entry.trigger.kind))) {
      const eventName = events.get(kind);
      if (eventName) node.addEventListener(eventName, event => fire(node, kind, event), options);
      if (kind === "scrollInto") observer.observe(node);
    }
  }
  let delayed = new AbortController();
  scheduleDelayed = () => {
    delayed.abort();
    delayed = new AbortController();
    for (const node of items) {
      if (current && node !== current && !current.contains(node)) continue;
      for (const entry of actions.get(node) || []) if (entry.trigger.kind === "afterDelay") {
        const timer = window.setTimeout(() => {
          if (!node.closest("[hidden]")) run(entry.action, node);
        }, entry.trigger.ms);
        delayed.signal.addEventListener("abort", () => clearTimeout(timer), { once: true });
      }
    }
  };
  scheduleDelayed();
  return () => {
    abort.abort();
    delayed.abort();
    observer.disconnect();
  };
}
