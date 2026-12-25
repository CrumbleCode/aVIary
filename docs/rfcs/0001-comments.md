# RFC 0001 — Mod comments for aVIary

- **Status:** Draft (for maintainer review)
- **Date:** 2026-12-25
- **Base:** `9853cea` (`v0.1.15`), upstream `CrumbleCode/aVIary` (MIT)
- **Scope:** docs-only design. No runtime code, no new dependencies, no change to
  `app/src-tauri/tauri.conf.json` CSP.
- **Decision owner:** aVIary maintainer. Items marked **OPEN** need a maintainer decision.

## 1. Mod-data conventions analysis

This section records how aVIary stores and receives mod data today, because a comments
system must fit those conventions instead of inventing a second identity or trust model.
All paths are relative to this worktree.

### 1.1 Sources and trust

The catalog merges three source types, documented in `crates/core/src/catalog.rs:1-7`:

| Source | Configuration | Trust | Notes |
|---|---|---|---|
| Official | Built-in `official` id | `Trust::Checked` | Signed index; refused when signature is wrong (`catalog.rs:4-5`, `catalog.rs:23-28`) |
| Third-party registry | `SourceKind::Registry { url, public_key? }` | `Trust::Signed` when a public key is configured, otherwise `Trust::Unverified` | Another list in aVIary's format (`config.rs:81-90`, `catalog.rs:356-388`) |
| GitHub repo | `SourceKind::Github { owner, repo }` | `Trust::Unverified` | Author's repo; aVIary follows releases via GitHub API (`config.rs:91-93`, `catalog.rs:389-399`) |

The official index is fetched from two URLs, raw first and the GitHub contents API second:

```text
https://raw.githubusercontent.com/CrumbleCode/aVIary-registry/published/index.json
https://api.github.com/repos/CrumbleCode/aVIary-registry/contents/index.json?ref=published
```

(`crates/core/src/catalog.rs:24-28`). The raw URL may briefly serve a new index with an
old signature after publish, so a bad pair is skipped for the next URL, and the last
list that verified is kept (`catalog.rs:143-184`, `catalog.rs:222-235`).

An optional `official_index_url` override exists in `AppConfig` for testing/mirrors
(`crates/core/src/config.rs:137-139`). Third-party registry source ids are whatever the
config gives them; GitHub sources get a derived id
`gh-<owner>-<repo>` lowercased with dots replaced by hyphens
(`catalog.rs:645-650`). GitHub owner/repo input is validated as non-empty ASCII
alphanumeric plus `-_ .` (`catalog.rs:637-644`).

### 1.2 Signature verification

Signing/verification is ed25519 over the exact index bytes, using base64url/base64
standard encoding of key and signature (`crates/core/src/crypto.rs:1`, `crypto.rs:128-153`).
`fetch_index` requires and checks `<url>.sig` whenever a public key is provided; the
signature is fetched through the same ETag cache and verification failure returns
`Error::BadSignature` (`catalog.rs:188-220`, `crypto.rs:139-153`).

Consequence for comments: **comments are not part of the trusted catalog, are not signed,
and must never be merged into `CatalogMod`, `Index`, or the registry pipeline.** They are
separate user-generated content with their own moderation boundary.

### 1.3 Schema version and Serde/TypeScript mirror

The registry schema constant is `SCHEMA: u32 = 1` (`crates/core/src/model.rs:7-8`). Rust
structs serialize with Serde field names; the TypeScript layer explicitly says it mirrors
those Serde shapes (`app/src/api.ts:1`) and uses snake_case fields such as
`ModVersion.keep_on_update`, `InstallPlan`, and `InstalledMod.how_to_use`
(`app/src/api.ts:17-31`, `app/src/api.ts:162-182`). Tauri commands are the boundary
(`app/src-tauri/src/lib.rs:1115` and following); the WebView does not talk to data
services directly.

Consequence for comments: the IPC payloads in the future implementation should keep the
same convention: Rust structs are the source of truth, Serde/snake_case crosses IPC, and
`app/src/api.ts` mirrors them in TypeScript. No Supabase JS SDK or direct browser fetch is
added to the WebView.

### 1.4 Identity: `entry.id`, `CatalogMod.key`, source qualification

A registry entry has an `entry.id` validated to lowercase ASCII letters, digits and
hyphens, max 64 chars (`crates/core/src/validate.rs:16-23`, `model.rs:103-105`). In the
merged catalog every mod has a `CatalogMod.key`, `source_id`, `source_name`, `trust`, and
the entry (`catalog.rs:41-51`). `key_for` is:

```rust
if source_id == OFFICIAL_ID { id } else { format!("{source_id}/{id}") }
```

(`crates/core/src/catalog.rs:100-106`). Requirements are resolved source-first and then
official (`catalog.rs:80-87`). Installed mods are keyed by this source-qualified key
(`app/src/api.ts:162-165`, `app/src/screens/MyMods.tsx:46`).

Consequence for comments: **entry id alone is not a global identity.** Comments must be
source-qualified so two sources with the same entry id do not share a thread, and official
and third-party/GitHub topics remain distinct. The stable user-facing identity is the
version-independent mod identity, not an installed copy, install path, or mod version.

