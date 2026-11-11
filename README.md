# nebula-remote

Your [nebula](https://github.com/AgentSystemLabs/nebula) sessions on your
phone: an inbox of what needs you, each session's conversation, and a push
notification when one asks something or finishes. It talks to the same nebula
daemon as the desktop TUI, so both always agree. See [PLAN.md](PLAN.md) for
the design and what's next.

## Setup

On the PC, once:

```sh
sudo ufw allow from 192.168.1.0/24 to any port 8443 proto tcp   # LAN only
make install-service    # builds, runs at login, puts `nebula-remote` on PATH
```

nebula's daemon normally starts when you open `nebula`, so after a reboot the
phone has nothing to show until you do. To start it at login instead, add this
to `~/.config/hypr/autostart.lua` (omarchy):

```lua
o.launch_on_start("bash -lic 'exec nebula daemon'")
```

Going through a login shell gives the daemon the same PATH and ssh-agent as
when a terminal starts it.

On the phone (Chrome, same Wi-Fi):

1. Open `https://192.168.1.117:8443`. Chrome warns about the certificate the
   first time; tap **Advanced → Proceed**.
2. Tap **Download certificate**, then in Android Settings search for
   **CA certificate** → **Install a certificate → CA certificate** → pick
   `nebula-remote-ca.crt`. Fully close Chrome and reopen the page. The warning
   is gone for good, and notifications can work.
3. On the PC run `nebula-remote pair`, and scan the QR code it prints (or type
   the code). Codes last 10 minutes and work once.
4. Tap **Turn on** for notifications, then **Settings → Send a test**.

Add it to the home screen from Chrome's menu for a full-screen app.

## Notifications

While you're at the PC, notifications wait: the desktop shows the session
anyway. Once you've had no keyboard or mouse input for 2 minutes, or you lock
the screen, whatever still needs you is sent. Anything you've dealt with at
the desk in the meantime is never sent. Change the delay, or turn this off, in
**Settings**. Mute a noisy project from its page (the bell) or in
**Settings → Muted projects**.

## Away from home (Tailscale)

Notifications reach the phone anywhere already, through Google's push
service. Opening the app needs the PC, which is on your Wi-Fi only. Tailscale
links the two from anywhere without opening your router:

```sh
sudo pacman -S tailscale
sudo systemctl enable --now tailscaled
sudo tailscale up                                                # sign in
sudo ufw allow in on tailscale0 to any port 8443 proto tcp
```

Install the Tailscale app on the phone, sign in to the same account, and turn
on **Always-on VPN** for it in Android settings. nebula-remote picks Tailscale
up within a minute, with no restart. Then on the phone, open **Settings →
Away from home → Switch to Tailscale**. The phone pairs at the new address
and its old pairing is removed, so nothing arrives twice. Then turn
notifications on again, add the new page to the home screen, and remove the
old icon. It works at home too, as long as Tailscale is on.

## Commands

| | |
|---|---|
| `nebula-remote pair` | Code + QR to pair a phone (at the Tailscale address when it's up) |
| `nebula-remote devices` | List paired devices |
| `nebula-remote revoke <id>` | Unpair one (and drop its notifications) |
| `nebula-remote cert` | Reissue the HTTPS certificate (done automatically when an address changes) |
| `journalctl --user -u nebula-remote -f` | Server log |
| `make sync-nebula` | After `nebula upgrade`: rebuild against the new protocol |
| `make dev` | Run in the foreground |
| `make uninstall-service` | Stop and remove the service |

Data lives in `~/.local/share/nebula-remote/` (TLS cert, VAPID key, paired
device token hashes, push subscriptions, notification settings). The local CA is mkcert's, in
`~/.local/share/mkcert/`. Its private key never leaves the PC.
