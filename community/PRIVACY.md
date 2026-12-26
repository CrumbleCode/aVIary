# Comments and votes: what is kept

This is about the comments and the "Does it work for you?" votes in aVIary. You can use aVIary without
them, and reading them needs no account.

**When you sign in** with GitHub, Discord or Fluxer, that site tells the service your account number, your
name and (GitHub) how old the account is. Kept are your name, the site, and a keyed hash of the account
number, so that you stay the same person the next time. The number itself is not kept. Your e-mail address
is never asked for, and the access that the site gives is thrown away right after reading your name.

**When you write**, the comment is kept with your name, the time, the build and the version of the mod.
Everybody can read it. An automatic check by a language model (Workers AI, at Cloudflare) reads the text of
the comment, without your name, to hide insults and spam. A person can look at it afterwards.

**When you vote**, your copy of aVIary sends a random number that it made itself, so that you have one vote.
It is not tied to your account or your name. Against ballot stuffing, a keyed hash of your connection's
address is kept for a day; the address itself is not kept.

**Where.** The service runs at Cloudflare, which handles the connection as it does for any website. Nothing
is sold, there are no ads, and there is no tracking.

**Removing.** You can remove each of your comments, and under Settings > Comments your account with all
comments at once. That happens right away and cannot be undone. One exception: if you were blocked, the
hash stays, so that the block stays too. Votes can be taken back with the same button.

Questions: [open an issue](https://github.com/CrumbleCode/aVIary/issues).