### 1.5 Localized `Text` maps and `tr()` fallback

Localized fields are `Text = BTreeMap<String, String>` with English required
(`crates/core/src/model.rs:80-81`). `ModEntry` carries `summary`, `description`,
`how_to_use` as `Text` (`model.rs:103-121`). Rust resolves with current language, then
English, then any language (`crates/core/src/model.rs:83-90`); TypeScript `tr()` does the
same (`app/src/api.ts:346-350`). UI chrome uses react-i18next with `en` and `nl`, fallback
to `en` (`app/src/i18n/index.ts:17-23`).

Consequence for comments: comment bodies are **plain UTF-8 user text, not localized
`Text` maps**, so they are not passed to `tr()`. UI labels around comments belong in
`en.json`/`nl.json`. An optional BCP-47 language hint can be shown, but it does not
change the stored body.

### 1.6 Network and caching

`Net` is `reqwest::blocking` with rustls and `.https_only(true)`; remote hosts are HTTPS
only, with no certificate exceptions (`crates/core/src/net.rs:1-2`, `net.rs:42-54`).
`file://` URLs are supported only for local paths (`net.rs:57-63`, `net.rs:79-86`).
Fetches use `If-None-Match` with ETag and handle `304 NotModified`
(`net.rs:91-106`, `catalog.rs:108-141`). Cache, state and config live under
`%LOCALAPPDATA%\aviary` (or `AVIARY_HOME`): `cache()`, `state()`, `config_file()`
(`crates/core/src/paths.rs:7-21`, `paths.rs:29-57`). Fetched bodies and `.etag` files are
stored side by side (`catalog.rs:117-132`). On network failure, the cached copy can be
returned with `stale = true` and `Catalog.offline` is exposed to the UI
(`catalog.rs:61-68`, `catalog.rs:135-139`).

Consequence for comments: comments must not be shoehorned into the signed catalog cache.
If comment read caching is added, use its own cache namespace under the same data home,
mark it stale/offline when network fails, and never treat cached user text as trusted
catalog metadata.

### 1.7 Frontend data fetching

TanStack Query keys are centralized in `app/src/hooks/data.ts:5-12` (`boot`, `catalog`,
`installed`, `sources`, `storage`, `lists`). Catalog uses finite `staleTime`, a 10-minute
refetch interval and refetch-on-focus (`hooks/data.ts:18-39`); boot uses
`staleTime: Infinity` (`hooks/data.ts:14-16`).

Consequence for comments: add a separate `comments` key family keyed by topic, with
lazy/on-demand queries only when the visible mod's comment panel is open; do not refetch
all topics in the catalog polling loop.

### 1.8 Plain-text remote content convention

The UI explicitly treats remote GitHub release notes as markdown-like text and renders
them as clean text, never as HTML (`app/src/screens/ModPage.tsx:14`, `plain()` at
`ModPage.tsx:25`). Description uses `plain(tr(e.description, lang))` inside a normal `<p>`
(`ModPage.tsx:191-194`); `how_to_use` is rendered directly as a text child
(`ModPage.tsx:196-203`); changelog uses the same `plain()` path (`ModPage.tsx:239`).
`freezePrototype: true` and the CSP are in `app/src-tauri/tauri.conf.json:31-32`; the CSP
allows images from a fixed host allowlist and `connect-src` only `ipc:` /
`http://ipc.localhost`. Tauri capabilities are limited to app commands, folder picker,
updater and window controls (`app/src-tauri/capabilities/default.json`).

Consequence for comments: bodies are **plain text only**, no HTML/markdown rendering, and
the WebView never connects to the comments backend directly; all network calls happen in
Rust through Tauri IPC.

### 1.9 Install-state persistence

Install state persists per installed mod, including a copy of `how_to_use` captured at
install time (`crates/core/src/state.rs:45-59`, `engine.rs:2594`, `engine.rs:2617`,
`app/src/api.ts:173`). Installed mod page data resolves the catalog entry by
source-qualified `key` (`app/src/screens/MyMods.tsx:46`).

Consequence for comments: a comment thread survives uninstall/reinstall and catalog
offline mode because it is attached to the mod identity, not to install state. If a mod
is uninstalled, its thread remains readable when the mod is viewed again.

### 1.10 Conventions the comments system must respect

1. **Not trusted catalog data:** never signed, never merged into `Index`/`CatalogMod`/
   registry validation; rendered as untrusted user content.
2. **Separate schema and storage:** no reuse of `SCHEMA` registry files; comments live in
   their own service/schema, versioned independently.
3. **Version-independent mod identity:** one thread per mod identity, not per version.
4. **Source-qualified topics:** official, registry and GitHub sources are distinct even
   when entry ids collide.
5. **Works on all sources:** official, signed/unsigned third-party registries, and
   unverified GitHub repos all get comments, including repos that aVIary has never
   curated.
6. **Plain text, no HTML:** text nodes only, no `dangerouslySetInnerHTML`, no remote
   script/connect from the WebView.
7. **Rust-only network and IPC boundary:** HTTPS only, CSP unchanged, no browser-side
   SDK tokens.
