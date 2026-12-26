import { useTranslation } from 'react-i18next'
import { ArrowRight, Keyboard } from 'lucide-react'
import { toUiError } from '../api'
import { useCatalog, useInstalled } from '../hooks/data'
import { buildGuides } from '../guides'
import { ErrorBox } from '../components/ErrorBox'
import { EmptyIcon, Loading } from '../components/Visuals'

/** One page with how to use every installed mod, and its keys. */
export function Guides({ onOpen, onDiscover }: { onOpen: (key: string) => void; onDiscover: () => void }) {
  const { t, i18n } = useTranslation()
  const installed = useInstalled()
  const catalog = useCatalog()

  if (installed.isPending) return <Loading label={t('common.loading')} />
  if (installed.isError) return <ErrorBox error={toUiError(installed.error)} action={() => void installed.refetch()} />
  if (!installed.data) return null

  // Without a mod list (offline, still loading) the page works all the same, only without the keys.
  const known = new Set(catalog.data?.mods.map((m) => m.key))
  const guides = buildGuides(installed.data, i18n.language, catalog.data?.mods)

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>{t('guides.title')}</h1>
          <p className="muted">{t('guides.intro')}</p>
        </div>
      </div>
      {guides.length === 0 ? (
        <div className="empty">
          <EmptyIcon />
          <p>{t('guides.empty')}</p>
          <button type="button" className="btn-primary" onClick={onDiscover}>
            {t('nav.discover')}
          </button>
        </div>
      ) : (
        <div className="guides-list">
          {guides.map((g) => (
            <section key={g.key} className={g.enabled ? 'panel guide' : 'panel guide off'} aria-label={g.name}>
              <div className="guide-head">
                <h2>{g.name}</h2>
                {!g.enabled && <span className="badge plain">{t('guides.off')}</span>}
                {known.has(g.key) && (
                  <button type="button" className="btn-link small" onClick={() => onOpen(g.key)}>
                    {t('guides.open')}
                    <ArrowRight size={14} />
                  </button>
                )}
              </div>
              <p className="pre">{g.text || t('guides.none')}</p>
              {g.hotkeys.length > 0 && (
                <div className="guide-keys">
                  <Keyboard size={16} aria-hidden="true" />
                  <span>{t('guides.keys')}</span>
                  {g.hotkeys.map((k) => (
                    <kbd key={k}>{k}</kbd>
                  ))}
                </div>
              )}
            </section>
          ))}
        </div>
      )}
    </div>
  )
}
