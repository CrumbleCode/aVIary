import { LoaderCircle } from 'lucide-react'

/** A large on/off switch with a proper label for screen readers. */
export function Toggle({
  checked,
  onChange,
  label,
  disabled,
  busy,
}: {
  checked: boolean
  onChange: (next: boolean) => void
  label: string
  disabled?: boolean
  /** A change is in flight: shown busy and not clickable until it settles. */
  busy?: boolean
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      aria-busy={busy || undefined}
      className={checked ? 'toggle on' : 'toggle'}
      disabled={disabled || busy}
      onClick={() => onChange(!checked)}
    >
      <span className="toggle-knob">{busy && <LoaderCircle size={12} strokeWidth={3} className="spin" aria-hidden="true" />}</span>
    </button>
  )
}
