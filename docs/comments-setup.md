# Comments setup (Supabase free tier)

aVIary's mod comments run on a free Supabase project: Postgres (tables + RLS), Auth (email + password,
optional TOTP), and one small Edge Function for username sign-in. The desktop app talks to Supabase
directly over HTTPS; there is no JS SDK and the Tauri CSP is unchanged.

Decisions baked into this setup:

- Accounts are username + password + email (Supabase Auth). Usernames are public; emails are never
  exposed through the comments API.
- TOTP 2FA is optional: users can enroll an authenticator, but reading, posting, editing, deleting and
  reporting work with or without a verified factor.
- Comments exist for every mod source (official signed registry, third-party registries, unverified
  GitHub repos), are version-independent, and are keyed by source-qualified topic keys:
  - official: `v1/official/<entry-id>`
  - registry: `v1/registry/<source>/<entry-id>`
  - github: `v1/github/<owner>/<repo>`
  Each segment is percent-encoded (see `crates/core/src/comments.rs` and `app/src/comments.ts`).
- Comments are plain text only, 1-2000 characters.
- Public read; sign-in required to write, edit, delete or report.

## 1. Create the project

1. Sign in at <https://supabase.com/dashboard> and create a new project (free plan).
2. Pick a region close to your players and save the database password somewhere safe.
3. Note the **Project URL** (`https://<project-ref>.supabase.co`) and the **publishable/anon key**
   from Project Settings -> API. These two values are non-secret and are the only ones the app uses.
   **Never** put the `service_role` key in the app, `comments.json`, or any build variable.

## 2. Run the migrations

The schema is in `supabase/migrations/0001_comments.sql`. It creates:

- `profiles` (public username only, unique case-insensitively; no email column),
- `comments` (soft delete via `deleted_at`, `edited_at`, index `(topic, created_at desc, id desc)`
  for keyset pagination),
- `reports` and `moderation_actions`,
- triggers: new-user profile creation, body trimming/validation, author forcing, update guard,
  5-comments-per-10-minutes rate limit, report validation, moderator-only moderation actions,
- RLS policies and column-level grants: public select of non-deleted comments and public profiles,
  author-only insert/update/delete (moderators may hide/edit), reports readable and updatable only by
  moderators, moderation actions moderator-only, no anon access to reports or moderation actions.

Apply it in either of these ways:

- SQL editor: open the SQL Editor in the dashboard, paste the migration file, and run it once.
- CLI: `supabase link --project-ref <project-ref>` then `supabase db push`.

## 3. Auth settings (email, optional TOTP)

Authentication -> Providers -> Email: keep Email enabled. Password sign-up and sign-in are used.

- **Confirm email**: if you leave it on, sign-up returns no session until the user clicks the link in
  their inbox (the app reports `needs_email_confirmation: true`). For local/small testing you can turn
  it off. With it on, configure custom SMTP under Project Settings -> Authentication -> SMTP: the
  built-in sender is rate-limited (a few emails per hour) and is meant for testing only. Any SMTP
  provider works (Resend, Postmark, SES, ...).
