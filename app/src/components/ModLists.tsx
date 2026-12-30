import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useQueryClient } from '@tanstack/react-query'
import { ArrowRightLeft, Copy, Download, ListPlus, Pencil, Share2, Trash2, Upload } from 'lucide-react'
import { api, toUiError, type ImportPreview, type InstallList, type SharedSource } from '../api'
import { Dialog } from './Dialog'
import { ErrorBox } from './ErrorBox'
import { keys, useBoot, useInstalled, useModLists, useRefresh } from '../hooks/data'
import { listLink } from '../links'
import { useFlow } from '../flow/context'
import { counts, listKeys, missingSources, setTicked, ticked } from '../importPick'

type Open =
  | { kind: 'none' }
  | { kind: 'new' }
  | { kind: 'rename'; name: string }
  | { kind: 'share'; name: string; code: string; short: string }
  | { kind: 'import' }
  | { kind: 'fromInstall'; lists: InstallList[] }

const sourceLabel = (s: SharedSource) =>
  s === 'official' ? 'aVIary' : 'registry' in s ? s.registry.url : `github.com/${s.github.repo}`

/** The mod list bar on My mods: pick a list, make, rename, delete, share and import lists. With no mods
 * installed (`empty`) only Import is offered, plus the picker when there are other lists: new, share and
 * rename have nothing to work with then. */
export function ModLists({
  empty = false,
  importText,
  onImportShown,
}: { empty?: boolean; importText?: string | null; onImportShown?: () => void } = {}) {
  const { t } = useTranslation()
  const flow = useFlow()
  const lists = useModLists()
  const boot = useBoot()
  const installed = useInstalled()
  const refresh = useRefresh()
  const qc = useQueryClient()
  const [open, setOpen] = useState<Open>({ kind: 'none' })
  const [name, setName] = useState('')
  if (!lists.data) return null
  // Another install to take the active list from: there has to be one besides this one.
  const others = (boot.data?.installs.length ?? 0) - 1
  const { active } = lists.data
  const names = lists.data.lists.map((l) => l.name)
  // Files from this computer can't be shared: nobody else could download them.
  const own = (lists.data.lists.find((l) => l.name === active)?.mods ?? []).filter((k) => k.startsWith('local/')).map((k) => installed.data?.state.mods[k]?.name ?? k.slice(6))
  const close = () => setOpen({ kind: 'none' })
  const after = () => {
    refresh()
    void qc.invalidateQueries({ queryKey: keys.lists })
  }

  const switchTo = (n: string) =>
    flow.run(t('lists.switching', { name: n }), async () => {
      await api.switchList(n)
      after()
    })

  return (
    <section className="lists-bar" aria-label={t('lists.title')}>
      {empty && names.length < 2 ? (
        <span className="eyebrow lists-pick">{t('lists.title')}</span>
      ) : (
        <label className="lists-pick">
          <span className="eyebrow">{t('lists.title')}</span>
          <select className="select" value={active} onChange={(e) => switchTo(e.target.value)}>
            {names.map((n) => (
              <option key={n} value={n}>
                {n}
              </option>
            ))}
          </select>
        </label>
      )}
      <div className="row wrap">
        {!empty && (
          <>
            <button type="button" className="btn-secondary small" onClick={() => (setName(''), setOpen({ kind: 'new' }))}>
              <ListPlus size={15} />
              {t('lists.new')}
            </button>
            <button type="button" className="btn-secondary small" onClick={() => (setName(active), setOpen({ kind: 'rename', name: active }))}>
              <Pencil size={15} />
              {t('lists.rename')}
            </button>
            <button
              type="button"
              className="btn-secondary small"
              onClick={() =>
                void api
                  .exportList(active)
                  .then((codes) => setOpen({ kind: 'share', name: active, ...codes }))
                  .catch((e) => flow.run('', () => Promise.reject(e)))
              }
            >
              <Share2 size={15} />
              {t('lists.share')}
            </button>
          </>
        )}
        <button type="button" className="btn-secondary small" onClick={() => setOpen({ kind: 'import' })}>
          <Upload size={15} />
          {t('lists.import')}
        </button>
        {others > 0 && (
          <button
            type="button"
            className="btn-secondary small"
            title={t('lists.fromInstallHelp')}
            onClick={() =>
              void api
                .otherInstallLists()
                .then((l) => setOpen({ kind: 'fromInstall', lists: l }))
                .catch((e) => flow.run('', () => Promise.reject(e)))
            }
          >
            <ArrowRightLeft size={15} />
            {t('lists.fromInstall')}
          </button>
        )}
        {!empty && names.length > 1 && (
          <button
            type="button"
            className="btn-ghost small danger"
            title={t('lists.deleteHelp')}
            onClick={() => {
              const other = names.find((n) => n !== active)!
              flow.run(t('common.loading'), async () => {
                await api.switchList(other)
                await api.deleteList(active)
                after()
              })
            }}
          >
            <Trash2 size={15} />
            {t('lists.delete')}
          </button>
        )}
      </div>
      <p className="muted small lists-help">{t(empty ? 'lists.helpEmpty' : 'lists.help')}</p>

      {(open.kind === 'new' || open.kind === 'rename') && (
        <Dialog
          open
          title={open.kind === 'new' ? t('lists.newTitle') : t('lists.renameTitle')}
          onClose={close}
          actions={
            <>
              <button type="button" className="btn-ghost" onClick={close}>
                {t('common.cancel')}
              </button>
              <button
                type="button"
                className="btn-primary"
                disabled={!name.trim()}
                onClick={() => {
                  const n = name.trim()
                  close()
                  flow.run(t('common.loading'), async () => {
                    if (open.kind === 'rename') await api.renameList(open.name, n)
                    else {
                      await api.saveList(n)
                      await api.switchList(n)
                    }
                    after()
                  })
                }}
              >
                {open.kind === 'new' ? t('lists.create') : t('common.save')}
              </button>
            </>
          }
        >
          {open.kind === 'new' && <p>{t('lists.newText')}</p>}
          <input className="search wide" autoFocus value={name} maxLength={60} onChange={(e) => setName(e.target.value)} placeholder={t('lists.namePlaceholder')} />
        </Dialog>
      )}

      {open.kind === 'share' && (
        <Dialog
          open
          title={t('lists.shareTitle', { name: open.name })}
          onClose={close}
          actions={
            <>
              <button type="button" className="btn-ghost" onClick={close}>
                {t('common.close')}
              </button>
              <button type="button" className="btn-primary" onClick={() => void navigator.clipboard.writeText(open.code)}>
                <Copy size={16} />
                {t('lists.copy')}
              </button>
            </>
          }
        >
          <p>{t('lists.shareText')}</p>
          {own.length > 0 && <p className="note">{t('lists.ownLeftOut', { names: own.join(', ') })}</p>}
          <textarea className="search wide code" readOnly rows={4} value={open.code} onFocus={(e) => e.currentTarget.select()} />
          <p className="muted small">{t('lists.shareLinkText')}</p>
          <div className="row">
            <input className="search wide" readOnly value={listLink(open.short)} onFocus={(e) => e.currentTarget.select()} />
            <button type="button" className="btn-secondary small" onClick={() => void navigator.clipboard.writeText(listLink(open.short))}>
              <Copy size={15} />
              {t('lists.copyLink')}
            </button>
          </div>
        </Dialog>
      )}

      {(open.kind === 'import' || open.kind === 'fromInstall' || !!importText) && (
        <ImportDialog
          key={open.kind === 'fromInstall' ? 'from-install' : (importText ?? 'manual')}
          initial={open.kind === 'fromInstall' ? '' : (importText ?? '')}
          from={open.kind === 'fromInstall' ? open.lists : undefined}
          onClose={() => {
            onImportShown?.()
            close()
          }}
          onDone={after}
        />
      )}
    </section>
  )
}

