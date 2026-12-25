import type { Installed, Text } from './api'

export interface ModGuide {
  key: string
  name: string
  version: string
  enabled: boolean
  /** Localized usage text; empty when the installed mod supplied none. */
  text: string
}

/** Same lookup as api.tr, kept here so this module runs without Tauri (Node tests). */
export function guideText(howToUse: Text | undefined, lang: string): string {
  if (!howToUse) return ''
  const picked = howToUse[lang] ?? howToUse.en ?? Object.values(howToUse)[0] ?? ''
  return picked.trim()
}

/**
 * Usage explanation for every installed mod (enabled or not), sorted by name.
 * Only managed mods are read; manually placed foreign files carry no guidance.
 */
export function buildGuides(installed: Pick<Installed, 'state'>, lang: string): ModGuide[] {
  return Object.values(installed.state.mods)
    .map((mod) => ({
      key: mod.key,
      name: mod.name,
      version: mod.version,
      enabled: mod.enabled,
      text: guideText(mod.how_to_use, lang),
    }))
    .sort((a, b) => {
      const an = a.name.toLocaleLowerCase()
      const bn = b.name.toLocaleLowerCase()
      if (an < bn) return -1
      if (an > bn) return 1
      return a.key < b.key ? -1 : a.key > b.key ? 1 : 0
    })
}