- **Password minimum length**: 8 (matches the app's validation); GoTrue enforces its own minimum too.
- **Username sign-in**: GoTrue only signs in by email/phone. The `comments-signin` Edge Function
  resolves the username to an email server-side with the service-role-only function
  `public.login_email(text)` and passes email + password to GoTrue, then returns only an allowlisted
  five-field token response (`access_token`, `refresh_token`, `token_type`, `expires_in`,
  `expires_at`); the GoTrue `user` object and the email are never returned to the app. Error
  responses are sanitized to fixed shapes before they reach the app.
- **TOTP (optional)**: Authentication -> Multi-Factor Auth -> enable TOTP. Users enroll from the app
  (`comments_totp_enroll_start` / `comments_totp_enroll_verify`), and after a later sign-in can verify
  a challenge (`comments_totp_challenge_verify`). Posting does not require a verified factor.

### Deploy the username sign-in Edge Function

```sh
supabase functions deploy comments-signin --no-verify-jwt --project-ref <project-ref>
```

`--no-verify-jwt` is required because the caller has not signed in yet. The function uses the
automatic Supabase function secrets (`SUPABASE_URL`, `SUPABASE_ANON_KEY`,
`SUPABASE_SERVICE_ROLE_KEY`); do not add them to the desktop build. It validates the username
format and password length, reconstructs the GoTrue token response from a field allowlist (dropping
the `user` object and email), and sanitizes every error response. Unknown-username attempts consume
a dummy GoTrue password grant, so they cost and rate-limit like wrong passwords for real accounts.
A best-effort per-isolate limiter keyed on the platform `cf-connecting-ip` header (never
client-supplied `x-forwarded-for` chains) evicts expired/oldest entries at a fixed map cap; it is
per isolate and not durable, so GoTrue's password rate limits remain authoritative.

## 4. Configure the app

The app reads the project URL and anon key from, in order:

1. `<aVIary data home>/comments.json` (Windows: `%LOCALAPPDATA%\aviary\comments.json`, unless
   `AVIARY_HOME` is set):
   ```json
   {
     "url": "https://<project-ref>.supabase.co",
     "anon_key": "<publishable-or-anon-key>"
   }
   ```
2. Runtime environment variables `AVIARY_SUPABASE_URL` and `AVIARY_SUPABASE_ANON_KEY`.
3. Build-time environment variables of the same names (`option_env!`).

If none are set, the comments UI reports `configured: false` and stays disabled. The URL must be a
bare `https://<ref>.supabase.co` origin.

Session tokens are stored by the app in the OS credential vault (Windows Credential Manager, service
`aviary-comments`, account `session`) through the `keyring` crate; they are never written to
`config.json`, logs, or `comments.json`. Signing out revokes the session and deletes the vault entry.

## 5. Moderation

Moderator status comes only from protected server metadata: `auth.users.raw_app_meta_data` ->
`{"role": "moderator"}`, visible in the JWT as `app_metadata.role`. Users cannot write `app_metadata`;
only the Admin API with the service-role key can. To promote a user (for example by their user id
from Authentication -> Users):

```sh
curl -fsSL -X PUT "https://<project-ref>.supabase.co/auth/v1/admin/users/<user-id>" \
  -H "apikey: <service-role-key>" \
  -H "Authorization: Bearer <service-role-key>" \
  -H "Content-Type: application/json" \
  -d '{"app_metadata": {"role": "moderator"}}'
```

Never commit that command with a real key; run it from your own shell or a secret-backed admin tool.

Moderator workflow:

- Read open reports in Supabase Studio (Table editor -> `reports`) or through the REST API with the
  service-role key. Reports are not readable by normal clients.
- Hide a comment by setting `deleted_at = now()` (the `comments_update_own` policy allows moderators,
  and the guard trigger makes deletes one-way). Edit history and soft-deleted bodies stay in the
  table for audit.
- Record each action in `moderation_actions` (insert allowed for moderators) and update report
  `status` / `resolved_at` / `resolved_by`.
- Rate limiting: the insert trigger limits each author to 5 comments per 10 minutes (deleted comments
  included) and throws `rate_limited`; list reads are capped at 100 rows per keyset page. Auth rate
  limits (sign-up, token refresh, emails) come from Supabase Auth. If abuse continues, enable
  Supabase CAPTCHA for Auth or restrict sign-ups.

## Verification

- `supabase/migrations/0001_comments.sql` is plain Postgres/Supabase SQL; apply it to a fresh project
  and check RLS from the Table editor (anon sees only `deleted_at is null` comments, no reports).
- Sign up with email + username, sign in with both email and username, post/edit/delete/report, enroll
  TOTP and verify a challenge.
- Rust unit tests for topic keys and pure helpers run in CI (`cargo test --workspace`); TS helper tests
  run with `npm test` in `app/`.