8. **Offline-tolerant reads, explicit offline writes:** a cached/stale mod page still
   works; posting requires connectivity and reports failure plainly.

## 2. Proposal

Add a per-mod comment thread to aVIary backed by a small hosted service.

### 2.1 Product decisions captured from the user (exact)

- **Accounts:** username + password + email.
- **TOTP 2FA:** optional. Users may enroll in TOTP; posting is allowed with or without
  TOTP. Enrolled users complete the TOTP challenge when prompted (see §4.3).
- **All mod sources have comments:** official index entries, third-party registry entries,
  and unverified GitHub repos.
- **Comments are keyed by versioned, source-qualified topic keys:**
  - official: `v1/official/<entry-id>`
  - registry: `v1/registry/<source>/<entry-id>`
  - GitHub: `v1/github/<owner>/<repo>`
  - every variable segment is percent-encoded (RFC 3986 unreserved characters
    `A-Z a-z 0-9 - . _ ~` stay literal; everything else uses uppercase `%XX`). Examples:
    `v1/official/some-mod`;
    `v1/registry/my-list/some-mod`;
    `v1/github/acme/My-Mod.exe`.
  - The topic is **version-independent**; the optional `v1/` prefix allows a future key
    migration without mixing threads.
- **Storage is lightweight and hostable on free or nearly free services.**

### 2.2 Topic derivation (canonical, server-side-ish in Rust)

The WebView does not hand a free-form topic string to the backend for writes. A future
Rust catalog helper derives the topic from the resolved `CatalogMod`/source config:

- official: `OFFICIAL_ID` plus `entry.id` (`catalog.rs:23-28`, `catalog.rs:100-106`).
- registry: the registry `source_id` from `SourceConfig` (`config.rs:81-90`), plus
  `entry.id`.
- GitHub: `owner` and `repo` from `SourceKind::Github` (`config.rs:91-93`), preserving
  the stored identifiers and percent-encoding each segment; treat owner/repo
  case-insensitively when deduplicating humans' threads if the source config is later
  normalized, and record the canonical form chosen in the catalog/source config.

Handling collisions and renames is an **OPEN** item (see §6): GitHub repository renames
and a registry changing its source id produce new topics unless a redirect/alias map is
defined. Switching a mod's source creates a new thread by design.

## 3. Recommended architecture

### 3.1 Supabase free tier as the backend

Use **Supabase Free** for MVP: Postgres + Supabase Auth, row-level security (RLS),
PostgREST and GoTrue over HTTPS. Why:

- Email/password auth, email verification, password reset and optional TOTP MFA are
  built in; we do not have to write password hashing or TOTP enrollment/challenge code.
- Postgres + RLS keeps comment rows, profiles, reports and moderation tables in one
  place with enforceable authorization at the database, not just in the client.
- Free tier supports a small project: 500 MB database, 1 GB file storage (unused here),
  5 GB egress, 50,000 MAU, 2 active projects, unlimited API requests; free projects pause
  after 1 week of inactivity. Limits checked 2026-12-25 on
  `https://supabase.com/pricing`; **re-verify before implementation**.
- Free plan includes custom SMTP configuration (needed for reliable verification/reset
  mail); the default mailer is rate-limited and not suitable as production mail.
- There is a real cost risk to flag: a quiet project can be paused after 7 idle days on
  Free. Mitigation options (OPEN): a scheduled tiny keep-alive request, accepting a rare
  manual unpause, or a paid plan when traffic justifies it.

Supabase secrets/config split:

- Ship in the app **only** the project URL and the publishable/anon key (they are public
  client identifiers). They are not secrets; RLS is the boundary.
- **Never ship, embed, or log the service-role key.** It exists only for maintainer
  moderation/account-deletion scripts outside the app (or CI/secure local ops), never in
  the repo, app bundle, frontend, or IPC responses.
- No Supabase JS SDK in the WebView. The existing CSP
  `connect-src ipc: http://ipc.localhost` stays unchanged
  (`app/src-tauri/tauri.conf.json:31`); all Supabase HTTP calls (GoTrue/PostgREST) are
  made from Rust over HTTPS (`reqwest` already exists; `net.rs:42-54`), and the WebView
  invokes Rust commands (`app/src-tauri/src/lib.rs:1115`).
- Supabase project URL and anon key are compile-time/config constants for the Rust layer.
  Do not add a WebView-side network CSP allowance for Supabase.

### 3.2 Tauri IPC commands (future implementation surface)

Expose narrow, typed commands; all payloads snake_case and mirrored in `app/src/api.ts`
like the existing catalog types (`api.ts:1`, `api.ts:76-90`). Indicative names:

