import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { UiError } from '../api'
import { ErrorIcon } from './Visuals'

/** What went wrong in one sentence, one button that fixes it, technical details behind a toggle. */
export function ErrorBox({
  error,
  action,
  actionLabel,
  compact = false,
  message: custom,
}: {
  error: UiError
  action?: () => void
  actionLabel?: string
  compact?: boolean
  /** Replaces the built-in errors.<kind> wording (e.g. comments has its own error texts). */
  message?: string
}) {
  const { t } = useTranslation()
  const [details, setDetails] = useState(false)
  // "the game is running: vodka-launcher.exe, vodka.exe": name the programs, since a launcher left
  // open in the tray counts too and is easy to miss.
  const running = error.kind === 'game_running' ? error.detail.split('running: ')[1]?.trim() : undefined
  const message =
    custom ??
    (running
      ? t('errors.game_running_named', { names: running })
      : t(`errors.${error.kind}`, { defaultValue: t('errors.other') }))
  return (
    <div className={compact ? 'error-box compact' : 'error-box'} role="alert">
      {!compact && <ErrorIcon />}
      <p className="error-message">{message}</p>
      <div className="row">
        {action && (
          <button type="button" className="btn-primary" onClick={action}>
            {actionLabel ?? t('common.tryAgain')}
          </button>
        )}
        <button type="button" className="btn-link" onClick={() => setDetails((d) => !d)} aria-expanded={details}>
          {details ? t('common.hideDetails') : t('common.showDetails')}
        </button>
      </div>
      {details && <pre className="error-details">{error.detail}</pre>}
    </div>
  )
}
