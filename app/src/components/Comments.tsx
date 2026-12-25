import { useCallback, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useQuery } from '@tanstack/react-query'
import { ChevronDown, ChevronUp, Flag, MessageSquare, Pencil, Trash2, UserRound } from 'lucide-react'
import { api, toUiError } from '../api'
import type {
  CatalogMod,
  Comment,
  CommentCursor,
  CommentReportReason,
  SessionInfo,
  TotpEnroll,
  UiError,
} from '../api'
import {
  MAX_BODY_CHARS,
  MAX_REPORT_NOTE_CHARS,
  canEditComment,
  canReportComment,
  commentErrorKey,
  draftState,
  normalizeBody,
  topicForMod,
  validateEmail,
  validatePassword,
  validateReport,
  validateUsername,
  type CommentViewer,
} from '../comments'
import { keys } from '../hooks/data'
import { Dialog } from './Dialog'
import { ErrorBox } from './ErrorBox'
import { Loading } from './Visuals'

const FACTOR_STORAGE_KEY = 'aviary.comments.totp-factor'
const REPORT_REASONS: CommentReportReason[] = ['spam', 'abuse', 'off_topic', 'other']

function storedFactorId(): string {
  try {
    return window.localStorage.getItem(FACTOR_STORAGE_KEY) ?? ''
  } catch {
    return ''
  }
}

function rememberFactorId(id: string) {
  try {
    window.localStorage.setItem(FACTOR_STORAGE_KEY, id)
  } catch {
    // Storage can be unavailable; the MFA prompt then asks for the factor id.
  }
}

function invalidError(e: unknown): UiError {
  return { kind: 'invalid', detail: e instanceof Error ? e.message : '' }
}

function formatWhen(iso: string, lang: string): string {
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return iso
  return d.toLocaleString(lang.toLowerCase().startsWith('nl') ? 'nl-NL' : 'en-US', {
    dateStyle: 'medium',
    timeStyle: 'short',
  })
}

/** The comments panel on a mod page. Nothing is fetched until the panel is opened. */
export function CommentsSection({ mod }: { mod: CatalogMod }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  return (
    <section className="panel comments-panel">
      <button
        type="button"
        className="comments-toggle"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
      >
        <MessageSquare size={18} />
        <span className="comments-toggle-title">{t('comments.title')}</span>
        {open ? <ChevronUp size={16} /> : <ChevronDown size={16} />}
      </button>
      {open && <CommentsThread mod={mod} />}
    </section>
  )
}

