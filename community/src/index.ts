// aVIary's comments, "works / does not work" votes and favourites. A Cloudflare Worker with a D1 database.
// Reading needs no account. Writing needs a sign-in with GitHub, Discord or Fluxer. Voting and favourites need none.

import { judge, MODEL, type Ai } from './moderate.ts'
import { authorizeUrl, isProvider, whoIs, type ProviderId } from './providers.ts'
import { clean, displayName, isBuildId, isModId, isVersion, refuse } from './text.ts'

interface Statement {
  bind(...v: unknown[]): Statement
  first<T = Record<string, unknown>>(): Promise<T | null>
  all<T = Record<string, unknown>>(): Promise<{ results: T[] }>
  run(): Promise<{ meta: { changes: number; last_row_id: number } }>
}
export interface Env {
  DB: { prepare(sql: string): Statement; batch(s: Statement[]): Promise<unknown> }
  AI?: Ai
  AI_MODEL?: string
  /** Turns account numbers, voters and connections into hashes. Changing it cuts every tie to them. */
  HASH_KEY: string
  GITHUB_ID?: string
  GITHUB_SECRET?: string
  DISCORD_ID?: string
  DISCORD_SECRET?: string
  FLUXER_ID?: string
  FLUXER_SECRET?: string
  /** Tests put their own here. */
  FETCH?: typeof fetch
}
export interface Ctx {
  waitUntil(p: Promise<unknown>): void
}
interface User {
  id: string
  name: string
  provider: string
  admin: number
  banned: number
}

const MIN = 60_000
const DAY = 24 * 60 * MIN
const SESSION = 180 * DAY
const PAGE = 30
/** An account has to be this old before it can write: spam accounts are made on the spot. */
const MIN_AGE = 3 * DAY
const REPORTS_TO_HIDE = 3

class Refused extends Error {
  status: number
  kind: string
  constructor(status: number, kind: string) {
    super(kind)
    this.status = status
    this.kind = kind
  }
}

