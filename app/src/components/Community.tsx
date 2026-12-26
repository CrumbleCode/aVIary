import { useEffect, useRef, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Check, EyeOff, Flag, LoaderCircle, MessageSquare, Send, ThumbsDown, ThumbsUp, Trash2, Users, X } from 'lucide-react'
import { api, toUiError, type ModComment, type SignInSite } from '../api'
import { ago, initials, otherBuilds, score, tint, type Count } from '../community'
import { Dialog } from './Dialog'
import { SiteIcon } from './SiteIcon'
import { buildName, keys, useCatalog } from '../hooks/data'

const SITES: { id: SignInSite; name: string }[] = [
  { id: 'discord', name: 'Discord' },
  { id: 'github', name: 'GitHub' },
  { id: 'fluxer', name: 'Fluxer' },
]
const siteName = (id: string) => SITES.find((s) => s.id === id)?.name ?? id
const MAX_CHARS = 1000
const PRIVACY = 'https://github.com/CrumbleCode/aVIary/blob/main/community/PRIVACY.md'

type Me = { name: string; provider: string; admin: boolean }

/** Who is signed in, and whether this version of aVIary has comments at all. */
function useCommunity() {
  return useQuery({ queryKey: keys.community, queryFn: api.communityState, staleTime: Infinity })
}
function useOfMod(modId: string, on: boolean) {
  return useQuery({ queryKey: [...keys.comments, modId], queryFn: () => api.communityRead(modId), staleTime: 60_000, retry: false, enabled: on })
}

/** The sentence for the short reason the service gave. */
function useWhy() {
  const { t } = useTranslation()
  return (e: unknown) => {
    const u = toUiError(e)
    const why = u.kind === 'community' ? u.detail.replace(/^comments: /, '') : ''
    return t(`community.no.${why}`, { defaultValue: t('community.no.busy') })
  }
}

function Problem({ children }: { children: ReactNode }) {
  return (
    <p className="cm-problem" role="alert">
      {children}
    </p>
  )
}

function Avatar({ name, site }: { name: string; site: string }) {
  return (
    <span className={`cm-avatar tint-${tint(name)}`} aria-hidden="true">
      {initials(name)}
      <span className="cm-site">
        <SiteIcon site={site} size={10} />
      </span>
    </span>
  )
}

/** Short summary at the top of the mod page; a click goes to the whole story. */
export function CommunityChip({ modId, buildId, build }: { modId: string; buildId?: string; build: string }) {
  const { t } = useTranslation()
  const on = !!useCommunity().data?.on
  const q = useOfMod(modId, on)
  if (!on || !q.data) return null
  const s = score((buildId && q.data.votes[buildId]) || { yes: 0, no: 0 })
  const total = q.data.total
  if (s.kind === 'none' && total === 0) return null
  return (
    <button type="button" className="cm-chip" onClick={() => document.getElementById('community')?.scrollIntoView({ behavior: 'smooth', block: 'start' })}>
      {s.kind !== 'none' && (
        <span>
          <ThumbsUp size={15} />
          {s.kind === 'few' ? t('community.chipFew', { yes: s.yes, all: s.all, build }) : t('community.chipPercent', { percent: s.percent, build })}
        </span>
      )}
      {total > 0 && (
        <span>
          <MessageSquare size={15} />
          {t('community.chipComments', { count: total })}
        </span>
      )}
    </button>
  )
}

/** "Does it work?" and the comments of one mod from the official list. */
export function Community({ modId, version, build, buildId, installed }: { modId: string; version?: string; build: string; buildId?: string; installed: boolean }) {
  const state = useCommunity()
  const on = !!state.data?.on
  const q = useOfMod(modId, on)
  const why = useWhy()
  const { t } = useTranslation()
  if (!on) return null
  return (
    <div id="community" className="community">
      {q.isError ? (
        <section className="panel">
          <h2>
            <Users size={18} />
            {t('community.title')}
          </h2>
          <div className="cm-offline">
            <p>{why(q.error)}</p>
            <button type="button" className="btn-secondary small" onClick={() => void q.refetch()}>
              {t('common.tryAgain')}
            </button>
          </div>
        </section>
      ) : !q.data ? (
        <section className="panel">
          <p className="cm-waiting" role="status">
            <LoaderCircle size={18} className="spin" />
            {t('common.loading')}
          </p>
        </section>
      ) : (
        <>
          <Works modId={modId} version={version} build={build} buildId={buildId} installed={installed} votes={q.data.votes} mine={buildId ? q.data.my_votes[buildId] : undefined} />
          <Comments
            modId={modId}
            version={installed ? version : undefined}
            buildId={buildId}
            me={state.data!.me}
            first={q.data.comments}
            total={q.data.total}
            more={q.data.more}
          />
        </>
      )}
    </div>
  )
}