function CommentsThread({ mod }: { mod: CatalogMod }) {
  const { t, i18n } = useTranslation()
  const lang = i18n.language
  const sources = useQuery({ queryKey: keys.sources, queryFn: api.sources })
  const topic = topicForMod(mod, sources.data ?? [])

  const [session, setSession] = useState<SessionInfo | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<UiError | null>(null)
  const [reloadKey, setReloadKey] = useState(0)
  const [items, setItems] = useState<Comment[]>([])
  const [next, setNext] = useState<CommentCursor | null>(null)
  const [moreBusy, setMoreBusy] = useState(false)
  const [moreError, setMoreError] = useState<UiError | null>(null)
  const [actionError, setActionError] = useState<UiError | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [draft, setDraft] = useState('')
  const [posting, setPosting] = useState(false)
  const [editingId, setEditingId] = useState<string | null>(null)
  const [editBody, setEditBody] = useState('')
  const [editBusy, setEditBusy] = useState(false)
  const [confirmDelete, setConfirmDelete] = useState<Comment | null>(null)
  const [reportTarget, setReportTarget] = useState<Comment | null>(null)
  const [accountOpen, setAccountOpen] = useState(false)
  const [mfaOpen, setMfaOpen] = useState(false)

  useEffect(() => {
    let alive = true
    const run = async () => {
      setLoading(true)
      setError(null)
      setMoreError(null)
      setActionError(null)
      try {
        const s = await api.commentsSession()
        if (!alive) return
        setSession(s)
        if (!s.configured) {
          setItems([])
          setNext(null)
          return
        }
        if (!topic) {
          setError({ kind: 'invalid', detail: 'the mod identity does not form a comments topic' })
          return
        }
        const page = await api.commentsList(topic, null, null)
        if (!alive) return
        setItems(page.comments)
        setNext(page.next_cursor)
      } catch (e) {
        if (!alive) return
        const err = toUiError(e)
        if (err.kind === 'comments_not_configured') {
          setSession({ configured: false, signed_in: false, profile: null, totp_enabled: false })
        } else {
          setError(err)
        }
      } finally {
        if (alive) setLoading(false)
      }
    }
    void run()
    return () => {
      alive = false
    }
  }, [topic, reloadKey])

  const applySession = useCallback((nextSession: SessionInfo) => {
    setSession(nextSession)
    setActionError(null)
    setNotice(null)
  }, [])

  const handleFail = useCallback((e: unknown) => {
    const err = toUiError(e)
    if (err.kind === 'mfa_required') {
      setMfaOpen(true)
      return
    }
    setActionError(err)
  }, [])

  const signOut = async () => {
    setActionError(null)
    setNotice(null)
    try {
      await api.commentsSignOut()
      setEditingId(null)
      setSession((prev) =>
        prev ? { ...prev, signed_in: false, profile: null, totp_enabled: false } : prev,
      )
    } catch (e) {
      handleFail(e)
    }
  }

  const loadMore = async () => {
    if (!topic || !next || moreBusy) return
    setMoreBusy(true)
    setMoreError(null)
    try {
      const page = await api.commentsList(topic, next, null)
      setItems((prev) => {
        const seen = new Set(prev.map((c) => c.id))
        return [...prev, ...page.comments.filter((c) => !seen.has(c.id))]
      })
      setNext(page.next_cursor)
    } catch (e) {
      setMoreError(toUiError(e))
    } finally {
      setMoreBusy(false)
    }
  }

  const post = async () => {
    if (!topic) return
    setActionError(null)
    setNotice(null)
    let body: string
    try {
      body = normalizeBody(draft)
    } catch (e) {
      setActionError(invalidError(e))
      return
    }
    setPosting(true)
    try {
      const created = await api.commentsAdd(topic, body)
      setItems((prev) => [created, ...prev.filter((c) => c.id !== created.id)])
      setDraft('')
    } catch (e) {
      handleFail(e)
    } finally {
      setPosting(false)
    }
  }

  const startEdit = (comment: Comment) => {
    setActionError(null)
    setNotice(null)
    setEditingId(comment.id)
    setEditBody(comment.body)
  }

  const cancelEdit = () => {
    setEditingId(null)
    setEditBody('')
  }

  const saveEdit = async (comment: Comment) => {
    setActionError(null)
    setNotice(null)
    let body: string
    try {
      body = normalizeBody(editBody)
    } catch (e) {
      setActionError(invalidError(e))
      return
    }
    setEditBusy(true)
    try {
      const updated = await api.commentsEdit(comment.id, body)
      setItems((prev) => prev.map((c) => (c.id === updated.id ? updated : c)))
      setEditingId(null)
      setEditBody('')
    } catch (e) {
      handleFail(e)
    } finally {
      setEditBusy(false)
    }
  }

  const remove = async (comment: Comment) => {
    setConfirmDelete(null)
    setActionError(null)
    setNotice(null)
    try {
      await api.commentsDelete(comment.id)
      setItems((prev) => prev.filter((c) => c.id !== comment.id))
      if (editingId === comment.id) cancelEdit()
    } catch (e) {
      handleFail(e)
    }
  }

  if (loading) return <Loading label={t('comments.loading')} />

  if (session && !session.configured) {
    return (
      <div className="comments-setup">
        <p>{t('comments.notConfigured')}</p>
        <p className="muted small">{t('comments.notConfiguredHelp')}</p>
      </div>
    )
  }

  if (error) {
    return (
      <ErrorBox
        error={error}
        message={t(commentErrorKey(error.kind))}
        action={() => setReloadKey((k) => k + 1)}
      />
    )
  }

  if (!topic) {
    return (
      <ErrorBox
        error={{ kind: 'invalid', detail: '' }}
        message={t('comments.errors.invalid')}
      />
    )
  }

  const viewer: CommentViewer = session ?? { signed_in: false, profile: null }
  const draftInfo = draftState(draft)

  return (
    <div className="comments-thread">
      <div className="comments-bar">
        {session?.signed_in && session.profile ? (
          <div className="comments-who">
            <UserRound size={15} />
            <span>{t('comments.signedInAs', { name: session.profile.username })}</span>
            {session.totp_enabled && (
              <span className="comments-badge">{t('comments.twoFactorOn')}</span>
            )}
            <span className="comments-bar-actions">
              <button
                type="button"
                className="btn-link"
                onClick={() => setAccountOpen(true)}
              >
                {t('comments.account')}
              </button>
              <button type="button" className="btn-link" onClick={() => void signOut()}>
                {t('comments.signOut')}
              </button>
            </span>
          </div>
        ) : (
          <div className="comments-who">
            <span className="muted small">{t('comments.signedOut')}</span>
            <button
              type="button"
              className="btn-secondary small"
              onClick={() => setAccountOpen(true)}
            >
              <UserRound size={15} />
              {t('comments.signIn')}
            </button>
          </div>
        )}
      </div>

      {actionError && (
        <ErrorBox
          error={actionError}
          compact
          message={t(commentErrorKey(actionError.kind))}
        />
      )}
      {notice && (
        <p className="comments-notice" role="status">
          {notice}
        </p>
      )}

      {viewer.signed_in && session?.profile ? (
        <form
          className="comments-composer"
          onSubmit={(e) => {
            e.preventDefault()
            void post()
          }}
        >
          <textarea
            className="search comments-input"
            rows={3}
            aria-label={t('comments.composerLabel')}
            placeholder={t('comments.composerPlaceholder')}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            aria-invalid={draftInfo.over}
            disabled={posting}
          />
          <div className="comments-composer-foot">
            <span className={draftInfo.over ? 'comments-counter over' : 'comments-counter'}>
              {draftInfo.over
                ? t('comments.counterOver', { count: -draftInfo.remaining })
                : t('comments.counter', { count: draftInfo.length, max: MAX_BODY_CHARS })}
            </span>
            <span className="muted small">{t('comments.plainTextOnly')}</span>
            <button
              type="submit"
              className="btn-primary small"
              disabled={posting || draftInfo.empty || draftInfo.over}
            >
              {posting ? t('common.loading') : t('comments.post')}
            </button>
          </div>
        </form>
      ) : (
        <div className="comments-signin-prompt">
          <p className="muted small">{t('comments.signedOutHelp')}</p>
          <button
            type="button"
            className="btn-primary small"
            onClick={() => setAccountOpen(true)}
          >
            {t('comments.signIn')}
          </button>
        </div>
      )}

      {items.length === 0 ? (
        <p className="comments-empty muted">{t('comments.empty')}</p>
      ) : (
        <ul className="comments-list">
          {items.map((comment) => (
            <CommentRow
              key={comment.id}
              comment={comment}
              lang={lang}
              viewer={viewer}
              editing={editingId === comment.id}
              editBody={editBody}
              editBusy={editBusy}
              onEdit={() => startEdit(comment)}
              onCancelEdit={cancelEdit}
              onChangeEdit={setEditBody}
              onSaveEdit={() => void saveEdit(comment)}
              onDelete={() => setConfirmDelete(comment)}
              onReport={() => setReportTarget(comment)}
            />
          ))}
        </ul>
      )}

      {moreError && (
        <ErrorBox
          error={moreError}
          compact
          message={t(commentErrorKey(moreError.kind))}
          action={() => void loadMore()}
        />
      )}
      {next && (
        <div className="comments-more">
          <button
            type="button"
            className="btn-secondary small"
            disabled={moreBusy}
            onClick={() => void loadMore()}
          >
            {moreBusy ? t('common.loading') : t('comments.loadMore')}
          </button>
        </div>
      )}

      {confirmDelete && (
        <Dialog
          open
          title={t('comments.deleteTitle')}
          onClose={() => setConfirmDelete(null)}
          actions={
            <>
              <button
                type="button"
                className="btn-secondary"
                onClick={() => setConfirmDelete(null)}
              >
                {t('common.cancel')}
              </button>
              <button
                type="button"
                className="btn-primary"
                onClick={() => void remove(confirmDelete)}
              >
                {t('comments.delete')}
              </button>
            </>
          }
        >
          <p>{t('comments.deleteText')}</p>
        </Dialog>
      )}

      {reportTarget && (
        <ReportDialog
          comment={reportTarget}
          onClose={() => setReportTarget(null)}
          onDone={() => {
            setReportTarget(null)
            setNotice(t('comments.reportSent'))
          }}
          onMfaRequired={() => {
            setReportTarget(null)
            setMfaOpen(true)
          }}
        />
      )}

      {accountOpen && (
        <AccountDialog
          session={session}
          onClose={() => setAccountOpen(false)}
          onSession={applySession}
          onSignOut={() => void signOut()}
          onMfaRequired={() => setMfaOpen(true)}
        />
      )}

      {mfaOpen && (
        <MfaDialog
          onClose={() => setMfaOpen(false)}
          onSession={applySession}
        />
      )}
    </div>
  )
}

