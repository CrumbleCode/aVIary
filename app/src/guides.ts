import type { CatalogMod, Installed, Text } from './api'

export interface ModGuide {
  key: string
  name: string
  version: string
  enabled: boolean
  /** Localized usage text; empty when the installed mod supplied none. */
  text: string
  /** Keys the mod listens to, from the mod list. */
  hotkeys: string[]
}

/** Same lookup as api.tr, kept here so this module runs without Tauri (Node tests). */
export function guideText(howToUse: Text | undefined, lang: string): string {
  if (!howToUse) return ''
  const picked = howToUse[lang] ?? howToUse.en ?? Object.values(howToUse)[0] ?? ''
  return picked.trim()
}

/**
 * How to use every installed mod: the ones that are on first, then by name.
 * Files placed by hand have no explanation and are left out.
 */
export function buildGuides(
  installed: Pick<Installed, 'state'>,
  lang: string,
  catalog: Pick<CatalogMod, 'key' | 'entry'>[] = [],
): ModGuide[] {
  const hotkeys = new Map(catalog.map((m) => [m.key, m.entry.claims.hotkeys]))
  return Object.values(installed.state.mods)
    .map((mod) => ({
      key: mod.key,
      name: mod.name,
      version: mod.version,
      enabled: mod.enabled,
      text: guideText(mod.how_to_use, lang),
      hotkeys: hotkeys.get(mod.key) ?? [],
    }))
    .sort(
      (a, b) =>
        Number(b.enabled) - Number(a.enabled) ||
        a.name.toLocaleLowerCase().localeCompare(b.name.toLocaleLowerCase()) ||
        a.key.localeCompare(b.key),
    )
}
