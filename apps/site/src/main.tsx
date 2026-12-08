import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { App } from './app'
import { FeatureGuide, featureSlug } from './feature-guides'
import { startSound } from './sound'
import '@fontsource/poppins/400.css'
import '@fontsource/poppins/500.css'
import '@fontsource/poppins/600.css'
import './styles.css'

startSound()

const root = document.getElementById('root')
if (!root) throw new Error('index.html is missing #root, so the page has nowhere to mount.')

const slug = featureSlug(window.location.pathname)

createRoot(root).render(
  <StrictMode>
    {slug ? <FeatureGuide slug={slug} /> : <App />}
  </StrictMode>,
)
