import { useState } from 'react'
import { AlertTriangle, Camera, Car, Check, Gamepad2, LayoutList, type LucideIcon, Music, PackageOpen, Puzzle, Shirt, Swords, Users, Wrench } from 'lucide-react'
import type { ModEntry } from '../api'
import mark from '../assets/brand/mark.png'

export function Loading({ label }: { label: string }) {
  return (
    <div className="bird-loading" role="status" aria-live="polite">
      <div className="spinner" aria-hidden="true" />
      <span>{label}</span>
    </div>
  )
}

export function EmptyIcon() {
  return (
    <div className="state-icon muted" aria-hidden="true">
      <PackageOpen size={28} />
    </div>
  )
}

export function SuccessIcon() {
  return (
    <div className="state-icon ok" aria-hidden="true">
      <Check size={30} strokeWidth={2.5} />
    </div>
  )
}

export function ConflictIcon() {
  return (
    <div className="state-icon warn" aria-hidden="true">
      <Swords size={28} />
    </div>
  )
}

export function ErrorIcon() {
  return (
    <div className="state-icon bad" aria-hidden="true">
      <AlertTriangle size={28} />
    </div>
  )
}

/** The square mark: the logo's "a" with the bird. */
export function BrandMark({ size = 22 }: { size?: number }) {
  return <img src={mark} alt="" aria-hidden="true" className="brand-mark" style={{ height: size }} />
}

/** Second glow colours for generated artwork; the first is always the accent. */
const GLOWS = ['#5cb8ff', '#9b7bff', '#ffb547', '#3ddc97', '#2ee6d6']

function hash(s: string): number {
  let h = 0
  for (const c of s) h = (h * 31 + c.charCodeAt(0)) | 0
  return Math.abs(h)
}

const CATEGORY_ICONS: Record<string, LucideIcon> = {
  gameplay: Gamepad2,
  vehicles: Car,
  music: Music,
  camera: Camera,
  coop: Users,
  menus: LayoutList,
  tools: Wrench,
  characters: Shirt,
}

/** The picture of the account behind a GitHub or GTA Hub home page. */
function ownerAvatar(homepage: string): string | null {
  const m = homepage.match(/^https?:\/\/(?:www\.)?(github\.com|git\.gtahub\.st)\/([^/?#]+)/i)
  if (!m) return null
  const owner = encodeURIComponent(m[2])
  return m[1].toLowerCase() === 'github.com' ? `https://avatars.githubusercontent.com/${owner}?s=200` : `https://git.gtahub.st/${owner}.png`
}

type CoverEntry = Pick<ModEntry, 'name' | 'homepage' | 'category' | 'kind' | 'images'>

/**
 * A mod's picture: its first screenshot that loads. Links that are dead (a repo taken down or moved) are
 * skipped; with none left it shows a cover made from the author's picture and the mod's category.
 */
export function ModImage({ entry, className = '', lazy = false }: { entry: CoverEntry; className?: string; lazy?: boolean }) {
  // How many links failed, for this list of screenshots (a new list starts again at the first).
  const list = entry.images.join('\n')
  const [fail, setFail] = useState({ list, n: 0 })
  const failed = fail.list === list ? fail.n : 0
  const src = entry.images[failed]
  if (!src) return <ModArt entry={entry} className={className} />
  return <img key={src} src={src} alt="" loading={lazy ? 'lazy' : undefined} className={className} onError={() => setFail({ list, n: failed + 1 })} />
}

/** Artwork for a mod without a screenshot that loads: the author's picture, blurred behind itself, with the category. */
export function ModArt({ entry, className = '' }: { entry: CoverEntry; className?: string }) {
  const avatar = ownerAvatar(entry.homepage)
  const [badAvatar, setBadAvatar] = useState<string | null>(null)
  const Icon = entry.kind === 'framework' ? Puzzle : (CATEGORY_ICONS[entry.category[0]] ?? Puzzle)
  const h = hash(entry.name)
  const second = GLOWS[h % GLOWS.length]
  const x = 20 + (h % 50)
  const face = avatar && avatar !== badAvatar
  return (
    <div className={`art ${face ? 'has-face' : ''} ${className}`} aria-hidden="true">
      {face ? (
        <img className="art-backdrop" src={avatar} alt="" onError={() => setBadAvatar(avatar)} />
      ) : (
        <>
          <div className="art-glow" style={{ background: 'var(--accent)', left: `${x - 30}%`, top: '-20%' }} />
          <div className="art-glow" style={{ background: second, right: `${x - 40}%`, bottom: '-35%', opacity: 0.4 }} />
        </>
      )}
      <div className="art-shade" />
      <div className="art-grid" />
      <div className="art-emblem">
        {face ? <img className="art-face" src={avatar} alt="" /> : <span className="art-icon-tile"><Icon size={30} strokeWidth={1.75} /></span>}
        {face && (
          <span className="art-badge">
            <Icon size={14} strokeWidth={2} />
          </span>
        )}
      </div>
    </div>
  )
}
