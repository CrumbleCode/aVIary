import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { listen } from '@tauri-apps/api/event'
import { api, toUiError, tr, type CatalogMod, type ForeignFile, type Installed, type InstallPlan, type Report, type UiError } from '../api'
import { Dialog } from '../components/Dialog'
import { bytes } from '../bytes'
import { ownInstallersFor } from '../ownInstaller'
import { ErrorBox } from '../components/ErrorBox'
import { ConflictIcon, Loading, SuccessIcon } from '../components/Visuals'
import { keys, useBoot, useInstalled, useRefresh } from '../hooks/data'

type Step =
  | { kind: 'idle' }
  | { kind: 'confirm'; title: string; text: string[]; yes: string; then: () => void; illustration?: 'conflict' }
  | { kind: 'choose'; a: { key: string; name: string }; b: { key: string; name: string }; pick: (key: string) => void }
  /** A question with its own buttons; the last one is the main one. */
  | { kind: 'ask'; title: string; text: string; buttons: { label: string; then: () => void }[] }
  | { kind: 'busy'; label: string }
  | { kind: 'success'; title: string; notes: string[]; howTo: { name: string; text: string }[] }
  | { kind: 'error'; error: UiError; retry?: () => void }

import { FlowCtx, ToggleCtx, foreignToggleKey } from './context'
import {
  dependentsOf,
  optimisticForeign,
  optimisticToggle,
  rollbackToggle,
  toggleKeys,
  type ToggleInstalled,
} from './toggles'

