import { useDeferredValue, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { api, latestVersion, toUiError, tr, type InstalledMod, type SourceView, type UiError } from '../api'
import { EmptyIcon, Loading, ModArt, ModImage } from '../components/Visuals'
import { Download, FlaskConical, FolderOpen, History, MoreHorizontal, Play, Plus, RefreshCw, Search, Send, Trash2, Wrench } from 'lucide-react'
import { ErrorBox } from '../components/ErrorBox'
import { Toggle } from '../components/Toggle'
import { ModLists } from '../components/ModLists'
import { SameModsBar } from '../components/SameMods'
import { AddMod } from '../components/AddMod'
import { LOCAL, addedMods, submitLink, type Added } from '../addMod'
import { useFolderDrop } from '../hooks/drop'
import { foreignToggleKey, useFlow, useToggles } from '../flow/context'
import { keys, modStatus, useCatalog, useInstalled, useSources } from '../hooks/data'
import { replacements } from '../replaced'
import { takeovers } from '../takeover'
import { filterAdded, filterForeign, filterInstalled, normalizeQuery } from '../mymodsFilter'

export function MyMods({
  onOpen,
  onChooseAgain,
  onDiscover,
  importText,
  onImportShown,
}: {
  onOpen: (key: string) => void
  onChooseAgain: () => void
  onDiscover: () => void
  importText?: string | null
  onImportShown?: () => void
}) {
  const { t, i18n } = useTranslation()
  const installed = useInstalled()
  const catalog = useCatalog()
  const flow = useFlow()
  const toggles = useToggles()
  const qc = useQueryClient()
  const sources = useSources()
  const [menu, setMenu] = useState<string | null>(null)
  const [adding, setAdding] = useState<{ file?: string; into?: string } | null>(null)
  const [checking, setChecking] = useState(false)
  const [checked, setChecked] = useState(false)
  const [query, setQuery] = useState('')
  // One deferred text feeds the filters, the empty-state checks and the "no results" message, so they always agree.
  const q = useDeferredValue(query)
  const searching = normalizeQuery(q) !== ''
  useFolderDrop(!importText, (file) => setAdding((a) => ({ ...a, file })))

  if (installed.isPending) return <Loading label={t('common.loading')} />
  if (installed.isError) return <ErrorBox error={toUiError(installed.error)} action={() => void installed.refetch()} />
  const data = installed.data
  if (!data) return null

  if (data.repair.roots_missing) {
    return (
      <div className="page">
        <ErrorBox error={{ kind: 'folder_missing', detail: data.mods_dir }} action={onChooseAgain} actionLabel={t('mymods.chooseAgain')} />
      </div>
    )
  }

  const mods = Object.values(data.state.mods).sort((a, b) => Number(a.kind === 'framework') - Number(b.kind === 'framework') || a.name.localeCompare(b.name))
  const catalogMod = (m: InstalledMod) => catalog.data?.mods.find((c) => c.key === m.key)
  const successors = replacements(Object.keys(data.state.mods), data.state.pinned ?? [], catalog.data?.mods ?? [])
  const hasUpdate = (m: InstalledMod) => {
    const c = catalogMod(m)
    return successors.has(m.key) || (!!c && modStatus(c, data) === 'update')
  }
  const updatable = mods.filter(hasUpdate)
  const added = addedMods(catalog.data, sources.data ?? [], Object.keys(data.state.mods))
  // The quick search: each list is cut down to the rows with the typed words; the order stays as it is.
  // Besides the raw fields, the words each row shows: display names of the host and the replacement, the source's name.
  const shownMods = filterInstalled(mods, q, (m) => {
    const c = catalogMod(m)
    return [
      c?.entry.author,
      c && tr(c.entry.summary, i18n.language),
      c?.source_name,
      m.host && data.state.mods[m.host.key]?.name,
      m.off_for && data.state.mods[m.off_for]?.name,
      successors.get(m.key)?.entry.name,
      m.kind === 'framework' ? t('discover.helper') : undefined,
      m.source === LOCAL ? t('addmod.fromFile') : undefined,
    ]
  })
  const shownAdded = filterAdded(added, q, (a) => [a.mod && latestVersion(a.mod.entry)?.version, a.mod?.source_name, a.source ? undefined : t('addmod.fromFile')])
  const shownForeign = filterForeign(data.foreign, q)
  const noResults = searching && shownMods.length + shownAdded.length + shownForeign.length === 0
  const sourceOf = (m: InstalledMod) => sources.data?.find((s) => s.id === m.source && s.kind === 'github')
  const setSources = (s: SourceView[]) => {
    qc.setQueryData(keys.sources, s)
    void qc.invalidateQueries({ queryKey: keys.catalog })
  }
  const failed = (e: unknown) => flow.run('', () => Promise.reject(e))
  const testVersions = (s: SourceView) => (
    <button
      type="button"
      role="menuitemcheckbox"
      aria-checked={s.prereleases}
      title={t('addmod.testVersionsHelp')}
      onClick={() => (setMenu(null), void api.setPrereleases(s.id, !s.prereleases).then(setSources).catch(failed))}
    >
      <FlaskConical size={15} />
      {s.prereleases ? t('addmod.testVersionsOff') : t('addmod.testVersions')}
    </button>
  )
  // Only GitHub projects: a file from the player's own PC has no page a curator can look at.
  const submit = (s: SourceView) => (
    <button type="button" role="menuitem" title={t('addmod.submitHelp')} onClick={() => (setMenu(null), void api.openLink(submitLink(s.detail)).catch(failed))}>
      <Send size={15} />
      {t('addmod.submit')}
    </button>
  )
  const forget = (a: Added) => {
    setMenu(null)
    if (a.source) void api.setSource(a.source.id, null, true).then(setSources).catch(failed)
    else void api.removeFile(a.id).then((c) => qc.setQueryData(keys.catalog, c)).catch(failed)
  }
  const checkNow = () => {
    setChecking(true)
    setChecked(false)
    void api
      .catalog(true, true)
      .then((c) => {
        qc.setQueryData(keys.catalog, c)
        setChecked(true)
      })
      .catch(failed)
      .finally(() => setChecking(false))
  }
  const problems = data.repair.problems
  const known = takeovers(
    data.foreign.map((f) => f.path),
    (catalog.data?.mods ?? []).filter((m) => !data.state.mods[m.key]),
  )
  // One mod that can't be updated doesn't stop the others; "Try again" only retries the ones that failed.
  const updateAll = () => {
    let left = updatable.map((m) => ({ key: m.key, name: m.name }))
    flow.run(t('common.loading'), async (say) => {
      const failed: { key: string; name: string; error: UiError }[] = []
      const all = left
      for (const [i, m] of all.entries()) {
        say(t('mymods.updating', { name: m.name, n: i + 1, total: all.length }))
        // The next one's files are fetched while this one is being placed.
        const next = all[i + 1]
        if (next) void api.prefetchMod(next.key).catch(() => {})
        try {
          await api.updateMod(m.key)
        } catch (e) {
          failed.push({ ...m, error: toUiError(e) })
        }
      }
      left = failed
      if (failed.length > 0) {
        throw { kind: failed[0].error.kind, detail: failed.map((f) => `${f.name}: ${f.error.detail}`).join('\n') } satisfies UiError
      }
    }, t('common.done'))
  }

  return (
    <div className="page">
      <header className="page-head">
        <div>
          <span className="eyebrow">{data.build_name}</span>
          <h1>{t('mymods.title')}</h1>
        </div>
        <div className="row">
          <button type="button" className="btn-secondary" onClick={() => void api.openModsFolder()}>
            <FolderOpen size={16} />
            {t('mymods.showFolder')}
          </button>
          <button type="button" className="btn-secondary" disabled={checking} onClick={checkNow}>
            <RefreshCw size={16} className={checking ? 'spin' : undefined} />
            {t('settings.checkUpdates')}
          </button>
          <button type="button" className={updatable.length > 0 ? 'btn-secondary' : 'btn-primary'} onClick={() => setAdding({})}>
            <Plus size={16} />
            {t('addmod.title')}
          </button>
          {updatable.length > 0 && (
            <button type="button" className="btn-primary" onClick={updateAll}>
              <Download size={16} />
              {t('mymods.updateAll')} ({updatable.length})
            </button>
          )}
        </div>
      </header>

      {checked && !checking && updatable.length === 0 && mods.length > 0 && (
        <p className="muted small" role="status">
          {t('mymods.upToDate')}
        </p>
      )}

      {/* Always there: a new player with no mods yet must be able to import a shared list. */}
      <ModLists empty={mods.length === 0} importText={importText} onImportShown={onImportShown} />

      <SameModsBar />

      {mods.length + data.foreign.length > 0 && (
        <div className="stat-row">
          <div className="stat">
            <b>{mods.length + data.foreign.length}</b>
            <span>{t('mymods.stats_total')}</span>
          </div>
          <div className="stat">
            <b>{mods.filter((m) => m.enabled).length + data.foreign.filter((f) => f.enabled).length}</b>
            <span>{t('mymods.stats_on')}</span>
          </div>
          <div className="stat">
            <b>{updatable.length}</b>
            <span>{t('mymods.stats_updates')}</span>
          </div>
        </div>
      )}

      {data.state.safe_mode && (
        <div className="banner info" role="status">
          <span>{t('mymods.safeModeBanner')}</span>
          <button type="button" className="btn-primary" onClick={() => flow.run(t('common.loading'), () => api.safeMode(false))}>
            {t('mymods.safeModeOn')}
          </button>
        </div>
      )}

      {problems.length > 0 && (
        <div className="banner warn" role="alert">
          <div>
            <strong>{t('mymods.problemsTitle')}</strong>
            <ul>
              {problems.slice(0, 5).map((p) => (
                <li key={p.path}>
                  {p.name}: <span className="path">{p.path}</span>
                </li>
              ))}
            </ul>
            <p className="muted small">{t('mymods.problemsHelp')}</p>
          </div>
          <button
            type="button"
            className="btn-primary"
            onClick={() =>
              flow.run(t('common.loading'), async () => {
                for (const key of new Set(problems.map((p) => p.key))) await api.fix(key)
              }, t('common.done'))
            }
          >
            <Wrench size={16} />
            {t('mymods.repair')}
          </button>
        </div>
      )}

      {mods.length + added.length + data.foreign.length > 0 && (
        <label className="search-wrap" style={{ marginBottom: 16 }}>
          <Search size={15} />
          <input
            type="search"
            className="search"
            placeholder={t('mymods.search')}
            aria-label={t('mymods.search')}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => e.key === 'Escape' && setQuery('')}
          />
        </label>
      )}

      {noResults && (
        <div className="empty">
          <EmptyIcon />
          <p>{t('mymods.noResults', { query: q.trim() })}</p>
          <button type="button" className="btn-secondary" onClick={() => setQuery('')}>
            {t('mymods.clearSearch')}
          </button>
        </div>
      )}

      {mods.length === 0 && !searching && (
        <div className="empty">
          <EmptyIcon />
          <p>{t('mymods.empty')}</p>
          <button type="button" className="btn-primary" onClick={onDiscover}>
            {t('nav.discover')}
          </button>
        </div>
      )}
      {shownMods.length > 0 && (
        <ul className="mod-list">
          {shownMods.map((m) => {
            const c = catalogMod(m)
            const next = successors.get(m.key)
            const busy = toggles.pending.has(m.key)
            return (
              <li key={m.key} className={m.enabled ? 'mod-row' : 'mod-row off'}>
                <div className="row-thumb">
                  {c ? <ModImage entry={c.entry} className="card-img" /> : <ModArt entry={{ name: m.name, homepage: '', category: [], kind: m.kind, images: [] }} />}
                </div>
                <button type="button" className="mod-row-main" onClick={() => c && onOpen(m.key)} disabled={!c}>
                  <strong>{m.name}</strong>
                  <span className="muted small">
                    {m.version}
                    {data.state.pinned?.includes(m.key) && ` · ${t('mymods.kept')}`}
                    {m.kind === 'framework' && ` · ${t('discover.helper')}`}
                    {m.host && ` · ${t('mymods.runsOn', { host: data.state.mods[m.host.key]?.name ?? m.host.key })}`}
                    {next && ` · ${t('mymods.replacedBy', { name: next.entry.name })}`}
                    {!m.enabled && m.off_for && ` · ${t('mymods.offFor', { host: data.state.mods[m.off_for]?.name ?? m.off_for })}`}
                    {m.source === LOCAL ? ` · ${t('addmod.fromFile')}` : m.source !== 'official' && ` · ${t('mymods.fromSource', { source: c?.source_name ?? m.source })}`}
                  </span>
                </button>
                {hasUpdate(m) && (
                  <button type="button" className="btn-primary small" onClick={() => flow.update(m.key, m.name)}>
                    {t('discover.update')}
                  </button>
                )}
                {m.enabled &&
                  (m.programs ?? []).map((p, i) => (
                    <button
                      key={p.path}
                      type="button"
                      className="btn-secondary small"
                      title={tr(p.label, i18n.language)}
                      onClick={() => flow.run(t('common.loading'), () => api.launchProgram(m.key, i))}
                    >
                      <Play size={14} />
                      {tr(p.label, i18n.language)}
                    </button>
                  ))}
                {m.installer ? (
                  <span className="muted small" title={t('mod.ownInstaller')}>
                    {t('mymods.ownInstaller')}
                  </span>
                ) : (
                  <Toggle
                    checked={m.enabled}
                    label={m.name}
                    busy={busy}
                    onChange={(on) => {
                      if (!toggles.pending.has(m.key)) flow.setEnabled(m.key, m.name, on)
                    }}
                  />
                )}
                <div className="menu-wrap">
                  <button type="button" className="btn-icon" aria-label={t('mymods.menu')} aria-expanded={menu === m.key} onClick={() => setMenu(menu === m.key ? null : m.key)}>
                    <MoreHorizontal size={18} />
                  </button>
                  {menu === m.key && (
                    <div className="menu" role="menu" onMouseLeave={() => setMenu(null)}>
                      <button type="button" role="menuitem" onClick={() => (setMenu(null), flow.restorePrevious(m.key, m.name))}>
                        <History size={15} />
                        {t('mymods.restorePrevious')}
                      </button>
                      {m.source === LOCAL && c && (
                        <button type="button" role="menuitem" onClick={() => (setMenu(null), setAdding({ into: m.key }))}>
                          <Plus size={15} />
                          {t('addmod.newVersion')}
                        </button>
                      )}
                      {sourceOf(m) && testVersions(sourceOf(m)!)}
                      {sourceOf(m) && submit(sourceOf(m)!)}
                      <button type="button" role="menuitem" onClick={() => (setMenu(null), void api.openModsFolder(m.key))}>
                        <FolderOpen size={15} />
                        {t('mymods.showFolder')}
                      </button>
                      <button type="button" role="menuitem" className="danger" onClick={() => (setMenu(null), flow.remove(m.key, m.name))}>
                        <Trash2 size={15} />
                        {t('mod.remove')}
                      </button>
                    </div>
                  )}
                </div>
              </li>
            )
          })}
        </ul>
      )}

      {shownAdded.length > 0 && (
        <section className="manual">
          <div className="section-head">
            <h2>{t('addmod.section')}</h2>
          </div>
          <p className="muted">{t('addmod.sectionHelp')}</p>
          <ul className="mod-list">
            {shownAdded.map((a) => {
              const v = a.mod && latestVersion(a.mod.entry)
              const name = a.mod?.entry.name ?? a.source?.name ?? a.id
              const paused = a.source && !a.source.enabled
              return (
                <li key={a.id} className={paused ? 'mod-row off' : 'mod-row'}>
                  <div className="row-thumb">
                    {a.mod ? (
                      <ModImage entry={a.mod.entry} className="card-img" />
                    ) : (
                      <ModArt entry={{ name, homepage: a.source ? `https://${a.source.detail}` : '', category: [], kind: 'mod', images: [] }} />
                    )}
                  </div>
                  <button type="button" className="mod-row-main" disabled={!a.mod} onClick={() => a.mod && onOpen(a.mod.key)}>
                    <strong>{name}</strong>
                    <span className="muted small">
                      {v && `${v.version} · `}
                      {a.source ? a.source.detail : t('addmod.fromFile')}
                      {a.problem && ` · ${t(a.problem === 'not_found' ? 'addmod.noRelease' : `errors.${a.problem}`, { defaultValue: t('errors.other') })}`}
                    </span>
                  </button>
                  {paused ? (
                    <button type="button" className="btn-secondary small" onClick={() => void api.setSource(a.source!.id, true).then(setSources).catch(failed)}>
                      {t('addmod.followAgain')}
                    </button>
                  ) : (
                    a.mod && (
                      <button type="button" className="btn-primary small" onClick={() => flow.install(a.mod!)}>
                        {t('discover.install')}
                      </button>
                    )
                  )}
                  <div className="menu-wrap">
                    <button type="button" className="btn-icon" aria-label={t('mymods.menu')} aria-expanded={menu === a.id} onClick={() => setMenu(menu === a.id ? null : a.id)}>
                      <MoreHorizontal size={18} />
                    </button>
                    {menu === a.id && (
                      <div className="menu" role="menu" onMouseLeave={() => setMenu(null)}>
                        {a.source ? (
                          <>
                            {testVersions(a.source)}
                            {submit(a.source)}
                          </>
                        ) : (
                          <button type="button" role="menuitem" onClick={() => (setMenu(null), setAdding({ into: a.id }))}>
                            <Plus size={15} />
                            {t('addmod.newVersion')}
                          </button>
                        )}
                        <button type="button" role="menuitem" className="danger" onClick={() => forget(a)}>
                          <Trash2 size={15} />
                          {t('settings.removeGame')}
                        </button>
                      </div>
                    )}
                  </div>
                </li>
              )
            })}
          </ul>
        </section>
      )}

      {shownForeign.length > 0 && (
        <section className="manual">
          <h2>{t('mymods.manual')}</h2>
          <p className="muted">{t('mymods.manualHelp')}</p>
          {(() => {
            // While a mod runs ViceHook mods on its own copy (VISE), ViceHook is off and no longer loads
            // plugins placed by hand in the mods folder.
            // The same for the game's own copy (VIctory Bogdy's ViceHook.dll).
            const host = Object.values(data.state.mods).find((m) => m.off_for && !m.enabled)
            const own = data.foreign.find((f) => f.off_for)
            const by = host?.off_for ? data.state.mods[host.off_for]?.name : own?.off_for
            const helper = host?.name ?? own?.name.replace(/\.dll$/i, '')
            const loose = data.foreign.filter((f) => f.enabled && /^\{mods\}\/[^/]+\.asi$/i.test(f.path))
            return by && helper && loose.length > 0 ? (
              <p className="note">{t('dialogs.hostLoose', { host: by, helper, files: loose.map((f) => f.name).join(', ') })}</p>
            ) : null
          })()}
          <ul className="mod-list">
            {shownForeign.map((f) => {
              const busy = toggles.pending.has(foreignToggleKey(f.path))
              return (
              <li key={f.path} className={f.enabled ? 'mod-row' : 'mod-row off'}>

                <div className="mod-row-main static">
                  <strong>{f.name}</strong>
                  <span className="path">
                    {f.path}
                    {f.off_for ? ` · ${t('mymods.offFor', { host: f.off_for })}` : ''}
                    {f.added ? ` · ${t('mymods.added', { date: new Date(f.added).toLocaleDateString(i18n.language, { year: 'numeric', month: 'short', day: 'numeric' }) })}` : ''}
                  </span>
                  {known.has(f.path) && <span className="muted">{t('mymods.looksLike', { mod: known.get(f.path)!.entry.name })}</span>}
                </div>
                {known.has(f.path) && (
                  <button type="button" className="btn-secondary" title={t('mymods.takeOverHelp')} onClick={() => flow.install(known.get(f.path)!)}>
                    {t('mymods.takeOver')}
                  </button>
                )}
                <Toggle
                  checked={f.enabled}
                  label={f.name}
                  busy={busy}
                  onChange={(on) => {
                    if (toggles.pending.has(foreignToggleKey(f.path))) return
                    const host = on && f.off_for ? Object.values(data.state.mods).find((m) => m.name === f.off_for) : undefined
                    if (host) return flow.ownOffFor(f.name, host.key, host.name)
                    toggles.setForeignEnabled(f.path, on)
                  }}
                />
                <div className="menu-wrap">
                  <button type="button" className="btn-icon" aria-label={t('mymods.menu')} aria-expanded={menu === f.path} onClick={() => setMenu(menu === f.path ? null : f.path)}>
                    <MoreHorizontal size={18} />
                  </button>
                  {menu === f.path && (
                    <div className="menu" role="menu" onMouseLeave={() => setMenu(null)}>
                      <button type="button" role="menuitem" onClick={() => (setMenu(null), void api.showForeign(f.path).catch(failed))}>
                        <FolderOpen size={15} />
                        {t('mymods.showFolder')}
                      </button>
                      <button type="button" role="menuitem" className="danger" onClick={() => (setMenu(null), flow.removeForeign(f))}>
                        <Trash2 size={15} />
                        {t('mod.remove')}
                      </button>
                    </div>
                  )}
                </div>
              </li>
              )
            })}
          </ul>
        </section>
      )}
      {adding && <AddMod file={adding.file} into={adding.into} onClose={() => setAdding(null)} onOpen={onOpen} />}
    </div>
  )
}