function ImportDialog({
  initial = '',
  from,
  onClose,
  onDone,
}: {
  initial?: string
  /** Another install to take the active list from; with it the pasted-text step is skipped. */
  from?: InstallList[]
  onClose: () => void
  onDone: () => void
}) {
  const { t } = useTranslation()
  const flow = useFlow()
  const [text, setText] = useState(initial)
  const [preview, setPreview] = useState<ImportPreview | null>(null)
  const [error, setError] = useState<unknown>(null)
  const [which, setWhich] = useState(0)
  // Mods the player unticked; everything starts ticked.
  const [unticked, setUnticked] = useState<ReadonlySet<number>>(new Set())
  const lists = useModLists()

  const others = from && from.length > 0 ? from : null
  const source = others ? others[Math.min(which, others.length - 1)] : null
  const shown = source ? source.preview : preview
  // The one line the list is read from; re-read when new sources are added.
  const code = source ? source.code : text
  const picked = shown ? ticked(shown.items, unticked) : []
  const countsNow = counts(picked)
  const needs = shown ? missingSources(picked, shown.missing_sources) : []

  const check = (value = text) => {
    setError(null)
    api.importPreview(value).then(setPreview, setError)
  }
  // Opened from a link: show what it holds straight away (installing still needs a click).
  useEffect(() => {
    if (initial) api.importPreview(initial).then(setPreview, setError)
  }, [initial])

  const go = (p: ImportPreview) => {
    // Ticked mods by their place in the list; the preview comes back in the same order.
    const keep = p.items.map((_, i) => i).filter((i) => !unticked.has(i))
    const needed = missingSources(ticked(p.items, unticked), p.missing_sources)
    onClose()
    flow.run(t('lists.importing', { name: p.list.name }), async () => {
      let cur = p
      // Lists and repos the player does not have yet (they agreed below).
      for (const s of needed) {
        if (s === 'official') continue
        if ('registry' in s) await api.addSource(s.registry.url, s.registry.public_key)
        else await api.addSource(`https://github.com/${s.github.repo}`)
      }
      if (needed.length) {
        await api.catalog(true)
        cur = await api.importPreview(code)
      }
      const chosen = cur.items.filter((_, i) => keep.includes(i))
      const installs = chosen.filter((i) => i.status === 'install' && i.key)
      for (const [i, item] of installs.entries()) {
        // The next mod's files are fetched while this one is being placed.
        const next = installs[i + 1]
        if (next?.key) void api.prefetchMod(next.key, next.version || undefined).catch(() => {})
        let plan
        try {
          plan = await api.planInstall(item.key!, item.version || undefined)
        } catch {
          plan = await api.planInstall(item.key!)
        }
        if (plan.blocked) continue
        // Exactly the mods of the list: extensions that are not in it stay out.
        await api.apply(
          plan.steps.filter((s) => !s.extension_of),
          plan.conflicts.map((c) => c.other_key),
        )
      }
      const keysOn = listKeys(chosen)
      const taken = new Set(lists.data?.lists.map((l) => l.name) ?? [])
      let name = cur.list.name
      for (let n = 2; taken.has(name); n++) name = `${cur.list.name} (${n})`
      await api.saveList(name, keysOn)
      await api.switchList(name)
      onDone()
    })
  }

  return (
    <Dialog
      open
      title={from ? t('lists.fromTitle') : t('lists.importTitle')}
      onClose={onClose}
      actions={
        <>
          <button type="button" className="btn-ghost" onClick={onClose}>
            {t('common.cancel')}
          </button>
          {shown ? (
            <button type="button" className="btn-primary" disabled={picked.length === 0} onClick={() => go(shown)}>
              <Download size={16} />
              {countsNow.install ? t('lists.installAndSwitch', { count: countsNow.install }) : t('lists.switchNow')}
            </button>
          ) : from ? null : (
            <button type="button" className="btn-primary" disabled={!text.trim()} onClick={() => check()}>
              {t('lists.check')}
            </button>
          )}
        </>
      }
    >
      {from &&
        (others ? (
          from.length > 1 ? (
            <label className="row import-from">
              <span className="eyebrow">{t('lists.fromWhich')}</span>
              <select
                className="select"
                value={source ? others.indexOf(source) : 0}
                onChange={(e) => {
                  setWhich(Number(e.target.value))
                  setUnticked(new Set())
                }}
              >
                {others.map((o, i) => (
                  <option key={o.id} value={i}>
                    {o.label.includes(o.build) ? o.label : `${o.label} · ${o.build}`}
                  </option>
                ))}
              </select>
            </label>
          ) : (
            <p className="muted small">{t('lists.fromThat', { name: source!.label })}</p>
          )
        ) : (
          <p>{t('lists.fromEmpty')}</p>
        ))}
      {shown ? (
        <>
          <p>
            <strong>{shown.list.name}</strong> · {t('lists.counts', countsNow)}
          </p>
          <ul className="import-list">
            {shown.items.map((i, idx) => (
              <li key={`${i.id}-${sourceLabel(i.source)}`}>
                <label className="import-pick">
                  <input
                    type="checkbox"
                    checked={!unticked.has(idx)}
                    onChange={(e) => setUnticked(setTicked(unticked, idx, e.target.checked))}
                  />
                  <span>
                    {i.name || i.id} <span className="muted small">{i.version}</span>
                  </span>
                </label>
                <span className={`badge ${i.status === 'not_found' ? 'broken' : i.status === 'installed' ? 'works' : 'untested'}`}>
                  {t(`lists.status.${i.status}`)}
                </span>
              </li>
            ))}
          </ul>
          {needs.some((s) => s !== 'official') && (
            <div className="trust-state warn">
              <p>
                {t('lists.newSources')}
                <br />
                {needs.map((s) => (
                  <code key={sourceLabel(s)} className="block">
                    {sourceLabel(s)}
                  </code>
                ))}
              </p>
            </div>
          )}
        </>
      ) : !from ? (
        <>
          <p>{t('lists.importText')}</p>
          <textarea className="search wide code" rows={4} autoFocus value={text} onChange={(e) => setText(e.target.value)} placeholder="AVIARY-LIST:…" />
          {error != null && <ErrorBox error={toUiError(error)} compact />}
        </>
      ) : null}
    </Dialog>
  )
}
