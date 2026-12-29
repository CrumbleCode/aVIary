import { useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { open } from '@tauri-apps/plugin-dialog'
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query'
import { toUiError, type Catalog, type CatalogMod } from '../api'
import { keys, useInstalled } from '../hooks/data'
import { useFlow } from '../flow/context'
import './personal.css'

type Choice = { tag:string; url:string; filename:string; size:number; preview:boolean; digest:string }
type Revision = { label:string; version:string; files:string[]; digest:string; origin:string; filename:string }
type Row = { key:string; name:string; repo:string; prerelease:boolean; message:string; checked:string; choices:Choice[]; revisions:Revision[] }
type Result = [{rows:Row[]}, CatalogMod[]]
type Action = {op:string; key?:string; value?:string; name?:string; label?:string; layout?:string; prerelease?:boolean}
const queryKey = ['personal']
const run = (request:Action) => invoke<Result>('personal_mods',{request})
const pretty = (bytes:number) => bytes ? (bytes/1048576).toFixed(2)+' MB' : 'Size unknown'
export function Personal({local}:{local:boolean}){
 const qc=useQueryClient()
 const data=useQuery({queryKey,queryFn:()=>run({op:'list'}),retry:false})
 const [repo,setRepo]=useState('')
 const [path,setPath]=useState('')
 const [name,setName]=useState('')
 const [label,setLabel]=useState('')
 const [layout,setLayout]=useState('auto')
 const [target,setTarget]=useState('')
 const [message,setMessage]=useState('')
 const action=useMutation({mutationFn:run,onSuccess:(result,req)=>{
   qc.setQueryData(queryKey,result)
   qc.setQueryData<Catalog>(keys.catalog,old=>old && ({...old,mods:[...old.mods.filter(m=>!m.key.startsWith('personal/')),...result[1]]}))
   if(req.op==='watch')setRepo('')
   if(req.op==='local'){setName('');setLabel('');setPath('');setTarget('')}
 }})
 const rows=data.data?.[0].rows??[]
 const visible=rows.filter(r=>local?r.revisions.length>0:!!r.repo)
 const submit=(a:Action)=>{setMessage('');action.mutate(a)}
 async function select(){
  try{
   const file=await open({multiple:false,directory:false,filters:[{name:'Mod packages',extensions:['zip','asi','luau']}]})
   if(file)setPath(file)
  }catch(e){setMessage(toUiError(e).detail)}
 }
 const error=action.error||data.error
 return <div className="page settings personal">
 <h1>{local?'Local Mods':'My Custom Repos'}</h1>
 <p>{local?'Keep a private copy and inspect the file destinations before installing.':'Watch GitHub releases privately. Adding a repository saves it immediately, even offline.'} Personal packages stay out of shared lists.</p>
 {error&&<p role="alert">{toUiError(error).detail}</p>}
 {message&&<p role="alert">{message}</p>}
 {action.isPending&&<p role="status">Working… {action.variables.op==='download'?'Downloading and checking the package.':''}</p>}
 <fieldset disabled={action.isPending||data.isPending}>
 <section className="panel">
 {local?<><div className="p-line">
 <button className="btn-secondary" onClick={()=>void select()}>Choose file</button>
 <span>{path.split(/[\\/]/).pop()||'ZIP, ASI or Luau'}</span></div>
 <div className="p-line"><select aria-label="Package" value={target} onChange={e=>setTarget(e.target.value)}>
 <option value="">New package</option>{rows.map(r=><option key={r.key} value={r.key}>{r.name}</option>)}</select>
 {!target&&<input placeholder="Name (optional)" value={name} onChange={e=>setName(e.target.value)}/>}
 <input placeholder="Version (optional)" value={label} onChange={e=>setLabel(e.target.value)}/>
 </div></>:<div className="p-line">
 <input placeholder="https://github.com/owner/repo" value={repo} onChange={e=>setRepo(e.target.value)}/>
 <button className="btn-primary" disabled={!repo.trim()} onClick={()=>submit({op:'watch',value:repo})}>Watch repository</button></div>}
 <div className="p-line"><label>Import layout <select value={layout} onChange={e=>setLayout(e.target.value)}>
 <option value="auto">Detect automatically</option><option value="plugins">Under plugins</option><option value="scripts">Under scripts</option><option value="mods">Under mods</option></select></label>
 {local&&<button className="btn-primary" disabled={!path} onClick={()=>submit({op:'local',key:target,value:path,name,label,layout})}>Import for review</button>}</div>
 </section>
 {!visible.length&&!data.isPending&&<p>{local?'No packages imported yet.':'No repositories watched yet.'}</p>}
 {visible.map(row=><Package key={row.key} row={row} mod={data.data?.[1].find(m=>m.key===row.key)} submit={submit} local={local} layout={layout}/>)}
 </fieldset>
 </div>
}
function Package({row,mod,submit,local,layout}:{row:Row;mod?:CatalogMod;submit:(a:Action)=>void;local:boolean;layout:string}){
 const flow=useFlow()
 const current=useInstalled().data?.state.mods[row.key]
 const [value,setValue]=useState('')
 const [link,setLink]=useState('')
 const [selected,setSelected]=useState('')
 const [rev,setRev]=useState('')
 const key=row.key
 const saved=row.revisions[0]
 const active=row.revisions.find(v=>v.version===current?.version)
 const shown=row.revisions.find(v=>v.version===rev)??saved
 const choices=row.choices.filter(c=>row.prerelease||!c.preview)
 const latest=choices[0]?.tag
 const signature=(name:string)=>name.toLowerCase().replace(/v?\d+(?:[._-]\d+)+/g,'#')
 const candidates=choices.filter(c=>c.tag===latest&&saved&&signature(c.filename)===signature(saved.filename))
 const suggested=candidates.length===1?candidates[0]:undefined
 const match=choices.find(c=>c.url===selected)??suggested
 const changed=active&&choices.some(c=>c.tag===active.label&&c.filename===active.filename&&c.digest&&c.digest!==active.digest)
 const action=(a:Action)=>{setRev('');submit({...a,key})}
 return <section className="panel">
 <h2>{row.name}</h2>
 <p>{current?'Installed '+(active?.label??current.version)+(current.enabled?' • On':' • Off'):'Not installed'}{saved?' · Saved '+saved.label+' · '+saved.filename:''}</p>
 {row.repo&&local&&<p>Tracking {row.repo}</p>}
 {!local&&<>
 <div className="p-line"><strong>{row.repo}</strong>
 <button className="btn-secondary small" onClick={()=>action({op:'refresh',prerelease:row.prerelease})}>Check releases</button>
 <label><input type="checkbox" checked={row.prerelease} onChange={e=>action({op:'refresh',prerelease:e.target.checked})}/> Prereleases</label>
 <button className="btn-link danger" onClick={()=>action({op:'forget'})}>Stop tracking</button></div>
 <p>{row.message} {row.checked&&' · '+new Date(row.checked).toLocaleString()}</p>
 {latest&&<p>Latest listed release <strong>{latest}</strong>{active&&active.label!==latest?' · Different from installed version':''}</p>}
 {changed&&<p role="alert">The installed release file has changed on GitHub. Review the new hash before updating.</p>}
 {choices.length>0&&<div className="p-line">
 <select aria-label="Release asset" value={match?.url??''} onChange={e=>setSelected(e.target.value)}><option value="">Choose a release file</option>
 {choices.map(c=><option key={c.url} value={c.url}>{c.tag} {c.preview?'(preview)':''} · {c.filename} · {pretty(c.size)}{c.url===saved?.origin?' · saved':''}</option>)}</select>
 <button disabled={!match} className="btn-primary" onClick={()=>action({op:'download',value:match?.url,layout})}>Download for review</button></div>}
 <details><summary>Use a direct GitHub release link</summary>
 <div className="p-line"><input placeholder="https://github.com/owner/repo/releases/download/tag/file.zip" value={value} onChange={e=>setValue(e.target.value)}/>
 <button className="btn-secondary" disabled={!value} onClick={()=>action({op:'download',value,layout})}>Download</button></div></details>
 </>}
 {local&&!row.repo&&<div className="p-line"><input placeholder="Link GitHub repository" value={link} onChange={e=>setLink(e.target.value)}/>
 <button className="btn-secondary" disabled={!link} onClick={()=>action({op:'watch',value:link})}>Link repository</button></div>}
 {shown&&mod&&<>
 <div className="p-line"><strong>Review package</strong>
 <select aria-label="Saved revision" value={shown.version} onChange={e=>setRev(e.target.value)}>
 {row.revisions.map(v=><option key={v.version} value={v.version}>{v.label} · {v.filename} · {v.version.slice(-8)}</option>)}</select></div>
 <p>Unverified · SHA-256 {shown.digest}</p>
 <pre>{shown.files.join('\n')}</pre>
 <div className="p-line">
 {current?.version!==shown.version&&<button className="btn-primary" onClick={()=>flow.install(mod,shown.version)}>{!current?'Review install':shown===saved?'Review update':'Restore this version'}</button>}
 {current&&<><button className="btn-secondary" onClick={()=>flow.setEnabled(key,row.name,!current.enabled)}>{current.enabled?'Disable':'Enable'}</button>
 <button className="btn-link danger" onClick={()=>flow.remove(key,row.name)}>Uninstall</button></>}
 </div></>}
 </section>
}
