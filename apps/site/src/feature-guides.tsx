import { REPO } from './download'

const guides = [
  {
    slug: 'play',
    title: 'Play a design while you build it',
    summary: 'Try a prototype in the canvas or open a live browser preview.',
    demo: 'A prototype changes state on click and receives a live copy edit through MCP.',
    steps: [
      ['Select a frame', 'Choose Play above a top-level frame. Try its links, controls, hover states, and animations. Press Escape to return to editing.'],
      ['Check the browser', 'Choose Browser or React above the frame for live updates. Pick a device size in Play and use Compare to see the native and browser versions side by side.'],
      ['Link a flow', 'Ask your agent to wire a button to another frame with setInteractions. Reopen the start frame to try the flow from the beginning.'],
    ],
  },
  {
    slug: 'review',
    title: 'Review a design on the canvas',
    summary: 'Pin feedback where it belongs, then review the agent’s proposed fix.',
    demo: 'Open a pinned request, compare its proposed changes, and apply the fix.',
    steps: [
      ['Leave feedback', 'Press C. Click a layer or a blank spot, or drag over a region. Write a comment and add markup if the shape helps explain the change.'],
      ['Assign the work', 'Choose an agent in the Comments panel. Assign several threads as one batch when the changes belong together.'],
      ['Review the changes', 'Open the proposed fix in the thread. Compare each pin’s before and after and apply the shared draft when the changes are ready.'],
    ],
  },
  {
    slug: 'liquid-glass',
    title: 'Put Liquid Glass in a design',
    summary: 'Apply a refractive material to a button, toolbar, or card on the canvas.',
    demo: 'An animated backdrop bends and blurs under a glass capsule in native Play.',
    steps: [
      ['Choose a layer', 'Select the layer and pick a Liquid Glass preset in the Design inspector. Use a rounded layer to get a capsule or card.'],
      ['Tune the material', 'Adjust frost and refraction over the actual background. Check that text stays readable as the content underneath changes.'],
      ['Export the result', 'PNG and JPG use the native renderer. HTML includes a browser glass effect. Copy SwiftUI from the inspector to use the system material in an Apple app.'],
    ],
  },
  {
    slug: 'import',
    title: 'Bring a Figma or Paper design to Sheet',
    summary: 'Keep editing your layouts after you import them.',
    demo: 'Drop a Figma sample on the canvas. Sheet opens its editable layers on a page.',
    steps: [
      ['From Figma', 'Choose File → Import Figma Link… and paste a design or layer URL with a Figma access token. You can also import a local .fig file from File or copy individual layers and paste them onto the canvas.'],
      ['From Paper', 'Copy your selection as React CSS. In Sheet, paste on the canvas or open Export and choose Import from Paper. HTML, JSX, and TSX files also open as layers.'],
      ['Move an agent workflow', 'Connect your agent from Settings → Agents. Replace Paper’s write_html with writeHtml in Sheet. Feed Paper’s get_jsx output to writeCode, then call exportCode to get the edited frame back as React. Inspect with getTreeSummary and getWebScreenshot.'],
      ['Check the import', 'See what came through in the import report. Inspect auto layout and fonts before editing, and use Undo to remove the import in one step.'],
    ],
  },
  {
    slug: '3d',
    title: 'Place a 3D scene on the canvas',
    summary: 'Use models and Gaussian splats inside an ordinary Sheet layer.',
    demo: 'A glTF model rotates inside a frame in the editor.',
    steps: [
      ['Bring an asset', 'Drop a GLB, self-contained glTF, PLY, SPLAT, or SPZ file onto the canvas. You can also choose Upload assets in the Assets tab.'],
      ['Frame the shot', 'Set the camera angle, distance, and field of view in the 3D scene inspector. Enter Play to try embedded glTF animation or drag to orbit a scene.'],
      ['Publish it', 'Export a still as PNG or JPG. For an interactive HTML export, serve the page and its sheet-assets folder together over HTTP.'],
    ],
  },
] as const

export function FeatureLinks({ current }: { current?: string }) {
  return (
    <nav className="feature-links" aria-label="Feature guides">
      {guides.filter(guide => guide.slug !== current).map(guide => (
        <a key={guide.slug} href={`/features/${guide.slug}/`} data-cuelume-navigate>{guide.title}</a>
      ))}
    </nav>
  )
}

export function FeatureGuide({ slug }: { slug: string }) {
  const guide = guides.find(candidate => candidate.slug === slug)
  if (!guide) return null

  return (
    <>
      <header className="nav guide-nav">
        <div className="nav-inner">
          <a className="brand" href="/" data-cuelume-navigate>Sheet</a>
          <nav aria-label="Main navigation">
            <a href="/#features" data-cuelume-navigate>Features</a>
            <a className="button button-small button-solid" href={`${REPO}/releases/latest`}>Download</a>
          </nav>
        </div>
      </header>
      <main className="feature-guide">
        <h1>{guide.title}</h1>
        <p className="lede">{guide.summary}</p>
        <figure className="feature-demo">
          <video
            controls
            playsInline
            preload="none"
            width={1120}
            height={700}
            aria-label={guide.demo}
            poster={`/demos/${guide.slug}.jpg`}
            src={`/demos/${guide.slug}.mp4`}
          />
          <figcaption>
            {guide.demo}
            {slug === 'import' && (
              <> <a href="https://github.com/gridaco/grida/blob/10a4962da038357e6639a278ad182a7129dcfa4c/fixtures/test-fig/clipboard/frame-with-r-g-b-rect.clipboard.html">Sample from Grida</a>.</>
            )}
          </figcaption>
        </figure>
        <ol className="guide-steps">
          {guide.steps.map(([title, description]) => (
            <li key={title}>
              <h2>{title}</h2>
              <p>{description}</p>
            </li>
          ))}
        </ol>
        <a className="button" href={`${REPO}/blob/main/apps/native/README.md`}>Read the native app guide</a>
        <FeatureLinks current={slug} />
      </main>
    </>
  )
}

export function featureSlug(path: string) {
  return guides.find(guide => path.replace(/\/$/, '') === `/features/${guide.slug}`)?.slug
}
