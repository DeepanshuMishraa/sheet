// Bundled with the website's locked React packages for offline browser preview.
import { createElement } from "react";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";

const blocked = new Set(["base", "embed", "iframe", "link", "meta", "object", "script", "style"]);
const renamed = {
  class: "className", for: "htmlFor", tabindex: "tabIndex", readonly: "readOnly",
  autofocus: "autoFocus", autocomplete: "autoComplete", colspan: "colSpan",
  rowspan: "rowSpan", maxlength: "maxLength", minlength: "minLength", srcset: "srcSet",
};
const flags = new Set(["autofocus", "checked", "controls", "disabled", "hidden", "inert", "loop",
  "multiple", "muted", "open", "readonly", "required", "reversed", "selected"]);
const voidTags = new Set(["area", "base", "br", "col", "embed", "hr", "img", "input",
  "link", "meta", "param", "source", "track", "wbr"]);

function compile(node, key) {
  if (node.nodeType === Node.TEXT_NODE) return node.textContent;
  if (node.nodeType !== Node.ELEMENT_NODE || blocked.has(node.localName.toLowerCase())) return null;
  const tag = node.localName;
  const props = { key };
  const style = node.getAttribute("style");
  if (style !== null) props.ref = element => { element?.setAttribute("style", style); };
  for (const { name, value } of node.attributes) {
    const lower = name.toLowerCase();
    if (lower.startsWith("on") || lower === "ref" || lower === "key" || lower === "style" || lower === "children"
      || lower === "srcdoc" || lower === "dangerouslysetinnerhtml" || lower === "innerhtml") continue;
    if (lower === "checked" && tag === "input") props.defaultChecked = true;
    else if (lower === "value" && (tag === "input" || tag === "select")) props.defaultValue = value;
    else props[renamed[lower] ?? name] = flags.has(lower) ? true : value;
  }
  if (tag === "textarea") {
    props.defaultValue = node.getAttribute("value") ?? node.textContent;
    delete props.value;
    return createElement(tag, props);
  }
  return createElement(tag, props, ...(voidTags.has(tag) ? [] : Array.from(node.childNodes, compile)));
}

const host = document.getElementById("sheet-react-preview");
if (host instanceof HTMLDivElement) {
  const tree = Array.from(host.childNodes, compile);
  host.replaceChildren();
  const root = createRoot(host);
  flushSync(() => root.render(tree));
}
