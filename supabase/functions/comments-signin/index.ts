// Username sign-in proxy for aVIary comments.
//
// GoTrue only signs in with email or phone. Supabase usernames live in public.profiles, and emails
// live in auth.users and must never be exposed to clients. This function runs server-side with the
// service_role key: it resolves the username to an email through the service-role-only SQL function
// public.login_email(text), then forwards email + password to GoTrue's password grant and returns
// only the token response. Nothing here is bundled into the desktop app.
//
// Deploy:
//   supabase functions deploy comments-signin --no-verify-jwt --project-ref <ref>
//
// Automatic function secrets (provided by Supabase): SUPABASE_URL, SUPABASE_ANON_KEY,
// SUPABASE_SERVICE_ROLE_KEY. Do not add the service_role key to the desktop app.

const SUPABASE_URL = Deno.env.get('SUPABASE_URL') ?? ''
const SERVICE_ROLE_KEY = Deno.env.get('SUPABASE_SERVICE_ROLE_KEY') ?? ''
const ANON_KEY = Deno.env.get('SUPABASE_ANON_KEY') ?? Deno.env.get('SUPABASE_PUBLISHABLE_KEY') ?? ''

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  })
}

Deno.serve(async (req) => {
  if (req.method !== 'POST') {
    return json({ error: 'method_not_allowed', message: 'POST only' }, 405)
  }
  if (!SUPABASE_URL || !SERVICE_ROLE_KEY || !ANON_KEY) {
    return json({ error: 'server_not_configured', message: 'function secrets are missing' }, 500)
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

  const lookup = await fetch(`${SUPABASE_URL}/rest/v1/rpc/login_email`, {
    method: 'POST',
    headers: {
      apikey: SERVICE_ROLE_KEY,
      Authorization: `Bearer ${SERVICE_ROLE_KEY}`,
      'Content-Type': 'application/json',
    },
    body: JSON.stringify({ p_username: username }),
  })
  if (!lookup.ok) {
    return json({ error: 'server_error', message: 'could not look up username' }, 500)
  }
  const email = await lookup.json()
  if (typeof email !== 'string' || !email) {
    // Same shape and status as a wrong password, so usernames are not enumerated here.
    return json({ error: 'invalid_credentials', error_description: 'Invalid login credentials', message: 'Invalid login credentials' }, 400)
  }

  const token = await fetch(`${SUPABASE_URL}/auth/v1/token?grant_type=password`, {
    method: 'POST',
    headers: {
      apikey: ANON_KEY,
      'Content-Type': 'application/json',
    },
    body: JSON.stringify({ email, password }),
  })
  const text = await token.text()
  return new Response(text, {
    status: token.status,
    headers: { 'Content-Type': 'application/json' },
  })
})
