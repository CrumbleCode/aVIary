# Comments and votes

A small service for the comments and the "Works for me / Does not work" votes under mods in aVIary.
It runs on Cloudflare's free plan (one Worker, one D1 database, Workers AI). When a daily limit is
reached it answers with an error until the next day; it does not start to cost money.

| | |
|---|---|
| Reading, voting | no account |
| Writing, reporting | signed in with GitHub, Discord or Fluxer |
| Kept about a player | the name on that site, and a keyed hash of the account number |
| Not kept | e-mail address, account number, IP address, tokens of those sites |

**Moderation.** Fixed rules refuse links, spam and repeated posts right away (`src/text.ts`). Everything
else shows at once, and a language model looks at it within seconds (`src/moderate.ts`): it can only
answer show, hide or unsure. What it hides or doubts, and what readers report, waits in aVIary under
Settings for a moderator. Three reports hide a comment until then.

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
6. Store the keys; each command asks for the value:
   ```
   npx wrangler secret put HASH_KEY         # any long random text; never change it afterwards
   npx wrangler secret put GITHUB_ID        # and GITHUB_SECRET, DISCORD_ID, DISCORD_SECRET,
                                            # FLUXER_ID, FLUXER_SECRET
   ```
7. Put the address in `SERVICE` in `crates/core/src/community.rs` and release aVIary.
8. Sign in once in aVIary, then make yourself moderator:
   ```
   npx wrangler d1 execute aviary-community --remote --command "UPDATE users SET admin = 1 WHERE name = '<your name>' AND provider = 'github'"
   ```

To switch everything off: `npx wrangler delete`. aVIary then says that the comments cannot be reached;
everything else keeps working.
