import { useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useQueryClient } from '@tanstack/react-query'
import { open as pickFile } from '@tauri-apps/plugin-dialog'
import { FileDown, FolderInput, GitBranch, Puzzle, ShieldAlert, ShieldCheck } from 'lucide-react'
import { api, latestVersion, toUiError, tr, type Catalog, type CatalogMod, type FileLook, type Place, type RepoLook, type UiError } from '../api'
import { isRepoLink, placeKey, repoLink } from '../addMod'
import { bytes } from '../bytes'
import { useFlow } from '../flow/context'
import { keys, useCatalog } from '../hooks/data'
import { Dialog } from './Dialog'
import { ErrorBox } from './ErrorBox'
import { Loading, ModImage } from './Visuals'

type Step = { kind: 'start' } | { kind: 'repo'; look: RepoLook } | { kind: 'file'; path: string; look: FileLook }

const PLACES: Place[] = ['mods', 'plugins', 'scripts']

/**
 * Adds a mod that is not in aVIary's list: one followed from GitHub, or a file from this computer.
 * First what it is and where it goes, then one click that installs it like any other mod.
 */
export function AddMod({
  file,
  into,
  onClose,
  onOpen,
}: {
  /** A file dropped on My mods: straight to its check. */
  file?: string
  /** The mod (key) a new version is picked for. */
  into?: string
  onClose: () => void
  onOpen: (key: string) => void
}) {
  const { t, i18n } = useTranslation()
  const lang = i18n.language
  const qc = useQueryClient()
  const flow = useFlow()
  const catalog = useCatalog()
  const [step, setStep] = useState<Step>({ kind: 'start' })
  const [link, setLink] = useState('')
  const [busy, setBusy] = useState(!!file)
  const [error, setError] = useState<UiError | null>(null)
  const [name, setName] = useState('')
  const [version, setVersion] = useState('')
  const [place, setPlace] = useState<Place | ''>('')
  const [target, setTarget] = useState(into ?? '')
  const nameOf = (key: string) => catalog.data?.mods.find((m) => m.key === key)?.entry.name ?? key

  const attempt = async (f: () => Promise<void>) => {
    setBusy(true)
    setError(null)
    try {
      await f()
    } catch (e) {
      setError(toUiError(e))
    } finally {
      setBusy(false)
    }
  }

  const showFile = useCallback(
    (path: string, look: FileLook) => {
      setStep({ kind: 'file', path, look })
      setName(look.name)
      setVersion(look.version)
      setPlace('')
      setTarget(into ?? look.like ?? '')
    },
    [into],
  )
  const readFile = (path: string) => attempt(async () => showFile(path, await api.lookAtFile(path)))
  const browse = async () => {
    const path = await pickFile({ multiple: false, title: t('addmod.pickTitle'), filters: [{ name: t('addmod.files'), extensions: ['zip', 'asi', 'dll', 'luau'] }] })
    if (typeof path === 'string') await readFile(path)
  }
  // A dropped file, also one dropped while the dialog is open.
  const seen = useRef<string | undefined>(undefined)
  useEffect(() => {
    if (!file || seen.current === file) return
    seen.current = file
    api
      .lookAtFile(file)
      .then((look) => {
        setError(null)
        showFile(file, look)
      }, (e) => setError(toUiError(e)))
      .finally(() => setBusy(false))
  }, [file, showFile])

  const choosePlace = (path: string, p: Place | '') => {
    setPlace(p)
    void attempt(async () => {
      const look = await api.lookAtFile(path, p || undefined)
      setStep({ kind: 'file', path, look })
    })
  }

  /** Follows the repo; the mod as the catalog has it now. */
  const follow = async (look: RepoLook): Promise<CatalogMod> => {
    qc.setQueryData(keys.sources, await api.addSource(look.mod.entry.homepage))
    const c = await api.catalog(true)
    qc.setQueryData(keys.catalog, c)
    const mod = c.mods.find((m) => m.key === look.mod.key)
    if (!mod) throw { kind: 'not_found', detail: look.mod.key } satisfies UiError
    return mod
  }
  const addRepo = (look: RepoLook, install: boolean) =>
    attempt(async () => {
      const mod = await follow(look)
      onClose()
      if (install) flow.install(mod, undefined, true)
    })
  const addFile = (path: string, install: boolean) =>
    attempt(async () => {
      const added = await api.addFile(path, name, version, place || undefined, target || undefined)
      qc.setQueryData<Catalog>(keys.catalog, added.catalog)
      const mod = added.catalog.mods.find((m) => m.key === added.key)
      const here = install ? await api.installed() : null
      onClose()
      if (!install || !mod) return
      if (here?.state.mods[added.key]) flow.update(added.key, mod.entry.name, added.version)
      else flow.install(mod, added.version, true)
    })

  const cancel = (
    <button type="button" className="btn-ghost" onClick={onClose}>
      {t('common.cancel')}
    </button>
  )
  // A link that leads nowhere, or to a page without a download: say what to look at.
  const problem =
    error && (error.kind === 'not_found' && step.kind === 'start' && link ? <p className="note">{t('addmod.noMod')}</p> : <ErrorBox error={error} compact />)

  if (file && busy && step.kind === 'start') {
    return (
      <Dialog open title={t('addmod.looking')} onClose={onClose} actions={cancel}>
        <Loading label={t('common.loading')} />
      </Dialog>
    )
  }

  if (step.kind === 'repo') {
    const { look } = step
    const e = look.mod.entry
    const v = latestVersion(e)
    return (
      <Dialog
        open
        title={t('addmod.found')}
        onClose={onClose}
        actions={
          look.known ? (
            <>
              {cancel}
              <button type="button" className="btn-primary" autoFocus onClick={() => (onClose(), onOpen(look.known!))}>
                {t('addmod.view')}
              </button>
            </>
          ) : (
            <>
              {cancel}
              {!look.followed && (
                <button type="button" className="btn-secondary" disabled={busy} onClick={() => void addRepo(look, false)}>
                  {t('addmod.onlyAdd')}
                </button>
              )}
              <button type="button" className="btn-primary" disabled={busy} autoFocus onClick={() => void addRepo(look, true)}>
                {busy ? t('common.loading') : t('discover.install')}
              </button>
            </>
          )
        }
      >
        <div className="add-found">
          <ModImage entry={e} className="add-thumb" />
          <div>
            <strong>{e.name}</strong>
            <span className="muted small">
              {t('discover.by', { author: e.author })}
              {v && ` · ${v.version}`}
              {v && v.asset.size > 0 && ` · ${bytes(v.asset.size, lang)}`}
            </span>
            <span className="small add-summary">{tr(e.summary, lang)}</span>
          </div>
        </div>
        {look.known ? <Checked text={t('addmod.known', { mod: nameOf(look.known) })} /> : <NotChecked text={t('addmod.repoNote')} />}
        {problem}
      </Dialog>
    )
  }

  if (step.kind === 'file') {
    const { look, path } = step
    const nowhere = look.places.length === 0
    return (
      <Dialog
        open
        title={target ? t('addmod.newVersionOf', { mod: nameOf(target) }) : t('addmod.found')}
        onClose={onClose}
        actions={
          <>
            {cancel}
            <button type="button" className="btn-secondary" disabled={busy || nowhere || (!target && !name.trim())} onClick={() => void addFile(path, false)}>
              {t('addmod.onlyAdd')}
            </button>
            <button type="button" className="btn-primary" disabled={busy || nowhere || (!target && !name.trim())} onClick={() => void addFile(path, true)}>
              {busy ? t('common.loading') : t('discover.install')}
            </button>
          </>
        }
      >
        <p className="muted small add-file-name">
          {look.file} · {bytes(look.size, lang)}
        </p>
        {look.known && (
          <>
            <Checked text={t('addmod.knownFile', { mod: nameOf(look.known) })} />
            <button type="button" className="btn-secondary small" onClick={() => (onClose(), onOpen(look.known!))}>
              {t('addmod.view')}
            </button>
          </>
        )}
        <div className="add-form">
          {look.like && !into && (
            <label className="add-wide">
              <span>{t('addmod.addAs')}</span>
              <select className="select" value={target} onChange={(e) => setTarget(e.target.value)}>
                <option value={look.like}>{t('addmod.asVersion', { mod: nameOf(look.like) })}</option>
                <option value="">{t('addmod.asNew')}</option>
              </select>
            </label>
          )}
          {!target && (
            <label>
              <span>{t('addmod.name')}</span>
              <input className="search" value={name} maxLength={60} onChange={(e) => setName(e.target.value)} />
            </label>
          )}
          <label>
            <span>{t('mod.version')}</span>
            <input className="search" value={version} maxLength={30} onChange={(e) => setVersion(e.target.value)} />
          </label>
          {(look.can_choose || place) && (
            <label className="add-wide">
              <span>{t('addmod.goesTo')}</span>
              <select className="select" value={place} disabled={busy} onChange={(e) => choosePlace(path, e.target.value as Place | '')}>
                <option value="">{nowhere && !place ? t('addmod.choosePlace') : t('addmod.auto')}</option>
                {PLACES.map((p) => (
                  <option key={p} value={p}>
                    {t(`addmod.place.${p}`)}
                  </option>
                ))}
              </select>
            </label>
          )}
        </div>
        {nowhere ? (
          <p className="note">{t('addmod.nowhere')}</p>
        ) : (
          <ul className="add-facts">
            {look.places.map(([dir, count]) => (
              <li key={dir}>
                <FolderInput size={16} />
                {t('addmod.filesTo', { count, place: t(placeKey(dir)) })}
              </li>
            ))}
            {look.needs.length > 0 && (
              <li>
                <Puzzle size={16} />
                {t('addmod.needs', { names: look.needs.map(nameOf).join(', ') })}
              </li>
            )}
            {look.left_out > 0 && <li className="muted">{t('addmod.leftOut', { count: look.left_out })}</li>}
          </ul>
        )}
        <NotChecked text={t('addmod.fileNote')} />
        {problem}
      </Dialog>
    )
  }

  return (
    <Dialog open title={into ? t('addmod.newVersionOf', { mod: nameOf(into) }) : t('addmod.title')} onClose={onClose} actions={cancel}>
      {!into && (
        <>
          <p>{t('addmod.text')}</p>
          <form
            className="add-link"
            onSubmit={(e) => {
              e.preventDefault()
              if (link.trim()) void attempt(async () => setStep({ kind: 'repo', look: await api.lookUpRepo(repoLink(link)) }))
            }}
          >
            <label htmlFor="add-link">
              <GitBranch size={16} />
              {t('addmod.fromGithub')}
            </label>
            <div className="row">
              <input id="add-link" className="search" autoFocus placeholder="https://github.com/…" value={link} onChange={(e) => (setLink(e.target.value), setError(null))} />
              <button type="submit" className="btn-primary" disabled={busy || !isRepoLink(link)}>
                {busy ? t('common.loading') : t('addmod.find')}
              </button>
            </div>
          </form>
          <div className="add-or">{t('addmod.or')}</div>
        </>
      )}
      <button type="button" className="drop-zone" disabled={busy} onClick={() => void browse()}>
        <FileDown size={26} />
        <strong>{t('addmod.drop')}</strong>
        <span className="muted small">{t('addmod.dropHelp')}</span>
      </button>
      {problem}
    </Dialog>
  )
}

function NotChecked({ text }: { text: string }) {
  return (
    <div className="trust-state warn">
      <ShieldAlert size={20} />
      <p>{text}</p>
    </div>
  )
}

function Checked({ text }: { text: string }) {
  return (
    <div className="trust-state ok">
      <ShieldCheck size={20} />
      <p>{text}</p>
    </div>
  )
}