| Command | Auth | Purpose |
|---|---|---|
| `comments_list` | none (public read) | List one topic page (keyset cursor, limit <= 50), returns comments + cursor + stale/offline flag |
| `comments_add` | signed in | Post body for a topic (topic derived from catalog/source; 1–2000 chars) |
| `comments_edit` | owner | Edit own comment body; server sets `edited_at` |
| `comments_delete` | owner | Soft-delete own comment |
| `comments_report` | signed in | Report comment with reason/note |
| `auth_status` | none | Whether a session exists in the OS vault, current public profile, MFA state |
| `auth_sign_up` | none | Create account (username, email, password) |
| `auth_verify_email` / `auth_resend_verification` | none/aal1 | Verify email code or resend |
| `auth_sign_in` | none | Email/username + password; returns `aal1` / challenge-required state |
| `auth_totp_enroll_start` | aal1 | Begin optional TOTP enrollment; returns secret/otpauth URI/QR payload |
| `auth_totp_enroll_verify` | aal1 | Verify first code and activate factor |
| `auth_totp_challenge` | aal1 | Complete TOTP challenge; upgrades session to aal2 |
| `auth_reset_request` / `auth_reset_confirm` | none | Email recovery code + new password |
| `auth_sign_out` | signed in | Revoke session and clear vault |
| `auth_delete_account` | aal2 or fresh sign-in | Request self-deletion (see §3.7) |

Implementation notes:

- Commands must resolve the topic in Rust from the catalog/source rather than accepting an
  arbitrary topic for writes. Reads may accept a validated topic (`v1/...`, percent-
  encoded segments) so third-party/GitHub pages work even if a source is offline.
- Rust strips/validates control characters allowed in plain text (allow `\n`, `\t`, reject
  NUL and disallowed C0 controls), enforces Unicode code-point count <= 2000 **and**
  UTF-8 byte bound (`octet_length <= 8000` in SQL as defense in depth).
- Errors are mapped to short user-readable messages without leaking tokens, emails, SQL,
  or stack traces; the existing `UiError`/error-box pattern is reused.
- Query keys: add `keys.comments(topic)` = `['comments', topic]`; one query per open mod
  panel, `staleTime` ~60s, no catalog-wide polling. Invalidate/mutate after
  add/edit/delete/report. The visible mod page (`ModPage.tsx`) lazily mounts the comment
  panel, so no comment traffic happens for mods the user never opens.

### 3.3 Session and token storage

- Supabase access token + refresh token are stored only in the **OS credential vault**
  (Windows Credential Manager; aVIary ships Windows NSIS, `tauri.conf.json` bundle
  targets). Not in `localStorage`, `config.json`, state files, logs or Query cache.
- Rust owns the session. The WebView receives only a small public status
  (`signed_in`, username, whether TOTP is enrolled, whether the current session is
  aal1/aal2), never access/refresh tokens or email.
- Refresh rotation: single-flight refresh in Rust before expiry and before every
  write/report; on invalid/revoked refresh, clear vault and return signed-out state.
  Sign-out calls Supabase logout and clears the vault.
- If the vault is unavailable, refuse to fall back to plaintext; show "cannot store
  session securely" and keep the user signed out.
- Account deletion and sign-out clear any local drafts tied to the account. Public
  comment read cache is not secret.

### 3.4 Plain-text content and pagination

- Body: plain text only; no markdown parser, no HTML injection, no embedded images or
  iframes. Render as React text (`white-space: pre-wrap`) and keep line breaks. This
  matches the existing `plain()` convention at `ModPage.tsx:14` and `ModPage.tsx:25`.
- Validation: trimmed non-empty, 1–2000 Unicode code points, UTF-8 bytes <= 8000,
  reject NUL/control chars except `\n`/`\t`, normalize NFC before storage. No HTML
  escaping is relied on for safety; React text nodes are the rendering boundary.
- URL handling: v1 keeps URLs as plain text (no auto-linkify) to avoid link-spam and
  opener abuse; safe linkification is **OPEN** if requested.
- List: flat list, newest-first, cursor/keyset pagination on `(topic, created_at, id)`
  with `id` (UUID) as tie-breaker, page size 20, max 50. Public list returns only
  `deleted_at is null` comments with author username, body, timestamps and edited flag.
- Lazy-loaded: only when the visible mod's comments panel is opened; no comments fetch on
  catalog boot or Discover list rendering.
