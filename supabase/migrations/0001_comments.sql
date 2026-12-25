-- Comments system for aVIary (Supabase free tier: Postgres + Auth + RLS).
--
-- Design:
--   * Accounts are Supabase Auth users (email + password). TOTP MFA is optional and enrollable from
--     the app; reading is public and posting never requires MFA.
--   * `profiles` holds the public username only. Email lives in `auth.users` and is never copied
--     here or exposed through the API; `login_email()` (service_role only) is the one bridge used by
--     the `comments-signin` Edge Function to turn a username into an email for GoTrue password
--     sign-in.
--   * Comments are keyed by a versioned, source-qualified topic key (see crates/core/src/comments.rs
--     and app/src/comments.ts):
--       official -> v1/official/<entry-id>
--       registry -> v1/registry/<source>/<entry-id>
--       github   -> v1/github/<owner>/<repo>
--     with each segment percent-encoded. Topics are version-independent: one thread per mod/source.
--   * Bodies are plain text, 1..2000 characters, trimmed by a trigger.
--   * Deletes are soft (`deleted_at`): reads filter `deleted_at is null`, authors can still see their
--     own deleted rows, and deleted rows cannot be restored (guard trigger).
--   * Moderators come from protected server metadata only:
--       auth.users.raw_app_meta_data (JWT `app_metadata`) -> {"role": "moderator"}
--     Only the Admin API with the service_role key can set `app_metadata`; users cannot. Never grant
--     the service_role key to the desktop app.
--
-- Rate limiting / moderation plan (free tier friendly):
--   * Writes/reads are throttled by Supabase Auth's built-in rate limits (sign-up, email, token
--     refresh) and by the per-author insert trigger below (5 comments / 10 minutes, checked against
--     all of the author's comments including deleted ones). Reads are keyset-paginated (limit <= 100)
--     so a single request cannot scan the table. The Edge Function `comments-signin` proxies username
--     sign-in to GoTrue so GoTrue's password rate limits still apply; add a CAPTCHA later if abused.
--   * Reports are one per user per comment and readable only by moderators. Moderators triage them
--     with the service_role key (Supabase Studio / Admin API), record every action in
--     `moderation_actions`, and hide comments by setting `deleted_at` (allowed by the update policy
--     for moderators). Client-supplied status columns are not in the insert column grants.
--   * Bodies are never HTML-rendered by the client. No image uploads, no markdown: plain text only.

create extension if not exists pgcrypto;

-- Public usernames. No email column by design.
create table public.profiles (
    user_id uuid primary key references auth.users (id) on delete cascade,
    username text not null check (username ~ '^[A-Za-z0-9_]{3,24}$'),
    created_at timestamptz not null default now()
);

create unique index profiles_username_lower_key on public.profiles (lower(username));

create table public.comments (
    id uuid primary key default gen_random_uuid(),
    topic text not null check (
        char_length(topic) <= 512
        and topic !~ '(^|/)\.\.?(/|$)'
        and regexp_replace(topic, '%[0-9A-F]{2}', '', 'g') !~ '%'
        -- Canonical encoding: reject uppercase triplets for unreserved bytes (A-Z, a-z, 0-9, -, ., _, ~).
        and topic !~ '%(2D|2E|3[0-9]|4[1-9A-F]|5[0-9A]|5F|6[1-9A-F]|7[0-9A]|7E)'
        and (
            topic ~ '^v1/official/([A-Za-z0-9._~-]|%[0-9A-F]{2})+$'
            or topic ~ '^v1/(registry|github)/([A-Za-z0-9._~-]|%[0-9A-F]{2})+/([A-Za-z0-9._~-]|%[0-9A-F]{2})+$'
        )
    ),
    author_id uuid not null default auth.uid() references public.profiles (user_id) on delete cascade,
    body text not null check (
        char_length(btrim(body)) between 1 and 2000
        and translate(body, E'\n\t', '') !~ '[[:cntrl:]]'
    ),
    created_at timestamptz not null default now(),
    edited_at timestamptz,
    deleted_at timestamptz
);

-- Keyset pagination: topic + newest first, id as tie-breaker.
create index comments_topic_created_idx on public.comments (topic, created_at desc, id desc);
create index comments_author_created_idx on public.comments (author_id, created_at desc);

create table public.reports (
    id uuid primary key default gen_random_uuid(),
    comment_id uuid not null references public.comments (id) on delete cascade,
    reporter_id uuid not null default auth.uid() references public.profiles (user_id) on delete cascade,
    reason text not null check (reason in ('spam', 'abuse', 'off_topic', 'other')),
    note text not null default '' check (
        char_length(note) <= 1000
        and translate(note, E'\n\t', '') !~ '[[:cntrl:]]'
    ),
    status text not null default 'open' check (status in ('open', 'resolved', 'dismissed')),
    created_at timestamptz not null default now(),
    resolved_at timestamptz,
    resolved_by uuid references public.profiles (user_id) on delete set null
);

create unique index reports_one_per_user_idx on public.reports (comment_id, reporter_id);
create index reports_status_created_idx on public.reports (status, created_at);

create table public.moderation_actions (
    id uuid primary key default gen_random_uuid(),
    moderator_id uuid not null default auth.uid() references public.profiles (user_id) on delete cascade,
    comment_id uuid references public.comments (id) on delete set null,
    report_id uuid references public.reports (id) on delete set null,
    action text not null check (
        action in ('hide_comment', 'restore_comment', 'edit_comment', 'dismiss_report', 'resolve_report', 'note')
    ),
    note text not null default '' check (char_length(note) <= 2000),
    created_at timestamptz not null default now()
);

create index moderation_actions_created_idx on public.moderation_actions (created_at desc);

-- Moderator check: role is taken from the JWT's `app_metadata`, which only the Auth server
-- (Admin API / service_role) can write. Nothing the desktop client sends can set it.
create or replace function public.is_moderator()
returns boolean
language sql
stable
set search_path = ''
as $$
    select coalesce(auth.jwt() -> 'app_metadata' ->> 'role', '') = 'moderator';
$$;

-- Sign-up trigger: creates the public profile from the metadata the client sent to GoTrue.
create or replace function public.handle_new_user()
returns trigger
language plpgsql
security definer
set search_path = ''
as $$
declare
    uname text := btrim(coalesce(new.raw_user_meta_data ->> 'username', ''));
begin
    if uname !~ '^[A-Za-z0-9_]{3,24}$' then
        raise exception 'invalid_username';
    end if;
    insert into public.profiles (user_id, username) values (new.id, uname);
    return new;
exception
    when unique_violation then
        raise exception 'username_taken';
end;
$$;

create trigger on_auth_user_created
    after insert on auth.users
    for each row execute function public.handle_new_user();

-- Username availability pre-check (usernames are public; emails are never touched).
create or replace function public.username_available(p_username text)
returns boolean
language sql
stable
security definer
set search_path = ''
as $$
    select btrim(p_username) ~ '^[A-Za-z0-9_]{3,24}$'
        and not exists (
            select 1 from public.profiles where lower(username) = lower(btrim(p_username))
        );
$$;

-- Username -> email lookup for the `comments-signin` Edge Function only. Deliberately not
-- executable by anon/authenticated so the API never returns an email to a client.
create or replace function public.login_email(p_username text)
returns text
language sql
stable
security definer
set search_path = ''
as $$
    select u.email
    from auth.users u
    join public.profiles p on p.user_id = u.id
    where lower(p.username) = lower(btrim(p_username))
    limit 1;
$$;

-- Comments insert guard: author is always auth.uid(), body is trimmed/validated, and the per-author
-- rate limit (5 comments / 10 minutes, deleted ones included) is enforced server-side. The
-- transaction-scoped advisory lock serializes same-author inserts so a race cannot exceed the limit.
create or replace function public.comments_before_insert()
returns trigger
language plpgsql
security definer
set search_path = ''
as $$
declare
    recent integer;
begin
    new.author_id := auth.uid();
    if new.author_id is null then
        raise exception 'not_authenticated' using errcode = '28000';
    end if;
    new.body := btrim(new.body);
    if char_length(new.body) < 1 then
        raise exception 'empty_body';
    end if;
    if char_length(new.body) > 2000 then
        raise exception 'body_too_long';
    end if;
    new.created_at := now();
    new.edited_at := null;
    new.deleted_at := null;
    -- Serialize concurrent inserts per author so two racing requests cannot both pass the count.
    perform pg_advisory_xact_lock(hashtextextended(new.author_id::text, 0));
    select count(*) into recent
    from public.comments
    where author_id = new.author_id and created_at > now() - interval '10 minutes';
    if recent >= 5 then
        raise exception 'rate_limited: at most 5 comments per 10 minutes' using errcode = 'P0001';
    end if;
    return new;
end;
$$;

create trigger comments_before_insert
    before insert on public.comments
    for each row execute function public.comments_before_insert();

-- Comments update guard: only body, edited_at and deleted_at change; topics/authors/timestamps are
-- immutable; edits stamp edited_at; soft-deletes are one-way and stamped server-side.
create or replace function public.comments_guard_update()
returns trigger
language plpgsql
set search_path = ''
as $$
begin
    if new.id <> old.id
        or new.topic <> old.topic
        or new.author_id <> old.author_id
        or new.created_at <> old.created_at then
        raise exception 'comments: only body and soft-delete may change';
    end if;
    if old.deleted_at is not null and new.deleted_at is distinct from old.deleted_at then
        raise exception 'comments: a deleted comment cannot be restored';
    end if;
    if new.body is distinct from old.body then
        if new.deleted_at is distinct from old.deleted_at then
            raise exception 'comments: edit and delete must be separate requests';
        end if;
        new.body := btrim(new.body);
        new.edited_at := now();
    else
        new.edited_at := old.edited_at;
        if new.deleted_at is not null and old.deleted_at is null then
            new.deleted_at := now();
        end if;
    end if;
    return new;
end;
$$;

create trigger comments_guard_update
    before update on public.comments
    for each row execute function public.comments_guard_update();

-- Reports: reporter is always auth.uid(); targets must be live comments.
create or replace function public.reports_before_insert()
returns trigger
language plpgsql
security definer
set search_path = ''
as $$
begin
    new.reporter_id := auth.uid();
    new.status := 'open';
    new.resolved_at := null;
    new.resolved_by := null;
    if not exists (
        select 1 from public.comments c where c.id = new.comment_id and c.deleted_at is null
    ) then
        raise exception 'comment_not_found';
    end if;
    new.note := btrim(coalesce(new.note, ''));
    return new;
end;
$$;

create trigger reports_before_insert
    before insert on public.reports
    for each row execute function public.reports_before_insert();

create or replace function public.moderation_actions_before_insert()
returns trigger
language plpgsql
security definer
set search_path = ''
as $$
begin
    if not public.is_moderator() then
        raise exception 'not_a_moderator' using errcode = '42501';
    end if;
    new.moderator_id := auth.uid();
    return new;
end;
$$;

create trigger moderation_actions_before_insert
    before insert on public.moderation_actions
    for each row execute function public.moderation_actions_before_insert();

-- Row level security.

alter table public.profiles enable row level security;
alter table public.comments enable row level security;
alter table public.reports enable row level security;
alter table public.moderation_actions enable row level security;

create policy profiles_public_read on public.profiles
    for select to anon, authenticated using (true);

create policy comments_public_read on public.comments
    for select to anon, authenticated
    using (deleted_at is null or author_id = auth.uid() or public.is_moderator());

create policy comments_insert_own on public.comments
    for insert to authenticated with check (author_id = auth.uid());

create policy comments_update_own on public.comments
    for update to authenticated
    using (author_id = auth.uid() or public.is_moderator())
    with check (author_id = auth.uid() or public.is_moderator());

-- No DELETE policy: comments are soft-deleted through `comments_update_own` (deleted_at), and the
-- DELETE privilege is revoked below, so no client can bypass the soft-delete guard trigger.
create policy reports_insert_own on public.reports
    for insert to authenticated with check (reporter_id = auth.uid());

create policy reports_moderator_read on public.reports
    for select to authenticated using (public.is_moderator());

create policy reports_moderator_update on public.reports
    for update to authenticated
    using (public.is_moderator()) with check (public.is_moderator());

create policy moderation_actions_moderator_read on public.moderation_actions
    for select to authenticated using (public.is_moderator());

create policy moderation_actions_moderator_insert on public.moderation_actions
    for insert to authenticated
    with check (moderator_id = auth.uid() and public.is_moderator());

-- Privileges: RLS narrows these; column grants keep server-controlled columns out of reach.
-- Start from no table privileges for client roles, then grant only the intended columns. There is
-- no DELETE grant on comments: soft delete is an UPDATE of deleted_at.
revoke all on table
    public.profiles,
    public.comments,
    public.reports,
    public.moderation_actions
from anon, authenticated;
revoke delete on table public.comments from anon, authenticated;
alter default privileges in schema public revoke delete on tables from anon, authenticated;

-- profiles: only the public columns, never a table-wide SELECT grant.
grant select (user_id, username, created_at) on public.profiles to anon, authenticated;

grant select on public.comments to anon, authenticated;
grant insert (topic, body) on public.comments to authenticated;
grant update (body, deleted_at) on public.comments to authenticated;

grant select on public.reports to authenticated;
grant insert (comment_id, reason, note) on public.reports to authenticated;
grant update (status, resolved_at, resolved_by) on public.reports to authenticated;

grant select on public.moderation_actions to authenticated;
grant insert (comment_id, report_id, action, note) on public.moderation_actions to authenticated;

grant execute on function public.is_moderator() to anon, authenticated;
grant execute on function public.username_available(text) to anon, authenticated;

revoke all on function public.login_email(text) from public, anon, authenticated;
grant execute on function public.login_email(text) to service_role;
