import { createContext, useContext } from 'react'
import type { CatalogMod, ForeignFile } from '../api'

export interface FlowApi {
  /** `agreed`: the player was just told that nobody checked this mod. */
  install: (mod: CatalogMod, version?: string, agreed?: boolean) => void
  setEnabled: (key: string, name: string, enabled: boolean) => void
  update: (key: string, name: string, version?: string) => void
  restorePrevious: (key: string, name: string) => void
  remove: (key: string, name: string) => void
  /** `say` replaces the waiting text while the action runs ("Updating X (2 of 5)"). */
  run: (label: string, action: (say: (label: string) => void) => Promise<unknown>, done?: string) => void
  /** The game's own copy of a helper (Bogdy's ViceHook.dll) is off for a mod's copy: say why, offer to switch that mod off. */
  ownOffFor: (file: string, hostKey: string, hostName: string) => void
  /** Ask, then put a mod placed by hand in the recycle bin. */
  removeForeign: (f: ForeignFile) => void
}

export const FlowCtx = createContext<FlowApi | null>(null)

export function useFlow(): FlowApi {
  const f = useContext(FlowCtx)
  if (!f) throw new Error('useFlow outside FlowProvider')
  return f
}

/** Key under which a hand-placed file is tracked while its toggle is in flight. */
export function foreignToggleKey(path: string): string {
  return `file:${path}`
}

export interface FlowToggles {
  /** Mod keys (and `file:<path>` for hand-placed files) with a toggle in flight. */
  pending: ReadonlySet<string>
  setForeignEnabled: (path: string, enabled: boolean) => void
}

export const ToggleCtx = createContext<FlowToggles | null>(null)

export function useToggles(): FlowToggles {
  const v = useContext(ToggleCtx)
  if (!v) throw new Error('useToggles outside FlowProvider')
  return v
}