function CommentRow({
  comment,
  lang,
  viewer,
  editing,
  editBody,
  editBusy,
  onEdit,
  onCancelEdit,
  onChangeEdit,
  onSaveEdit,
  onDelete,
  onReport,
}: {
  comment: Comment
  lang: string
  viewer: CommentViewer
  editing: boolean
  editBody: string
  editBusy: boolean
  onEdit: () => void
  onCancelEdit: () => void
  onChangeEdit: (value: string) => void
  onSaveEdit: () => void
  onDelete: () => void
  onReport: () => void
}) {
  const { t } = useTranslation()
  const own = canEditComment(viewer, comment)
  const reportable = canReportComment(viewer)
  const editInfo = draftState(editBody)

  return (
    <li className="comment-item">
      <div className="comment-head">
        <span className="comment-avatar" aria-hidden="true">
          {comment.author_username.slice(0, 1).toUpperCase()}
        </span>
        <strong className="comment-author">{comment.author_username}</strong>
        <time className="muted small" dateTime={comment.created_at}>
          {formatWhen(comment.created_at, lang)}
        </time>
        {comment.edited_at && (
          <span className="muted small">
            · {t('comments.editedOn', { date: formatWhen(comment.edited_at, lang) })}
          </span>
        )}
      </div>
      {editing ? (
        <div className="comments-edit">
          <textarea
            className="search comments-input"
            rows={3}
            aria-label={t('comments.editing')}
            value={editBody}
            onChange={(e) => onChangeEdit(e.target.value)}
            disabled={editBusy}
            aria-invalid={editInfo.over}
          />
          <div className="comments-composer-foot">
            <span className={editInfo.over ? 'comments-counter over' : 'comments-counter'}>
              {editInfo.over
                ? t('comments.counterOver', { count: -editInfo.remaining })
                : t('comments.counter', { count: editInfo.length, max: MAX_BODY_CHARS })}
            </span>
            <span className="comments-bar-actions">
              <button
                type="button"
                className="btn-ghost small"
                onClick={onCancelEdit}
                disabled={editBusy}
              >
                {t('common.cancel')}
              </button>
              <button
                type="button"
                className="btn-primary small"
                onClick={onSaveEdit}
                disabled={editBusy || editInfo.empty || editInfo.over}
              >
                {editBusy ? t('common.loading') : t('common.save')}
              </button>
            </span>
          </div>
        </div>
      ) : (
        <p className="comment-body">{comment.body}</p>
      )}
      {!editing && (own || reportable) && (
        <div className="comment-actions">
          {own && (
            <button type="button" className="btn-link small" onClick={onEdit}>
              <Pencil size={14} />
              {t('comments.edit')}
            </button>
          )}
          {own && (
            <button type="button" className="btn-link small danger" onClick={onDelete}>
              <Trash2 size={14} />
              {t('comments.delete')}
            </button>
          )}
          {reportable && (
            <button type="button" className="btn-link small" onClick={onReport}>
              <Flag size={14} />
              {t('comments.report')}
            </button>
          )}
        </div>
      )}
    </li>
  )
}