export function FlowProvider({ children }: { children: ReactNode }) {
  const { t, i18n } = useTranslation()
  const [step, setStep] = useState<Step>({ kind: 'idle' })
  const [progress, setProgress] = useState<number | null>(null)
  const [pending, setPending] = useState<ReadonlySet<string>>(() => new Set())
  const pendingRef = useRef<Set<string>>(new Set())
  const qc = useQueryClient()
  const boot = useBoot()
  const installed = useInstalled(!!boot.data?.active)
  const refresh = useRefresh()
  const lang = i18n.language

  const markPending = useCallback((add: string[]) => {
    for (const k of add) pendingRef.current.add(k)
    setPending(new Set(pendingRef.current))
  }, [])

  const clearPending = useCallback((done: string[]) => {
    let changed = false
    for (const k of done) changed = pendingRef.current.delete(k) || changed
    if (changed) setPending(new Set(pendingRef.current))
  }, [])

  useEffect(() => {
    const un = listen<[number, number | null]>('download-progress', (e) => {
      const [done, total] = e.payload
      setProgress(total ? Math.round((done / total) * 100) : null)
    })
    return () => {
      void un.then((f) => f())
    }
  }, [])

  const close = useCallback(() => setStep({ kind: 'idle' }), [])

  const fail = useCallback((e: unknown, retry?: () => void) => {
    setStep({ kind: 'error', error: toUiError(e), retry })
  }, [])

  /** What moved onto a mod's copy of a helper, or back, said once. */
  const movedNotes = useCallback(
    (r: Report | null) => [
      ...Object.entries(r?.moved_on ?? {}).map(([host, mods]) => t('dialogs.movedOn', { host, mods: mods.join(', ') })),
      ...(r?.moved_back?.length ? [t('dialogs.movedBack', { mods: r.moved_back.join(', ') })] : []),
      ...(r?.foreign_off?.length ? [t('dialogs.ownOff', { files: r.foreign_off.join(', ') })] : []),
      ...(r?.foreign_on?.length ? [t('dialogs.ownOn', { files: r.foreign_on.join(', ') })] : []),
    ],
    [t],
  )

  const succeed = useCallback(
    (title: string, report: Report | null, extraNotes: string[] = [], names: Record<string, string> = {}) => {
      const notes = [...extraNotes, ...movedNotes(report)]
      for (const [name, old] of Object.entries(report?.replaced ?? {})) notes.push(t('dialogs.replaced', { name, names: old.join(', ') }))
      if (report?.extensions?.length) notes.push(t('dialogs.extensionsIn', { names: report.extensions.join(', ') }))
      if (report?.extensions_failed?.length) notes.push(t('dialogs.extensionsFailed', { names: report.extensions_failed.join(', ') }))
      if (report?.changed_files.length) notes.push(t('dialogs.changedFiles'))
      const howTo = report
        ? Object.entries(report.how_to_use)
            .map(([key, h]) => ({ name: names[key] ?? key, text: tr(h, lang) }))
            .filter((h) => h.text)
        : []
      setStep({ kind: 'success', title, notes, howTo })
    },
    [t, lang, movedNotes],
  )

  /**
   * Waits for the refetch of the installed list that `refresh` started. With `cancelRefetch` off
   * it joins the request already in flight instead of starting a second one. Always settles: a
   * failed or stuck request must not keep a toggle busy or lock it.
   */
  const awaitInstalled = useCallback(async () => {
    let timer: ReturnType<typeof setTimeout> | undefined
    try {
      await Promise.race([
        qc.invalidateQueries({ queryKey: keys.installed }, { cancelRefetch: false }).catch(() => undefined),
        new Promise<void>((resolve) => {
          timer = setTimeout(resolve, 15_000)
        }),
      ])
    } finally {
      if (timer !== undefined) clearTimeout(timer)
    }
  }, [qc])

  /** Runs one backend action with a waiting dialog; errors get a "Try again". */
  const exec = useCallback(
    async <T,>(label: string, action: () => Promise<T>, retry: () => void): Promise<T | undefined> => {
      setProgress(null)
      setStep({ kind: 'busy', label })
      try {
        const r = await action()
        refresh({ catalog: false })
        return r
      } catch (e) {
        refresh()
        fail(e, retry)
        return undefined
      }
    },
    [fail, refresh],
  )

  // Once per install and start: versions whose list entry changed since they were placed go in again
  // (VISE 0.9.0 got its own ViceHook). Said afterwards; a failure (the game is open) waits for next time.
  const refreshedFor = useRef<string | null>(null)
  const active = boot.data?.active ?? null
  useEffect(() => {
    if (!active || !installed.data || refreshedFor.current === active) return
    refreshedFor.current = active
    void api
      .refreshInstalled()
      .then((r) => {
        if (!r.refreshed?.length && !r.foreign_off?.length) {
          // Nothing to tell, but a note about a changed file may be gone now.
          if (r.done.some((d) => d.startsWith('self_updates:'))) refresh({ catalog: false })
          return
        }
        refresh({ catalog: false })
        succeed(
          t('dialogs.refreshedTitle'),
          r,
          r.refreshed?.length ? [t('dialogs.refreshedText', { mods: r.refreshed.join(', ') })] : [],
        )
      })
      .catch((e) => console.warn('refresh_installed', e))
  }, [active, installed.data, refresh, succeed, t])

  // The "before your first mod" notice is gone (owner's decision); kept as a pass-through.
  const withSafety = useCallback((then: () => void) => then(), [])

  const install = useCallback(
    (mod: CatalogMod, version?: string, agreed = false) => {
      const name = mod.entry.name
      const go = () => withSafety(() => void plan())
      const plan = async () => {
        setProgress(null)
        setStep({ kind: 'busy', label: t('common.loading') })
        let p: InstallPlan
        try {
          p = await api.planInstall(mod.key, version)
        } catch (e) {
          return fail(e, go)
        }
        if (p.blocked) {
          return fail({ kind: 'invalid', detail: p.blocked })
        }
        const notes: string[] = []
        for (const w of p.warnings) {
          if (w.kind === 'broken') notes.push(t('dialogs.brokenText', { mod: w.name, build: w.build }))
          if (w.kind === 'likely') notes.push(t('dialogs.likelyText', { mod: w.name, via: w.via }))
          if (w.kind === 'foreign_file') notes.push(t('dialogs.foreignText'))
        }
        // ViceHook mods moving onto VISE and ViceHook going off: said before, as a question.
        const hostLines = p.warnings.flatMap((w) =>
          w.kind === 'host' && (w.off || w.loose.length || w.own?.length)
            ? [
                ...(w.mods.length ? [t('dialogs.hostText', { host: w.host, helper: w.helper, mods: w.mods.join(', ') })] : []),
                ...(w.off ? [t('dialogs.hostOff', { host: w.host, helper: w.off })] : []),
                ...(w.own?.length ? [t('dialogs.hostOwn', { host: w.host, files: w.own.join(', ') })] : []),
                ...(w.loose.length ? [t('dialogs.hostLoose', { host: w.host, helper: w.helper, files: w.loose.join(', ') })] : []),
              ]
            : [],
        )
        const toDo = p.steps.filter((s) => s.action !== 'nothing')
        const apply = async (disableFirst: string[]) => {
          const r = await exec(t('dialogs.installing', { mod: name }), () => api.apply(p.steps, disableFirst), go)
          // Mods that only their own installer can put in place: start it and wait until it closes.
          const runOwn = async (keys: string[]): Promise<void> => {
            const [k, ...rest] = keys
            if (k === undefined) {
              if (r) succeed(t('dialogs.successTitle'), r, notes, Object.fromEntries(p.steps.map((s) => [s.key, s.name])))
              return
            }
            const n = p.steps.find((s) => s.key === k)?.name ?? k
            const again = () => void runOwn(keys)
            const placed = await exec(t('dialogs.runInstaller', { mod: n }), () => api.runInstaller(k, false), again)
            if (placed === undefined) return
            if (placed !== false) return runOwn(rest)
            // Closed halfway, or put in another program than the one chosen in aVIary.
            const forget = async () => {
              if (await exec(t('common.loading'), () => api.uninstall(k, false), () => void forget())) close()
            }
            setStep({
              kind: 'ask',
              title: t('dialogs.notPlacedTitle', { mod: n }),
              text: t('dialogs.notPlacedText', { mod: n }),
              buttons: [
                { label: t('dialogs.offList'), then: () => void forget() },
                { label: t('dialogs.keepInList'), then: close },
                { label: t('dialogs.openAgain'), then: again },
              ],
            })
          }
          await runOwn(r?.run_installers ?? [])
        }
        // Each question is asked in turn: conflict, then not-checked, then helper programs.
        const askDeps = (disableFirst: string[]) => {
          const deps = toDo.filter((s) => s.dependency)
          if (deps.length === 0 && hostLines.length === 0) return void apply(disableFirst)
          const hostWarn = p.warnings.find((w) => w.kind === 'host')
          setStep({
            kind: 'confirm',
            title: deps.length
              ? t('dialogs.depTitle')
              : hostWarn && hostWarn.mods.length === 0
                ? t('dialogs.hostTitleOwn', { host: hostWarn.host, helper: hostWarn.helper })
                : t('dialogs.hostTitle'),
            text: [
              ...(deps.length ? [t('dialogs.depText', { mod: name, helpers: deps.map((d) => d.name).join(', ') })] : []),
              ...hostLines,
            ],
            yes: deps.length ? t('dialogs.depYes') : t('dialogs.hostYes'),
            then: () => void apply(disableFirst),
          })
        }
        // A large download (models, textures): its size and disk space first; no room, no start.
        const askLarge = (disableFirst: string[]) => {
          const big = p.warnings.find((w) => w.kind === 'large_download')
          if (!big || big.kind !== 'large_download') return askUnverified(disableFirst)
          const size = bytes(big.bytes, lang)
          const need = bytes(big.need, lang)
          // The size counts the mods it needs too; say so when there are any.
          const withNeeded = p.steps.some((s) => s.dependency && (s.action === 'install' || s.action === 'update'))
          const mod = withNeeded ? t('dialogs.largeWithNeeded', { mod: name }) : name
          if (!big.enough_space) {
            return setStep({
              kind: 'confirm',
              title: t('dialogs.largeNoSpaceTitle'),
              text: [t('dialogs.largeNoSpace', { mod, size, need, free: bytes(big.free ?? 0, lang) })],
              yes: t('common.tryAgain'),
              then: go,
            })
          }
          setStep({
            kind: 'confirm',
            title: t('dialogs.largeTitle'),
            text: [
              t('dialogs.largeText', { mod, size }),
              t('dialogs.largeSpace', {
                need,
                free: big.free === null ? '?' : bytes(big.free, lang),
              }),
            ],
            yes: t('dialogs.largeYes', { size }),
            then: () => askUnverified(disableFirst),
          })
        }
        const askUnverified = (disableFirst: string[]) => {
          const unv = p.warnings.flatMap((w) => (w.kind === 'unverified' && !(agreed && w.key === mod.key) ? [w] : []))
          if (unv.length === 0) return askDeps(disableFirst)
          setStep({
            kind: 'confirm',
            title: t('dialogs.unverifiedTitle'),
            text: unv.map((w) =>
              w.key.startsWith('local/') ? t('dialogs.unverifiedFile', { mod: w.name }) : t('dialogs.unverifiedText', { mod: w.name, source: w.source }),
            ),
            yes: t('dialogs.unverifiedYes'),
            then: () => askDeps(disableFirst),
          })
        }
        const c = p.conflicts[0]
        if (c) {
          setStep({
            kind: 'choose',
            a: { key: c.new_key, name: c.new_name },
            b: { key: c.other_key, name: c.other_name },
            pick: (key) => {
              if (key === c.other_key) return close()
              askLarge(p.conflicts.map((x) => x.other_key))
            },
          })
          return
        }
        if (toDo.length === 0) return close()
        askLarge([])
      }
      go()
    },
    [t, lang, withSafety, fail, exec, succeed, close],
  )

  // The same rule as the backend: mods that need it, and mods that run on its copy of a helper and
  // have nothing else to run on. Those with the helper itself installed go back to it, so they stay.
  const dependents = useCallback(
    (key: string, enabledOnly: boolean) => dependentsOf(installed.data?.state.mods ?? {}, key, enabledOnly),
    [installed.data],
  )

  const setEnabled = useCallback(
    (key0: string, name0: string, enabled0: boolean) => {
      // Named, so that "Switch VISE off" in ViceHook's question can ask again for VISE.
      const ask = (key: string, name: string, enabled: boolean): void => {
        // A switch already in flight for this mod: do not send the backend a second one.
        if (pendingRef.current.has(key)) return
        const go = (cascade: boolean) => {
          void (async () => {
            // Drop any installed fetch still in flight (a mount or another action's refresh): its
            // answer is from before this toggle and would otherwise land on top of the optimistic
            // write and flip the switch back for a moment.
            try {
              await qc.cancelQueries({ queryKey: keys.installed })
            } catch {
              // Nothing to do: the optimistic write and the reconcile refetch below still run.
            }
            const snapshot: ToggleInstalled | undefined = qc.getQueryData<Installed>(keys.installed)
            const optimistic = snapshot ? optimisticToggle(snapshot, key, enabled, cascade) : null
            const pendingKeys = [
              ...new Set([key, ...(optimistic ? toggleKeys(optimistic.change) : [])]),
            ]
            // Any key this cascade would touch is already in flight: leave it to that action.
            if (pendingKeys.some((k) => pendingRef.current.has(k))) return
            markPending(pendingKeys)
            if (optimistic) qc.setQueryData(keys.installed, optimistic.next)
            let r: Report | undefined
            let retried = false
            try {
              r = await exec(
                t('common.loading'),
                () =>
                  api.setEnabled(key, enabled, cascade).catch((e) => {
                    // Put the toggle back before exec's refresh asks the backend for the real state.
                    if (optimistic) {
                      qc.setQueryData<Installed>(keys.installed, (cur) => (cur ? rollbackToggle(cur, optimistic.change) : cur))
                    }
                    throw e
                  }),
                () => {
                  // Retry is offered while this attempt is still waiting on the refetch; free this
                  // attempt's keys (and only these) so the guard lets the new attempt through.
                  retried = true
                  clearPending(pendingKeys)
                  go(cascade)
                },
              )
              // Keep the switch busy until the refreshed installed list has landed, so a late
              // pre-toggle answer can never show through.
              await awaitInstalled()
            } finally {
              if (!retried) clearPending(pendingKeys)
            }
            if (r && movedNotes(r).length) succeed(t('common.done'), r)
            else if (r) close()
          })()
        }
        const mods = installed.data?.state.mods ?? {}
        const me = mods[key]
        const deps = enabled ? [] : dependents(key, true)
        // A helper switched off for another mod's copy of it: say why, and offer to switch that one off.
        const host = enabled && me?.off_for ? mods[me.off_for] : undefined
        // A mod with its own copy of a helper: the mods on that helper move onto it, and it goes off.
        const provided = enabled ? (me?.provides ?? []).map((p) => p.key) : []
        const moving = Object.values(mods).filter(
          (m) => m.enabled && !m.host && m.kind !== 'framework' && m.requires.some((r) => provided.includes(r)),
        )
        const real = provided.map((k) => mods[k]).filter((m) => m?.enabled)
        // The game's own copy of that helper (VIctory Bogdy's ViceHook.dll) goes off too, and the files
        // placed by hand that it loaded stop loading.
        const helperFiles = enabled ? (me?.provides ?? []).flatMap((p) => p.files ?? []).map((f) => f.toLowerCase()) : []
        const foreign = installed.data?.foreign ?? []
        const own = foreign.filter((f) => f.enabled && helperFiles.includes(f.path.toLowerCase()))
        const loose =
          real.length || own.length
            ? foreign.filter((f) => f.enabled && /^\{mods\}\/[^/]+\.asi$/i.test(f.path)).map((f) => f.name)
            : []
        if (host) {
          setStep({
            kind: 'confirm',
            title: t('dialogs.offForTitle', { mod: name, host: host.name }),
            text: [t('dialogs.offForText', { mod: name, host: host.name })],
            yes: t('dialogs.offForYes', { host: host.name }),
            then: () => ask(host.key, host.name, false),
          })
        } else if (moving.length || real.length || own.length) {
          const helperName = real[0]?.name ?? 'ViceHook'
          setStep({
            kind: 'confirm',
            title: moving.length ? t('dialogs.hostTitle') : t('dialogs.hostTitleOwn', { host: name, helper: helperName }),
            text: [
              ...(moving.length
                ? [t('dialogs.hostText', { host: name, helper: helperName, mods: moving.map((m) => m.name).join(', ') })]
                : []),
              ...real.map((r) => t('dialogs.hostOff', { host: name, helper: r.name })),
              ...(own.length ? [t('dialogs.hostOwn', { host: name, files: own.map((f) => f.name).join(', ') })] : []),
              ...(loose.length ? [t('dialogs.hostLoose', { host: name, helper: helperName, files: loose.join(', ') })] : []),
            ],
            yes: t('dialogs.hostYes'),
            then: () => withSafety(() => go(false)),
          })
        } else if (deps.length) {
          setStep({
            kind: 'confirm',
            title: t('dialogs.dependentsTitle'),
            text: [t('dialogs.dependentsOff', { names: deps.map((d) => d.name).join(', ') })],
            yes: t('dialogs.switchAllOff'),
            then: () => go(true),
          })
        } else if (enabled) {
          withSafety(() => go(false))
        } else {
          go(false)
        }
      }
      ask(key0, name0, enabled0)
    },
    [exec, t, close, dependents, withSafety, movedNotes, succeed, installed.data, qc, markPending, clearPending, awaitInstalled],
  )

  const setForeignEnabled = useCallback(
    function setForeign(path: string, enabled: boolean) {
      const pendingKey = foreignToggleKey(path)
      if (pendingRef.current.has(pendingKey)) return
      void (async () => {
        try {
          await qc.cancelQueries({ queryKey: keys.installed })
        } catch {
          // Nothing to do: the optimistic write and the reconcile refetch below still run.
        }
        if (pendingRef.current.has(pendingKey)) return
        const snapshot: ToggleInstalled | undefined = qc.getQueryData<Installed>(keys.installed)
        const optimistic = snapshot ? optimisticForeign(snapshot, path, enabled) : null
        markPending([pendingKey])
        if (optimistic) qc.setQueryData(keys.installed, optimistic.next)
        let retried = false
        void api
          .setForeignEnabled(path, enabled)
          .then(async () => {
            refresh()
            await awaitInstalled()
          })
          .catch(async (e) => {
            if (optimistic) {
              qc.setQueryData<Installed>(keys.installed, (cur) => (cur ? rollbackToggle(cur, optimistic.change) : cur))
            }
            refresh()
            fail(e, () => {
              // Retry is offered while this attempt is still waiting on the refetch; free this
              // attempt's key (and only this key) so the guard lets the new attempt through.
              retried = true
              clearPending([pendingKey])
              setForeign(path, enabled)
            })
            // Keep the switch busy until the refreshed list that shows the real state lands.
            await awaitInstalled()
          })
          .finally(() => {
            if (!retried) clearPending([pendingKey])
          })
      })()
    },
    [qc, refresh, fail, markPending, clearPending, awaitInstalled],
  )

  const update = useCallback(
    (key: string, name: string, version?: string, restored = false) => {
      const go = () => {
        void (async () => {
          // A mod that is off stays off: no "press F4", but why it is off (ViceHook while VISE is on).
          const mods = installed.data?.state.mods ?? {}
          const before = mods[key]
          const r = await exec(t('dialogs.installing', { mod: name }), () => api.updateMod(key, version), go)
          if (!r) return
          const title = restored ? t('dialogs.restored', { mod: name, version }) : t('dialogs.updated', { mod: name })
          if (before && !before.enabled) {
            const host = before.off_for ? mods[before.off_for]?.name : undefined
            const why = host ? t('dialogs.updatedOffFor', { mod: name, host }) : t('dialogs.updatedOff', { mod: name })
            succeed(title, { ...r, how_to_use: {} }, [why])
          } else succeed(title, r, [], { [key]: name })
        })()
      }
      go()
    },
    [exec, t, succeed, installed.data],
  )

  const restorePrevious = useCallback(
    (key: string, name: string) => {
      void (async () => {
        try {
          const v = await api.previousVersion(key)
          if (v) update(key, name, v, true)
          else fail({ kind: 'not_found', detail: 'no earlier version' })
        } catch (e) {
          fail(e)
        }
      })()
    },
    [update, fail],
  )

  const remove = useCallback(
    (key: string, name: string) => {
      const own = installed.data?.state.mods[key]?.installer
      const viaInstaller = ownInstallersFor(key, installed.data?.state.mods ?? {})
      // Mods with their own installer go first, one by one. aVIary forgets each once it is really out:
      // that window can also be closed halfway. One that stays keeps the mod it needs as well.
      const takeOut = async (left: typeof viaInstaller, cascade: boolean): Promise<void> => {
        const [m, ...rest] = left
        if (!m) return own ? close() : go(cascade)
        const again = () => void takeOut(left, cascade)
        const placed = await exec(t('dialogs.runUninstaller', { mod: m.name }), () => api.runInstaller(m.key, true), again)
        if (placed === undefined) return
        const forget = async (): Promise<void> => {
          if (await exec(t('common.loading'), () => api.uninstall(m.key, true), () => void forget())) return takeOut(rest, cascade)
        }
        if (placed === false) return forget()
        const keep = { label: t('dialogs.keepInList'), then: close }
        setStep(
          placed
            ? {
                kind: 'ask',
                title: t('dialogs.stillThereTitle', { mod: m.name }),
                text: t('dialogs.stillThereText', { mod: m.name }),
                buttons: [{ label: t('dialogs.offList'), then: () => void forget() }, keep, { label: t('dialogs.openAgain'), then: again }],
              }
            : {
                kind: 'ask',
                title: t('dialogs.isOutTitle', { mod: m.name }),
                text: t('dialogs.isOutText', { mod: m.name }),
                buttons: [keep, { label: t('dialogs.isOutYes'), then: () => void forget() }],
              },
        )
      }
      const go = (cascade: boolean) => {
        void (async () => {
          const r = await exec(t('common.loading'), () => api.uninstall(key, cascade), () => go(cascade))
          if (r) {
            if (r.changed_files.length || movedNotes(r).length) succeed(t('common.done'), r)
            else close()
          }
        })()
      }
      const deps = dependents(key, false)
      setStep({
        kind: 'confirm',
        title: t('dialogs.removeTitle', { mod: name }),
        text: [
          ...(own
            ? [t('dialogs.removeOwnInstaller', { mod: name }), ...(tr(own.uninstall_help, i18n.language) ? [tr(own.uninstall_help, i18n.language)] : [])]
            : [t('dialogs.removeText')]),
          ...viaInstaller
            .filter((m) => m.key !== key)
            .flatMap((m) => [t('dialogs.removeOwnInstaller', { mod: m.name }), tr(m.installer?.uninstall_help, i18n.language)])
            .filter(Boolean),
          ...(deps.length ? [t('dialogs.dependentsRemove', { names: deps.map((d) => d.name).join(', ') })] : []),
        ],
        yes: deps.length ? t('dialogs.removeAll') : t('common.remove'),
        then: () => void takeOut(viaInstaller, deps.length > 0),
      })
    },
    [exec, t, succeed, close, dependents, installed.data, i18n.language, movedNotes],
  )

  const run = useCallback(
    (label: string, action: (say: (label: string) => void) => Promise<unknown>, done?: string) => {
      const go = () => {
        void (async () => {
          setStep({ kind: 'busy', label })
          const say = (next: string) => setStep((s) => (s.kind === 'busy' ? { kind: 'busy', label: next } : s))
          try {
            await action(say)
            refresh({ boot: true })
            if (done) setStep({ kind: 'success', title: done, notes: [], howTo: [] })
            else close()
          } catch (e) {
            refresh()
            fail(e, go)
          }
        })()
      }
      go()
    },
    [refresh, close, fail],
  )

  const ownOffFor = useCallback(
    (file: string, hostKey: string, hostName: string) =>
      setStep({
        kind: 'confirm',
        title: t('dialogs.ownOffForTitle', { file, host: hostName }),
        text: [t('dialogs.ownOffForText', { file, host: hostName })],
        yes: t('dialogs.offForYes', { host: hostName }),
        then: () => setEnabled(hostKey, hostName, false),
      }),
    [t, setEnabled],
  )

  const removeForeign = useCallback(
    (f: ForeignFile) =>
      setStep({
        kind: 'confirm',
        title: t('dialogs.removeOwnTitle', { file: f.name }),
        text: [t('dialogs.removeOwnText'), ...(f.beside?.length ? [t('dialogs.removeOwnBeside', { files: f.beside.join(', ') })] : [])],
        yes: t('mod.remove'),
        then: () => run(t('common.loading'), () => api.removeForeign(f.path), t('common.done')),
      }),
    [t, run],
  )

  const value = useMemo(
    () => ({ install, setEnabled, update, restorePrevious, remove, run, ownOffFor, removeForeign }),
    [install, setEnabled, update, restorePrevious, remove, run, ownOffFor, removeForeign],
  )

  const toggles = useMemo(() => ({ pending, setForeignEnabled }), [pending, setForeignEnabled])

  return (
    <FlowCtx.Provider value={value}>
      <ToggleCtx.Provider value={toggles}>
        {children}
        <FlowDialogs step={step} progress={progress} close={close} />
      </ToggleCtx.Provider>
    </FlowCtx.Provider>
  )
}

