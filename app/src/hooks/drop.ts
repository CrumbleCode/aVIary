import { useEffect, useRef } from 'react'
import { getCurrentWebview } from '@tauri-apps/api/webview'

/** Calls `onFolder` with the first path (a folder or a file) dropped on the window while `active`. */
export function useFolderDrop(active: boolean, onFolder: (path: string) => void) {
  const cb = useRef(onFolder)
  useEffect(() => {
    cb.current = onFolder
  }, [onFolder])
  useEffect(() => {
    if (!active) return
    let unlisten: (() => void) | undefined
    let cancelled = false
    void getCurrentWebview()
      .onDragDropEvent((e) => {
        if (e.payload.type === 'drop' && e.payload.paths.length > 0) cb.current(e.payload.paths[0])
      })
      .then((f) => {
        if (cancelled) f()
        else unlisten = f
      })
      .catch(() => undefined)
    return () => {
      cancelled = true
      unlisten?.()
    }
  }, [active])
}
