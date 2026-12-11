// Runs in an isolated world, both via activeTab and the agent's temporary Chrome profile.
// Read-only traversal: no DOM clones, page scripts, network requests or per-node screenshots.
async function measurePage(fullPage = false) {
  await Promise.race([document.fonts.ready, new Promise(resolve => setTimeout(resolve, 1500))])
  const width = innerWidth
  const height = fullPage ? Math.max(innerHeight, document.documentElement.scrollHeight) : innerHeight
  if (width * height > 16000000 || height > 16000) throw Error('Page too tall. Capture the viewport instead.')
  const layers = []
  // When the root is transparent Chrome propagates the body background to the viewport.
  const rootStyle = getComputedStyle(document.documentElement)
  const bodyPaint = document.body && rootStyle.backgroundColor === 'rgba(0, 0, 0, 0)' &&
    rootStyle.backgroundImage === 'none' && getComputedStyle(document.body).backgroundColor
  const range = document.createRange()
  const intersects = (a, b) => a.right > b.left && a.bottom > b.top && a.left < b.right && a.top < b.bottom
  const transparent = 'rgba(0, 0, 0, 0)'
  if (bodyPaint && bodyPaint !== transparent) {
    add(null, new DOMRect(0, 0, width, height), 'Page background', { 'background-color': bodyPaint })
  }
  const font = ['font-family', 'font-weight', 'font-style', 'font-size', 'letter-spacing', 'color',
    'text-transform', 'text-decoration-line', 'text-shadow']
  const textStyle = s => Object.fromEntries(font.map(key => [key, s.getPropertyValue(key)]))
  function add(parent, rect, name, styles, text, raster = false) {
    if (layers.length >= 6000) throw Error('Over 6,000 layers. Try a smaller viewport.')
    const { x, y, width, height } = rect
    return layers.push({ parent, x, y, width, height, name, styles, text, raster }) - 1
  }
  // Split only wrapped runs. Binary search for each line break instead of measuring every glyph.
  function lines(node, style, parent, clip) {
    if (!node.data.trim()) return
    const end = node.length
    if (end > 65536) throw Error('Text run too long. Try a different page.')
    for (let start = 0; start < end;) {
      range.setStart(node, start)
      range.setEnd(node, end)
      const rects = range.getClientRects()
      const first = rects[0]
      if (!first) break
      let lo = start + 1, hi = end
      if (rects.length > 1) {
        while (lo < hi) {
          const mid = Math.ceil((lo + hi) / 2)
          range.setEnd(node, mid)
          if ([...range.getClientRects()].some(r => r.top > first.top + first.height / 2)) hi = mid - 1
          else lo = mid
        }
      } else lo = end
      range.setEnd(node, lo)
      let text = node.data.slice(start, lo)
      start = lo
      if (!text.trim()) continue
      // Anchor the first painted glyph. Leading whitespace can collapse at a wrap.
      if (!style.whiteSpace.startsWith('pre') && style.whiteSpace !== 'break-spaces') {
        text = text.trimStart()
        range.setStart(node, lo - text.length)
        text = text.trimEnd()
        range.setEnd(node, range.startOffset + text.length)
        text = text.replace(/[ \t\r\n]+/g, ' ')
      }
      const rect = range.getBoundingClientRect()
      if (!rect.width || !rect.height || !intersects(rect, clip)) continue
      const styles = textStyle(style)
      styles['line-height'] = rect.height + 'px'
      styles['white-space'] = 'pre'
      add(parent, rect, text.trim().slice(0, 60), styles, text)
    }
  }
  function visit(el, parent, clip, depth) {
    if (depth > 100) throw Error('This page is nested too deeply.')
    const s = getComputedStyle(el)
    if (s.display === 'none' || s.opacity === '0' || s.contentVisibility === 'hidden') return
    const r = el.getBoundingClientRect()
    const visible = s.visibility === 'visible' && r.width > 0 && r.height > 0 && intersects(r, clip)
    // Viewport overflow propagates from body. An absolute app shell can leave both roots 0px tall.
    const clips = el !== document.documentElement && el !== document.body && s.overflowX !== 'visible'
    if (clips && !intersects(r, clip)) return
    if (clips) clip = { left: Math.max(r.left, clip.left), top: Math.max(r.top, clip.top),
      right: Math.min(r.right, clip.right), bottom: Math.min(r.bottom, clip.bottom) }
    const tag = el.localName
    if (visible) {
      const styles = {}
      const name = el.getAttribute('aria-label')?.slice(0, 80) || el.id.slice(0, 80) || tag
      const media = ['svg', 'img', 'canvas', 'video', 'iframe', 'object', 'embed'].includes(tag)
      const generated = !el.hasChildNodes() && ['::before', '::after'].some(p => !['none', 'normal'].includes(getComputedStyle(el, p).content))
      const bitmap = media || generated || s.backgroundImage !== 'none' && !el.hasChildNodes()
      if (s.zIndex !== 'auto') styles['z-index'] = s.zIndex
      if (bitmap) {
        add(parent, r, name, styles, undefined, true)
        return
      }
      if (s.backgroundColor !== transparent && !(el === document.body && bodyPaint)) styles['background-color'] = s.backgroundColor
      if (s.backgroundImage.startsWith('linear-gradient(')) styles['background-image'] = s.backgroundImage
      if (s.opacity !== '1') styles.opacity = s.opacity
      if (s.boxShadow !== 'none') styles['box-shadow'] = s.boxShadow
      if (clips) styles.overflow = 'hidden'
      for (const corner of ['top-left', 'top-right', 'bottom-left', 'bottom-right']) {
        const key = 'border-' + corner + '-radius'
        if (s.getPropertyValue(key) !== '0px') styles[key] = s.getPropertyValue(key)
      }
      for (const side of ['top', 'right', 'bottom', 'left']) {
        const key = 'border-' + side
        if (s.getPropertyValue(key + '-width') !== '0px') {
          for (const attr of ['width', 'color', 'style']) styles[key + '-' + attr] = s.getPropertyValue(key + '-' + attr)
        }
      }
      // A submit control's static caption is its rendered label. Never read live input values.
      if (tag === 'input' && ['submit', 'button', 'reset'].includes(el.type)) {
        const label = el.getAttribute('value')
        if (label) {
          Object.assign(styles, textStyle(s), { 'text-align': 'center', 'white-space': 'pre',
            'line-height': Math.max(1, r.height - parseFloat(s.borderTopWidth) - parseFloat(s.borderBottomWidth)) + 'px' })
          add(parent, r, label.slice(0, 60), styles, label)
          return
        }
      }
      if (tag === 'input' && el.matches(':placeholder-shown') && el.placeholder.trim()) {
        const inset = parseFloat(s.paddingLeft) + parseFloat(s.borderLeftWidth)
        const placeholder = getComputedStyle(el, '::placeholder')
        const field = add(parent, r, name, styles)
        const area = new DOMRect(r.left + inset, r.top, Math.max(1, r.width - inset), r.height)
        add(field, area, 'Placeholder', { ...textStyle(placeholder), 'line-height': r.height + 'px', 'white-space': 'pre' }, el.placeholder)
        return
      }
      if (Object.keys(styles).length || el.childElementCount > 1 || ['header','main','section','nav','footer','button'].includes(tag)) {
        parent = add(parent, r, name, styles)
      }
    }
    // Skip fields, editable content and their descendants.
    if (['input', 'textarea', 'select'].includes(tag) || el.isContentEditable) return
    const children = tag === 'slot' ? el.assignedNodes({ flatten: true }) : (el.shadowRoot || el).childNodes
    for (const child of children) {
      if (child.nodeType === 1) visit(child, parent, clip, depth + 1)
      else if (child.nodeType === 3 && s.visibility === 'visible') lines(child, s, parent, clip)
    }
  }
  visit(document.documentElement, null, new DOMRect(0, 0, width, height), 0)
  return { width, height, name: document.title.slice(0, 120) || location.hostname, layers }
}
