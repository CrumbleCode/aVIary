import { useTranslation } from 'react-i18next'
import { BookOpen } from 'lucide-react'
import { toUiError } from '../api'
import { useInstalled } from '../hooks/data'
import { buildGuides } from '../guides'
import { ErrorBox } from '../components/ErrorBox'
import { EmptyIcon, Loading } from '../components/Visuals'

/** One page with the post-install usage text of every installed mod, from local state only. */
export function ModGuides() {
  const { t, i18n } = useTranslation()
  const installed = useInstalled()

  if (installed.isPending) return <Loading label={t('common.loading')} />
  if (installed.isError) return <ErrorBox error={toUiError(installed.error)} action={() => void installed.refetch()} />
  if (!installed.data) return null

  const guides = buildGuides(installed.data, i18n.language)

  return (
    <div className="page guides">
      <div className="page-head">
        <div>
          <span className="eyebrow">{t('nav.guides')}</span>
          <h1>{t('guides.title')}</h1>
          <p className="muted">{t('guides.intro')}</p>
        </div>
      </div>
      {guides.length === 0 ? (
        <div className="panel">
          <EmptyIcon />
          <p>{t('guides.empty')}</p>
        </div>
      ) : (
        <div className="guides-list">
          {guides.map((g) => (
            <section key={g.key} className="panel guide" aria-label={g.name}>
              <h2>
                <BookOpen size={18} />
                {g.name}
              </h2>
              <p className="guide-meta">
                {t('guides.version', { version: g.version })}
                {!g.enabled && ` · ${t('guides.off')}`}
              </p>
              {g.text ? (
                <p className="pre how-to">{g.text}</p>
              ) : (
                <p className="guide-missing">{t('guides.noInstructions')}</p>
              )}
            </section>
          ))}
        </div>
      )}
    </div>
  )
}