const enc = new TextEncoder()
const b64 = (b: ArrayBuffer | Uint8Array) =>
  btoa(String.fromCharCode(...new Uint8Array(b as ArrayBuffer)))
    .replace(/\+/g, '-')
    .replace(/\//g, '_')
    .replace(/=+$/, '')
const random = () => b64(crypto.getRandomValues(new Uint8Array(32)))
const sha = async (s: string) => b64(await crypto.subtle.digest('SHA-256', enc.encode(s)))
async function keyed(env: Env, s: string): Promise<string> {
  const k = await crypto.subtle.importKey('raw', enc.encode(env.HASH_KEY), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign'])
  return b64(await crypto.subtle.sign('HMAC', k, enc.encode(s)))
}

const json = (data: unknown, status = 200, headers: Record<string, string> = {}) =>
  new Response(JSON.stringify(data), {
    status,
    headers: { 'content-type': 'application/json; charset=utf-8', 'cache-control': 'no-store', 'x-content-type-options': 'nosniff', ...headers },
  })

function page(title: string, text: string, link?: string): Response {
  const esc = (s: string) => s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`)
  const go = link ? `<p><a class="b" href="${esc(link)}">Open aVIary</a></p><meta http-equiv="refresh" content="0;url=${esc(link)}">` : ''
  return new Response(
    `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>aVIary</title><style>body{font:16px/1.5 system-ui,sans-serif;background:#0a0c11;color:#eef0f6;display:grid;place-content:center;min-height:90vh;text-align:center;padding:16px}.b{display:inline-block;padding:12px 22px;border-radius:10px;background:#ff6b4a;color:#14070a;font-weight:700;text-decoration:none}</style><h1>${esc(title)}</h1><p>${esc(text)}</p>${go}</html>`,
    {
      headers: {
        'content-type': 'text/html; charset=utf-8',
        'cache-control': 'no-store',
        'referrer-policy': 'no-referrer',
        'content-security-policy': "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'",
      },
    },
  )
}

async function body(req: Request): Promise<Record<string, unknown>> {
  const text = await req.text()
  if (text.length > 10_000) throw new Refused(413, 'long')
  try {
    const v = JSON.parse(text || '{}')
    if (v && typeof v === 'object' && !Array.isArray(v)) return v
  } catch {
    // falls through
  }
  throw new Refused(400, 'bad_request')
}

async function user(req: Request, env: Env): Promise<User | null> {
  const token = /^Bearer ([\w-]{20,100})$/.exec(req.headers.get('authorization') ?? '')?.[1]
  if (!token) return null
  return env.DB.prepare(
    'SELECT u.id, u.name, u.provider, u.admin, u.banned FROM sessions s JOIN users u ON u.id = s.user WHERE s.token = ? AND s.expires > ?',
  )
    .bind(await sha(token), Date.now())
    .first<User>()
}
async function signedIn(req: Request, env: Env): Promise<User> {
  const u = await user(req, env)
  if (!u) throw new Refused(401, 'sign_in')
  return u
}
const count = async (s: Statement) => (await s.first<{ n: number }>())?.n ?? 0

// ---------- Signing in ----------

function keysOf(env: Env, p: ProviderId): { id: string; secret: string } {
  const [id, secret] = {
    github: [env.GITHUB_ID, env.GITHUB_SECRET],
    discord: [env.DISCORD_ID, env.DISCORD_SECRET],
    fluxer: [env.FLUXER_ID, env.FLUXER_SECRET],
  }[p]
  // Discord's Public Key stands right beside its Client Secret and is easily copied instead.
  const publicKey = p === 'discord' && /^[0-9a-f]{64}$/i.test(secret ?? '')
  if (!id || !secret || publicKey) throw new Refused(404, 'provider_off')
  return { id, secret }
}
function ready(env: Env, p: ProviderId): boolean {
  try {
    return !!keysOf(env, p)
  } catch {
    return false
  }
}
const redirectOf = (url: URL, p: ProviderId) => `${url.origin}/login/${p}/callback`

/** The app opens this in the browser. `challenge` is the hash of a secret that never leaves the app. */
async function loginStart(url: URL, env: Env, p: ProviderId): Promise<Response> {
  const challenge = url.searchParams.get('challenge') ?? ''
  if (!/^[\w-]{43}$/.test(challenge)) throw new Refused(400, 'bad_request')
  const { id } = keysOf(env, p)
  const state = random()
  const verifier = random()
  await env.DB.prepare('INSERT INTO logins (state, provider, challenge, verifier, expires) VALUES (?, ?, ?, ?, ?)')
    .bind(await sha(state), p, challenge, verifier, Date.now() + 10 * MIN)
    .run()
  return new Response(null, {
    status: 302,
    headers: { location: authorizeUrl(p, id, redirectOf(url, p), state, await sha(verifier)), 'cache-control': 'no-store', 'referrer-policy': 'no-referrer' },
  })
}

/** Back from the provider. The one-time code goes to the app, which alone knows the secret behind it. */
async function loginBack(url: URL, env: Env, p: ProviderId): Promise<Response> {
  const state = await sha(url.searchParams.get('state') ?? '')
  const row = await env.DB.prepare('SELECT verifier FROM logins WHERE state = ? AND provider = ? AND user IS NULL AND expires > ?')
    .bind(state, p, Date.now())
    .first<{ verifier: string }>()
  const code = url.searchParams.get('code')
  if (!row || !code) return page('Not signed in', 'The sign-in was cancelled or took too long. Go back to aVIary and try again.')
  let who
  try {
    who = await whoIs(p, { ...keysOf(env, p), code, redirect: redirectOf(url, p), verifier: row.verifier }, env.FETCH ?? fetch)
  } catch (e) {
    console.error('sign-in', p, (e as Error).message)
    return page('Not signed in', 'The other site did not answer as expected. Go back to aVIary and try again.')
  }
  if (!(Date.now() - who.since > MIN_AGE)) return page('Your account is very new', 'To keep spam out, you can write from three days after your account was made. You can read and vote right away.')
  const id = await keyed(env, `user:${p}:${who.id}`)
  const once = random()
  await env.DB.batch([
    env.DB.prepare('INSERT INTO users (id, provider, name, created) VALUES (?, ?, ?, ?) ON CONFLICT(id) DO UPDATE SET name = excluded.name').bind(
      id,
      p,
      displayName(who.name),
      Date.now(),
    ),
    env.DB.prepare('UPDATE logins SET user = ?, code = ?, expires = ? WHERE state = ? AND user IS NULL').bind(id, await sha(once), Date.now() + 5 * MIN, state),
  ])
  return page('Signed in', 'You can go back to aVIary now. Did it not open by itself? Use the button.', `aviary://login/${once}`)
}

async function session(req: Request, env: Env): Promise<Response> {
  const { code, verifier } = await body(req)
  if (typeof code !== 'string' || typeof verifier !== 'string') throw new Refused(400, 'bad_request')
  // The code works once, also when the secret is wrong.
  const row = await env.DB.prepare('DELETE FROM logins WHERE code = ? AND expires > ? RETURNING user, challenge')
    .bind(await sha(code), Date.now())
    .first<{ user: string; challenge: string }>()
  if (!row || row.challenge !== (await sha(verifier))) throw new Refused(401, 'sign_in')
  const token = random()
  await env.DB.prepare('INSERT INTO sessions (token, user, expires) VALUES (?, ?, ?)')
    .bind(await sha(token), row.user, Date.now() + SESSION)
    .run()
  const u = await env.DB.prepare('SELECT name, provider, admin FROM users WHERE id = ?').bind(row.user).first<User>()
  return json({ token, name: u!.name, provider: u!.provider, admin: !!u!.admin })
}

// ---------- Comments ----------

interface Row {
  id: number
  mod: string
  user: string
  name: string
  provider: string
  body: string
  build: string | null
  version: string | null
  created: number
  status: string
  reports?: number
}
const show = (r: Row, me: User | null) => ({
  id: r.id,
  name: r.name,
  provider: r.provider,
  body: r.body,
  build: r.build,
  version: r.version,
  at: r.created,
  ...(me?.id === r.user ? { mine: true } : {}),
})

async function votesOf(env: Env, mod: string) {
  const { results } = await env.DB.prepare('SELECT build, SUM(works) AS yes, COUNT(*) - SUM(works) AS no FROM votes WHERE mod = ? GROUP BY build')
    .bind(mod)
    .all<{ build: string; yes: number; no: number }>()
  return Object.fromEntries(results.map((r) => [r.build, { yes: r.yes, no: r.no }]))
}

async function read(req: Request, url: URL, env: Env, mod: string): Promise<Response> {
  const me = await user(req, env)
  const before = Number(url.searchParams.get('before')) || Number.MAX_SAFE_INTEGER
  const [votes, total, list] = await Promise.all([
    votesOf(env, mod),
    count(env.DB.prepare("SELECT COUNT(*) AS n FROM comments WHERE mod = ? AND status = 'shown'").bind(mod)),
    env.DB.prepare(
      "SELECT c.*, u.name, u.provider FROM comments c JOIN users u ON u.id = c.user WHERE c.mod = ? AND c.status = 'shown' AND c.id < ? ORDER BY c.id DESC LIMIT ?",
    )
      .bind(mod, before, PAGE + 1)
      .all<Row>(),
  ])
  const rows = list.results
  return json({ votes, comments: rows.slice(0, PAGE).map((r) => show(r, me)), total, more: rows.length > PAGE })
}

async function check(env: Env, c: { id: number; body: string }): Promise<void> {
  const verdict = env.AI ? await judge(env.AI, env.AI_MODEL ?? MODEL, c.body) : null
  if (verdict === null) {
    // After three tries without an answer a person has a look; the comment stays visible.
    await env.DB.prepare('UPDATE comments SET tries = tries + 1, checked = (tries >= 2), review = (tries >= 2) WHERE id = ? AND checked = 0').bind(c.id).run()
    return
  }
  // A comment that readers got hidden in the meantime stays hidden until a person decides.
  await env.DB.prepare("UPDATE comments SET checked = 1, status = CASE WHEN ? THEN 'hidden' ELSE status END, review = MAX(review, ?) WHERE id = ? AND checked = 0")
    .bind(verdict === 'hide' ? 1 : 0, verdict === 'show' ? 0 : 1, c.id)
    .run()
}

async function write(req: Request, env: Env, ctx: Ctx, mod: string): Promise<Response> {
  const me = await signedIn(req, env)
  if (me.banned) throw new Refused(403, 'banned')
  const b = await body(req)
  const text = clean(typeof b.body === 'string' ? b.body : '')
  const no = refuse(text)
  if (no) throw new Refused(422, no)
  const now = Date.now()
  const recent = await env.DB.prepare(
    'SELECT COUNT(*) AS day, COALESCE(SUM(created > ?), 0) AS now, COALESCE(SUM(body = ?), 0) AS same FROM comments WHERE user = ? AND created > ?',
  )
    .bind(now - 10 * MIN, text, me.id, now - DAY)
    .first<{ day: number; now: number; same: number }>()
  if (recent!.same > 0) throw new Refused(409, 'twice')
  if (recent!.now >= 4 || recent!.day >= 25) throw new Refused(429, 'slow_down')
  const r = await env.DB.prepare('INSERT INTO comments (mod, user, body, build, version, created) VALUES (?, ?, ?, ?, ?, ?)')
    .bind(mod, me.id, text, isBuildId(b.build) ? b.build : null, isVersion(b.version) ? b.version : null, now)
    .run()
  const id = r.meta.last_row_id
  ctx.waitUntil(check(env, { id, body: text }))
  const row: Row = {
    id,
    mod,
    user: me.id,
    name: me.name,
    provider: me.provider,
    body: text,
    build: isBuildId(b.build) ? b.build : null,
    version: isVersion(b.version) ? b.version : null,
    created: now,
    status: 'shown',
  }
  return json(show(row, me), 201)
}

async function remove(req: Request, env: Env, id: number): Promise<Response> {
  const me = await signedIn(req, env)
  const r = await env.DB.prepare('DELETE FROM comments WHERE id = ? AND user = ?').bind(id, me.id).run()
  if (!r.meta.changes) throw new Refused(404, 'not_found')
  return json({ ok: true })
}

async function report(req: Request, env: Env, id: number): Promise<Response> {
  const me = await signedIn(req, env)
  if (me.banned) throw new Refused(403, 'banned')
  if ((await count(env.DB.prepare('SELECT COUNT(*) AS n FROM reports WHERE user = ? AND created > ?').bind(me.id, Date.now() - DAY))) >= 20) throw new Refused(429, 'slow_down')
  const c = await env.DB.prepare("SELECT user, checked, review FROM comments WHERE id = ? AND status = 'shown'").bind(id).first<{ user: string }>()
  if (!c) throw new Refused(404, 'not_found')
  if (c.user === me.id) throw new Refused(422, 'own')
  await env.DB.prepare('INSERT OR IGNORE INTO reports (comment, user, created) VALUES (?, ?, ?)').bind(id, me.id, Date.now()).run()
  // One report puts it on the list for a person; several hide it until that person decides.
  await env.DB.prepare(
    "UPDATE comments SET review = 1, status = CASE WHEN (SELECT COUNT(*) FROM reports WHERE comment = ?1) >= ?2 THEN 'hidden' ELSE status END WHERE id = ?1 AND review < 2",
  )
    .bind(id, REPORTS_TO_HIDE)
    .run()
  return json({ ok: true })
}

// ---------- Votes ----------

/** The connection of today as a keyed hash. A home has one IPv6 network, not one address. */
async function connection(req: Request, env: Env, now: number): Promise<string> {
  const ip = req.headers.get('cf-connecting-ip') ?? ''
  const net = ip.includes(':') ? ip.split(':').slice(0, 4).join(':') : ip
  return keyed(env, `net:${new Date(now).toISOString().slice(0, 10)}:${net}`)
}
const isVoter = (v: unknown): v is string => typeof v === 'string' && /^[\w-]{20,64}$/.test(v)

async function vote(req: Request, env: Env, mod: string): Promise<Response> {
  const b = await body(req)
  if (!isBuildId(b.build) || !isVoter(b.voter)) throw new Refused(400, 'bad_request')
  if (b.works !== true && b.works !== false && b.works !== null) throw new Refused(400, 'bad_request')
  const voter = await keyed(env, `voter:${b.voter}`)
  if (b.works === null) {
    await env.DB.prepare('DELETE FROM votes WHERE mod = ? AND build = ? AND voter = ?').bind(mod, b.build, voter).run()
    return json({ votes: await votesOf(env, mod) })
  }
  const now = Date.now()
  const who = await connection(req, env, now)
  const known = await env.DB.prepare('SELECT 1 AS n FROM votes WHERE mod = ? AND build = ? AND voter = ?').bind(mod, b.build, voter).first()
  if (!known) {
    const used = await env.DB.prepare('SELECT COUNT(*) AS day, COALESCE(SUM(mod = ?), 0) AS here FROM vote_log WHERE who = ? AND at > ?')
      .bind(mod, who, now - DAY)
      .first<{ day: number; here: number }>()
    if (used!.here >= 4 || used!.day >= 60) throw new Refused(429, 'slow_down')
  }
  await env.DB.batch([
    env.DB.prepare(
      'INSERT INTO votes (mod, build, voter, works, version, updated) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(mod, build, voter) DO UPDATE SET works = excluded.works, version = excluded.version, updated = excluded.updated',
    ).bind(mod, b.build, voter, b.works ? 1 : 0, isVersion(b.version) ? b.version : null, now),
    ...(known ? [] : [env.DB.prepare('INSERT INTO vote_log (who, mod, at) VALUES (?, ?, ?)').bind(who, mod, now)]),
  ])
  return json({ votes: await votesOf(env, mod) })
}

// ---------- Favourites ----------

async function favorite(req: Request, env: Env, mod: string): Promise<Response> {
  const b = await body(req)
  if (!isVoter(b.voter) || typeof b.on !== 'boolean') throw new Refused(400, 'bad_request')
  const voter = await keyed(env, `voter:${b.voter}`)
  const now = Date.now()
  const change: Statement[] = []
  if (b.on) {
    const who = await connection(req, env, now)
    // Giving, taking back and giving again by one player counts once.
    const used = await env.DB.prepare('SELECT COUNT(*) AS day, COALESCE(SUM(mod = ?1 AND voter <> ?2), 0) AS here FROM favorite_log WHERE who = ?3')
      .bind(mod, voter, who)
      .first<{ day: number; here: number }>()
    if (used!.here >= 4 || used!.day >= 300) throw new Refused(429, 'slow_down')
    change.push(
      env.DB.prepare('INSERT OR IGNORE INTO favorite_log (who, mod, voter, at) VALUES (?, ?, ?, ?)').bind(who, mod, voter, now),
      env.DB.prepare('INSERT OR IGNORE INTO favorites (mod, voter, created) VALUES (?, ?, ?)').bind(mod, voter, now),
    )
  } else change.push(env.DB.prepare('DELETE FROM favorites WHERE mod = ? AND voter = ?').bind(mod, voter))
  change.push(env.DB.prepare('INSERT OR REPLACE INTO favorite_totals (mod, n) SELECT ?1, COUNT(*) FROM favorites WHERE mod = ?1').bind(mod))
  await env.DB.batch(change)
  return json({ count: await count(env.DB.prepare('SELECT n FROM favorite_totals WHERE mod = ?').bind(mod)), at: now })
}

/** How many favourites every mod has, up to ten minutes old. */
async function favorites(env: Env): Promise<Response> {
  const row = await env.DB.prepare('SELECT body, at FROM favorite_list WHERE id = 1').first<{ body: string; at: number }>()
  return json({ counts: JSON.parse(row?.body ?? '{}'), at: row?.at ?? 0 })
}

async function listFavorites(env: Env, now: number): Promise<void> {
  const { results } = await env.DB.prepare('SELECT mod, n FROM favorite_totals WHERE n > 0 ORDER BY n DESC LIMIT 5000').all<{ mod: string; n: number }>()
  await env.DB.batch([
    env.DB.prepare('INSERT OR REPLACE INTO favorite_list (id, body, at) VALUES (1, ?, ?)').bind(JSON.stringify(Object.fromEntries(results.map((r) => [r.mod, r.n]))), now),
    env.DB.prepare('DELETE FROM favorite_log WHERE at < ?').bind(now - DAY),
  ])
}

// ---------- The person who decides ----------

async function reviewList(req: Request, env: Env): Promise<Response> {
  const me = await signedIn(req, env)
  if (!me.admin) throw new Refused(403, 'not_allowed')
  const { results } = await env.DB.prepare(
    'SELECT c.*, u.name, u.provider, (SELECT COUNT(*) FROM reports r WHERE r.comment = c.id) AS reports FROM comments c JOIN users u ON u.id = c.user WHERE c.review = 1 ORDER BY c.id LIMIT 100',
  ).all<Row>()
  return json({ comments: results.map((r) => ({ ...show(r, me), mod: r.mod, hidden: r.status === 'hidden', reports: r.reports })) })
}

async function decide(req: Request, env: Env, id: number): Promise<Response> {
  const me = await signedIn(req, env)
  if (!me.admin) throw new Refused(403, 'not_allowed')
  const b = await body(req)
  if (b.verdict !== 'show' && b.verdict !== 'hide') throw new Refused(400, 'bad_request')
  // review 2 = a person decided: reports no longer hide it.
  const r = await env.DB.prepare('UPDATE comments SET status = ?, review = 2, checked = 1 WHERE id = ? RETURNING user')
    .bind(b.verdict === 'show' ? 'shown' : 'hidden', id)
    .first<{ user: string }>()
  if (!r) throw new Refused(404, 'not_found')
  if (b.ban === true && r.user !== me.id) {
    await env.DB.batch([
      env.DB.prepare('UPDATE users SET banned = 1 WHERE id = ? AND admin = 0').bind(r.user),
      env.DB.prepare("UPDATE comments SET status = 'hidden', review = 2, checked = 1 WHERE user = ? AND (SELECT banned FROM users WHERE id = ?) = 1").bind(r.user, r.user),
    ])
  }
  return json({ ok: true })
}

async function forgetMe(req: Request, env: Env): Promise<Response> {
  const me = await signedIn(req, env)
  // A ban outlives the account: without it, removing and returning would lift it.
  const gone = me.banned
    ? env.DB.prepare("UPDATE users SET name = 'Player' WHERE id = ?").bind(me.id)
    : env.DB.prepare('DELETE FROM users WHERE id = ?').bind(me.id)
  await env.DB.batch([
    ...['comments', 'reports', 'sessions', 'logins'].map((t) => env.DB.prepare(`DELETE FROM ${t} WHERE user = ?`).bind(me.id)),
    gone,
  ])
  return json({ ok: true })
}

async function route(req: Request, env: Env, ctx: Ctx): Promise<Response> {
  const url = new URL(req.url)
  const [a, b, c, d] = url.pathname.split('/').slice(1)
  const at = `${req.method} ${a}`
  if (at === 'GET login' && b && isProvider(b)) {
    if (c === undefined) return loginStart(url, env, b)
    if (c === 'callback') return loginBack(url, env, b)
  }
  if (a !== 'v1') throw new Refused(404, 'not_found')
  const on = `${req.method} ${b}`
  if (b === 'mods' && isModId(c)) {
    if (req.method === 'GET' && !d) return read(req, url, env, c)
    if (req.method === 'POST' && d === 'comments') return write(req, env, ctx, c)
    if (req.method === 'POST' && d === 'vote') return vote(req, env, c)
    if (req.method === 'POST' && d === 'favorite') return favorite(req, env, c)
  }
  const id = /^\d{1,15}$/.test(c ?? '') ? Number(c) : 0
  if (on === 'DELETE comments' && id) return remove(req, env, id)
  if (on === 'POST comments' && id && d === 'report') return report(req, env, id)
  if (on === 'GET review' && !c) return reviewList(req, env)
  if (on === 'POST review' && id) return decide(req, env, id)
  if (on === 'GET favorites') return favorites(env)
  if (on === 'POST session') return session(req, env)
  if (on === 'GET me') {
    const u = await signedIn(req, env)
    return json({ name: u.name, provider: u.provider, admin: !!u.admin, banned: !!u.banned })
  }
  if (on === 'DELETE me') return forgetMe(req, env)
  if (on === 'DELETE session') {
    const token = (req.headers.get('authorization') ?? '').replace(/^Bearer /, '')
    await env.DB.prepare('DELETE FROM sessions WHERE token = ?').bind(await sha(token)).run()
    return json({ ok: true })
  }
  if (on === 'GET providers') return json({ providers: (['github', 'discord', 'fluxer'] as const).filter((p) => ready(env, p)) })
  throw new Refused(404, 'not_found')
}

export default {
  async fetch(req: Request, env: Env, ctx: Ctx): Promise<Response> {
    try {
      return await route(req, env, ctx)
    } catch (e) {
      if (e instanceof Refused) return json({ error: e.kind }, e.status)
      console.error(e)
      return json({ error: 'server' }, 500)
    }
  },

  /** Every ten minutes: comments the model has not looked at yet, what has run out, and the list of favourites. */
  async scheduled(_: unknown, env: Env, ctx: Ctx): Promise<void> {
    const now = Date.now()
    ctx.waitUntil(listFavorites(env, now))
    const { results } = await env.DB.prepare('SELECT id, body FROM comments WHERE checked = 0 AND created < ? ORDER BY id LIMIT 15')
      .bind(now - 2 * MIN)
      .all<{ id: number; body: string }>()
    ctx.waitUntil(
      (async () => {
        for (const c of results) await check(env, c)
        await env.DB.batch([
          env.DB.prepare('DELETE FROM logins WHERE expires < ?').bind(now),
          env.DB.prepare('DELETE FROM sessions WHERE expires < ?').bind(now),
          env.DB.prepare('DELETE FROM vote_log WHERE at < ?').bind(now - DAY),
        ])
      })(),
    )
  },
}