function FlowDialogs({ step, progress, close }: { step: Step; progress: number | null; close: () => void }) {
  const { t } = useTranslation()
  switch (step.kind) {
    case 'idle':
      return null
    case 'confirm':
      return (
        <Dialog
          open
          title={step.title}
          onClose={close}
          illustration={step.illustration === 'conflict' ? <ConflictIcon /> : undefined}
          actions={
            <>
              <button type="button" className="btn-secondary" onClick={close}>
                {t('common.cancel')}
              </button>
              <button type="button" className="btn-primary" onClick={step.then} autoFocus>
                {step.yes}
              </button>
            </>
          }
        >
          {step.text.map((p) => (
            <p key={p}>{p}</p>
          ))}
        </Dialog>
      )
    case 'choose':
      return (
        <Dialog
          open
          title={t('dialogs.conflictTitle')}
          onClose={close}
          illustration={<ConflictIcon />}
          actions={
            <>
              <button type="button" className="btn-secondary" onClick={() => step.pick(step.b.key)}>
                {t('dialogs.use', { name: step.b.name })}
              </button>
              <button type="button" className="btn-primary" onClick={() => step.pick(step.a.key)} autoFocus>
                {t('dialogs.use', { name: step.a.name })}
              </button>
            </>
          }
        >
          <p>{t('dialogs.conflictText', { a: step.a.name, b: step.b.name })}</p>
        </Dialog>
      )
    case 'ask':
      return (
        <Dialog
          open
          title={step.title}
          onClose={close}
          actions={step.buttons.map((b, i) => {
            const main = i === step.buttons.length - 1
            return (
              <button key={b.label} type="button" className={main ? 'btn-primary' : 'btn-secondary'} onClick={b.then} autoFocus={main}>
                {b.label}
              </button>
            )
          })}
        >
          <p>{step.text}</p>
        </Dialog>
      )
    case 'busy':
      return (
        <Dialog
          open
          required
          title={step.label}
          actions={
            <button type="button" className="btn-secondary" onClick={() => void api.cancelJob().catch(() => {})}>
              {t('common.cancel')}
            </button>
          }
        >
          <Loading
            label={
              progress === null
                ? t('common.loading')
                : progress >= 100
                  ? t('dialogs.unpacking')
                  : t('dialogs.downloading', { percent: progress })
            }
          />
          {progress !== null && (
            <div className="progress" role="progressbar" aria-valuenow={progress} aria-valuemin={0} aria-valuemax={100}>
              <div style={{ width: `${progress}%` }} />
            </div>
          )}
        </Dialog>
      )
    case 'success':
      return (
        <Dialog
          open
          title={step.title}
          onClose={close}
          illustration={<SuccessIcon />}
          actions={
            <button type="button" className="btn-primary" onClick={close} autoFocus>
              {t('common.done')}
            </button>
          }
        >
          {step.howTo.map((h) => (
            <div key={h.name} className="how-to">
              <strong>{step.howTo.length > 1 ? h.name : t('mod.howToUse')}</strong>
              <p>{h.text}</p>
            </div>
          ))}
          {step.notes.map((n) => (
            <p key={n} className="note">
              {n}
            </p>
          ))}
          {step.howTo.length > 0 && <p className="muted">{t('dialogs.successPlay')}</p>}
        </Dialog>
      )
    case 'error': {
      const retry = step.retry
      return (
        <Dialog
          open
          title={step.error.kind === 'conflict' ? t('dialogs.conflictTitle') : step.error.kind === 'game_running' ? t('dialogs.gameOpenTitle') : step.error.kind === 'cancelled' ? t('errors.cancelled') : t('errors.other')}
          onClose={close}
          actions={
            <button type="button" className="btn-secondary" onClick={close}>
              {t('common.close')}
            </button>
          }
        >
          <ErrorBox error={step.error} action={retry} actionLabel={t('common.tryAgain')} />
        </Dialog>
      )
    }
  }
}
