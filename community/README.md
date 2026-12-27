# Comments, votes and favorites

A small service for the comments and the "Works for me / Does not work" votes under mods in aVIary.
It runs on Cloudflare's free plan (one Worker, one D1 database, Workers AI). When a daily limit is
reached it answers with an error until the next day; it does not start to cost money.

| | |
|---|---|
| Reading, voting, favorites | no account |
| Writing, reporting | signed in with GitHub, Discord or Fluxer |
| Kept about a player | the name on that site, and a keyed hash of the account number |
| Not kept | e-mail address, account number, IP address, tokens of those sites |

**Moderation.** Fixed rules refuse links, spam and repeated posts right away (`src/text.ts`). Everything
else shows at once, and a language model looks at it within seconds (`src/moderate.ts`): it can only
answer show, hide or unsure. What it hides or doubts, and what readers report, waits in aVIary under
Settings for a moderator. Three reports hide a comment until then.

**Favorites.** Each copy of aVIary counts once per mod, by the same random number as for votes. The scheduled
job writes all totals into one row every ten minutes, because aVIary asks for them at every start and a free
database has a daily limit on rows read. aVIary adds these numbers to the stars on GitHub. It does not give
stars itself: GitHub allows that only with write access to all public repositories of the player.

**After a change to `schema.sql`**, run step 3 again before the deploy; it only adds what is missing.

**Signing in.** aVIary makes a secret and opens `/login/<site>?challenge=<hash of the secret>`. After the
sign-in the browser opens `aviary://login/<code>`. The code works once, for five minutes, and only
together with the secret. So a link sent by somebody else cannot sign you in, or them as you.

## Test

```
npm test                                   # needs Node 24 or newer, nothing to install
```

## Set up (once)

1. `npx wrangler login`
2. `npx wrangler d1 create aviary-community`, and put the `database_id` in `wrangler.toml`
3. `npx wrangler d1 execute aviary-community --remote --file schema.sql`
4. `npx wrangler deploy` prints the address: `https://aviary-community.<name>.workers.dev`
5. Make an app at each site, with this redirect address (one per site):
   - GitHub: Settings > Developer settings > OAuth Apps, `<address>/login/github/callback`
   - Discord: discord.com/developers/applications > OAuth2, `<address>/login/discord/callback`
   - Fluxer: User settings > Applications, `<address>/login/fluxer/callback`
6. Store the keys: `npx wrangler secret put <NAME>` asks for the value, or use the dashboard (Workers >
   aviary-community > Settings > Variables and Secrets), **type Secret, not Text**. The names are `HASH_KEY`
   (any long random text; never change it afterwards), `GITHUB_ID`, `GITHUB_SECRET`, `DISCORD_ID`,
   `DISCORD_SECRET`, `FLUXER_ID` and `FLUXER_SECRET`. At Discord the secret is the **Client Secret** on the
   OAuth2 page (32 characters), not the Public Key (64). A site without keys is refused with `provider_off`.
7. Put the address in `SERVICE` in `crates/core/src/community.rs` and release aVIary.
8. Sign in once in aVIary, then make yourself moderator:
   ```
   npx wrangler d1 execute aviary-community --remote --command "UPDATE users SET admin = 1 WHERE name = '<your name>' AND provider = 'github'"
   ```

To switch everything off: `npx wrangler delete`. aVIary then says that the comments cannot be reached;
everything else keeps working.
