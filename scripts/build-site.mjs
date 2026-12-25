// Builds the website for GitHub Pages: copies docs/ to the output folder and fills in
// the mod cards and the changelog as plain HTML, so search engines and AI crawlers that
// don't run JavaScript still see them. Writes a page per mod (mods/<id>/), the list of all
// mods (mods/), sitemap.xml and the mod list in llms.txt.
// Usage: node scripts/build-site.mjs <out-dir>     (GITHUB_TOKEN is used if set)
import fs from 'node:fs'
import path from 'node:path'

const SITE = 'https://aviary.at/'
const INDEX = 'https://raw.githubusercontent.com/CrumbleCode/aVIary-registry/published/index.json'
const RELEASES = 'https://api.github.com/repos/CrumbleCode/aVIary/releases?per_page=4'
const out = process.argv[2]
if (!out) throw new Error('usage: build-site.mjs <out-dir>')
const src = path.join(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '..', 'docs')

const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c])
const date = (iso) => new Date(iso).toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year: 'numeric', timeZone: 'UTC' })
const getJson = async (url) => {
  const headers = { Accept: 'application/vnd.github+json', 'User-Agent': 'aviary-site-build' }
  if (process.env.GITHUB_TOKEN && url.includes('api.github.com')) headers.Authorization = `Bearer ${process.env.GITHUB_TOKEN}`
  const r = await fetch(url, { headers })
  if (!r.ok) throw new Error(`${url}: ${r.status}`)
  return r.json()
}
const between = (html, name, inner) => {
  const re = new RegExp(`<!-- ${name} -->[\\s\\S]*?<!-- /${name} -->`)
  if (!re.test(html)) throw new Error(`marker ${name} missing`)
  return html.replace(re, `<!-- ${name} -->${inner}<!-- /${name} -->`)
}

fs.rmSync(out, { recursive: true, force: true })
fs.cpSync(src, out, { recursive: true })

const idx = await getJson(INDEX)
const buildNames = Object.fromEntries((idx.builds || []).map((b) => [b.id, b.name]))
const score = (m) => (m.downloads || 0) + 15 * (m.stars || 0)
const mods = [...(idx.mods || [])].sort((a, b) => score(b) - score(a))
// The highest version, as the app picks it (see compareVersions in docs/assets/site.js).
const compareVersions = (a, b) => {
  ;[a, b] = [a, b].map((s) => String(s).replace(/^v/, '').split('+')[0])
  const [x, y] = [a, b].map((s) => /^\d+\.\d+\.\d+(?=-|$)/.exec(s)?.[0])
  if (x && x === y && a !== b) {
    if (a === x) return 1
    if (b === y) return -1
  }
  return a.localeCompare(b, 'en', { numeric: true })
}
const latest = (m) => {
  const all = m.versions || []
  const ok = all.filter((v) => v.available !== false)
  return [...(ok.length ? ok : all)].sort((a, b) => compareVersions(b.version, a.version) || String(b.released).localeCompare(String(a.released)))[0] || {}
}

