import { configFrom, type Config } from './config'
import type { Env } from './env'
import { envValue } from './env'

const CORS_MAX_AGE = '86400'

/**
 * The MCP endpoint moved to the native server (`native/crates/sheet-server`, started by the
 * Sheet app or `sheet-mcp`). This process keeps the editor's API and answers health checks.
 */
const MCP_MOVED =
  'Sheet\'s MCP server is now the native one: run the Sheet app, or `cargo run -p sheet-mcp` (add `--stdio` for stdio clients), and point the agent at http://127.0.0.1:4100/mcp. Nothing was changed.'

export type AppState = {
  config: Config
}

export function createAppState(config: Config): AppState {
  return { config }
}

export function stateFromEnv(env: Env | NodeJS.ProcessEnv): AppState {
  return createAppState(configFrom((key) => envValue(env, key)))
}

export async function handleRequest(request: Request, state: AppState) {
  if (request.method === 'OPTIONS') {
    return cors(new Response(null, { status: 204 }))
  }
  const url = new URL(request.url)
  const path = url.pathname.replace(/\/+$/, '') || '/'
  if (request.method === 'GET' && (path === '/' || path === '/health')) {
    return cors(json(200, { name: 'sheet-server', api: `${state.config.publicUrl}/api` }))
  }
  if (request.method === 'GET' && path === '/ready') {
    let ready = false
    try {
      const { checkDatabaseConnection } = await import('@sheet/db')
      await checkDatabaseConnection()
      ready = true
    } catch {
      ready = false
    }
    return cors(json(ready ? 200 : 503, { service: 'api', ready }))
  }
  if (path === '/mcp') {
    return cors(json(410, { jsonrpc: '2.0', error: { code: -32000, message: MCP_MOVED }, id: null }))
  }
  return cors(json(404, { error: 'Not found' }))
}

function json(status: number, value: unknown) {
  return new Response(JSON.stringify(value), { status, headers: { 'content-type': 'application/json' } })
}

function cors(response: Response) {
  const headers = new Headers(response.headers)
  headers.set('Access-Control-Allow-Origin', '*')
  headers.set('Access-Control-Allow-Methods', 'GET, POST, DELETE, OPTIONS')
  headers.set('Access-Control-Allow-Headers', '*')
  headers.set('Access-Control-Max-Age', CORS_MAX_AGE)
  return new Response(response.body, { status: response.status, headers })
}
