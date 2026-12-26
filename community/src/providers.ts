// The three places a player can sign in with. Only the name and the account number are asked for;
// the number is turned into a keyed hash right away and never stored.

export type ProviderId = 'github' | 'discord' | 'fluxer'

export interface Person {
  id: string
  name: string
  /** When the account was made, in ms. */
  since: number
}

interface Provider {
  authorize: string
  token: string
  me: string
  scope: string
  person(d: Record<string, unknown>): Person
}

const snowflake = (epoch: number) => (id: string) => Number(BigInt(id) >> 22n) + epoch
const digits = (v: unknown): string => {
  const s = String(v ?? '')
  if (!/^\d{1,20}$/.test(s)) throw new Error('no account number')
  return s
}
const EPOCH = 1420070400000

export const PROVIDERS: Record<ProviderId, Provider> = {
  github: {
    authorize: 'https://github.com/login/oauth/authorize',
    token: 'https://github.com/login/oauth/access_token',
    me: 'https://api.github.com/user',
    scope: '',
    person: (d) => ({ id: digits(d.id), name: String(d.login), since: Date.parse(String(d.created_at)) }),
  },
  discord: {
    authorize: 'https://discord.com/oauth2/authorize',
    token: 'https://discord.com/api/oauth2/token',
    me: 'https://discord.com/api/users/@me',
    scope: 'identify',
    person: (d) => ({ id: digits(d.id), name: String(d.global_name || d.username), since: snowflake(EPOCH)(digits(d.id)) }),
  },
  fluxer: {
    authorize: 'https://fluxer.com/api/v1/oauth2/authorize',
    token: 'https://fluxer.com/api/v1/oauth2/token',
    me: 'https://fluxer.com/api/v1/oauth2/userinfo',
    scope: 'identify',
    person: (d) => ({ id: digits(d.id), name: String(d.global_name || d.username), since: snowflake(EPOCH)(digits(d.id)) }),
  },
}

export const isProvider = (s: string): s is ProviderId => Object.hasOwn(PROVIDERS, s)

export function authorizeUrl(p: ProviderId, clientId: string, redirect: string, state: string, challenge: string): string {
  const u = new URL(PROVIDERS[p].authorize)
  const q: Record<string, string> = {
    client_id: clientId,
    redirect_uri: redirect,
    response_type: 'code',
    state,
    code_challenge: challenge,
    code_challenge_method: 'S256',
  }
  if (PROVIDERS[p].scope) q.scope = PROVIDERS[p].scope
  for (const [k, v] of Object.entries(q)) u.searchParams.set(k, v)
  return u.toString()
}

export async function whoIs(
  p: ProviderId,
  a: { id: string; secret: string; code: string; redirect: string; verifier: string },
  get: typeof fetch,
): Promise<Person> {
  const headers = { accept: 'application/json', 'user-agent': 'aVIary-community' }
  const t = await get(PROVIDERS[p].token, {
    method: 'POST',
    headers: { ...headers, 'content-type': 'application/x-www-form-urlencoded' },
    body: new URLSearchParams({
      grant_type: 'authorization_code',
      client_id: a.id,
      client_secret: a.secret,
      code: a.code,
      redirect_uri: a.redirect,
      code_verifier: a.verifier,
    }).toString(),
  })
  const token = ((await t.json()) as { access_token?: unknown }).access_token
  if (!t.ok || typeof token !== 'string') throw new Error(`${p}: no token (${t.status})`)
  const m = await get(PROVIDERS[p].me, { headers: { ...headers, authorization: `Bearer ${token}` } })
  if (!m.ok) throw new Error(`${p}: no user (${m.status})`)
  return PROVIDERS[p].person((await m.json()) as Record<string, unknown>)
}
