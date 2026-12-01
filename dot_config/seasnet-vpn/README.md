# SEASnet VPN lifetime

`ssh seasnet` reaches cs35l.seas.ucla.edu through a userspace UCLA VPN
(openconnect + ocproxy) that forwards only that host's port 22. Other SSH hosts
and system traffic use their normal connections.

## Who can start it

A foreground command on a terminal, typed by you or run by an agent in its pty:
`seasnet-vpn start`, or `ssh seasnet` / `relayctl …` when the VPN is down. That
opens the **UCLA VPN Sign-In** window on the current Space: a Touch ID card, or UCLA's
pages where that can't work (see below). Cancel, Esc, ⌘W or Ctrl-C in the terminal cancels
at once; an unfinished login times out after 5 minutes and the window closes. Login progress and refusals
are written to your terminal even when the caller hides ssh's stderr, which
relayctl does.

Everything else rides an existing tunnel or fails at once with a one-line
reason, and never opens the login window. That covers:

- Mutagen
- background jobs (`ssh seasnet &`)
- BatchMode
- anything with no controlling terminal

An ssh whose `ConnectTimeout` is shorter than a login is refused too, rather
than killed halfway through Duo; run `seasnet-vpn start` first. An agent whose
shell has no terminal (a plain subprocess rather than a pty) falls under "no
controlling terminal" and is refused.

After a failed or cancelled login, SSH stops reopening the login for 1, 2, 4,
… up to 30 minutes. `seasnet-vpn start` always tries right away.

## The sign-in window

**Touch ID card.** It says what asked (`ssh seasnet`, `relayctl …` or
`seasnet-vpn start`, and the agent or space when that is certain) and takes your
fingerprint in the window itself. Every step at UCLA's VPN server comes from this
Mac; vlt does only the IdP part (password and Duo):

1. Alongside the card, the web window starts hidden. It opens the VPN server's login
   and stops at UCLA's IdP: that page is not loaded, and its URL (the server's SAML
   request) is the one thing it reports. It keeps the server's cookies.
2. Your touch signs that IdP URL, and vlt signs in there with password and Duo.
3. vlt answers with the IdP's signed-in form. The hidden window posts it to the VPN
   server, as the IdP's own page would, and runs the server's pages from there
   unseen until the one request openconnect waits for on `[::1]:29786`. The card
   then closes.

UCLA's server refuses a login that it opened for one address and that another
address finishes; that is why vlt (in Cloudflare) never talks to it.

The fingerprint is enforced by the Secure Enclave: the approval key signs only
after a match, has no password path, and stops working if the enrolled
fingerprints change. vlt accepts a login only with its signature over a one-time
challenge and that exact IdP URL (`vlt-vpn-login-v2`; v1, over the VPN server's
login URL, is retired). Set up once, or again after changing fingerprints:

- `seasnet-vpn approve-key --create` makes the key and prints its public half;
  enroll that in vlt. It never overwrites a key; `--create --replace` makes a new
  one and keeps the old file aside.
- `seasnet-vpn approve-key --show` prints the public half again.

The key file is `~/.local/share/seasnet-vpn/approve-key.json` (mode 600). It works
on this Mac only, and only with your finger.

A vlt login is sent once. After it fails, or its answer is lost, there is no Retry:
run the command again to start fresh. The same goes when the VPN server doesn't
take the form the hidden window posted (it refuses, goes quiet, or openconnect
stopped waiting): the card says which, with no web window, because that login is
used up. Cancelling a vlt login already sent doesn't stop it at UCLA, but this Mac
won't connect; the terminal says so. If it is unclear whether the result reached
openconnect, `seasnet-vpn` checks whether openconnect moved on, and otherwise ends
the attempt.