- Offline: reads may show the last cached page for that topic with an "offline/stale"
  marker, stored under a separate cache namespace next to the catalog cache
  (`%LOCALAPPDATA%\aviary\cache\`), not as trusted catalog data. Writes/edits/deletes/
  reports require connectivity and fail with a clear offline message; no queued offline
  writes in v1 (avoids stale sessions and duplicate posts).

### 3.5 Data model (Postgres)

All tables in the `public` schema (or a dedicated `comments` schema exposed to
PostgREST). UUID primary keys; timestamps `timestamptz`.

**`profiles`**

- `id uuid primary key references auth.users(id) on delete cascade`
- `username text not null` — public handle, 3–24 chars, `[a-z0-9_-]` after normalization,
  reserved-name list; unique case-insensitively via `unique index on lower(username)`
  (or `citext`)
- `created_at timestamptz not null default now()`, `updated_at`
- `banned_at timestamptz null` (only service role/moderator can set)
- **Email is never stored in `profiles`**; it lives only in `auth.users` and is never
  exposed by any view/RPC to clients.

**`comments`**

- `id uuid primary key default gen_random_uuid()`
- `topic text not null` — validated key shape and <= 256 chars; indexed
- `author_id uuid not null references profiles(id)`
- `body text not null` — check `char_length(body) between 1 and 2000` and
  `octet_length(body) <= 8000`
- `created_at timestamptz not null default now()`
- `updated_at timestamptz not null default now()`
- `edited_at timestamptz null` — set by trigger when body changes after creation
- `deleted_at timestamptz null` — soft delete; public list excludes these
- Constraints/triggers: body/author/topic immutable except body & edit fields; updates
  cannot change `author_id`, `topic`, `created_at`; soft delete is one-way via RPC.
- Indexes: `(topic, created_at desc, id desc) where deleted_at is null` for keyset
  pagination; `(author_id, created_at desc)` for rate checks.

**`reports`**

- `id uuid primary key`, `comment_id uuid not null references comments(id)`,
  `reporter_id uuid not null references profiles(id)`,
  `reason text not null check (reason in ('spam','abuse','off_topic','other'))`,
  `detail text null check (detail is null or char_length(detail) <= 500)`,
  `status text not null default 'open' check (status in ('open','resolved','dismissed'))`,
  `created_at timestamptz`, `resolved_at timestamptz`, `resolved_by text null`
- `unique (comment_id, reporter_id)` prevents duplicate report spam per reporter.

**`moderation_actions`**

- `id uuid primary key`, `comment_id uuid null`, `report_id uuid null`,
  `actor text not null` (maintainer id or `service_role`/script label),
  `action text not null check (action in ('hide_comment','restore_comment','ban_user',
  'unban_user','dismiss_report','delete_account','note'))`,
  `note text null`, `created_at timestamptz not null default now()`
- Append-only audit table; not writable/readable by app clients.

**`account_deletion_requests`** (optional) if self-deletion is asynchronous; or keep
deletion synchronous via a `SECURITY DEFINER` RPC (see §3.7).

### 3.6 RLS policy summary

Enable RLS on every table and verify with anon/authenticated tokens.

| Table | anon | authenticated |
|---|---|---|
| `profiles` | `SELECT` only (id, username, created_at; **not email**) | `SELECT`; insert own row via sign-up trigger/RPC; update own username only |
| `comments` | `SELECT` where `deleted_at is null` | `SELECT` where `deleted_at is null`; `INSERT` with `author_id = auth.uid()`, own profile not banned, body length checks, optional rate-limit check, and MFA check; `UPDATE` own row body only via RPC (or column-limited) setting `edited_at`; `DELETE` denied physically, soft delete own via RPC |
| `reports` | none | `INSERT` with `reporter_id = auth.uid()` and existing comment; `SELECT` own reports; update/delete denied |
| `moderation_actions` | none | none (service role only) |

Additional policy details:

- **MFA policy:** posting allowed with or without TOTP. A user who never enrolled posts
  at `aal1`. A user who has a verified TOTP factor must complete the challenge; require
  `aal2` for their writes (and optionally enforce with a helper that checks whether the
  user has a verified factor). This honors "optional TOTP" while protecting enrolled
  accounts. **OPEN:** confirm whether enrolled users must be aal2 for all writes.
- **No email exposure:** never `select *` from `auth.users` via a public view; profiles
  are the only public identity table. Usernames are public; emails are not.
- **Definer functions:** RPCs (`post_comment`, `edit_comment`, `soft_delete_comment`,
  `report_comment`, `delete_my_account`, username lookup if any) use
  `SECURITY DEFINER`, `set search_path = public, pg_temp`, pin `auth.uid()`, revoke
  execute from `public`/`anon` where applicable, and re-check body/topic/rate limits.
  RLS remains the primary boundary; RPCs must not become confused-deputy holes.
- **Rate limit policies:** enforced in DB/RPC for comments and reports (client-side
  checks are advisory only; Rust also checks for fast, friendly errors). Suggested
  starting values (OPEN to tune): 5 comments per 10 minutes and 20 per day per user,
  10 edits per hour per user, 1 open report per comment per reporter, 20 reports per day
  per user. DB checks count indexed rows and fail with a distinct rate-limit error.
- **Topic validation:** RPC validates the canonical `v1/...` shape and percent-encoding,
  max length 256. Write commands compute the topic in Rust from catalog/source config so
  arbitrary topic creation from the WebView is avoided.

### 3.7 Account deletion and retention

- **Self-delete:** an authenticated user invokes `auth_delete_account` (fresh sign-in
  preferred; require aal2 if TOTP enrolled). A `SECURITY DEFINER` RPC or maintainer-run
  admin path removes the Auth user (`auth.users`), which cascades the profile and PII.
  Comments: recommended default is to **anonymize** comments (`author_id` detached or
  author displayed as `[deleted]`) unless the user chooses to delete their comments;
  **OPEN:** choose delete-all vs anonymize-keep.
- **Retention:** soft-deleted comments retained for audit for 90 days, reports and
  moderation actions retained 12 months, then purged by a maintainer script. Auth logs
  retained per Supabase project settings. Publish these periods in a short privacy note
  before launch. **OPEN:** tighten/confirm periods; identify the data controller.
- **Do not** collect emails in profiles, phone numbers, real names, or IP-based tracking
  beyond Supabase's infrastructure logs.

### 3.8 Rate limiting and abuse notes

- Email verification required before posting; Supabase Auth rate limits on sign-up,
  sign-in, password reset and email resend; custom SMTP provider should have its own
  bounce/rate safeguards.
- Per-user DB rate limits above; per-comment length and control-char validation; unique
  report constraint; no image uploads.
- Rust layer maps 429/rate-limit errors to a localized message; never retries
  writes blindly (avoids duplicate comments).
- Maintainer break-glass: disable posting via a small DB flag (e.g. a `settings` row
  checked by RLS/RPC) so a spam flood can be stopped without shipping a new app build.
  **OPEN:** add admin flag in v1 or keep manual.
- No automated content classifier in v1; rely on verified email, rate limits, reports
  and moderation. If spam becomes severe, add keyword/URL throttles or external spam
  scoring later.

## 4. Auth flows

Backend: Supabase Auth (GoTrue) called from Rust over HTTPS. Password hashing, token
issuance and refresh stay in Supabase; aVIary never sees or stores passwords after the
request completes and never logs them.

### 4.1 Sign-up (username, email, password)

1. User enters username, email, password in the app. Client-side validation: username
   format and length, email shape, password strength (minimum length; Supabase policy
   configured server-side too).
2. Rust calls Supabase `signUp` with email/password and `data: { username }`.
3. A database trigger/`SECURITY DEFINER` function creates the `profiles` row from
   `auth.users` metadata, normalizing/validating username and enforcing uniqueness
   case-insensitively. If the username is taken, surface a clear username error (never
   reveal the email); handle conflict transactionally.
4. Supabase sends an email verification message via custom SMTP. Until verified, the
   account can sign in at most to request verification/reset but **cannot post**;
   `auth_verify_email` confirms the code/token, then the session can write.
5. Rate-limit resends; show a neutral message if the email is already registered to
   avoid account enumeration.

### 4.2 Sign-in

- v1: sign in with **email + password** through Supabase Auth; username is the public
  display handle. (Username-or-email login needs an RPC that resolves username to email
  and adds enumeration/complexity; **OPEN** whether to add it later.)
- On success Rust stores access + refresh tokens in the OS vault; returns public session
  status. If the account has a verified TOTP factor, respond "TOTP challenge required"
  with an `aal1` session and complete §4.3 before allowing writes.
- Generic error text for bad credentials; never echo email or token in errors.

### 4.3 Optional TOTP enrollment and challenge

- **Enrollment is optional and user-initiated** from Settings/Account. It does not gate
  posting for users who never enroll.
- Enroll flow: authenticated user → `auth_totp_enroll_start` → Rust calls Supabase MFA
  enroll for `totp` with a friendly issuer/account label → returns the secret and an
  `otpauth://` URI (and a locally generated QR SVG/data URL; no remote QR image, CSP
  unchanged). Secret is shown once, with a warning. User enters a 6-digit code →
  `auth_totp_enroll_verify` → Supabase verifies and activates the factor. Unverified
  factors are cleaned up.
