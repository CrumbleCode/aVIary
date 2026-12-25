// Username sign-in proxy for aVIary comments.
//
// GoTrue only signs in with email or phone. Supabase usernames live in public.profiles, and emails
// live in auth.users and must never be exposed to clients. This function runs server-side with the
// service_role key: it resolves the username to an email through the service-role-only SQL function
// public.login_email(text), then forwards email + password to GoTrue's password grant and returns
// only the five token fields. Nothing here is bundled into the desktop app.
//
// Security notes:
//   * The username is validated with the same pattern as the profiles table before any lookup.
//   * An unknown username runs a single dummy GoTrue password grant with a fixed dummy email and
//     returns the same fixed 400 invalid_credentials body. Assumption: GoTrue's own password grant
//     makes an unknown email cost about the same as a wrong password for a real account (upstream
//     Supabase Auth mitigates timing-based user enumeration in the password grant). Avoids stacking
//     a local PBKDF2 cost on top, which overcompensated. GoTrue also rate-limits both paths alike.
//   * The token response is reconstructed from an allowlist (no `user` object, no email/metadata).
//   * Function-level rate limiting below is best-effort per isolate only; GoTrue's built-in
//     password/rate limits stay authoritative. Add Supabase CAPTCHA or a shared store if abused.
//
// Deploy:
//   supabase functions deploy comments-signin --no-verify-jwt --project-ref <ref>
//
// Automatic function secrets (provided by Supabase): SUPABASE_URL, SUPABASE_ANON_KEY,
// SUPABASE_SERVICE_ROLE_KEY. Do not add the service_role key to the desktop app.

const SUPABASE_URL = Deno.env.get('SUPABASE_URL') ?? ''
const SERVICE_ROLE_KEY = Deno.env.get('SUPABASE_SERVICE_ROLE_KEY') ?? ''
const ANON_KEY = Deno.env.get('SUPABASE_ANON_KEY') ?? Deno.env.get('SUPABASE_PUBLISHABLE_KEY') ?? ''

const USERNAME_RE = /^[A-Za-z0-9_]{3,24}$/
const DUMMY_EMAIL = 'no-such-user@invalid.example'

const INVALID_CREDENTIALS = {
  error: 'invalid_credentials',
  error_description: 'Invalid login credentials',
  message: 'Invalid login credentials',
}

// Best-effort per-isolate throttle. Isolates restart freely, so this only blunts bursts; GoTrue's
// own password attempt limits remain the real control.
const WINDOW_MS = 60_000
const MAX_ATTEMPTS = 30
const MAX_KEYS = 4096
const attempts = new Map<string, { count: number; resetAt: number }>()

// Cloudflare sets `cf-connecting-ip` on requests reaching Supabase Edge Functions. It is the only
// IP header we trust; `x-forwarded-for` chains can be client-supplied and are ignored. Missing or
// malformed values share the `unknown` bucket.
function clientIp(req: Request): string {
  const raw = req.headers.get('cf-connecting-ip')?.trim() ?? ''
  return /^[0-9a-fA-F:.]{2,64}$/.test(raw) ? raw.toLowerCase() : 'unknown'
}

function allowRequest(key: string, now = Date.now()): boolean {
  if (!attempts.has(key)) {
    // Hard cap: evict expired entries first, then the oldest insertion(s) if still full.
    if (attempts.size >= MAX_KEYS) {
      for (const [k, v] of attempts) {
        if (v.resetAt <= now) attempts.delete(k)
      }
    }
    while (attempts.size >= MAX_KEYS) {
      const oldest = attempts.keys().next().value
      if (oldest === undefined) break
      attempts.delete(oldest)
    }
  }
  const entry = attempts.get(key)
  if (!entry || entry.resetAt <= now) {
    attempts.delete(key)
    attempts.set(key, { count: 1, resetAt: now + WINDOW_MS })
    return true
  }
  if (entry.count >= MAX_ATTEMPTS) return false
  entry.count += 1
  return true
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  })
}

async function readJson(resp: Response): Promise<Record<string, unknown>> {
  try {
    const value = await resp.json()
    return value && typeof value === 'object' && !Array.isArray(value)
      ? (value as Record<string, unknown>)
      : {}
  } catch {
    return {}
  }
}

async function passwordGrant(email: string, password: string): Promise<Response> {
  return await fetch(`${SUPABASE_URL}/auth/v1/token?grant_type=password`, {
    method: 'POST',
    headers: {
      apikey: ANON_KEY,
      'Content-Type': 'application/json',
    },
    body: JSON.stringify({ email, password }),
  })
}

