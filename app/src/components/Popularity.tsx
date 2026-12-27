import { useTranslation } from 'react-i18next'
import { Download, GitFork, Star, TrendingUp } from 'lucide-react'
import type { ModEntry } from '../api'
import { hostLabel } from '../links'
import { compact } from '../bytes'
import { popularity } from '../hooks/data'
import { useFavoriteCount } from '../hooks/favorites'

/** The short popularity line on a mod card: a label when it stands out, then downloads. The stars are on its star button. */
export function PopularityLine({ entry, modKey }: { entry: ModEntry; modKey: string }) {
  const { t, i18n } = useTranslation()
  const p = popularity(entry, useFavoriteCount(modKey))
  const lang = i18n.language
  const showTier = p.tier === 'hot' || p.tier === 'popular' || p.tier === 'rising'
  return (
    <span className="popularity" title={t('pop.explain')}>
      {showTier && (
        <span className={`pop-tier ${p.tier}`}>
          <TrendingUp size={12} />
          {t(`pop.${p.tier}`)}
        </span>
      )}
      {p.downloads != null ? (
        <span className="pop-num" aria-label={t('pop.downloads', { n: p.downloads })}>
          <Download size={12} />
          {compact(p.downloads, lang)}
        </span>
      ) : p.external?.downloads != null ? (
        <span className="pop-num" title={t('pop.externalHelp', { site: p.external.site, date: p.external.checked })}>
          <Download size={12} />
          {compact(p.external.downloads, lang)} · {p.external.site}
        </span>
      ) : null}
    </span>
  )
}

/** The popularity rows in the facts list of a mod page. */
export function PopularityFacts({ entry, modKey }: { entry: ModEntry; modKey: string }) {
  const { t, i18n } = useTranslation()
  const here = useFavoriteCount(modKey)
  const p = popularity(entry, here)
  const lang = i18n.language
  const ext = p.external
  return (
    <>
      <li>
        <span>{t('pop.title')}</span>
        <span title={t('pop.explain')}>{t(`pop.${p.tier}`)}</span>
      </li>
      {(p.stars != null || here > 0) && (
        <li>
          <span>
            <Star size={13} /> {t('pop.starsLabel')}
          </span>
          <span>
            {((p.stars ?? 0) + here).toLocaleString(lang)}
            {here > 0 && p.stars != null && (
              <small className="fact-sum">{t('favorites.sum', { there: p.stars.toLocaleString(lang), here: here.toLocaleString(lang), host: hostLabel(entry.homepage) })}</small>
            )}
          </span>
        </li>
      )}
      {p.forks != null && p.forks > 0 && (
        <li>
          <span>
            <GitFork size={13} /> {t('pop.forksLabel')}
          </span>
          <span>{p.forks.toLocaleString(lang)}</span>
        </li>
      )}
      {p.downloads != null && (
        <li>
          <span>
            <Download size={13} /> {t('mod.factDownloads')}
          </span>
          <span>{p.downloads.toLocaleString(lang)}</span>
        </li>
      )}
      {ext && (ext.downloads != null || ext.likes != null) && (
        <li>
          <span>{t('pop.onSite', { site: ext.site })}</span>
          <span title={t('pop.externalHelp', { site: ext.site, date: ext.checked })}>
            {[
              ext.downloads != null ? t('pop.downloads', { n: compact(ext.downloads, lang) }) : null,
              ext.likes != null ? t('pop.likes', { n: compact(ext.likes, lang) }) : null,
            ]
              .filter(Boolean)
              .join(' · ')}
          </span>
        </li>
      )}
    </>
  )
}
