/** aviary:// links: what a clicked link asks the app to show. Never installs by itself. */
export type AppLink = { kind: 'mod'; id: string } | { kind: 'list'; text: string } | { kind: 'login'; code: string }

export function parseLink(raw: string): AppLink | null {
  const m = /^aviary:\/\/([a-z]+)\/?(.*)$/i.exec(raw.trim())
  if (!m) return null
  const kind = m[1].toLowerCase()
  const rest = m[2].replace(/\/+$/, '')
  if (kind === 'mod' || kind === 'install') {
    const id = decodeURIComponent(rest.split(/[/?#]/)[0] ?? '')
    return /^[a-z0-9][a-z0-9._-]{0,63}$/i.test(id) ? { kind: 'mod', id: id.toLowerCase() } : null
  }
  if (kind === 'list') {
    const code = decodeURIComponent(rest).replace(/^AVIARY-LIST:/i, '')
    return /^[A-Za-z0-9_-]{8,}$/.test(code) ? { kind: 'list', text: `AVIARY-LIST:${code}` } : null
  }
  // Back from signing in; the app only accepts it when it started that sign-in itself.
  if (kind === 'login') return /^[\w-]{20,64}$/.test(rest) ? { kind: 'login', code: rest } : null
  return null
}

/** The https page that hands a link to the app (GitHub and Reddit do not open aviary:// links). */
export const LINK_PAGE = 'https://aviary.at/open/'

/** "GitHub" for github.com, otherwise the site's own name (git.gtahub.st). */
export function hostLabel(url: string): string {
  try {
    const h = new URL(url).hostname
    return h === 'github.com' ? 'GitHub' : h
  } catch {
    return 'GitHub'
  }
}

/** The front page of the repository a mod lives in, where its star button is; null when it is not in one. */
export function repoPage(homepage: string): string | null {
  const m = /^https:\/\/(github\.com|git\.gtahub\.st)\/([^/?#]+)\/([^/?#]+?)(?:\.git)?(?:[/?#].*)?$/i.exec(homepage)
  return m ? `https://${m[1].toLowerCase()}/${m[2]}/${m[3]}` : null
}

/**
 * Where a player can report a problem with a mod: the issues page of its own repository.
 * Null when the mod's page is not a repository on a host that has one.
 */
export function issuesPage(homepage: string): string | null {
  const m = /^https:\/\/(github\.com|git\.gtahub\.st)\/([^/?#]+)\/([^/?#]+?)(?:\.git)?\/?$/i.exec(homepage)
  return m ? `https://${m[1].toLowerCase()}/${m[2]}/${m[3]}/issues` : null
}

export const modLink = (id: string) => `${LINK_PAGE}?mod=${encodeURIComponent(id)}`
/** Takes the short code: the long one makes links that browsers and Discord cut off. */
export const listLink = (short: string) => `${LINK_PAGE}?list=${encodeURIComponent(short)}`
