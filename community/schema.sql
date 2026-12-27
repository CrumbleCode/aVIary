-- Comments and "works / does not work" votes for aVIary. Runs on Cloudflare D1.
-- No e-mail addresses, no account numbers, no IP addresses: `id` and `voter` are keyed hashes.

CREATE TABLE IF NOT EXISTS users (
  id TEXT PRIMARY KEY,
  provider TEXT NOT NULL,
  name TEXT NOT NULL,
  admin INTEGER NOT NULL DEFAULT 0,
  banned INTEGER NOT NULL DEFAULT 0,
  created INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
  token TEXT PRIMARY KEY,
  user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  expires INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS sessions_user ON sessions(user);

-- A sign-in on its way: from the browser to the site and back to the app.
CREATE TABLE IF NOT EXISTS logins (
  state TEXT PRIMARY KEY,
  provider TEXT NOT NULL,
  challenge TEXT NOT NULL,
  verifier TEXT NOT NULL,
  code TEXT,
  user TEXT REFERENCES users(id) ON DELETE CASCADE,
  expires INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS logins_code ON logins(code);

-- status: shown | hidden. checked: 0 = the moderation still has to look, 1 = done.
-- review: 1 = a person has to decide.
CREATE TABLE IF NOT EXISTS comments (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  mod TEXT NOT NULL,
  user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  body TEXT NOT NULL,
  build TEXT,
  version TEXT,
  created INTEGER NOT NULL,
  status TEXT NOT NULL DEFAULT 'shown',
  checked INTEGER NOT NULL DEFAULT 0,
  tries INTEGER NOT NULL DEFAULT 0,
  review INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS comments_mod ON comments(mod, status, id);
CREATE INDEX IF NOT EXISTS comments_user ON comments(user, created);
CREATE INDEX IF NOT EXISTS comments_checked ON comments(checked, id);
CREATE INDEX IF NOT EXISTS comments_review ON comments(review, id);

CREATE TABLE IF NOT EXISTS reports (
  comment INTEGER NOT NULL REFERENCES comments(id) ON DELETE CASCADE,
  user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created INTEGER NOT NULL,
  PRIMARY KEY (comment, user)
);
CREATE INDEX IF NOT EXISTS reports_user ON reports(user);

CREATE TABLE IF NOT EXISTS votes (
  mod TEXT NOT NULL,
  build TEXT NOT NULL,
  voter TEXT NOT NULL,
  works INTEGER NOT NULL,
  version TEXT,
  updated INTEGER NOT NULL,
  PRIMARY KEY (mod, build, voter)
);

-- Counts votes per connection for one day, against ballot stuffing. Emptied by the scheduled job.
CREATE TABLE IF NOT EXISTS vote_log (
  who TEXT NOT NULL,
  mod TEXT NOT NULL,
  at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS vote_log_who ON vote_log(who, at);

-- Favourites. `voter` is the same keyed hash as for votes: one copy of aVIary, one favourite per mod.
CREATE TABLE IF NOT EXISTS favorites (
  mod TEXT NOT NULL,
  voter TEXT NOT NULL,
  created INTEGER NOT NULL,
  PRIMARY KEY (mod, voter)
);

-- How many favourites each mod has, so that nobody has to count them again.
CREATE TABLE IF NOT EXISTS favorite_totals (
  mod TEXT PRIMARY KEY,
  n INTEGER NOT NULL
);

-- All totals as one text, written by the scheduled job: aVIary asks for it at every start, and this is one row.
CREATE TABLE IF NOT EXISTS favorite_list (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  body TEXT NOT NULL,
  at INTEGER NOT NULL
);

-- Which copies gave a favourite from one connection today, against ballot stuffing. Emptied by the scheduled job.
CREATE TABLE IF NOT EXISTS favorite_log (
  who TEXT NOT NULL,
  mod TEXT NOT NULL,
  voter TEXT NOT NULL,
  at INTEGER NOT NULL,
  PRIMARY KEY (who, mod, voter)
);
CREATE INDEX IF NOT EXISTS favorite_log_at ON favorite_log(at);