- Sign-in with enrollment: password succeeds at `aal1`; app prompts for the 6-digit
  TOTP code; Rust calls challenge + verify, upgrading the session to `aal2`; store the
  upgraded tokens in the vault. The code is never logged.
- Lost authenticator: no silent bypass in the app. Recovery via verified email reset /
  maintainer-assisted factor removal (service role, audited). **OPEN:** whether to add
  one-time recovery codes or support contact flow and policy for lost TOTP.

### 4.4 Password reset / email recovery

- Use Supabase email recovery OTP/code flow (not a deep link, to avoid CSP and custom
  scheme changes): `auth_reset_request(email)` sends a recovery code/link via custom
  SMTP; user enters code + new password in-app; Rust calls verify/recovery then updates
  the password, then clears any old sessions if configured.
- Reset response is generic (do not confirm whether an email exists). Resend is rate
  limited. Recovery email content is configured in Supabase templates with the project's
  sender domain.
- If email verification or reset mail is unreliable, check Supabase SMTP settings and
  provider limits first; document the sender address in the app's account UI.

### 4.5 Session refresh and revocation

- On app start, `auth_status` reads the vault, validates/refreshes if needed (single
  flight), and returns public status. Public comment reads never require a session.
- Before a write/report/account action, Rust refreshes if the access token is near
  expiry. Refresh failure → clear vault, signed-out state, toast "session expired".
- Sign-out revokes refresh token at Supabase and deletes vault entry. Password reset
  and account deletion revoke sessions. No token is ever passed to the WebView.

## 5. Alternative backend comparison

Free-tier figures below were **checked 2026-12-25** from the providers' public pricing
pages (`supabase.com/pricing`, `appwrite.io/pricing` + free-plan docs,
`developers.cloudflare.com/d1/platform/pricing/`, `turso.tech/pricing`,
`neon.com/pricing`, and GitHub/giscus docs). Providers change limits; **re-verify before
implementation** and treat figures as planning inputs, not guarantees.

