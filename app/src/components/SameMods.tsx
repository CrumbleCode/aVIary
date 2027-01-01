import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { useQueryClient } from '@tanstack/react-query'
import { RefreshCw } from 'lucide-react'
import { api, toUiError, type SameDifference, type SameResult, type UiError } from '../api'
import { useToggles } from '../flow/context'
import { keys, useBoot, useInstalled } from '../hooks/data'
import { changed, signature, type Seen } from '../sameMods'
import { Dialog } from './Dialog'
import { ErrorBox } from './ErrorBox'
import { Toggle } from './Toggle'

interface SameMods {
  on: boolean
  busy: boolean
  results: SameResult[] | null
  error: UiError | null
  /** Gives the other games the mods of the one in use. */
  now: () => Promise<void>
}

const Ctx = createContext<SameMods | null>(null)

const useSameMods = () => {
  const v = useContext(Ctx)
  if (!v) throw new Error('useSameMods outside SameModsProvider')
  return v
}

/** Keeps the other games the same as the one in use, when the player asked for that in Settings. */
export function SameModsProvider({ children }: { children: ReactNode }) {
  const boot = useBoot()
  const installed = useInstalled(!!boot.data?.active)
  const { pending } = useToggles()
  const on = !!boot.data?.same_mods && boot.data.installs.length > 1
  const active = boot.data?.active
  const state = installed.data?.state
  const [busy, setBusy] = useState(false)
  const [results, setResults] = useState<SameResult[] | null>(null)
  const [error, setError] = useState<UiError | null>(null)
  const seen = useRef<Seen | null>(null)

  const now = useCallback(async () => {
    setBusy(true)
    setError(null)
    try {
      setResults(await api.sameModsNow())
    } catch (e) {
      setError(toUiError(e))
    } finally {
      setBusy(false)
    }
  }, [])

  const waiting = busy || pending.size > 0
  useEffect(() => {
    if (!on) {
      seen.current = null
      return
    }
    // The list of the game before this one is still on screen for a moment after choosing another.
    if (!state || state.install_id !== active || state.safe_mode) return
    const cur = { id: state.install_id, sig: signature(state.mods) }
    if (!changed(seen.current, cur)) {
      if (seen.current?.id !== cur.id) setResults(null)
      seen.current = cur
      return
    }
    if (waiting) return
    // A few switches in a row go over in one turn.
    const timer = setTimeout(() => {
      seen.current = cur
      void now()
    }, 800)
    return () => clearTimeout(timer)
  }, [on, active, state, waiting, now])

  const value = useMemo(() => ({ on, busy, results, error, now }), [on, busy, results, error, now])
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>
}

/** On My mods: whether the other games have the same mods now, and what could not go along. */
export function SameModsBar() {
  const { t } = useTranslation()
  const same = useSameMods()
  if (!same.on) return null
  const trouble = (same.results ?? []).filter((r) => r.error || r.skipped.length > 0)
  const reason = (s: SameResult['skipped'][number]) => t(`same.why.${s.why}`, { detail: s.detail ?? '' })
  return (
    <section className="panel same-mods" aria-live="polite">
      <div className="section-head">
        <p>{same.busy ? t('same.busy') : same.results && trouble.length === 0 && !same.error ? t('same.done') : t('same.on')}</p>
        <button type="button" className="btn-secondary small" disabled={same.busy} onClick={() => void same.now()}>
          <RefreshCw size={14} className={same.busy ? 'spin' : undefined} />
          {t('same.now')}
        </button>
      </div>
      {same.error && <ErrorBox error={same.error} compact />}
      {!same.busy &&
        trouble.map((r) => (
          <div key={r.id} className="note">
            <strong>{t('same.notOn', { game: r.label })}</strong>
            {r.error && <ErrorBox error={r.error} compact />}
            {r.skipped.length > 0 && (
              <ul>
                {r.skipped.map((s) => (
                  <li key={s.key}>
                    {s.name}: {reason(s)}
                  </li>
                ))}
              </ul>
            )}
          </div>
        ))}
    </section>
  )
}

/** In Settings: the switch itself. Switching it on first shows what happens to each game. */
export function SameModsSetting({ onError }: { onError: (e: UiError) => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const boot = useBoot()
  const same = useSameMods()
  const [ask, setAsk] = useState<SameDifference[] | null>(null)
  const [looking, setLooking] = useState(false)
  if (!boot.data || boot.data.installs.length < 2) return null
  const from = boot.data.installs.find((i) => i.id === boot.data.active)?.label ?? ''
  const set = async (on: boolean) => {
    try {
      qc.setQueryData(keys.boot, await api.setPrefs({ same_mods: on }))
      if (on) await same.now()
    } catch (e) {
      onError(toUiError(e))
    }
  }
  const look = async () => {
    setLooking(true)
    try {
      setAsk(await api.sameModsPreview())
    } catch (e) {
      onError(toUiError(e))
    } finally {
      setLooking(false)
    }
  }
  return (
    <div className="mod-row same-mods-setting">
      <Toggle checked={same.on} label={t('same.title')} busy={looking || same.busy} onChange={(on) => void (on ? look() : set(false))} />
      <div className="mod-row-main static">
        <strong>{t('same.title')}</strong>
        <span className="muted small">{t('same.help')}</span>
      </div>
      <Dialog
        open={!!ask}
        title={t('same.askTitle')}
        onClose={() => setAsk(null)}
        actions={
          <>
            <button type="button" className="btn-secondary" onClick={() => setAsk(null)}>
              {t('common.cancel')}
            </button>
            <button
              type="button"
              className="btn-primary"
              onClick={() => {
                setAsk(null)
                void set(true)
              }}
            >
              {t('same.askYes')}
            </button>
          </>
        }
      >
        <p>{t('same.askText', { game: from })}</p>
        {(ask ?? []).map((g) => (
          <div key={g.id}>
            <p>
              <strong>{g.label}</strong>
            </p>
            <ul>
              {g.error && <li>{t(`errors.${g.error.kind}`, { defaultValue: t('errors.other') })}</li>}
              {g.on.length > 0 && <li>{t('same.goesOn', { names: g.on.join(', ') })}</li>}
              {g.off.length > 0 && <li>{t('same.goesOff', { names: g.off.join(', ') })}</li>}
              {!g.error && g.on.length + g.off.length === 0 && <li>{t('same.already')}</li>}
            </ul>
          </div>
        ))}
      </Dialog>
    </div>
  )
}