**Web sign-in.** When a touch can't do it, the hidden window comes up in the same
place, for the same login, and the terminal says why in one line. It goes on from
the IdP page it stopped at only while vlt never took that request to UCLA (the IdP
refuses a SAML request it has already seen); otherwise, or if it never got there,
it opens the VPN server's login again, with the same cookies, for a fresh one. That happens
by itself when there is no key or it no longer works, Touch ID is unavailable (lid
closed), the hidden window couldn't reach the IdP, or vlt can't be reached, has no
valid VPN credentials, doesn't know the key, refuses, needs you to act (then `vlt
vpn reset`), or answers with something other than a sign-in for this VPN server.
Otherwise it is the **Sign in here instead** button: wrong finger, locked or
interrupted Touch ID, a failed login, a rate limit, or a lost answer from vlt.

- Password and Duo push work there. Passkeys, security keys and Touch ID don't:
  they need an Apple entitlement. ⌘\ may fill from 1Password.
- Once UCLA's VPN server has the sign-in, its own pages run behind the Connecting
  panel and are never shown. The window hides in the same callback that gives it
  the login result, and nothing loads after that.
- `~/.local/state/seasnet-vpn/signin-trace.log` keeps the last three attempts' steps,
  hidden ones included (reaching the IdP, posting vlt's form): verdict, method,
  host, a known path or "other", status and time. No queries, tokens, form values
  or page text.
- Only HTTPS on `ucla.edu` and Duo's `api-*.duosecurity.com` opens, plus the one
  `localhost:29786` request. Anything else, pop-ups included, is blocked with a
  message.
- It remembers nothing: no cookies, no Duo "remember this device". A remembered
  session could let a later login finish with nobody there. An earlier build's
  store is never read.
- It is a separate process with neither the approval key nor vlt, and the card
  never creates a web view. The card gets only the IdP URL to sign; the web window
  gets only vlt's form, which it checks again (this server's ACS, `SAMLResponse`
  and `RelayState` only) and sends url-encoded, never as script or HTML.

The login opens in Zen only if neither window can be built or run.

`signin/*.swift` is compiled on first use (a few seconds, again after any change)
into `~/.local/share/seasnet-vpn/UCLA VPN Sign-In.app`, and only the very file that
was built is run. `approve-key --create` always builds afresh, in a private folder.
Window title and app name: `UCLA VPN Sign-In`; bundle id: `co.mackhaymond.seasnet-vpn-signin`. No URLs,
tokens or signatures are logged or put on a command line of ours; only
openconnect's own call to `seasnet-vpn` and the Zen fallback carry the login URL.

To check it without opening a window, build it with
`xcrun swiftc -D TESTING signin/*.swift -o /tmp/signin-testing` and run that with
`--self-test DIR` or `--render-previews DIR`. The app `seasnet-vpn` builds has
neither, nor the software key they use.

## When it stops

The VPN disconnects after `idle_minutes` (in `config.toml`, default 30) with
both of these true:

- no SSH session open over it except Mutagen's, and
- no change to any file a running seasnet Mutagen session syncs. Changes count
  in both directions, because Mutagen writes remote edits into the local tree.
  Ignored paths such as `.git/` do not count.

Mutagen's own connection and keepalives never count as use. Before
disconnecting, the helper pauses the Mutagen sessions whose remote is a
`seasnet-vpn proxy` host. A disconnect from sleep, a network change or UCLA
also leads to a pause: Mutagen's next reconnect is refused and its sessions are
paused, so it does not retry every 20 s.

The next successful start resumes exactly the sessions the helper paused
(listed in `~/.local/state/seasnet-vpn/paused-sync.json`). If the tunnel is
already up but sync was left paused, your next `ssh seasnet` or `relayctl`
resumes it. A session that fails to resume stays on the list for the next try.
Sessions you paused yourself stay paused.

An open interactive `ssh seasnet` holds the tunnel for as long as it stays open,
even if you forget it. UCLA may still end the session on its side.

## Commands

- `seasnet-vpn status`: connection, idle minutes, paused sessions, login back-off, recent events.
- `seasnet-vpn stop`: pause seasnet sync, then disconnect.
- `seasnet-vpn start`: log in, then resume the paused sync.

The event log is `~/.local/state/seasnet-vpn/events.log`. The openconnect log
of the last login is `openconnect.log`.