function isInvalidCredentials(body: Record<string, unknown>): boolean {
  const code = String(body.error ?? body.error_code ?? body.code ?? '').toLowerCase()
  const description = String(body.error_description ?? body.message ?? body.msg ?? '').toLowerCase()
  return (
    code === 'invalid_grant' ||
    code === 'invalid_credentials' ||
    description.includes('invalid login credentials') ||
    description.includes('invalid grant')
  )
}

function isMfaRequired(body: Record<string, unknown>): boolean {
  const code = String(body.error ?? body.error_code ?? body.code ?? '').toLowerCase()
  const description = String(body.error_description ?? body.message ?? body.msg ?? '').toLowerCase()
  return code.includes('mfa') || description.includes('mfa')
}

/** Fixed, allowlisted error shape: no raw provider text, no user fields. */
function errorResponse(status: number, body: Record<string, unknown>): Response {
  if (status === 429) {
    return json({ error: 'rate_limited', message: 'too many requests' }, 429)
  }
  if (isInvalidCredentials(body)) {
    return json(INVALID_CREDENTIALS, 400)
  }
  if (isMfaRequired(body)) {
    return json(
      { error: 'mfa_required', error_description: 'verify your authenticator code' },
      400,
    )
  }
  if (status >= 500) {
    return json({ error: 'authentication_failed', message: 'could not sign in right now' }, 502)
  }
  return json({ error: 'authentication_failed', message: 'could not sign in' }, 400)
}

async function tokenResponse(token: Response): Promise<Response> {
  const raw = await readJson(token)
  if (token.status >= 200 && token.status < 300) {
    if (typeof raw.access_token !== 'string' || raw.access_token.length === 0) {
      return json({ error: 'authentication_failed', message: 'could not sign in' }, 502)
    }
    // Reconstruct only the token fields; never forward the user object or any email.
    return json(
      {
        access_token: raw.access_token,
        refresh_token: typeof raw.refresh_token === 'string' ? raw.refresh_token : '',
        token_type: typeof raw.token_type === 'string' ? raw.token_type : 'bearer',
        expires_in: typeof raw.expires_in === 'number' ? raw.expires_in : null,
        expires_at: typeof raw.expires_at === 'number' ? raw.expires_at : null,
      },
      200,
    )
  }
  return errorResponse(token.status, raw)
}

Deno.serve(async (req) => {
  if (req.method !== 'POST') {
    return json({ error: 'method_not_allowed', message: 'POST only' }, 405)
  }
  if (!SUPABASE_URL || !SERVICE_ROLE_KEY || !ANON_KEY) {
    return json({ error: 'server_not_configured', message: 'function secrets are missing' }, 500)
  }

  const clientKey = clientIp(req)
  if (!allowRequest(clientKey)) {
    return json({ error: 'rate_limited', message: 'too many requests' }, 429)
  }

  let username = ''
  let password = ''
  try {
    const body = await req.json()
    username = typeof body?.username === 'string' ? body.username.trim() : ''
    password = typeof body?.password === 'string' ? body.password : ''
  } catch {
    return json({ error: 'validation_failed', message: 'invalid JSON body' }, 400)
  }
  if (!username || !password) {
    return json({ error: 'validation_failed', message: 'username and password are required' }, 400)
  }
  if ([...password].length > 256) {
    return json({ error: 'validation_failed', message: 'invalid password' }, 400)
  }
  if (!USERNAME_RE.test(username)) {
    return json({ error: 'validation_failed', message: 'invalid username' }, 400)
  }

  let lookup: Response
  try {
    lookup = await fetch(`${SUPABASE_URL}/rest/v1/rpc/login_email`, {
      method: 'POST',
      headers: {
        apikey: SERVICE_ROLE_KEY,
        Authorization: `Bearer ${SERVICE_ROLE_KEY}`,
        'Content-Type': 'application/json',
      },
      body: JSON.stringify({ p_username: username }),
    })
  } catch {
    return json({ error: 'authentication_failed', message: 'could not sign in right now' }, 502)
  }
  if (!lookup.ok) {
    return json({ error: 'authentication_failed', message: 'could not sign in right now' }, 502)
  }
  let email = ''
  try {
    const data = await lookup.json()
    email = typeof data === 'string' ? data : ''
  } catch {
    email = ''
  }

  if (!email) {
    // One dummy grant: same endpoint cost and rate limiting as a wrong password for a real account.
    const dummy = await passwordGrant(DUMMY_EMAIL, password).catch(() => null)
    if (dummy && dummy.status === 429) {
      return json({ error: 'rate_limited', message: 'too many requests' }, 429)
    }
    return json(INVALID_CREDENTIALS, 400)
  }

  let token: Response
  try {
    token = await passwordGrant(email, password)
  } catch {
    return json({ error: 'authentication_failed', message: 'could not sign in right now' }, 502)
  }
  return await tokenResponse(token)
})
