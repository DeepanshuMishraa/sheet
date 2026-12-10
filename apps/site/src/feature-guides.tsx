import { REPO } from './download'

const guides = [
  {
    slug: 'play',
    title: 'Play a design while you build it',
    summary: 'Try a prototype in the canvas or open a live browser preview.',
    demo: 'A prototype changes state on click and receives a live copy edit through MCP.',
    steps: [
      ['Select a frame', 'Choose Play above a top-level frame. Try its links, controls, hover states, and animations. Press Escape to return to editing.'],
      ['Check the browser', 'Choose Browser above the frame for live updates. Pick a device size in Play and use Compare to see the native and browser versions side by side.'],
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
    slug: 'import',
    title: 'Bring a Figma design or HTML to Sheet',
    summary: 'Keep editing your layouts after you import them.',
    demo: 'Drop a Figma sample on the canvas. Sheet opens its editable layers on a page.',
    steps: [
      ['From Figma', 'Choose File → Import Figma Link… and paste a design or layer URL with a Figma access token. You can also import a local .fig file from File or copy individual layers and paste them onto the canvas.'],
      ['From HTML', 'Paste HTML on the canvas or open .html files from Export. Elements and CSS become editable layers.'],
      ['Move an agent workflow', 'Connect your agent from Settings → Agents. It writes HTML with writeHtml and calls exportCode to get the edited frame back as React. Inspect with getTreeSummary and getWebScreenshot.'],
      ['Check the import', 'See what came through in the import report. Inspect auto layout and fonts before editing, and use Undo to remove the import in one step.'],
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
