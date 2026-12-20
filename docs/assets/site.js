// aVIary site: live mod list (Discover), latest release + changelog, the four small demos.
// No cookies or analytics. Requests: the public mod list (raw.githubusercontent.com), mod pictures (GitHub, git.gtahub.st)
// and the public releases of the app (api.github.com).
(function () {
  'use strict';
  var reduce = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  var $ = function (s, r) { return (r || document).querySelector(s); };
  var $$ = function (s, r) { return Array.prototype.slice.call((r || document).querySelectorAll(s)); };
  var el = function (tag, cls, text) { var e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };
  var wait = function (ms) { return new Promise(function (r) { setTimeout(r, ms); }); };
  var fmtDate = function (iso) { return new Date(iso).toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year: 'numeric' }); };

  // ---- table of contents: mark the section you're in ----
  var tocLinks = $$('.toc a');
  if ('IntersectionObserver' in window && tocLinks.length) {
    var io = new IntersectionObserver(function (entries) {
      entries.forEach(function (e) {
        if (!e.isIntersecting) return;
        tocLinks.forEach(function (a) { a.classList.toggle('here', a.getAttribute('href') === '#' + e.target.id); });
      });
    }, { rootMargin: '-20% 0px -70% 0px' });
    $$('main section[id]').forEach(function (s) { io.observe(s); });
  }

  // ---- latest release: download button + changelog ----
  fetch('https://api.github.com/repos/CrumbleCode/aVIary/releases?per_page=4', { headers: { Accept: 'application/vnd.github+json' } })
    .then(function (r) { return r.ok ? r.json() : Promise.reject(); })
    .then(function (rels) {
      rels = rels.filter(function (r) { return !r.draft && !r.prerelease; });
      if (!rels.length) return;
      var latest = rels[0];
      var exe = (latest.assets || []).filter(function (a) { return /_x64-setup\.exe$/.test(a.name); })[0];
      $('#dlVersion').textContent = latest.tag_name;
      $('#barVersion').textContent = latest.tag_name;
      if (exe) {
        $('#dlLink').href = exe.browser_download_url;
        $('#dlMeta').textContent = 'Windows 10/11, 64-bit · ' + (exe.size / 1048576).toFixed(1) + ' MB · ' + fmtDate(latest.published_at);
      }
      var box = $('#releases');
      box.textContent = '';
      rels.slice(0, 3).forEach(function (r) {
        var d = el('div', 'rel');
        var h = el('h3', null, r.tag_name);
        h.appendChild(el('span', null, fmtDate(r.published_at)));
        d.appendChild(h);
        var ul = null;
        (r.body || '').split(/\r?\n/).forEach(function (line) {
          line = line.replace(/\*\*|`/g, '').trim();
          if (!line || /^#/.test(line) || /^(Not affiliated|Needs nothing else)/.test(line)) { ul = null; return; }
          if (/^[-*] /.test(line)) {
            if (!ul) { ul = el('ul'); d.appendChild(ul); }
            ul.appendChild(el('li', null, line.slice(2)));
          } else { ul = null; d.appendChild(el('p', null, line)); }
        });
        box.appendChild(d);
      });
      var more = el('p', 'small');
      var a = el('a', null, 'All releases on GitHub');
      a.href = 'https://github.com/CrumbleCode/aVIary/releases';
      more.appendChild(a);
      box.appendChild(more);
    })
    .catch(function () { /* the static links stay */ });

  // ---- available mods: a Discover screen like the app's ----
  var CATS = { gameplay: 'Gameplay', characters: 'Characters', vehicles: 'Vehicles', music: 'Music & radio', camera: 'Camera', coop: 'Co-op', menus: 'Trainers', tools: 'Tools' };
  var GLOWS = ['#5cb8ff', '#9b7bff', '#ffb547', '#3ddc97', '#2ee6d6'];
  var IMG_HOSTS = ['https://raw.githubusercontent.com/', 'https://user-images.githubusercontent.com/', 'https://git.gtahub.st/'];
  var mods = [], byId = {}, buildNames = {}, cat = '', PER_PAGE = 12, page = 0;

  // The highest version, as the app picks it: numbers count as numbers, 1.0.0-beta comes before 1.0.0.
  function compareVersions(a, b) {
    var split = function (s) { return String(s).replace(/^v/, '').split('+')[0]; };
    a = split(a); b = split(b);
    var num = /^\d+\.\d+\.\d+(?=-|$)/, x = num.exec(a), y = num.exec(b);
    if (x && y && x[0] === y[0] && a !== b) { if (a === x[0]) return 1; if (b === y[0]) return -1; }
    return a.localeCompare(b, 'en', { numeric: true });
  }
  function latest(m) {
    var all = m.versions || [], ok = all.filter(function (v) { return v.available !== false; });
    return (ok.length ? ok : all).slice().sort(function (a, b) { return compareVersions(b.version, a.version) || String(b.released).localeCompare(String(a.released)); })[0] || {};
  }
  function images(m) { return (m.images || []).filter(function (u) { return IMG_HOSTS.some(function (h) { return u.indexOf(h) === 0; }); }); }
  function en(t) { return (t && (t.en || t[Object.keys(t)[0]])) || ''; }
  function score(m) { return (m.downloads || 0) + 15 * (m.stars || 0); }
  function created(m) { return m.repo_created || (m.versions || []).map(function (v) { return v.released || ''; }).sort()[0] || ''; }
  function compact(n) { return n >= 1e6 ? (n / 1e6).toFixed(1).replace(/\.0$/, '') + 'M' : n >= 1e3 ? (n / 1e3).toFixed(n >= 1e4 ? 0 : 1).replace(/\.0$/, '') + 'k' : String(n); }
  function hash(s) { var h = 0; for (var i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) | 0; return Math.abs(h); }

  // Artwork for mods without screenshots: a soft two-tone glow over a fine grid with the initial.
  function art(name) {
    var h = hash(name), x = 20 + (h % 50), box = el('div', 'art');
    box.setAttribute('aria-hidden', 'true');
    var g1 = el('div', 'art-glow'); g1.style.background = 'var(--acc)'; g1.style.left = (x - 30) + '%'; g1.style.top = '-20%';
    var g2 = el('div', 'art-glow'); g2.style.background = GLOWS[h % GLOWS.length]; g2.style.right = (x - 40) + '%'; g2.style.bottom = '-35%'; g2.style.opacity = '.4';
    box.appendChild(g1); box.appendChild(g2); box.appendChild(el('div', 'art-grid'));
    box.appendChild(el('span', 'art-glyph', name.replace(/[^A-Za-z0-9]/g, '').slice(0, 1).toUpperCase() || '?'));
    return box;
  }
  function picture(m, cls) {
    var src = images(m)[0];
    if (!src) return art(m.name || '?');
    var i = el('img', cls); i.src = src; i.alt = ''; i.loading = 'lazy'; i.decoding = 'async';
    i.onerror = function () { i.replaceWith(art(m.name || '?')); };
    return i;
  }
  function badges(m, limit) {
    var box = el('div', 'badges'), b = latest(m).builds || {}, keys = Object.keys(b);
    var groups = {};
    keys.forEach(function (k) { (groups[b[k]] = groups[b[k]] || []).push(buildNames[k] || k); });
    var label = { works: 'Works with ', untested: 'Not yet tested with ', broken: "Doesn't work with " };
    Object.keys(groups).filter(function (st) { return st !== 'untested'; }).forEach(function (st) {
      var names = groups[st], shown = limit && names.length > limit ? names.slice(0, limit).join(', ') + ' +' + (names.length - limit) : names.join(', ');
      box.appendChild(el('span', 'badge ' + (label[st] ? st : 'plain'), (label[st] || st + ': ') + shown));
    });
    return box;
  }
  function openLink(m, cls, text) { var a = el('a', cls, text || 'Open in aVIary'); a.href = 'open/?mod=' + encodeURIComponent(m.id); return a; }

  // A real link to the mod's own page; a plain click shows the same in a dialog.
  function modLink(m, cls, text) {
    var a = el('a', cls, text); a.href = 'mods/' + encodeURIComponent(m.id) + '/';
    a.addEventListener('click', function (e) {
      if (e.button || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
      e.preventDefault(); showMod(m.id);
    });
    return a;
  }

  function card(m) {
    var li = el('li'), c = el('article', 'card'), v = latest(m);
    var open = modLink(m, 'card-open'); open.setAttribute('aria-label', 'About ' + m.name);
    open.appendChild(picture(m, 'card-img'));
    var body = el('div', 'card-body');
    var t = modLink(m, 'card-title', m.name);
    body.appendChild(t);
    body.appendChild(el('span', 'by', 'by ' + (m.author || '?') + (v.version ? ' · ' + v.version : '') + (m.kind === 'framework' ? ' · framework' : '')));
    body.appendChild(el('p', 'sum', en(m.summary)));
    body.appendChild(badges(m, 2));
    var foot = el('div', 'card-foot');
    foot.appendChild(el('span', 'stat', m.downloads ? compact(m.downloads) + ' downloads' : ''));
    foot.appendChild(openLink(m, 'btn btn-acc sm', 'Install'));
    c.appendChild(open); c.appendChild(body); c.appendChild(foot); li.appendChild(c);
    return li;
  }

  // The featured mod: one of the five most popular mods with a picture, a different one each day.
  function featured() {
    var top = mods.filter(function (m) { return images(m).length; }).slice(0, 5);
    var box = $('#featured'); box.textContent = '';
    if (!top.length) return;
    var m = top[Math.floor(Date.now() / 864e5) % top.length];
    var a = el('div', 'feature-art'); a.appendChild(picture(m)); box.appendChild(a);
    var b = el('div', 'feature-body');
    b.appendChild(el('span', 'eyebrow', 'Featured'));
    b.appendChild(el('h3', null, m.name));
    b.appendChild(el('p', null, en(m.summary)));
    b.appendChild(badges(m, 3));
    var row = el('div', 'actions');
    row.appendChild(openLink(m, 'btn btn-acc', 'Install'));
    var view = modLink(m, 'btn btn-ghost', 'View →');
    row.appendChild(view); b.appendChild(row); box.appendChild(b);
  }

  fetch('https://raw.githubusercontent.com/CrumbleCode/aVIary-registry/published/index.json')
    .then(function (r) { return r.ok ? r.json() : Promise.reject(); })
    .then(function (idx) {
      (idx.builds || []).forEach(function (b) { buildNames[b.id] = b.name; });
      mods = (idx.mods || []).slice().sort(function (a, b) { return score(b) - score(a) || a.name.localeCompare(b.name); });
      mods.forEach(function (m) { byId[m.id] = m; });
      $('#modCount').textContent = mods.length + ' mods';
      var cats = {};
      mods.forEach(function (m) { (m.category || []).forEach(function (c) { cats[c] = 1; }); });
      Object.keys(CATS).filter(function (c) { return cats[c]; }).forEach(function (c) {
        var b = el('button', 'chip', CATS[c]); b.type = 'button'; b.setAttribute('data-cat', c); b.setAttribute('aria-pressed', 'false');
        $('#cats').appendChild(b);
      });
      Object.keys(buildNames).forEach(function (b) {
        var o = el('option', null, buildNames[b]); o.value = b; $('#build').appendChild(o);
      });
      if (idx.generated) $('#listMeta').textContent = 'List last published ' + fmtDate(idx.generated) + '.';
      featured();
      render();
      fromHash();
    })
    .catch(function () {
      var g = $('#modGrid'); g.textContent = '';
      var li = el('li', 'muted');
      li.appendChild(document.createTextNode('Couldn\'t load the list right now. It\'s also on '));
      var a = el('a', null, 'GitHub'); a.href = 'https://github.com/CrumbleCode/aVIary-registry/tree/main/mods';
      li.appendChild(a); g.appendChild(li);
    });

  function render() {
    var q = $('#q').value.trim().toLowerCase(), build = $('#build').value, sort = $('#sort').value;
    var hits = mods.filter(function (m) {
      if (q && [m.name, m.author, en(m.summary)].concat(m.category || []).join(' ').toLowerCase().indexOf(q) < 0) return false;
      if (cat && (m.category || []).indexOf(cat) < 0) return false;
      if (build && !(latest(m).builds || {})[build]) return false;
      return true;
    });
    if (sort === 'new') hits.sort(function (a, b) { return created(b).localeCompare(created(a)); });
    else if (sort === 'updated') hits.sort(function (a, b) { return (latest(b).released || '').localeCompare(latest(a).released || ''); });
    else if (sort === 'name') hits.sort(function (a, b) { return a.name.localeCompare(b.name, 'en', { sensitivity: 'base' }); });
    var pages = Math.max(1, Math.ceil(hits.length / PER_PAGE));
    if (page >= pages) page = pages - 1;
    var g = $('#modGrid'); g.textContent = '';
    hits.slice(page * PER_PAGE, page * PER_PAGE + PER_PAGE).forEach(function (m) { g.appendChild(card(m)); });
    if (!hits.length) g.appendChild(el('li', 'muted', 'Nothing matches that.'));
    pager(pages, hits.length);
  }

  // Page buttons under the grid: 1 2 3 … with the current page, its neighbours, first and last.
  function pager(pages, total) {
    var nav = $('#pager');
    nav.textContent = '';
    nav.hidden = pages < 2;
    if (pages < 2) return;
    function btn(label, to, opts) {
      var bt = el('button', opts && opts.cls, label);
      bt.type = 'button';
      if (opts && opts.aria) bt.setAttribute('aria-label', opts.aria);
      if (to === page && !(opts && opts.arrow)) bt.setAttribute('aria-current', 'page');
      bt.disabled = to < 0 || to >= pages || (to === page && !(opts && opts.arrow));
      bt.addEventListener('click', function () {
        page = to; render();
        var top = $('#mods .dtools').getBoundingClientRect().top;
        if (top < 0) $('#mods .dtools').scrollIntoView({ block: 'start' });
      });
      nav.appendChild(bt);
    }
    btn('‹', page - 1, { cls: 'arrow', arrow: true, aria: 'Previous page' });
    var last = -1;
    for (var p = 0; p < pages; p++) {
      if (p === 0 || p === pages - 1 || Math.abs(p - page) <= 1) {
        if (last >= 0 && p - last > 1) nav.appendChild(el('span', 'gap', '…'));
        btn(String(p + 1), p);
        last = p;
      }
    }
    btn('›', page + 1, { cls: 'arrow', arrow: true, aria: 'Next page' });
    nav.appendChild(el('span', 'range mono', (page * PER_PAGE + 1) + '–' + Math.min(total, page * PER_PAGE + PER_PAGE) + ' of ' + total));
  }
  ['#q', '#build', '#sort'].forEach(function (s) { $(s).addEventListener('input', function () { page = 0; render(); }); });
  $('#cats').addEventListener('click', function (e) {
    var b = e.target.closest('.chip'); if (!b) return;
    cat = b.getAttribute('data-cat') || '';
    $$('.chip', $('#cats')).forEach(function (c) { var on = c === b; c.classList.toggle('on', on); c.setAttribute('aria-pressed', on ? 'true' : 'false'); });
    page = 0; render();
  });

  // ---- one mod, in a dialog: pictures, what it does, how to use it, builds ----
  var mv = $('#modView');
  function plain(s) { return String(s || '').replace(/\*\*|__|`/g, '').replace(/\[([^\]]+)\]\([^)]+\)/g, '$1'); }
  function showMod(id) {
    var m = byId[id];
    if (!m || !mv || !mv.showModal) { if (m) location.href = 'open/?mod=' + encodeURIComponent(id); return; }
    var v = latest(m), pics = images(m), body = $('#mvBody');
    body.textContent = '';
    var banner = el('div', 'mv-banner'); banner.appendChild(picture(m)); body.appendChild(banner);
    var head = el('div', 'mv-head');
    var h = el('h3', null, m.name); h.id = 'mvName'; head.appendChild(h);
    head.appendChild(el('span', 'by', 'by ' + (m.author || '?') + (v.version ? ' · version ' + v.version : '')));
    head.appendChild(badges(m));
    body.appendChild(head);
    var main = el('div', 'mv-main'), text = el('div'), side = el('aside', 'mv-side');
    if (pics.length) {
      var gal = el('div', 'mv-gallery'), shot = el('div', 'mv-shot'), big = el('img'), thumbs = el('div', 'mv-thumbs');
      big.alt = m.name + ' screenshot'; big.src = pics[0]; shot.appendChild(big); gal.appendChild(shot);
      if (pics.length > 1) {
        pics.forEach(function (src, i) {
          var b = el('button'); b.type = 'button'; b.setAttribute('aria-label', 'Picture ' + (i + 1));
          b.setAttribute('aria-current', i === 0 ? 'true' : 'false');
          var t = el('img'); t.src = src; t.alt = ''; t.loading = 'lazy'; b.appendChild(t);
          b.addEventListener('click', function () {
            big.src = src;
            $$('button', thumbs).forEach(function (x) { x.setAttribute('aria-current', x === b ? 'true' : 'false'); });
          });
          thumbs.appendChild(b);
        });
        gal.appendChild(thumbs);
      }
      text.appendChild(gal);
    }
    var sec = function (title, s) { if (!s) return; text.appendChild(el('h4', null, title)); text.appendChild(el('p', null, plain(s))); };
    sec('What it does', [en(m.summary), en(m.description)].filter(Boolean).join('\n\n'));
    sec('How to use it', en(m.how_to_use));
    var log = plain(en(v.changelog));
    if (log) sec('New in ' + v.version, log.length > 700 ? log.slice(0, 700).replace(/\s+\S*$/, '') + ' …' : log);
    side.appendChild(openLink(m, 'btn btn-acc', 'Install with aVIary'));
    var site = 'GitHub'; try { var h = new URL(m.homepage).hostname; if (h !== 'github.com') site = h; } catch (e) {}
    var gh = el('a', 'btn btn-ghost', 'Project on ' + site); gh.href = m.homepage || '#'; gh.rel = 'noopener'; side.appendChild(gh);
    var dl = el('dl');
    var row = function (k, val) { if (!val) return; dl.appendChild(el('dt', null, k)); dl.appendChild(el('dd', null, val)); };
    row('Builds', Object.keys(v.builds || {}).map(function (b) { return buildNames[b] || b; }).join(', '));
    row('Category', (m.category || []).map(function (c) { return CATS[c] || c; }).join(', '));
    row('Needs', (m.requires || []).map(function (r) { return (byId[r.id] ? byId[r.id].name : r.id) + (r.min ? ' ' + r.min + '+' : ''); }).join(', '));
    row("Can't run with", (m.conflicts || []).map(function (c) { return byId[c] ? byId[c].name : c; }).join(', '));
    row('Keys', ((m.claims && m.claims.hotkeys) || []).join(', '));
    row('Released', v.released ? fmtDate(v.released) : '');
    row('Downloads', m.downloads ? compact(m.downloads) : '');
    row('License', m.license);
    side.appendChild(dl);
    main.appendChild(text); main.appendChild(side); body.appendChild(main);
    if (!mv.open) mv.showModal();
    mv.scrollTop = 0;
    if (location.hash !== '#mod=' + id) history.replaceState(null, '', '#mod=' + id);
  }
  function fromHash() { var m = /^#mod=([\w.-]+)$/.exec(location.hash); if (m) showMod(m[1]); }
  if (mv) {
    mv.addEventListener('click', function (e) {
      if (e.target.closest('[data-mv="close"]') || e.target === mv) mv.close();
    });
    mv.addEventListener('close', function () { if (/^#mod=/.test(location.hash)) history.replaceState(null, '', '#mods'); });
    window.addEventListener('hashchange', fromHash);
  }

  // ---- lightbox for the screenshots ----
  var lb = $('#lightbox');
  var shots = $$('[data-lightbox]');
  if (lb && lb.showModal && shots.length) {
    var lbImg = $('#lbImg'), cur = 0;
    var show = function (i) {
      cur = (i + shots.length) % shots.length;
      var a = shots[cur], thumb = $('img', a);
      lbImg.classList.add('loading');
      lbImg.onload = function () { lbImg.classList.remove('loading'); };
      lbImg.src = a.getAttribute('href');
      lbImg.alt = thumb ? thumb.alt : '';
      $('#lbCap').textContent = a.getAttribute('data-caption') || '';
      $('#lbNum').textContent = (cur + 1) + ' / ' + shots.length;
      new Image().src = shots[(cur + 1) % shots.length].getAttribute('href'); // preload the next one
    };
    shots.forEach(function (a, i) {
      a.addEventListener('click', function (e) {
        if (e.ctrlKey || e.metaKey || e.shiftKey || e.button !== 0) return; // keep "open in new tab"
        e.preventDefault();
        show(i);
        lb.showModal();
      });
    });
    lb.addEventListener('click', function (e) {
      var act = e.target.closest('[data-lb]');
      if (act) { var k = act.getAttribute('data-lb'); if (k === 'close') lb.close(); else show(cur + (k === 'next' ? 1 : -1)); return; }
      if (e.target === lb || e.target.tagName === 'FIGURE') lb.close(); // click next to the image
    });
    lb.addEventListener('keydown', function (e) {
      if (e.key === 'ArrowRight') show(cur + 1);
      else if (e.key === 'ArrowLeft') show(cur - 1);
    });
    var x0 = null;
    lb.addEventListener('touchstart', function (e) { x0 = e.touches[0].clientX; }, { passive: true });
    lb.addEventListener('touchend', function (e) {
      if (x0 == null) return;
      var dx = e.changedTouches[0].clientX - x0; x0 = null;
      if (Math.abs(dx) > 50) show(cur + (dx < 0 ? 1 : -1));
    });
    lb.addEventListener('close', function () { lbImg.removeAttribute('src'); });
  }

  // ---- copy button ----
  $$('[data-copy]').forEach(function (b) {
    b.addEventListener('click', function () {
      navigator.clipboard.writeText($('#' + b.getAttribute('data-copy')).textContent).then(function () {
        b.textContent = 'Copied'; setTimeout(function () { b.textContent = 'Copy'; }, 1500);
      });
    });
  });

  // ---- demos: loop while visible ----
  var CODE = 'AVIARY-LIST:eyJhdmlhcnlfbW9kbGlzdCI6MSwibmFtZSI6IkNvLW9wIG5pZ2h0IiwibW9kcyI6W3siaWQiOiJ2aS1tcCJ9XX0';
  var demos = {
    install: async function (st, alive) {
      var btn = $('[data-el=btn]', st), bar = $('[data-el=progress]', st), fill = $('i', bar), toast = $('[data-el=toast]', st), cur = $('[data-el=cursor]', st);
      while (alive()) {
        btn.textContent = 'Install'; btn.className = 'mock-btn';
        bar.classList.remove('on'); fill.style.transition = 'none'; fill.style.width = '0';
        toast.classList.remove('on');
        cur.style.transition = 'none';
        cur.style.transform = 'translate(' + st.clientWidth * 0.2 + 'px,' + st.clientHeight * 0.9 + 'px)';
        await wait(600); if (!alive()) return;
        var s = st.getBoundingClientRect(), r = btn.getBoundingClientRect();
        cur.style.transition = '';
        cur.style.transform = 'translate(' + (r.left - s.left + r.width * 0.45) + 'px,' + (r.top - s.top + r.height * 0.5) + 'px)';
        await wait(1000); if (!alive()) return;
        btn.classList.add('pressed'); await wait(150); btn.classList.remove('pressed');
        btn.textContent = 'Installing'; btn.classList.add('done');
        bar.classList.add('on'); void fill.offsetWidth;
        fill.style.transition = 'width 1.4s ease-in-out'; fill.style.width = '100%';
        await wait(1500); if (!alive()) return;
        btn.textContent = 'On'; toast.classList.add('on');
        await wait(2600);
      }
    },
    lists: async function (st, alive) {
      var name = $('[data-el=listname]', st);
      var sets = [['Story mode', ['kerosene', 'radio', 'sunburn']], ['Co-op night', ['vimp', 'radio']], ['Car meet', ['stance', 'radio', 'sunburn']]];
      for (var i = 0; alive(); i++) {
        var set = sets[i % sets.length];
        name.textContent = set[0]; name.classList.add('flash');
        $$('li', st).forEach(function (li) {
          var on = set[1].indexOf(li.getAttribute('data-mod')) >= 0;
          $('.switch', li).classList.toggle('on', on); li.classList.toggle('off', !on);
        });
        await wait(400); name.classList.remove('flash');
        await wait(2200);
      }
    },
    share: async function (st, alive) {
      var code = $('[data-el=code]', st), dlg = $('[data-el=dialog]', st), post = $('.mock-post', st);
      while (alive()) {
        code.textContent = ''; dlg.classList.remove('on'); post.classList.remove('back');
        await wait(500);
        for (var i = 0; i <= CODE.length && alive(); i += 4) { code.textContent = CODE.slice(0, i); await wait(30); }
        await wait(800); if (!alive()) return;
        post.classList.add('back'); dlg.classList.add('on');
        await wait(3800);
      }
    },
    updates: async function (st, alive) {
      var all = $('[data-el=all]', st), pills = $$('[data-el=u]', st), ems = $$('em[data-to]', st);
      var from = ems.map(function (e) { return e.textContent; });
      while (alive()) {
        all.textContent = 'Update all (3)'; all.className = 'mock-btn';
        pills.forEach(function (p) { p.classList.remove('gone'); });
        ems.forEach(function (e, i) { e.textContent = from[i]; e.classList.remove('new'); });
        await wait(1500); if (!alive()) return;
        all.classList.add('pressed'); await wait(150); all.classList.remove('pressed');
        all.textContent = 'Updating'; all.classList.add('done');
        for (var i = 0; i < ems.length && alive(); i++) {
          await wait(600);
          pills[i].classList.add('gone'); ems[i].textContent = ems[i].getAttribute('data-to'); ems[i].classList.add('new');
        }
        all.textContent = 'Up to date';
        await wait(2500);
      }
    }
  };
  // With "reduce motion" on, show the end state and don't animate.
  var still = {
    install: function (st) { $('[data-el=btn]', st).textContent = 'On'; $('[data-el=toast]', st).classList.add('on'); $('[data-el=cursor]', st).style.display = 'none'; },
    lists: function (st) { $$('li', st).forEach(function (li) { var on = ['kerosene', 'radio', 'sunburn'].indexOf(li.getAttribute('data-mod')) >= 0; $('.switch', li).classList.toggle('on', on); li.classList.toggle('off', !on); }); },
    share: function (st) { $('[data-el=code]', st).textContent = CODE; $('[data-el=dialog]', st).classList.add('on'); $('.mock-post', st).classList.add('back'); },
    updates: function (st) { $$('[data-el=u]', st).forEach(function (p) { p.classList.add('gone'); }); $$('em[data-to]', st).forEach(function (e) { e.textContent = e.getAttribute('data-to'); e.classList.add('new'); }); $('[data-el=all]', st).textContent = 'Up to date'; }
  };
  $$('[data-demo]').forEach(function (st) {
    var kind = st.getAttribute('data-demo');
    if (reduce || !('IntersectionObserver' in window)) { still[kind](st); return; }
    var visible = false, running = false;
    var start = function () {
      if (running || !visible || document.hidden) return;
      running = true;
      demos[kind](st, function () { return visible && !document.hidden; }).then(function () { running = false; start(); });
    };
    new IntersectionObserver(function (es) { visible = es[0].isIntersecting; start(); }, { threshold: 0.4 }).observe(st);
    document.addEventListener('visibilitychange', start);
  });
})();
