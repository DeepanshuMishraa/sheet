const button = document.querySelector('button')
const message = document.querySelector('p')
button.onclick = async () => {
  button.disabled = true
  message.textContent = 'Reading page layers…'
  try {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true })
    if (!/^https?:/.test(tab.url)) throw Error('Open an HTTP or HTTPS page first.')
    const [{ result }] = await chrome.scripting.executeScript({ target: { tabId: tab.id }, func: measurePage })
    if (!result) throw Error('Could not measure this page. Try a smaller window.')
    if (result.layers.some(layer => layer.raster)) {
      const data = await chrome.tabs.captureVisibleTab(tab.windowId, { format: 'png' })
      const [current] = await chrome.tabs.query({ active: true, currentWindow: true })
      if (current.id !== tab.id || current.url !== tab.url) throw Error('The tab changed. Try again.')
      result.png = data.split(',')[1]
    }
    message.textContent = 'Saving to Sheet…'
    const response = await fetch('http://127.0.0.1:4100/api/capture', {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(result),
      redirect: 'error', credentials: 'omit'
    }).catch(() => { throw Error('Open Sheet on this computer and try again.') })
    const saved = await response.json()
    if (!response.ok) throw Error(saved.error || 'Update Sheet and try again.')
    message.textContent = 'Saved “' + saved.name + '” in Sheet Home · ' + saved.layers + ' layers, including ' + saved.images + ' images.'
    button.textContent = 'Done'
    button.onclick = () => window.close()
  } catch (error) {
    message.textContent = error.message
  } finally {
    button.disabled = false
  }
}
