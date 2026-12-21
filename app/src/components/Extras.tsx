import { useState, useSyncExternalStore } from 'react'
import { useTranslation } from 'react-i18next'
import { listen } from '@tauri-apps/api/event'
import { HardDriveDownload, Square, Trash2 } from 'lucide-react'
import { api, tr, type ExtraSpec, type InstalledMod } from '../api'
import { Dialog } from './Dialog'
import { useRefresh } from '../hooks/data'
import { bytes } from '../bytes'

/** The one extra being set up, kept outside React so it survives leaving the page. */
type Run = { key: string; id: string; lines: string[]; error?: string; stopped?: boolean; done?: boolean }
let run: Run | null = null
const subs = new Set<() => void>()
const emit = () => subs.forEach((f) => f())
const set = (r: Run | null) => {
  run = r
  emit()
}
let listening = false
function ensureListening() {
  if (listening) return
  listening = true
  void listen<{ key: string; id: string; line: string }>('extra-log', (ev) => {
    if (!run || run.key !== ev.payload.key || run.id !== ev.payload.id) return
    set({ ...run, lines: [...run.lines, ev.payload.line].slice(-200) })
  })
}
function useRun(): Run | null {
  return useSyncExternalStore(
    (f) => {
      subs.add(f)
      return () => subs.delete(f)
    },
    () => run,
  )
}

export function Extras({ mod, specs }: { mod: InstalledMod; specs: ExtraSpec[] }) {
  const { t, i18n } = useTranslation()
  const lang = i18n.language
  const refresh = useRefresh()
  const current = useRun()
  const [ask, setAsk] = useState<{ spec: ExtraSpec; need: number; free: number | null; enough: boolean } | null>(null)
  if (specs.length === 0) return null

  const start = async (spec: ExtraSpec) => {
    const plan = await api.extraPlan(mod.key, spec.id)
    setAsk({ spec, need: plan.need_bytes, free: plan.free_bytes, enough: plan.enough_space })
  }
  const go = async (spec: ExtraSpec) => {
    setAsk(null)
    ensureListening()
    set({ key: mod.key, id: spec.id, lines: [] })
    try {
      await api.installExtra(mod.key, spec.id)
      set({ ...(run as Run), done: true })
    } catch (e) {
      const detail = (e as { detail?: string })?.detail ?? String(e)
      set({ ...(run as Run), error: detail, stopped: detail === 'stopped' })
    }
    refresh()
  }

  return (
    <section className="panel extras">
      <h2>
        <HardDriveDownload size={18} />
        {t('extras.title')}
      </h2>
      {specs.map((spec) => {
        const rec = mod.extras?.find((r) => r.id === spec.id)
        const mine = current && current.key === mod.key && current.id === spec.id ? current : null
        const busy = !!mine && !mine.done && !mine.error
        return (
          <div key={spec.id} className="extra">
            <h3>{tr(spec.label, lang)}</h3>
            {tr(spec.about ?? {}, lang) && <p className="pre">{tr(spec.about ?? {}, lang)}</p>}
            <p className="muted small">
              {t('extras.size', { size: bytes(spec.disk_mb * 1024 * 1024, lang) })}{' '}
              {rec ? t('extras.ready', { date: new Date(rec.installed_at).toLocaleDateString(lang) }) : t('extras.notYet')}
            </p>
            {!mod.enabled && !rec && <p className="note">{t('extras.on')}</p>}
            <div className="row">
              {busy ? (
                <button type="button" className="btn-secondary" onClick={() => void api.cancelExtra()}>
                  <Square size={16} />
                  {t('extras.stop')}
                </button>
              ) : (
                <>
                  <button
                    type="button"
                    className={rec ? 'btn-secondary' : 'btn-primary'}
                    disabled={!mod.enabled || (!!current && !current.done && !current.error)}
                    onClick={() => void start(spec)}
                  >
                    <HardDriveDownload size={16} />
                    {rec ? t('extras.setUpAgain') : t('extras.setUp')}
                  </button>
                  {rec && (
                    <button
                      type="button"
                      className="btn-ghost danger"
                      onClick={() => void api.removeExtra(mod.key, spec.id).then(() => refresh())}
                    >
                      <Trash2 size={16} />
                      {t('extras.remove')}
                    </button>
                  )}
                </>
              )}
            </div>
            {busy && <p className="muted small">{t('extras.busy')}</p>}
            {mine?.error && (
              <p className="note">{mine.stopped ? t('extras.stopped') : t('extras.failed', { detail: mine.error })}</p>
            )}
            {mine && mine.lines.length > 0 && (
              <pre className="extra-log" aria-live="polite">
                {mine.lines.slice(-12).join('\n')}
              </pre>
            )}
          </div>
        )
      })}
      <Dialog
        open={!!ask}
        title={ask ? t('extras.confirmTitle', { name: tr(ask.spec.label, lang) }) : ''}
        onClose={() => setAsk(null)}
        actions={
          <>
            <button type="button" className="btn-secondary" onClick={() => setAsk(null)}>
              {t('common.cancel')}
            </button>
            {ask?.enough && (
              <button type="button" className="btn-primary" onClick={() => void go(ask.spec)}>
                {t('extras.setUp')}
              </button>
            )}
          </>
        }
      >
        {ask && (
          <p>
            {(ask.enough ? t('extras.confirmText', {
              size: bytes(ask.need, lang),
              free: ask.free == null ? '?' : bytes(ask.free, lang),
            }) : t('extras.noSpace', {
              size: bytes(ask.need, lang),
              free: ask.free == null ? '?' : bytes(ask.free, lang),
            }))}
          </p>
        )}
      </Dialog>
    </section>
  )
}
