// Hands a link to the aVIary app: ?mod=<id> or ?list=<code>. Reads nothing else, stores nothing.
(function () {
  var q = new URLSearchParams(location.search);
  var mod = (q.get('mod') || '').toLowerCase();
  var list = (q.get('list') || '').replace(/^(AVIARY-)?LIST:/i, '');
  var title = document.getElementById('title');
  var what = document.getElementById('what');
  var btn = document.getElementById('open');
  var target = null;
  // Browsers drop links to apps that are longer than this.
  var MAX = 2000;

  function b64(text) {
    return atob(text.replace(/-/g, '+').replace(/_/g, '/'));
  }
  function open(url) {
    btn.href = url;
    location.href = url;
  }
  function describe(name, count) {
    title.textContent = name || 'Mod list';
    what.textContent = count + (count === 1 ? ' mod' : ' mods') + '. aVIary shows what you already have and what it would install.';
  }
  // Short links (z2...) are compressed. Up to about 25 mods they go to the app in the long form, which
  // every aVIary version reads; longer lists go as they are and need aVIary 0.1.15.
  function openShort(code) {
    var packed = Uint8Array.from(b64(code.slice(2)), function (c) { return c.charCodeAt(0); });
    var stream = new Blob([packed]).stream().pipeThrough(new DecompressionStream('deflate'));
    return new Response(stream).json().then(function (d) {
      var mods = (d.o || []).map(function (id) { return { id: id, name: '', source: 'official' }; }).concat(d.x || []);
      describe(d.n, mods.length);
      var bytes = new TextEncoder().encode(JSON.stringify({ aviary_modlist: 1, name: d.n, build: d.b || '', mods: mods }));
      var long = 'aviary://list/' + btoa(String.fromCharCode.apply(null, bytes)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
      if (long.length <= MAX) return long;
      what.textContent += ' A list this long needs aVIary 0.1.15 or newer.';
      return 'aviary://list/' + code;
    });
  }

  if (/^[a-z0-9][a-z0-9._-]{0,63}$/.test(mod)) {
    target = 'aviary://mod/' + mod;
    what.textContent = 'This opens the mod in aVIary.';
    fetch('https://raw.githubusercontent.com/CrumbleCode/aVIary-registry/published/index.json')
      .then(function (r) { return r.json(); })
      .then(function (idx) {
        var m = (idx.mods || []).filter(function (x) { return x.id === mod; })[0];
        if (!m) return;
        title.textContent = m.name;
        what.textContent = (m.summary && (m.summary.en || '')) + ' By ' + m.author + '.';
        var img = (m.images || [])[0];
        if (img && (img.indexOf('https://raw.githubusercontent.com/') === 0 || img.indexOf('https://git.gtahub.st/') === 0)) {
          var shot = document.getElementById('shot');
          shot.src = img;
          shot.hidden = false;
        }
      })
      .catch(function () {});
  } else if (/^z2[A-Za-z0-9_-]{8,20000}$/.test(list)) {
    what.textContent = 'A mod list for aVIary.';
    var direct = 'aviary://list/' + list;
    // `Promise.resolve().then`: an old browser without DecompressionStream still opens the app.
    Promise.resolve(list).then(openShort).catch(function () { return direct; }).then(open);
    return;
  } else if (/^[A-Za-z0-9_-]{8,20000}$/.test(list)) {
    target = 'aviary://list/' + list;
    try {
      var data = JSON.parse(decodeURIComponent(escape(b64(list))));
      describe(data.name, (data.mods || []).length);
    } catch (e) {
      what.textContent = 'A mod list for aVIary.';
    }
  }
  if (!target) {
    title.textContent = 'This link is incomplete';
    what.textContent = 'Ask whoever shared it for the full link.';
    btn.hidden = true;
    return;
  }
  open(target);
})();
