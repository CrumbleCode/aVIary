import { useTranslation } from 'react-i18next'
import { FolderOpen, FileText, Bug, History, Link2, Trash2, Puzzle, FileCode2 } from 'lucide-react'
import { ModArt, ModImage } from '../components/Visuals'
import { ChevronRight, ChevronDown } from 'lucide-react'
import { Toggle } from '../components/Toggle'
import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { invoke } from '@tauri-apps/api/core'
import { open as pick } from '@tauri-apps/plugin-dialog'
import { api, toUiError } from '../api'
import { useInstalled, useBoot, useCatalog } from '../hooks/data'
import { foreignToggleKey, useFlow, useToggles } from '../flow/context'
import { ModLists } from '../components/ModLists'
import './workbench.css'

function badge(state:string) {
  if(state==='On') return 'badge works'
  if(state==='Missing'||state==='Conflict') return 'badge unverified'
  if(['Review','Partial','Shared'].includes(state)) return 'badge untested'
  return 'badge'
}
const categories=['Plugins','Scripts','Other'] as const
function category(path:string){
  if (/\.(asi|dll)$/i.test(path)) return 'Plugins'
  if (/\.luau?$/i.test(path)) return 'Scripts'
  return 'Other'
}
function GroupTitle({name,count}:{name:string;count:number}){
  return <div className="wb-label"><span className="wb-dot" aria-hidden="true"/>{name}<span className="muted small">{count}</span></div>
}
type FileRow = [string,string,string]
function SupportingFiles({paths,openFolder}:{paths:string[];openFolder:(path:string)=>void}){
  const [visible,setVisible]=useState(false)
  const [query,setQuery]=useState('')
  const [limit,setLimit]=useState(40)
  if(!paths.length)return null
  const filtered=visible?paths.filter(p=>p.toLowerCase().includes(query.trim().toLowerCase())):[]
  return <div className="wb-group wb-Other">
    <button type="button" className="wb-support" aria-expanded={visible} onClick={()=>setVisible(!visible)}>
      {visible?<ChevronDown size={16}/>:<ChevronRight size={16}/>}
      <span className="wb-dot" aria-hidden="true"/>Supporting files
      <span className="badge plain">{paths.length.toLocaleString()}</span>
    </button>
    {visible&&<>
      {paths.length>40&&<input className="search wide" placeholder="Find a supporting file" value={query} onChange={e=>{setQuery(e.target.value);setLimit(40)}}/>}
      <div className="wb-paths">
        {filtered.slice(0,limit).map(path=><button type="button" className="btn-ghost small" key={path} onClick={()=>openFolder(path)} title="Open containing folder"><FolderOpen size={14}/>{path}</button>)}
        {!filtered.length&&<p>No matching files</p>}
        {limit<filtered.length&&<button className="btn-link" onClick={()=>setLimit(n=>n+40)}>Show more ({filtered.length-limit} remaining)</button>}
      </div>
    </>}
  </div>
}
export function Workbench({setImport}:{setImport:(value:{file?:string;into?:string})=>void}) {
  const { t }=useTranslation()
  const [debug,setDebug]=useState<{key:string;body:string}|null>(null)
  const flow=useFlow(), toggles=useToggles()
  const catalog=useCatalog().data
  const data=useInstalled().data
  const [expanded,setExpanded]=useState<string[]>([])
  const active=useBoot().data?.active
  const scan=useQuery({queryKey:['modder-scan',active],queryFn:()=>invoke<[boolean,FileRow[]]>('modder_scan'),enabled:!!active,refetchInterval:10000})
  const [filter,setFilter]=useState('')
  const [log,setLog]=useState('')
  const [term,setTerm]=useState('')
  const [error,setError]=useState('')
  const [busy,setBusy]=useState(false)
  const rows=scan.data?.[1]??[]
  const locked=busy||!scan.data||!!scan.error||scan.data[0]||!!data?.state.safe_mode
  const mods=Object.values(data?.state.mods??{}).sort((a,b)=>a.name.localeCompare(b.name))
  const loose=data?.foreign??[]
  const matches=(s:string)=>s.toLowerCase().includes(filter.trim().toLowerCase())
  async function act(fn:()=>Promise<unknown>){
    setError('');setBusy(true)
    try {await fn()}catch(e){setError(toUiError(e).detail)}finally{setBusy(false)}
  }
  function logs(q:string){
    setTerm(q);document.getElementById('modder-log')?.scrollIntoView({block:'center'})
    void act(async()=>setLog(await invoke<string>('modder_log',{filter:q,key:null})||'No matching lines in recent logs.'))
  }
  function folder(key:string,path?:string){void act(()=>invoke('modder_folder',{key,path:path??null}))}
  function diagnose(key:string){
    setDebug({key,body:'Reading recent logs…'})
    void act(async()=>{
      try{
        const body=await invoke<string>('modder_log',{filter:'',key})
        setDebug({key,body})
      }catch(e){setDebug({key,body:toUiError(e).detail})}
    })
  }
  function change(key:string,path:string,enabled:boolean){
    flow.run('Switching component',async()=>{
      await invoke('modder_switch',{key,path,enabled})
      await scan.refetch()
    })
  }
  function report(){
    void act(async()=>{
      const lines=[await api.diagnostics(),'Components',...rows.map(r=>r.join(' · ')),'Unmanaged',...loose.map(f=>f.path),'Repair',...(data?.repair.problems??[]).map(f=>f.kind+' '+f.path)]
      const url=URL.createObjectURL(new Blob([lines.join('\n')],{type:'text/plain'}))
      const link=document.createElement('a');link.download='aviary-modder.txt';link.href=url;link.click()
      setTimeout(()=>URL.revokeObjectURL(url),30000)
    })
  }
  const counts=rows.filter(r=>['Shared','Conflict','Missing'].includes(r[2]))
  return <div className="workbench">
    <section className="panel">
      <div className="eyebrow">{scan.data?.[0]?'Game running · changes locked':'Installed files'}</div>
      <h2>{mods.filter(m=>m.enabled).length} active mods · {loose.length} unmanaged files</h2>
      <div className="tools">
        <input className="search" aria-label="Filter mods and files" placeholder="Find a mod, script or plugin" value={filter} onChange={e=>setFilter(e.target.value)}/>
        <button className="btn-secondary small" onClick={()=>void scan.refetch()}>Rescan</button>
        <button className="btn-secondary small" onClick={report}>Export diagnostics</button>
      </div>
      <p>Component switches last until a full re-enable or reinstall. Shared files are locked. Unmanaged files may belong to a manual install.</p>
      {counts.length>0&&<details><summary>{counts.length} file claims to review</summary>{counts.map(([k,p,s])=><p key={k+p}>{s} · {k} · {p}</p>)}</details>}
      {(error||scan.error)&&<p role="alert">{error||toUiError(scan.error).detail}</p>}
      <ModLists empty={!mods.length}/>
    </section>
    <section className="panel">
      <div className="tools"><strong id="modder-log">VISE log</strong><input className="search" placeholder="Filter by name or error" value={term} onChange={e=>setTerm(e.target.value)}/><button className="btn-secondary small" onClick={()=>logs(term)}>Read latest</button></div>
      {log&&<pre>{log}</pre>}
    </section>
    <section className="mod-list">
    {mods.map(m=>{
      const files=rows.filter(r=>r[0]===m.key)
      if(!matches(m.name)&&!m.files.some(f=>matches(f.path)))return null
      const link='modder.build.'+active+'.'+m.key
      const file=localStorage.getItem(link)
      const entry=catalog?.mods.find(x=>x.key===m.key)?.entry
      const show=expanded.includes(m.key)
      const shownPaths=new Set(files.map(r=>r[1]))
      const extra=show?m.files.map(f=>f.path).filter(path=>!shownPaths.has(path)):[]
      const pending=toggles.pending.has(m.key)
      const issues=files.some(([, ,s])=>['Shared','Conflict','Missing'].includes(s))
      const paused=files.filter(([, ,s])=>s==='Off').length
      const state=!m.enabled?'Off':issues?'Review':paused?'Partial':'On'
      const date=new Date(m.installed_at)
      return <div key={m.key} className={'wb-mod'+(show?' expanded':'')}>
        <div className={m.enabled?'mod-row':'mod-row off'}>
          <div className="row-thumb">{entry?<ModImage entry={entry} className="card-img"/>:<ModArt entry={{name:m.name,homepage:'',category:[],kind:m.kind,images:[]}}/>}</div>
          <button className="mod-row-main" aria-expanded={show} onClick={()=>setExpanded(old=>show?old.filter(k=>k!==m.key):[...old,m.key])}>
            <strong>{m.name}</strong>
            <span className="muted small">{m.version} · {files.length} {files.length===1?'component':'components'}{show&&<> · {m.files.length.toLocaleString()} {m.files.length===1?'file':'files'} total · Installed {Number.isNaN(date.getTime())?m.installed_at:date.toLocaleDateString()}</>}</span>
          </button>
          <span className={badge(state)}>{state}</span>
          <button type="button" className="btn-icon" aria-expanded={show} aria-label={'Components for '+m.name} onClick={()=>setExpanded(old=>show?old.filter(k=>k!==m.key):[...old,m.key])}>{show?<ChevronDown size={18}/>:<ChevronRight size={18}/>}</button>
          <Toggle label={m.name} checked={m.enabled} busy={pending} disabled={locked||!!m.installer} onChange={on=>flow.setEnabled(m.key,m.name,on)}/>
        </div>
        {show&&<div className="wb-body">
        <div className="wb-tree">
        {categories.map(group=>{
          const subset=files.filter(([,path])=>category(path)===group)
          if(!subset.length)return null
          return <div className={'wb-group wb-'+group} key={group}>
          <GroupTitle name={group} count={subset.length}/>
          {subset.map(([,path,status])=><div className="tools component wb-file" key={path}>
          <button className="btn-ghost" title={path} onClick={()=>folder(m.key,path)}>
            {/\.luau?$/i.test(path)?<FileCode2 size={16}/>:<Puzzle size={16}/>}
            <span><strong>{path.split('/').pop()}</strong><small className="muted">{path.slice(0,path.lastIndexOf('/')+1)}</small></span>
          </button>
          <span className={badge(status)}>{status==='Managed'&&!m.enabled?'Mod off':status}</span>
          <Toggle label={path} checked={status==='On'} disabled={locked||pending||!m.enabled||!['On','Off'].includes(status)} onChange={on=>change(m.key,path,on)}/>
        </div>)}
          </div>
        })}
        {scan.data&&!scan.error&&<SupportingFiles paths={extra} openFolder={path=>folder(m.key,path)}/>}
        </div>
        <div className="tools wb-actions">
          <button className="btn-secondary small" onClick={()=>folder(m.key)}><FolderOpen size={15}/>Folder</button>
          <button className="btn-secondary small" onClick={()=>logs(m.name)}><FileText size={15}/>Log</button>
          <button className="btn-secondary small" disabled={busy} onClick={()=>diagnose(m.key)}><Bug size={15}/>Debug</button>
          <button className="btn-secondary small" disabled={locked} onClick={()=>flow.restorePrevious(m.key,m.name)}><History size={15}/>Rollback</button>
          <button className="btn-secondary small" onClick={()=>void act(async()=>{
            const path=await pick({multiple:false,filters:[{name:'Build',extensions:['zip','luau','dll','asi']}]})
            if(path){localStorage.setItem(link,path);setImport({file:path,into:m.key.startsWith("local/")?m.key:undefined})}
          })}><Link2 size={15}/>Link local build</button>
          {file&&<button className="btn-secondary small" title={file} onClick={()=>setImport({file,into:m.key.startsWith("local/")?m.key:undefined})}>Review linked build</button>}
          <button className="btn-ghost danger small wb-remove" disabled={locked||pending} onClick={()=>flow.remove(m.key,m.name)}><Trash2 size={15}/>{t('mod.remove')}</button>
        </div>
        {debug?.key===m.key&&<div className="wb-debug" role="status">
          <div className="tools"><strong>Debug · {m.name}</strong><button className="btn-link" onClick={()=>setDebug(null)}>Close</button></div>
          <p>Recent log matches are clues. They don’t establish the cause of a crash.</p>
          <pre>{debug.body}</pre>
          {data?.repair.problems.filter(x=>x.key===m.key).map(x=><p key={x.path}>{x.kind} · {x.path}</p>)}
        </div>}
        </div>}
      </div>
    })}
    {categories.map(group=>{
      const subset=loose.filter(f=>matches(f.path)&&category(f.path)===group)
      if(!subset.length)return null
      return <div key={group} className={'wb-group wb-'+group}>
        <GroupTitle name={'Unmanaged · '+group} count={subset.length}/>
        {subset.map(f=><div key={f.path} className="mod-row component"><span>{f.path}</span><span className={badge(f.enabled?'On':'Off')}>{f.enabled?'On':'Off'}</span><Toggle label={f.path} checked={f.enabled} disabled={locked||!!f.off_for} busy={toggles.pending.has(foreignToggleKey(f.path))} onChange={on=>toggles.setForeignEnabled(f.path,on)}/></div>)}
      </div>
    })}
    </section>
  </div>
}