const IMG_HOSTS = ['https://raw.githubusercontent.com/', 'https://user-images.githubusercontent.com/', 'https://git.gtahub.st/']
// The site a mod's project lives on, for link texts: GitHub or e.g. git.gtahub.st.
const siteOf = (m) => { try { const h = new URL(m.homepage).hostname; return h === 'github.com' ? 'GitHub' : h } catch { return 'GitHub' } }
const pic = (m) => (m.images || []).find((u) => IMG_HOSTS.some((h) => u.startsWith(h)))
const statusLabel = { works: 'Works with ', untested: 'Not yet tested with ', broken: "Doesn't work with " }
const badges = (m, limit) => {
  const b = latest(m).builds || {}
  const groups = {}
  for (const [k, st] of Object.entries(b)) (groups[st] ||= []).push(buildNames[k] || k)
  return '<div class="badges">' + Object.entries(groups).filter(([st]) => st !== 'untested').map(([st, names]) => {
    const shown = limit && names.length > limit ? `${names.slice(0, limit).join(', ')} +${names.length - limit}` : names.join(', ')
    return `<span class="badge ${statusLabel[st] ? st : 'plain'}">${esc((statusLabel[st] || st + ': ') + shown)}</span>`
  }).join('') + '</div>'
}
const glyph = (m) => `<div class="art" aria-hidden="true"><div class="art-grid"></div><span class="art-glyph">${esc((m.name || '?').replace(/[^A-Za-z0-9]/g, '').charAt(0).toUpperCase() || '?')}</span></div>`
const rows = mods.slice(0, 12).map((m) => {
  const v = latest(m)
  const img = pic(m)
  return `<li><article class="card"><a class="card-open" href="mods/${encodeURIComponent(m.id)}/" aria-label="About ${esc(m.name)}">` +
    (img ? `<img class="card-img" src="${esc(img)}" alt="" loading="lazy">` : glyph(m)) + '</a>' +
    `<div class="card-body"><a class="card-title" href="mods/${encodeURIComponent(m.id)}/">${esc(m.name)}</a>` +
    `<span class="by">by ${esc(m.author || '?')}${v.version ? ' · ' + esc(v.version) : ''}</span>` +
    `<p class="sum">${esc(m.summary?.en || '')}</p>${badges(m, 2)}</div>` +
    `<div class="card-foot"><span class="stat"></span><a class="btn btn-acc sm" href="open/?mod=${encodeURIComponent(m.id)}">Install</a></div></article></li>`
}).join('\n')
const top = mods.filter(pic).slice(0, 5)
const feat = top.length ? top[Math.floor(Date.now() / 864e5) % top.length] : null
const featuredHtml = feat
  ? `<div class="feature-art"><img src="${esc(pic(feat))}" alt=""></div><div class="feature-body"><span class="eyebrow">Featured</span>` +
    `<h3>${esc(feat.name)}</h3><p>${esc(feat.summary?.en || '')}</p>${badges(feat, 3)}` +
    `<div class="actions"><a class="btn btn-acc" href="open/?mod=${encodeURIComponent(feat.id)}">Install</a><a class="btn btn-ghost" href="mods/${encodeURIComponent(feat.id)}/">View →</a></div></div>`
  : ''