| Backend | Free-tier limits (checked 2026-12-25) | Auth + optional TOTP fit | Comments/moderation fit | Fit for aVIary |
|---|---|---|---|---|
| **Supabase** (recommended) | Free: 500 MB Postgres, 1 GB file storage (unused), 5 GB egress, 50,000 MAU, unlimited API requests, 2 active projects; **pauses after 1 week inactivity**; custom SMTP on Free | Built in: email/password, email verification, password reset, optional TOTP MFA, session refresh; no custom auth code; free-tier SMTP limits require configuring custom SMTP | Postgres + RLS + indexes + RPC triggers; keyset pagination natural; reports/moderation tables easy; maintenance via dashboard/SQL | **Best fit.** Auth, DB, RLS and MFA all in one free service; Rust calls REST directly; main risk is idle pause and SMTP setup |
| **Appwrite** | Free plan at organization level (resources shared across org); published caps in Console; when a limit is hit the project freezes (Console read-only until upgrade/cleanup); current 2026 pricing page no longer lists fixed free numbers | Built-in Auth with email/password and TOTP MFA; accounts/sessions APIs; self-host option | Databases with document permissions (not Postgres RLS); queries/pagination possible; moderation via server SDK only (service key never in app) | Viable, but free-plan freeze semantics and document-permission model make relational reporting/rate limits coarser; needs a separate auth/data service style in Rust; migration/exit path weaker than plain Postgres |
| **GitHub Discussions / giscus** | Free on public GitHub repos (giscus app); no extra hosting cost; GitHub API/Discussions rate limits apply | **GitHub identity only** — no username/password/email accounts, no aVIary-owned TOTP enrollment or recovery; identity and 2FA are GitHub's account only | Discussion threads per repo/category; giscus maps pages via term/URL; moderation through GitHub; one shared repo for all mods or complex term mapping; no custom rate limits | **Rejected** under the user decision "accounts = username + password + email": forces GitHub accounts and gives no email/password signup or aVIary-controlled optional TOTP. Only viable if identity requirements are relaxed |
| **Cloudflare Workers + D1** | Workers Free: 100,000 requests/day; D1 Free: 5 million rows read/day, 100,000 rows written/day, 5 GB total storage, 10 databases; scale-to-zero compute | **No built-in auth** — custom password hashing, sessions, email verification via external SMTP, TOTP enrollment/challenge code, reset flows all ours; higher security risk | SQLite with SQL; custom API endpoints; moderation tooling custom; rate limiting via Durable Objects/KV or SQL; good edge latency | Good cost/latency, **too much auth code** for this project; email/SMTP still external; only pick if maintainer wants to own auth and API |
| **Turso** (libSQL) | Free: 100 databases, 5 GB storage, 500M rows read/month, 10M rows written/month, 3 GB syncs/month, 1-day point-in-time restore; pricing page notes Turso is now part of Supabase | Database only — **no auth/MFA/email**; needs an API layer (Workers/Functions) plus auth provider and SMTP; custom TOTP if not using an IdP | SQL/libSQL good for comments; replication/embedded reads not useful with multi-user writes; moderation custom | **Rejected for MVP:** adds another service (auth/API layer) and still needs email; only interesting as a later DB alternative |
| **Neon** | Free: 100 projects, 1 GB storage/project (20 GB total), 100 CU-hours/project/month, 5 GB egress/project, scale-to-zero after 5 min idle, **does not pause Free projects for inactivity**; managed Better Auth option | Postgres only; managed Better Auth can cover email/password + sessions (verify TOTP/MFA support and limits before relying on it); otherwise external auth | Serverless Postgres, SQL/RLS-capable; needs a server/function layer or direct Postgres connection from Rust; moderation via SQL | **Viable fallback** if Supabase idle pause or SMTP is a blocker, but requires more moving parts (auth provider + API/role enforcement) than Supabase; revisit if pause becomes a real problem |

Constraints captured:

- **GitHub Discussions/giscus: GitHub identity only.** It cannot satisfy
  username+password+email accounts or app-owned optional TOTP.
- **Cloudflare Workers + D1: custom auth code required.** Every account/security flow
  (password storage, verification, reset, sessions, TOTP, rate limiting) becomes aVIary's
  responsibility.
- **Free-tier limits, pausing and SMTP:** Supabase pauses after 7 days idle; Appwrite
  freezes a project at resource cap; Neon scales to zero but does not pause Free for
  inactivity; Supabase/Appwrite/Workers/Neon all need an external or configured SMTP
  path for production email; free SMTP tiers have daily/monthly caps (verify provider
  at implementation time).

## 6. Threat model, security, and moderation

### 6.1 Threats and mitigations