function ReportDialog({
  comment,
  onClose,
  onDone,
  onMfaRequired,
}: {
  comment: Comment
  onClose: () => void
  onDone: () => void
  onMfaRequired: () => void
}) {
  const { t } = useTranslation()
  const [reason, setReason] = useState<CommentReportReason>('spam')
  const [note, setNote] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<UiError | null>(null)

  const submit = async () => {
    setError(null)
    let payload: { reason: CommentReportReason; note: string }
    try {
      payload = validateReport(reason, note)
    } catch (e) {
      setError(invalidError(e))
      return
    }
    setBusy(true)
    try {
      await api.commentsReport(comment.id, payload.reason, payload.note ? payload.note : null)
      onDone()
    } catch (e) {
      const err = toUiError(e)
      if (err.kind === 'mfa_required') {
        onMfaRequired()
        return
      }
      setError(err)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog
      open
      title={t('comments.reportTitle')}
      onClose={onClose}
      actions={
        <>
          <button type="button" className="btn-secondary" onClick={onClose} disabled={busy}>
            {t('common.cancel')}
          </button>
          <button
            type="button"
            className="btn-primary"
            onClick={() => void submit()}
            disabled={busy}
          >
            {busy ? t('common.loading') : t('comments.reportSend')}
          </button>
        </>
      }
    >
      <p>{t('comments.reportText')}</p>
      <label className="comments-field">
        <span>{t('comments.reportReason')}</span>
        <select
          className="select"
          value={reason}
          onChange={(e) => setReason(e.target.value as CommentReportReason)}
          disabled={busy}
        >
          {REPORT_REASONS.map((r) => (
            <option key={r} value={r}>
              {t(`comments.reportReasons.${r}`)}
            </option>
          ))}
        </select>
      </label>
      <label className="comments-field">
        <span>{t('comments.reportNote')}</span>
        <textarea
          className="search comments-input"
          rows={3}
          placeholder={t('comments.reportNotePlaceholder')}
          value={note}
          maxLength={MAX_REPORT_NOTE_CHARS}
          onChange={(e) => setNote(e.target.value)}
          disabled={busy}
        />
      </label>
      {error && (
        <ErrorBox error={error} compact message={t(commentErrorKey(error.kind))} />
      )}
    </Dialog>
  )
}

function AccountDialog({
  session,
  onClose,
  onSession,
  onSignOut,
  onMfaRequired,
}: {
  session: SessionInfo | null
  onClose: () => void
  onSession: (session: SessionInfo) => void
  onSignOut: () => void
  onMfaRequired: () => void
}) {
  const { t } = useTranslation()
  const [tab, setTab] = useState<'signin' | 'signup'>('signin')
  const [identifier, setIdentifier] = useState('')
  const [email, setEmail] = useState('')
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<UiError | null>(null)
  const [confirmEmail, setConfirmEmail] = useState<string | null>(null)
  const [enroll, setEnroll] = useState<TotpEnroll | null>(null)
  const [totpCode, setTotpCode] = useState('')
  const [totpBusy, setTotpBusy] = useState(false)
  const [totpError, setTotpError] = useState<UiError | null>(null)
  const [totpDone, setTotpDone] = useState(false)

  const doSignIn = async () => {
    setError(null)
    const rawIdentifier = identifier.trim()
    let id = ''
    try {
      if (!rawIdentifier) throw new Error('Enter your email or username.')
      id = rawIdentifier.includes('@') ? validateEmail(rawIdentifier) : validateUsername(rawIdentifier)
      if (!password) throw new Error('Enter your password.')
    } catch (e) {
      setError(invalidError(e))
      return
    }
    setBusy(true)
    try {
      const info = await api.commentsSignIn(id, password)
      onSession(info)
      onClose()
    } catch (e) {
      const err = toUiError(e)
      if (err.kind === 'mfa_required') {
        onMfaRequired()
        onClose()
        return
      }
      setError(err)
    } finally {
      setBusy(false)
    }
  }

  const doSignUp = async () => {
    setError(null)
    let name = ''
    let mail = ''
    try {
      name = validateUsername(username)
      mail = validateEmail(email)
      validatePassword(password)
    } catch (e) {
      setError(invalidError(e))
      return
    }
    setBusy(true)
    try {
      const result = await api.commentsSignUp(mail, name, password)
      onSession(result.session)
      if (result.needs_email_confirmation) {
        setConfirmEmail(mail)
        setPassword('')
        return
      }
      onClose()
    } catch (e) {
      setError(toUiError(e))
    } finally {
      setBusy(false)
    }
  }

  const startTotp = async () => {
    setTotpError(null)
    setTotpDone(false)
    setTotpBusy(true)
    try {
      const started = await api.commentsTotpEnrollStart()
      setEnroll(started)
      setTotpCode('')
    } catch (e) {
      setTotpError(toUiError(e))
    } finally {
      setTotpBusy(false)
    }
  }

  const verifyTotp = async () => {
    if (!enroll) return
    setTotpError(null)
    const code = totpCode.trim()
    if (!/^\d{6}$/.test(code)) {
      setTotpError({ kind: 'invalid', detail: 'Enter the 6-digit code from your authenticator app.' })
      return
    }
    setTotpBusy(true)
    try {
      const info = await api.commentsTotpEnrollVerify(enroll.factor_id, code)
      rememberFactorId(enroll.factor_id)
      onSession(info)
      setEnroll(null)
      setTotpCode('')
      setTotpDone(true)
    } catch (e) {
      setTotpError(toUiError(e))
    } finally {
      setTotpBusy(false)
    }
  }

  const signedIn = !!session?.signed_in && !!session.profile

  return (
    <Dialog
      open
      title={t('comments.auth.title')}
      onClose={onClose}
      actions={
        <>
          {signedIn && (
            <button
              type="button"
              className="btn-secondary"
              onClick={() => {
                onSignOut()
                onClose()
              }}
            >
              {t('comments.signOut')}
            </button>
          )}
          <button type="button" className="btn-secondary" onClick={onClose}>
            {t('common.close')}
          </button>
        </>
      }
    >
      {signedIn && session?.profile ? (
        <div className="comments-account">
          <p>{t('comments.auth.profile', { name: session.profile.username })}</p>
          <div className="comments-account-section">
            <h3>{t('comments.auth.totpTitle')}</h3>
            {session.totp_enabled && (
              <p className="muted small">
                {totpDone ? t('comments.auth.totpDone') : t('comments.auth.totpOn')}
              </p>
            )}
            {!session.totp_enabled && enroll && (
              <div className="comments-totp">
                <p className="muted small">{t('comments.auth.totpScan')}</p>
                <img
                  className="comments-qr"
                  src={enroll.qr_code}
                  alt={t('comments.auth.totpQrAlt')}
                />
                <div className="comments-totp-rows">
                  <div>
                    <span className="comments-label">{t('comments.auth.totpSecret')}</span>
                    <code className="path selectable">{enroll.secret}</code>
                  </div>
                  <div>
                    <span className="comments-label">{t('comments.auth.totpUri')}</span>
                    <code className="path selectable">{enroll.uri}</code>
                  </div>
                </div>
                <label className="comments-field">
                  <span>{t('comments.auth.totpCode')}</span>
                  <input
                    className="search"
                    inputMode="numeric"
                    autoComplete="one-time-code"
                    value={totpCode}
                    maxLength={10}
                    onChange={(e) => setTotpCode(e.target.value)}
                    disabled={totpBusy}
                  />
                </label>
                {totpError && (
                  <ErrorBox
                    error={totpError}
                    compact
                    message={t(commentErrorKey(totpError.kind))}
                  />
                )}
                <div className="row">
                  <button
                    type="button"
                    className="btn-primary small"
                    onClick={() => void verifyTotp()}
                    disabled={totpBusy}
                  >
                    {totpBusy ? t('common.loading') : t('comments.auth.totpVerify')}
                  </button>
                  <button
                    type="button"
                    className="btn-ghost small"
                    onClick={() => {
                      setEnroll(null)
                      setTotpCode('')
                      setTotpError(null)
                    }}
                    disabled={totpBusy}
                  >
                    {t('common.cancel')}
                  </button>
                </div>
                <p className="muted small">{t('comments.auth.totpLater')}</p>
              </div>
            )}
            {!session.totp_enabled && !enroll && (
              <>
                <p className="muted small">{t('comments.auth.totpOff')}</p>
                <button
                  type="button"
                  className="btn-secondary small"
                  onClick={() => void startTotp()}
                  disabled={totpBusy}
                >
                  {totpBusy ? t('common.loading') : t('comments.auth.totpStart')}
                </button>
                {totpError && (
                  <ErrorBox
                    error={totpError}
                    compact
                    message={t(commentErrorKey(totpError.kind))}
                  />
                )}
              </>
            )}
          </div>
        </div>
      ) : confirmEmail ? (
        <div className="comments-confirm">
          <p>{t('comments.auth.confirmText', { email: confirmEmail })}</p>
          <p className="muted small">{t('comments.auth.confirmHint')}</p>
          <button
            type="button"
            className="btn-secondary small"
            onClick={() => {
              setConfirmEmail(null)
              setTab('signin')
            }}
          >
            {t('comments.auth.backToSignIn')}
          </button>
        </div>
      ) : (
        <>
          <div className="comments-tabs" role="tablist" aria-label={t('comments.auth.title')}>
            <button
              type="button"
              role="tab"
              aria-selected={tab === 'signin'}
              className={tab === 'signin' ? 'chip on' : 'chip'}
              onClick={() => {
                setTab('signin')
                setError(null)
              }}
            >
              {t('comments.auth.signInTab')}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={tab === 'signup'}
              className={tab === 'signup' ? 'chip on' : 'chip'}
              onClick={() => {
                setTab('signup')
                setError(null)
              }}
            >
              {t('comments.auth.signUpTab')}
            </button>
          </div>
          <form
            className="comments-form"
            onSubmit={(e) => {
              e.preventDefault()
              void (tab === 'signin' ? doSignIn() : doSignUp())
            }}
          >
            {tab === 'signup' ? (
              <>
                <label className="comments-field">
                  <span>{t('comments.auth.username')}</span>
                  <input
                    className="search"
                    autoComplete="username"
                    value={username}
                    maxLength={24}
                    onChange={(e) => setUsername(e.target.value)}
                    disabled={busy}
                  />
                  <span className="muted small">{t('comments.auth.usernameHelp')}</span>
                </label>
                <label className="comments-field">
                  <span>{t('comments.auth.email')}</span>
                  <input
                    className="search"
                    type="email"
                    autoComplete="email"
                    value={email}
                    onChange={(e) => setEmail(e.target.value)}
                    disabled={busy}
                  />
                </label>
              </>
            ) : (
              <label className="comments-field">
                <span>{t('comments.auth.identifier')}</span>
                <input
                  className="search"
                  autoComplete="username"
                  value={identifier}
                  onChange={(e) => setIdentifier(e.target.value)}
                  disabled={busy}
                />
              </label>
            )}
            <label className="comments-field">
              <span>{t('comments.auth.password')}</span>
              <input
                className="search"
                type="password"
                autoComplete={tab === 'signup' ? 'new-password' : 'current-password'}
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                disabled={busy}
              />
              {tab === 'signup' && (
                <span className="muted small">{t('comments.auth.passwordHelp')}</span>
              )}
            </label>
            {error && (
              <ErrorBox error={error} compact message={t(commentErrorKey(error.kind))} />
            )}
            <div className="row">
              <button type="submit" className="btn-primary small" disabled={busy}>
                {busy
                  ? t('common.loading')
                  : tab === 'signin'
                    ? t('comments.auth.signInAction')
                    : t('comments.auth.signUpAction')}
              </button>
            </div>
          </form>
        </>
      )}
    </Dialog>
  )
}

function MfaDialog({
  onClose,
  onSession,
}: {
  onClose: () => void
  onSession: (session: SessionInfo) => void
}) {
  const { t } = useTranslation()
  const [factorId, setFactorId] = useState(storedFactorId)
  const [needsFactor] = useState(() => storedFactorId() === '')
  const [code, setCode] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<UiError | null>(null)

  const submit = async () => {
    setError(null)
    const fid = factorId.trim()
    const entered = code.trim()
    if (!fid) {
      setError({ kind: 'invalid', detail: 'Enter the authenticator ID from your account.' })
      return
    }
    if (!/^\d{6}$/.test(entered)) {
      setError({ kind: 'invalid', detail: 'Enter the 6-digit code from your authenticator app.' })
      return
    }
    setBusy(true)
    try {
      const info = await api.commentsTotpChallengeVerify(fid, entered)
      rememberFactorId(fid)
      onSession(info)
      onClose()
    } catch (e) {
      setError(toUiError(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog
      open
      title={t('comments.auth.mfaTitle')}
      onClose={onClose}
      actions={
        <>
          <button type="button" className="btn-secondary" onClick={onClose} disabled={busy}>
            {t('common.cancel')}
          </button>
          <button
            type="button"
            className="btn-primary"
            onClick={() => void submit()}
            disabled={busy}
          >
            {busy ? t('common.loading') : t('comments.auth.mfaVerify')}
          </button>
        </>
      }
    >
      <p>{t('comments.auth.mfaText')}</p>
      {needsFactor && (
        <label className="comments-field">
          <span>{t('comments.auth.mfaFactor')}</span>
          <input
            className="search"
            value={factorId}
            onChange={(e) => setFactorId(e.target.value)}
            disabled={busy}
          />
          <span className="muted small">{t('comments.auth.mfaFactorHelp')}</span>
        </label>
      )}
      <label className="comments-field">
        <span>{t('comments.auth.totpCode')}</span>
        <input
          className="search"
          inputMode="numeric"
          autoComplete="one-time-code"
          value={code}
          maxLength={10}
          onChange={(e) => setCode(e.target.value)}
          disabled={busy}
        />
      </label>
      {error && (
        <ErrorBox error={error} compact message={t(commentErrorKey(error.kind))} />
      )}
    </Dialog>
  )
}