let releasesHtml = ''
try {
  const rels = (await getJson(RELEASES)).filter((r) => !r.draft && !r.prerelease).slice(0, 3)
  releasesHtml = rels.map((r) => {
    let html = `<div class="rel"><h3>${esc(r.tag_name)} <span>${esc(date(r.published_at))}</span></h3>`
    let inList = false
    for (let line of (r.body || '').split(/\r?\n/)) {
      line = line.replace(/\*\*|`/g, '').trim()
      const bullet = /^[-*] /.test(line)
      if (inList && !bullet) { html += '</ul>'; inList = false }
      if (!line || line.startsWith('#') || /^(Not affiliated|Needs nothing else)/.test(line)) continue
      if (bullet) { if (!inList) { html += '<ul>'; inList = true } html += `<li>${esc(line.slice(2))}</li>` } else html += `<p>${esc(line)}</p>`
    }
    if (inList) html += '</ul>'
    return html + '</div>'
  }).join('\n') + '\n<p class="small"><a href="https://github.com/CrumbleCode/aVIary/releases">All releases on GitHub</a></p>'
} catch (e) {
  console.warn('releases skipped:', e.message)
}

const file = path.join(out, 'index.html')
let html = fs.readFileSync(file, 'utf8')
html = between(html, 'mods', '\n' + rows + '\n')
if (featuredHtml) html = between(html, 'featured', featuredHtml)
if (releasesHtml) html = between(html, 'releases', '\n' + releasesHtml + '\n')
html = html.replace('<span class="count mono" id="modCount"></span>', `<span class="count mono" id="modCount">${mods.length} mods</span>`)
fs.writeFileSync(file, html)

const today = new Date().toISOString().slice(0, 10)
const urls = [[SITE, today], [SITE + 'mods/', today], [SITE + 'guide/', null], ...writeModPages()]
fs.writeFileSync(path.join(out, 'sitemap.xml'),
  '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n' +
  urls.map(([loc, mod]) => `  <url><loc>${esc(loc)}</loc>${mod ? `<lastmod>${mod}</lastmod>` : ''}</url>\n`).join('') + '</urlset>\n')

const llms = path.join(out, 'llms.txt')
const list = mods.map((m) => {
  const v = latest(m)
  const builds = Object.keys(v.builds || {}).map((b) => buildNames[b] || b).join(', ')
  return `- [${m.name}](${m.homepage}) by ${m.author}${m.kind === 'framework' ? ' (framework)' : ''}: ${m.summary?.en || ''}${builds ? ` Builds: ${builds}.` : ''}`
}).join('\n')
fs.writeFileSync(llms, fs.readFileSync(llms, 'utf8').replace('<!-- mods -->', `${mods.length} mods as of ${today}:\n\n${list}`))

// ---- a page per mod and the list of all mods ----
function writeModPages() {
  const CATS = { gameplay: 'Gameplay', characters: 'Characters', vehicles: 'Vehicles', music: 'Music & radio', camera: 'Camera', coop: 'Co-op', menus: 'Trainers', tools: 'Tools' }
  const byId = Object.fromEntries(mods.map((m) => [m.id, m]))
  const template = fs.readFileSync(path.join(out, 'guide', 'index.html'), 'utf8')
  const bar = /<header class="bar">[\s\S]*?<\/header>/.exec(template)[0]
  const foot = /<footer class="foot">[\s\S]*?<\/footer>/.exec(template)[0]
  const csp = /<meta http-equiv="Content-Security-Policy"[^>]*>/.exec(template)[0]
  const clean = (s) => String(s || '')
    .replace(/<!--[\s\S]*?-->|<[^>\n]+>/g, '').replace(/!\[[^\]]*\]\([^)]*\)/g, '').replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
    .replace(/```[\s\S]*?(```|$)/g, '').replace(/\*\*|__|`/g, '').replace(/^#+\s*/gm, '').replace(/^\s*[-*]\s+/gm, '• ').replace(/\n{3,}/g, '\n\n').trim()
  const cut = (s, n) => (s.length > n ? s.slice(0, n).replace(/\s+\S*$/, '') + '…' : s)
  const paras = (s) => clean(s).split(/\n\n+/).filter(Boolean).map((p) => `<p>${esc(p).replace(/\n/g, '<br>')}</p>`).join('\n')
  const ld = (o) => `<script type="application/ld+json">${JSON.stringify({ '@context': 'https://schema.org', ...o }).replace(/</g, '\\u003c')}</script>`
  // up: the way back to the site root, e.g. '../../'.
  const page = ({ url, up, title, description, image, head = '', body }) => `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
${csp}
<meta name="referrer" content="strict-origin-when-cross-origin">
<title>${esc(title)}</title>
<meta name="description" content="${esc(description)}">
<link rel="canonical" href="${esc(url)}">
<meta name="robots" content="index, follow, max-image-preview:large">
<meta property="og:type" content="website">
<meta property="og:site_name" content="aVIary">
<meta property="og:url" content="${esc(url)}">
<meta property="og:title" content="${esc(title)}">
<meta property="og:description" content="${esc(description)}">
<meta property="og:image" content="${esc(image || SITE + 'img/og.png')}">
<meta name="twitter:card" content="summary_large_image">
${head}
<meta name="theme-color" content="#0A0C11">
<link rel="icon" href="${up}img/mark.png">
<link rel="stylesheet" href="${up}assets/site.css">
</head>
<body>
<a class="skip" href="#main">Skip to content</a>
${bar.replaceAll('href="../', `href="${up}`).replaceAll('src="../', `src="${up}`)}
<main id="main" class="page">
${body}
</main>
${foot}
</body>
</html>
`
  const write = (dir, html) => {
    fs.mkdirSync(path.join(out, dir), { recursive: true })
    fs.writeFileSync(path.join(out, dir, 'index.html'), html)
  }
  const kindName = (m) => (m.kind === 'framework' ? 'mod framework' : 'mod')
  const item = (m, base) => `<li><a href="${base}${encodeURIComponent(m.id)}/">${esc(m.name)}</a> <span class="by">by ${esc(m.author || '?')}</span><br>${esc(m.summary?.en || '')}</li>`
  // The steps to install a version by hand, written from its install rules, so the page
  // answers "how do I install X" with the real file names and folders.
  const buildsById = Object.fromEntries((idx.builds || []).map((b) => [b.id, b]))
  const code = (s) => `<code>${esc(s)}</code>`
  const exeOf = (b) => code(b.exe?.[0] || 'the game program')
  const dirText = (b, dir) => dir === 'mods'
    ? (b.mods_dirs?.[0] || '{exe}/mods').replace(/^\{exe\}\/(.*)$/, (_, d) => `${code(d)} beside ${exeOf(b)}`)
      .replace(/^\{localappdata\}\/(.*)$/, (_, d) => code(`%LOCALAPPDATA%\\${d.replaceAll('/', '\\')}`))
      .replace(/^\{root\}\/(.*)$/, (_, d) => `${code(d)} in the game folder`)
    : `the folder with ${exeOf(b)}`
  const releasePage = (m, v) => (v.asset?.url || '').replace(/\/releases\/download\/([^/]+)\/[^/]+$/, '/releases/tag/$1') || m.homepage || '#'
  const manual = (m, v) => {
    if (v.installer?.file) return `<p>Download ${code(v.asset?.url?.split('/').pop() || 'the release')} from the <a href="${esc(releasePage(m, v))}">author's release</a>, close the game and run ${code(v.installer.file.split('/').pop())}. It's the author's own installer.</p>`
    const rules = (v.install || []).filter((r, i, all) => !all.slice(0, i).some((o) => o.from.endsWith('/**') && o.to === r.to.slice(0, o.to.length) && r.from.startsWith(o.from.slice(0, -2))))
    if (!rules.length) return ''
    const where = (to) => {
      const [, base, sub] = /^\{(mods|exe)\}\/?(.*?)\/?$/.exec(to) || [null, null, to]
      const name = base === 'mods' ? 'the mods folder' : base === 'exe' ? "the game program's folder" : code(to)
      return sub ? `${code(sub)} in ${name}` : name
    }
    const what = (from) => (from.endsWith('/**') ? `everything in ${code(from.slice(0, -3) + '/')}`
      : /^(.*\/)?\*(\.\w+)$/.test(from) ? from.replace(/^(.*\/)?\*(\.\w+)$/, (_, d, ext) => `the ${code(ext)} files${d ? ` in ${code(d)}` : ''}`) : code(from))
    const zip = v.asset?.url?.split('/').pop()
    const mb = v.asset?.size ? ` (${(v.asset.size / 1048576).toFixed(1)} MB)` : ''
    const used = new Set(rules.map((r) => /^\{(mods|exe)\}/.exec(r.to)?.[1]).filter(Boolean))
    const builds = Object.keys(v.builds || {}).map((id) => buildsById[id]).filter(Boolean)
    const folders = builds.length && used.size
      ? `<ul>${builds.map((b) => `<li>${esc(b.name)}: ${[...used].map((d) => (used.size > 1 ? `${d === 'mods' ? 'mods folder' : 'program folder'}: ` : '') + dirText(b, d)).join('; ')}</li>`).join('')}</ul>`
      : ''
    return `<ol class="list">
<li>Download ${zip ? `${code(zip)}${mb}` : 'the release'} from the <a href="${esc(releasePage(m, v))}">author's release</a>.${v.asset?.sha256 ? ` Its SHA-256 should be <code class="hash">${esc(v.asset.sha256)}</code>.` : ''}</li>
<li>Close the game.</li>
<li>From the zip, copy:<ul>${rules.map((r) => `<li>${what(r.from)} to ${where(r.to)}</li>`).join('')}</ul></li>
${folders ? `<li>${used.size > 1 ? 'Where those folders are' : used.has('mods') ? 'Where the mods folder is' : "Where the game program's folder is"}:${folders}</li>` : ''}
<li>Start the game. To remove the mod, delete the same files.</li>
</ol>`
  }
  const result = []
  for (const m of mods) {
    const v = latest(m)
    const url = `${SITE}mods/${encodeURIComponent(m.id)}/`
    const pics = (m.images || []).filter((u) => IMG_HOSTS.some((h) => u.startsWith(h)))
    const builds = Object.keys(v.builds || {}).map((b) => buildNames[b] || b).join(', ')
    const link = (id) => (byId[id] ? `<a href="../${encodeURIComponent(id)}/">${esc(byId[id].name)}</a>` : esc(id))
    const needs = (m.requires || []).map((r) => link(r.id) + (r.min ? ` ${esc(r.min)} or newer` : '')).join(', ')
    const rows = [
      ['Version', esc(v.version)], ['Released', v.released ? esc(date(v.released)) : ''], ['Builds', esc(builds)], ['Needs', needs],
      ['Comes with', (m.extensions || []).map(link).join(', ')],
      ["Can't run with", (m.conflicts || []).map(link).join(', ')], ['Keys', esc((m.claims?.hotkeys || []).join(', '))],
      ['Category', esc((m.category || []).map((c) => CATS[c] || c).join(', '))], ['License', esc(m.license)],
    ].filter(([, x]) => x).map(([k, x]) => `<dt>${k}</dt><dd>${x}</dd>`).join('')
    const log = cut(clean(v.changelog?.en), 900)
    const related = mods.filter((o) => o !== m && (o.category || []).some((c) => (m.category || []).includes(c))).slice(0, 5)
    const body = `<p class="crumbs small"><a href="../../">aVIary</a> / <a href="../">GTA 6 mods</a> / ${esc(m.name)}</p>
<h1>${esc(m.name)}</h1>
<p class="by">GTA 6 (GTA VI) ${kindName(m)} for PC by ${esc(m.author || '?')}</p>
${badges(m)}
<p class="lead">${esc(m.summary?.en || '')}</p>
<p class="actions"><a class="btn btn-acc" href="../../open/?mod=${encodeURIComponent(m.id)}" rel="nofollow">Install with aVIary</a> <a class="btn btn-ghost" href="${esc(m.homepage || '#')}">Project on ${esc(siteOf(m))}</a></p>
${pics.length ? `<div class="pics">${pics.map((p, i) => `<img src="${esc(p)}" alt="${esc(m.name)}, screenshot ${i + 1}"${i ? ' loading="lazy"' : ''}>`).join('')}</div>` : ''}
${m.description?.en ? `<h2>About</h2>\n${paras(m.description.en)}` : ''}
<h2>How to install ${esc(m.name)} on GTA 6 PC</h2>
<h3>With aVIary (one click)</h3>
<ol class="list">
<li><a href="../../#download">Download aVIary</a>, a free and open-source mod manager. It finds your game and the build you play on.</li>
<li>Open ${esc(m.name)} in Discover, or use the <a href="../../open/?mod=${encodeURIComponent(m.id)}" rel="nofollow">install link</a>.</li>
<li>Click Install. aVIary puts the files in the right folder for your build${needs ? ` and also installs what the mod needs: ${needs}` : ''}, and checks the download against the file that was reviewed. Uninstall takes the same files out again.</li>
</ol>
${manual(m, v) ? `<h3>By hand</h3>\n${needs ? `<p>Install ${needs} first.</p>\n` : ''}${manual(m, v)}` : `<p>To do it by hand, follow the author's instructions on <a href="${esc(m.homepage || '#')}">${esc(siteOf(m))}</a>.</p>`}
<p class="small">More help, and what to do when the game crashes, in the <a href="../../guide/">guide</a>.</p>
${m.how_to_use?.en ? `<h2>How to use ${esc(m.name)}</h2>\n${paras(m.how_to_use.en)}` : ''}
<h2>Details</h2>
<dl class="facts">${rows}</dl>
${log ? `<h2>New in ${esc(v.version)}</h2>\n${paras(log)}` : ''}
${related.length ? `<h2>Similar mods</h2>\n<ul class="list">${related.map((o) => item(o, '../')).join('\n')}</ul>` : ''}`
    write(`mods/${m.id}`, page({
      url, up: '../../', image: pics[0], title: `${m.name} for GTA 6 PC: download and install | aVIary`,
      description: cut(`${m.summary?.en || m.name} How to install ${m.name} on GTA 6 PC: one click with aVIary, or by hand.`.replace(/\s+/g, ' ').trim(), 160),
      head: ld({
        '@type': 'SoftwareApplication', name: m.name, url, applicationCategory: 'GameApplication', applicationSubCategory: 'Game mod',
        operatingSystem: 'Windows 10, Windows 11', softwareVersion: v.version, ...(v.released ? { datePublished: v.released } : {}),
        ...(pics[0] ? { image: pics[0] } : {}), author: { '@type': 'Person', name: m.author || '?' }, ...(m.license ? { license: m.license } : {}),
        description: m.summary?.en || '', offers: { '@type': 'Offer', price: '0', priceCurrency: 'USD' }, sameAs: m.homepage,
      }) + ld({ '@type': 'BreadcrumbList', itemListElement: [['aVIary', SITE], ['GTA 6 mods', SITE + 'mods/'], [m.name, url]].map(([name, u], i) => ({ '@type': 'ListItem', position: i + 1, name, item: u })) }),
      body,
    }))
    result.push([url, v.released || null])
  }
  const groups = Object.entries(CATS).map(([c, name]) => [c, name, mods.filter((m) => m.category?.[0] === c)]).filter(([, , l]) => l.length)
  const rest = mods.filter((m) => !CATS[m.category?.[0]])
  if (rest.length) groups.push(['other', 'Other', rest])
  write('mods', page({
    url: SITE + 'mods/', up: '../', title: `GTA 6 mods for PC: all ${mods.length} mods | aVIary`,
    description: `${mods.length} free, open-source GTA 6 (GTA VI) mods for PC: gameplay, characters, vehicles, radio, co-op, trainers and tools. Checked by a person, installed with one click.`,
    body: `<p class="crumbs small"><a href="../">aVIary</a> / GTA 6 mods</p>
<h1>GTA 6 mods for PC</h1>
<p>All ${mods.length} mods in aVIary's list, most popular first. Every download comes from its author's own release, and a person looked at each mod before it went in. <a href="../#mods">Search and filter</a> them on the front page, or read <a href="../guide/">how to install GTA 6 mods</a>.</p>
<p>${groups.map(([c, name, l]) => `<a href="#${c}">${esc(name)}</a> (${l.length})`).join(' · ')}</p>
${groups.map(([c, name, l]) => `<h2 id="${c}">${esc(name)}</h2>\n<ul class="list">${l.map((m) => item(m, '')).join('\n')}</ul>`).join('\n')}`,
  }))
  return result
}

console.log(`site built: ${mods.length} mods, ${releasesHtml ? 'changelog included' : 'no changelog'}`)