| Threat | Mitigation |
|---|---|
| XSS / HTML injection via comments | Plain text only, React text nodes, no markdown/HTML renderer, no `dangerouslySetInnerHTML`, CSP unchanged (`tauri.conf.json:31`) |
| Token theft / exposure in WebView | Tokens only in OS credential vault and Rust memory; WebView gets status only; no Supabase JS SDK; no tokens/emails in logs or Query cache |
| Service-role key leak | Never shipped; stored only in maintainer tooling outside repo; rotate if exposed; anon key + RLS is the app boundary |
| Broken RLS / privilege escalation | Test policies with anon and authenticated roles; column-limited views; `SECURITY DEFINER` functions pin `search_path`, validate inputs, re-check `auth.uid()`; deny direct writes to reports/moderation/moderator fields |
| Spam/bots | Email verification, auth rate limits, DB/RPC comment and report rate limits, length bounds, report queue, maintainer disable-posting flag; no offline queued writes |
| Impersonation / username squatting | Case-insensitive unique usernames, reserved names, format limits; consider confusable/homoglyph checks later; auth email stays private |
| Account enumeration | Generic errors on sign-up/reset/sign-in; do not expose emails; username availability check is an intentional exception (OPEN if avoidable) |
| Malicious GitHub/third-party mod comment vandalism | Comments never signed/trusted; topic source-qualified; moderation and reports apply equally to unverified sources; UI marks comments as community content, not curator review |
| Stale cache / offline confusion | Separate comment cache namespace marked stale/offline; no writes offline; catalog `Catalog.offline` pattern reused (`catalog.rs:66-67`) |
| Supply-chain / dependency surface | No new runtime dependencies proposed by this RFC; Rust HTTP uses existing HTTPS-only client; future implementation adds auth/vault/QR crates deliberately with review |
| Replay/duplicate writes | Short-lived access token, refresh rotation, no blind write retry; unique report constraint |
| Illegal content / safety escalation | Report reasons include abuse; maintainer removes content, bans accounts, preserves moderation log, publishes contact route; legal compliance decision is OPEN |

### 6.2 Moderation plan (v1)

1. Users can report any visible comment when signed in. Reasons: spam, abuse,
   off-topic, other (+ <=500 char note). Reports are private to reporter and maintainers.
2. Maintainer triage runs through Supabase dashboard/SQL or a local service-key script
   (never in the app): dismiss, soft-delete (`deleted_at`), or ban (`profiles.banned_at`)
   plus append a `moderation_actions` row. Target response time is best-effort (propose
   72 hours; **OPEN**).
3. Comment authors can edit (unlimited or windowed; **OPEN**) and soft-delete their own
   comments. Public list hides deleted rows; moderation retains the row for audit.
4. Banned accounts cannot post/comment/report; their existing content stays visible
   unless separately hidden. Unban restores normal ability.
5. No in-app moderator role/admin UI in v1. If added later, use a `moderators` table or
   JWT custom claim with RLS for read-only report queue and moderator actions, still no
   service-role key in the app.
6. Publish short community rules and a privacy note (what is stored, retention, how to
   report, how to delete the account) before enabling comments in a release.

### 6.3 Unresolved decisions for the maintainer

1. **TOTP enforcement after enrollment:** confirm that enrolled users must complete
   TOTP (aal2) for writes, while never-enrolled users post at aal1.
2. **Sign-in identifier:** email+password in v1 (username public), or add
   username-or-email sign-in via a resolving RPC.
3. **Account deletion content policy:** anonymize/keep comments vs delete all of the
   user's comments; exact retention periods (proposed 90 days soft-deleted comments,
   12 months moderation records).
4. **SMTP provider and sender domain:** which free/near-free provider and From address;
   who owns the domain and Supabase project/org; budget for paid tier if idle pause or
   limits bite.
5. **Idle pause mitigation:** scheduled keep-alive, manual unpause, or upgrade plan.
6. **Edit policy:** unlimited edits with `edited_at`, or an edit window (e.g. 15 min);
   whether comments can be deleted by their author or only flagged.
7. **URLs in comments:** keep as plain text (recommended v1) or safe-linkify `https://`
   URLs for Tauri opener.
8. **Comment placement:** ModPage only vs also MyMods/installed view and Discover cards;
   whether comments are visible on official-only surfaces.
9. **Topic aliases:** handling GitHub repo renames and registry source-id changes
   (redirect table vs new thread by design).
10. **Moderation ownership/SLA/legal:** who moderates, response target, takedown contact,
    data-controller identity, and age/age-rating policy.
11. **Feature kill switch:** DB flag to disable posting/reporting without an app update.
12. **Optional future features:** threaded replies, reactions, notifications, moderator
    in-app UI, i18n language hints on comments — explicitly out of scope for v1.

## 7. Verification and non-goals

- This RFC changes documentation only. It adds **no** runtime code, **no** dependency,
  **no** CSP/allowlist change, **no** catalog schema change, and **no** service-role key
  usage in the app.
- Before implementation, verify: free-tier limits and Supabase SMTP/MFA behavior, RLS
  policies with both anon and authenticated tokens, topic percent-encoding and
  source-qualified key derivation against `catalog.rs`/`config.rs`, credential-vault
  behavior on Windows, and offline read/write error paths.
- Acceptance criteria for a future implementation PR: public read without login; write/
  edit/delete/report require a signed-in account; TOTP optional; all three source types
  produce correct `v1/...` topics; comments never enter the signed catalog; no tokens or
  emails leave Rust; comments panel lazy-loads only for the visible mod; 2000-char limit
  and keyset pagination; service-role key absent from the bundle.
