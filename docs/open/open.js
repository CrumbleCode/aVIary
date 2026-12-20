// Hands a link to the aVIary app: ?mod=<id> or ?list=<code>. Reads nothing else, stores nothing.
(function () {
  var q = new URLSearchParams(location.search);
  var mod = (q.get('mod') || '').toLowerCase();
  var list = (q.get('list') || '').replace(/^AVIARY-LIST:/i, '');
  var title = document.getElementById('title');
  var what = document.getElementById('what');
  var btn = document.getElementById('open');
  var target = null;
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
  } else if (/^[A-Za-z0-9_-]{8,20000}$/.test(list)) {
    target = 'aviary://list/' + list;
    try {
      var b64 = list.replace(/-/g, '+').replace(/_/g, '/');
      var data = JSON.parse(decodeURIComponent(escape(atob(b64))));
      title.textContent = data.name || 'Mod list';
      what.textContent = (data.mods || []).length + ' mods. aVIary shows what you already have and what it would install.';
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
  btn.href = target;
  location.href = target;
})();