function Bar({ count }: { count: Count }) {
  const all = count.yes + count.no
  return (
    <span className="cm-bar" aria-hidden="true">
      {count.yes > 0 && <span className="yes" style={{ flexGrow: count.yes / all }} />}
      {count.no > 0 && <span className="no" style={{ flexGrow: count.no / all }} />}
    </span>
  )
}

function Works({
  modId,
  version,
  build,
  buildId,
  installed,
  votes,
  mine,
}: {
  modId: string
  version?: string
  build: string
  buildId?: string
  installed: boolean
  votes: Record<string, Count>
  mine?: boolean
}) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const why = useWhy()
  const catalog = useCatalog()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const here = (buildId && votes[buildId]) || { yes: 0, no: 0 }
  const s = score(here)
  const others = otherBuilds(votes, buildId)

  const vote = async (works: boolean) => {
    setBusy(true)
    setError(null)
    try {
      await api.communityVote(modId, buildId!, version, mine === works ? null : works)
      await qc.invalidateQueries({ queryKey: [...keys.comments, modId] })
    } catch (e) {
      setError(why(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <section className="panel">
      <h2>
        <Users size={18} />
        {t('community.worksTitle')}
      </h2>
      <div className="cm-works">
        <div className="cm-result">
          {s.kind === 'none' ? (
            <p>{t('community.worksNone', { build })}</p>
          ) : (
            <>
              <p className="cm-score">
                <strong>{s.kind === 'few' ? t('community.few', { yes: s.yes, all: s.all }) : `${s.percent}%`}</strong>
                <span>{t('community.saysWorks', { build })}</span>
              </p>
              <Bar count={here} />
              <p className="cm-legend">
                <span className="yes">
                  <Check size={14} />
                  {t('community.countYes', { count: here.yes })}
                </span>
                <span className="no">
                  <X size={14} />
                  {t('community.countNo', { count: here.no })}
                </span>
              </p>
            </>
          )}
        </div>
        <div className="cm-you">
          <span className="cm-ask">{t('community.ask')}</span>
          <div className="cm-vote" role="group" aria-label={t('community.ask')}>
            <button type="button" className={mine === true ? 'on yes' : ''} aria-pressed={mine === true} disabled={busy || !installed || !buildId} onClick={() => void vote(true)}>
              <ThumbsUp size={16} />
              {t('community.yes')}
            </button>
            <button type="button" className={mine === false ? 'on no' : ''} aria-pressed={mine === false} disabled={busy || !installed || !buildId} onClick={() => void vote(false)}>
              <ThumbsDown size={16} />
              {t('community.noVote')}
            </button>
          </div>
          <span className="cm-hint">{installed ? t(mine === undefined ? 'community.voteHint' : 'community.voteThanks') : t('community.voteAfterInstall')}</span>
        </div>
      </div>
      {error && <Problem>{error}</Problem>}
      {others.length > 0 && (
        <div className="cm-others">
          <span className="cm-ask">{t('community.others')}</span>
          <ul>
            {others.map(([b, c]) => (
              <li key={b}>
                <span>{buildName(catalog.data, b)}</span>
                <Bar count={c} />
                <span className="muted">{t('community.few', { yes: c.yes, all: c.yes + c.no })}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
  )
}

/** One comment. `actions` sits on the right of the first line, `below` under the text. */
function Comment({ c, actions, tags, below }: { c: ModComment; actions?: ReactNode; tags?: ReactNode; below?: ReactNode }) {
  const { i18n } = useTranslation()
  const catalog = useCatalog()
  const [now] = useState(Date.now)
  return (
    <li className="cm-item">
      <Avatar name={c.name} site={c.provider} />
      <div className="cm-main">
        <div className="cm-head">
          <strong title={siteName(c.provider)}>{c.name}</strong>
          <time dateTime={new Date(c.at).toISOString()} title={new Date(c.at).toLocaleString(i18n.language)}>
            {ago(c.at, now, i18n.language)}
          </time>
          {actions && <span className="cm-actions">{actions}</span>}
        </div>
        <p className="pre">{c.body}</p>
        {(tags || c.build || c.version) && (
          <div className="cm-tags">
            {tags}
            {c.build && <span>{buildName(catalog.data, c.build)}</span>}
            {c.version && <span>{c.version}</span>}
          </div>
        )}
        {below}
      </div>
    </li>
  )
}

function Comments({
  modId,
  version,
  buildId,
  me,
  first,
  total,
  more: firstMore,
}: {
  modId: string
  version?: string
  buildId?: string
  me: Me | null
  first: ModComment[]
  total: number
  more: boolean
}) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const why = useWhy()
  const [older, setOlder] = useState<{ list: ModComment[]; more: boolean } | null>(null)
  const [text, setText] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [reported, setReported] = useState<number[]>([])
  const [removing, setRemoving] = useState<number | null>(null)

  const run = async (f: () => Promise<unknown>) => {
    setBusy(true)
    setError(null)
    try {
      await f()
      return true
    } catch (e) {
      setError(why(e))
      void qc.invalidateQueries({ queryKey: keys.community })
      return false
    } finally {
      setBusy(false)
    }
  }
  const reload = () => qc.invalidateQueries({ queryKey: [...keys.comments, modId] })
  const list = [...first, ...(older?.list ?? []).filter((o) => !first.some((c) => c.id === o.id))]
  const more = older ? older.more : firstMore
  const chars = [...text.trim()].length

  return (
    <section className="panel">
      <h2>
        <MessageSquare size={18} />
        {t('community.title')}
        {total > 0 && <span className="cm-count">{total}</span>}
      </h2>
      {me ? (
        <form
          className="cm-form"
          onSubmit={(e) => {
            e.preventDefault()
            void run(async () => {
              await api.communityWrite(modId, text, buildId, version)
              setText('')
              await reload()
            })
          }}
        >
          <Avatar name={me.name} site={me.provider} />
          <div className="cm-box">
            <textarea rows={2} value={text} onChange={(e) => setText(e.target.value)} placeholder={t('community.placeholder')} aria-label={t('community.placeholder')} />
            <div className="cm-send">
              <span className={chars > MAX_CHARS ? 'danger' : undefined}>
                {chars > MAX_CHARS * 0.8 ? `${chars} / ${MAX_CHARS}` : t('community.as', { name: me.name, site: siteName(me.provider) })}
              </span>
              <button type="submit" className="btn-primary small" disabled={busy || chars < 2 || chars > MAX_CHARS}>
                <Send size={14} />
                {t('community.send')}
              </button>
            </div>
          </div>
        </form>
      ) : (
        <SignIn />
      )}
      {error && <Problem>{error}</Problem>}
      {list.length === 0 && <p className="cm-none">{t('community.none')}</p>}
      {list.length > 0 && (
        <ul className="cm-list">
          {list.map((c) => (
            <Comment
              key={c.id}
              c={c}
              actions={
                c.mine ? (
                  <button type="button" onClick={() => setRemoving(c.id)}>
                    <Trash2 size={14} />
                    {t('common.remove')}
                  </button>
                ) : reported.includes(c.id) ? (
                  <span className="cm-done">
                    <Check size={14} />
                    {t('community.reported')}
                  </span>
                ) : (
                  me && (
                    <button type="button" disabled={busy} onClick={() => void run(() => api.communityReport(c.id)).then((ok) => ok && setReported((r) => [...r, c.id]))}>
                      <Flag size={14} />
                      {t('community.report')}
                    </button>
                  )
                )
              }
            />
          ))}
        </ul>
      )}
      {more && (
        <button
          type="button"
          className="btn-secondary small cm-more"
          disabled={busy}
          onClick={() =>
            void run(async () => {
              const p = await api.communityRead(modId, list[list.length - 1].id)
              setOlder((o) => ({ list: [...(o?.list ?? []), ...p.comments], more: p.more }))
            })
          }
        >
          {t('community.more')}
        </button>
      )}
      <Dialog
        open={removing !== null}
        title={t('community.removeTitle')}
        onClose={() => setRemoving(null)}
        actions={
          <>
            <button type="button" className="btn-secondary" onClick={() => setRemoving(null)}>
              {t('common.cancel')}
            </button>
            <button
              type="button"
              className="btn-primary"
              onClick={() => {
                const id = removing!
                setRemoving(null)
                void run(async () => {
                  await api.communityRemove(id)
                  setOlder((o) => o && { ...o, list: o.list.filter((c) => c.id !== id) })
                  await reload()
                })
              }}
            >
              {t('common.remove')}
            </button>
          </>
        }
      />
    </section>
  )
}

function SignIn() {
  const { t } = useTranslation()
  const why = useWhy()
  const [at, setAt] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const sites = useQuery({ queryKey: keys.sites, queryFn: api.communityProviders, staleTime: 10 * 60_000, retry: 1 })
  const alive = useRef(true)
  useEffect(() => {
    alive.current = true
    return () => void (alive.current = false)
  }, [])
  const go = (site: { id: SignInSite; name: string }) => {
    setError(null)
    api.communityLogin(site.id).then(
      () => alive.current && setAt(site.name),
      (e) => alive.current && setError(why(e)),
    )
  }
  return (
    <div className="cm-signin">
      {at ? (
        <>
          <p className="cm-waiting" role="status">
            <LoaderCircle size={18} className="spin" />
            {t('community.waiting', { site: at })}
          </p>
          <button type="button" className="btn-secondary small" onClick={() => setAt(null)}>
            {t('community.otherSite')}
          </button>
        </>
      ) : (
        <>
          <p>
            <strong>{t('community.signIn')}</strong>
            <br />
            {t('community.privacy')}{' '}
            <button type="button" className="cm-more-link" onClick={() => void api.openLink(PRIVACY)}>
              {t('community.privacyMore')}
            </button>
          </p>
          <div className="cm-sites">
            {SITES.filter((s) => sites.data?.includes(s.id)).map((s) => (
              <button key={s.id} type="button" className="btn-secondary" onClick={() => go(s)}>
                <SiteIcon site={s.id} size={17} />
                {s.name}
              </button>
            ))}
          </div>
        </>
      )}
      {(error || sites.isError) && <Problem>{error ?? why(sites.error)}</Problem>}
    </div>
  )
}

/** In Settings: the player's sign-in, and for a moderator the comments that wait for a decision. */
export function CommunitySettings() {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const state = useCommunity()
  const why = useWhy()
  const [error, setError] = useState<string | null>(null)
  const [leaving, setLeaving] = useState(false)
  if (!state.data?.on) return null
  const me = state.data.me
  const run = (f: () => Promise<unknown>) => {
    setError(null)
    f()
      .catch((e) => setError(why(e)))
      .finally(() => {
        void qc.invalidateQueries({ queryKey: keys.community })
        void qc.invalidateQueries({ queryKey: keys.comments })
      })
  }
  return (
    <>
      <section className="panel">
        <h2>{t('community.title')}</h2>
        {me ? (
          <>
            <div className="cm-account">
              <Avatar name={me.name} site={me.provider} />
              <div>
                <strong>{me.name}</strong>
                <span>{t('community.via', { site: siteName(me.provider) })}</span>
              </div>
              <button type="button" className="btn-secondary small" onClick={() => run(api.communityLogout)}>
                {t('community.signOut')}
              </button>
            </div>
            <button type="button" className="btn-link danger" onClick={() => setLeaving(true)}>
              <Trash2 size={14} />
              {t('community.forget')}
            </button>
            <Dialog
              open={leaving}
              title={t('community.forget')}
              onClose={() => setLeaving(false)}
              actions={
                <>
                  <button type="button" className="btn-secondary" onClick={() => setLeaving(false)}>
                    {t('common.cancel')}
                  </button>
                  <button
                    type="button"
                    className="btn-primary"
                    onClick={() => {
                      setLeaving(false)
                      run(api.communityForget)
                    }}
                  >
                    {t('common.remove')}
                  </button>
                </>
              }
            >
              <p>{t('community.forgetConfirm')}</p>
            </Dialog>
          </>
        ) : (
          <SignIn />
        )}
        {error && <Problem>{error}</Problem>}
      </section>
      {me?.admin && <Review />}
    </>
  )
}

function Review() {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const why = useWhy()
  const catalog = useCatalog()
  const q = useQuery({ queryKey: keys.review, queryFn: api.communityReview, retry: false })
  const [error, setError] = useState<string | null>(null)
  const decide = (id: number, show: boolean, ban = false) => {
    setError(null)
    api
      .communityDecide(id, show, ban)
      .catch((e) => setError(why(e)))
      .finally(() => {
        void qc.invalidateQueries({ queryKey: keys.review })
        void qc.invalidateQueries({ queryKey: keys.comments })
      })
  }
  const list = q.data?.comments ?? []
  return (
    <section className="panel">
      <h2>
        {t('community.review')}
        {list.length > 0 && <span className="cm-count">{list.length}</span>}
      </h2>
      {(error || q.isError) && <Problem>{error ?? why(q.error)}</Problem>}
      {q.data && list.length === 0 && <p>{t('community.reviewNone')}</p>}
      <ul className="cm-list">
        {list.map((c) => (
          <Comment
            key={c.id}
            c={c}
            tags={
              <>
                <span className={c.hidden ? 'cm-hidden' : undefined}>
                  {c.hidden && <EyeOff size={12} />}
                  {c.hidden ? t('community.hidden') : t('community.visible')}
                </span>
                {c.reports > 0 && <span>{t('community.reports', { count: c.reports })}</span>}
                <span>{catalog.data?.mods.find((m) => m.source_id === 'official' && m.entry.id === c.mod)?.entry.name ?? c.mod}</span>
              </>
            }
            below={
              <div className="cm-decide">
                <button type="button" className="btn-secondary small" onClick={() => decide(c.id, true)}>
                  <Check size={14} />
                  {t('community.show')}
                </button>
                <button type="button" className="btn-secondary small" onClick={() => decide(c.id, false)}>
                  <EyeOff size={14} />
                  {t('community.hide')}
                </button>
                <button type="button" className="btn-link danger" onClick={() => decide(c.id, false, true)}>
                  {t('community.ban')}
                </button>
              </div>
            }
          />
        ))}
      </ul>
    </section>
  )
}
