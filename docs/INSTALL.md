# Installing Lyrion Anywhere

This guide takes you from a working LMS at home to playing your music on your phone over the internet. It takes about half an hour if you already have a domain name; most of that time is setting up HTTPS. With a domain on Cloudflare, the plugin's built-in Cloudflare Tunnel ([Option C](#option-c-built-in-cloudflare-tunnel)) replaces the HTTPS set-up altogether.

> **In a hurry?** Two short walkthroughs cover the common cases with screenshots: [Set up with a domain](SETUP-DOMAIN.md) (the built-in Cloudflare Tunnel, or your own reverse proxy) and [Set up over a VPN](SETUP-VPN.md). This page is the complete reference.

Every name and address here is an example. Throughout:

| In this guide | Means | Replace with |
|---|---|---|
| `music.example.com` | the public address people will use | your own (sub)domain |
| `lms.example.lan` / `10.0.0.20` | the machine running LMS | your LMS machine |
| `10.0.0.10` | the machine running the reverse proxy, if it isn't the LMS machine | your proxy |

**Contents**

1. [Before you start](#1-before-you-start)
2. [Install the gateway](#2-install-the-gateway)
   - [Option A: the LMS plugin (recommended)](#option-a-the-lms-plugin-recommended)
   - [Option B: Docker](#option-b-docker)
   - [Option C: built-in Cloudflare Tunnel](#option-c-built-in-cloudflare-tunnel)
   - [Option D: your own VPN, no HTTPS](#option-d-your-own-vpn-no-https)
3. [Configure the plugin](#3-configure-the-plugin)
4. [Set up HTTPS (reverse proxy)](#4-set-up-https-reverse-proxy)
5. [Create users](#5-create-users)
6. [First sign-in, and installing the app](#6-first-sign-in-and-installing-the-app)
7. [Check your set-up](#7-check-your-set-up)
8. [Everyday administration](#8-everyday-administration)
9. [Troubleshooting](#9-troubleshooting)
10. [Updating and uninstalling](#10-updating-and-uninstalling)

---

## 1. Before you start

You need:

- **Lyrion Music Server 9.0 or later**, working on your home network.
- **A domain name** you can point at your home, e.g. `music.example.com`. A free dynamic-DNS name works, as does a subdomain of a domain you own.
- **A reverse proxy with an HTTPS certificate** for that name: nginx, Caddy, Traefik or similar. Let's Encrypt certificates are free. If you have nothing yet, [Caddy](https://caddyserver.com) is the quickest (§4.2): it gets and renews certificates by itself.
- **Port 443 forwarded** from your router to the reverse proxy (and port 80, if your certificate tool uses HTTP validation).
- **Or, instead of the last three:** a domain on Cloudflare and the plugin's built-in Cloudflare Tunnel ([Option C](#option-c-built-in-cloudflare-tunnel)), which needs no reverse proxy, no certificate and no forwarded port.
- **Or, instead of the domain, the proxy and the forwarded port:** a VPN your devices already use to reach home ([Option D](#option-d-your-own-vpn-no-https)).
- **Optional: `ffmpeg`** on the machine running the gateway (e.g. `sudo apt install ffmpeg`). It is used for offline downloads as MP3 or Opus, and for the lower-data streams (*High* and *Data saver*) that phones can ask for on mobile data. MP3 needs the `libmp3lame` encoder; Opus needs `libopus`, or failing that ffmpeg's own Opus encoder, which every ffmpeg has (a little behind libopus in quality, which hardly shows for music at these rates). Distribution packages include both libraries. Without ffmpeg, downloads are offered in their original format only and streams are always sent as they are; with one that lacks an encoder, that format is simply not offered. The plugin's *Status* panel says what the gateway found. Lyrion Anywhere doesn't bundle ffmpeg.
  - **piCorePlayer:** its `pcp-ffmpeg.tcz` extension is a minimal build with ffmpeg's own Opus encoder and no MP3 encoder, so Opus downloads and the lower-data streams work with it as shipped, and MP3 isn't offered. For MP3 as well, put a static ffmpeg build that includes `libmp3lame` and `libopus` (several projects publish them for ARM and x86) somewhere that survives a reboot (persistent storage, backed up), and enter its path in *ffmpeg path*.

What you must **not** do: forward or expose LMS's own ports (3483, 9000, 9090) to the internet. Lyrion Anywhere exists so that you never have to.

```
 phone / browser ──HTTPS──▶ reverse proxy ──HTTP──▶ gateway ──▶ LMS
  (internet)                  (port 443)          (port 9443)   (LAN only)
```

With the built-in Cloudflare Tunnel (Option C), the connection is made the other way round, from your home outwards:

```
 phone / browser ──HTTPS──▶ Cloudflare ◀──outbound── cloudflared ──HTTP──▶ gateway ──▶ LMS
  (internet)               (its edge)                (on the LMS machine)  (port 9444)
```

The gateway gives the tunnel a listener of its own, on loopback port 9444, and only requests that arrive there are treated as the tunnel's.

## 2. Install the gateway

### Option A: the LMS plugin (recommended)

The plugin bundles the gateway for Linux on x86_64, aarch64 (64-bit Raspberry Pi and similar) and armhf (32-bit Raspberry Pi OS on an ARMv7 or later processor; not the ARMv6 of the Raspberry Pi 1 and the first Pi Zero, where the status says so), plus the web app. It starts the gateway with LMS, restarts it if it stops, and gives you a settings page for everything.

**From a release** (recommended):

1. In LMS, open *Settings › Plugins*.
2. At the bottom, under *Additional repositories*, add this address and click *Apply*:

   ```
   https://github.com/JameZUK/lyrion-anywhere/releases/latest/download/repo.xml
   ```

3. Find **Lyrion Anywhere** in the list, tick it, click *Apply*, and restart LMS when asked.

LMS then offers updates automatically. Releases and their notes are on the project's [Releases](https://github.com/JameZUK/lyrion-anywhere/releases) page.

**From source:**

```sh
git clone https://github.com/JameZUK/lyrion-anywhere.git
cd lyrion-anywhere
tools/build-release.sh          # needs Docker with BuildKit; ~10 minutes the first time
ls dist/                        # LyrionAnywhere-<version>.zip, repo.xml
```

Unzip `dist/LyrionAnywhere-<version>.zip` into a folder called `LyrionAnywhere` inside LMS's plugin folder, then restart LMS. *Settings › Information* in LMS lists its plugin folders. On the Debian/Ubuntu package it is `/var/lib/squeezeboxserver/Plugins/`:

```sh
sudo unzip dist/LyrionAnywhere-0.1.0.zip -d /var/lib/squeezeboxserver/Plugins/LyrionAnywhere
sudo chown -R squeezeboxserver: /var/lib/squeezeboxserver/Plugins/LyrionAnywhere
sudo systemctl restart lyrionmusicserver      # or: logitechmediaserver / squeezeboxserver
```

Keep exactly one copy of the plugin in that folder. A backup copy left next to it (e.g. `LyrionAnywhere.old`) confuses LMS's plugin loader.

> **How the bundled gateway is checked.** The plugin refuses to run a bundled gateway whose checksum doesn't match `Bin/SHA256SUMS`, which catches a corrupt or accidentally replaced file. It isn't a signature, so only install releases from the project's own GitHub page.

### Option B: Docker

Use this if your LMS runs somewhere the plugin can't run its binary (e.g. Windows or macOS), or if you want the gateway on a different machine from LMS. You then manage accounts from the command line instead of LMS's settings page.

```sh
git clone https://github.com/JameZUK/lyrion-anywhere.git
cd lyrion-anywhere
docker build -t lyrion-anywhere .
docker volume create anywhere-data

# Your first admin account (you'll be asked for the password on standard input):
docker run --rm -i -v anywhere-data:/data lyrion-anywhere \
    admin --data-dir /data create-user alice --role admin

# Run the gateway:
docker run -d --name lyrion-anywhere --restart unless-stopped --network host \
    -v anywhere-data:/data lyrion-anywhere \
    serve --data-dir /data --static-dir /web \
          --listen 127.0.0.1:9443 \
          --lms lms.example.lan \
          --allowed-origin https://music.example.com
```

The main `serve` options:

| Option | Default | Purpose |
|---|---|---|
| `--listen` | `127.0.0.1:9443` | Where your reverse proxy connects. Keep it on loopback, or a LAN address firewalled to the proxy. |
| `--lms` | `127.0.0.1` | LMS's host name or address. |
| `--lms-http-port`, `--lms-cli-port`, `--lms-slimproto-port` | 9000, 9090, 3483 | LMS's ports, if you changed them. |
| `--allowed-origin` | | Your public URL, e.g. `https://music.example.com`. |
| `--trusted-proxy` | | The proxy's address, if it isn't on the same machine (repeatable). |
| `--trusted-network` | | A private network (CIDR, e.g. `10.8.0.0/24`) whose devices may connect over plain HTTP, such as your VPN (repeatable; [Option D](#option-d-your-own-vpn-no-https)). Passwords and sign-ins cross it unencrypted. Bind `--listen` to the VPN interface's address when you use it. A network outside the private ranges stops the gateway from starting. |
| `--client-ip-header` | | Behind a CDN, the header carrying the visitor's address, e.g. `CF-Connecting-IP` (see §4.3). |
| `--admin-listen` | `127.0.0.1:9445` | The admin API, for the plugin and the `admin` commands. Never expose it. |
| `--ffmpeg` | `ffmpeg` on `PATH` | ffmpeg for MP3/Opus downloads and the lower-data streams (an absolute path). |
| `--no-transcode` | | Don't use ffmpeg at all: downloads in their original format only, and no lower-data streams. |
| `--download-cache-mb` | 2048 | Disk space (MiB, 16–1048576) for transcoded downloads, kept in `<data-dir>/download-cache`. The least recently used are removed first. The original being transcoded counts against it while it is on disk, so a transcode of a track larger than the cache is refused (413); its original can still be downloaded. |
| `--live-transcode-jobs` | 4 | Live streams re-encoded to Opus at once for players that ask for *High* or *Data saver* (0–64; 0 turns lower-data streams off). Beyond it, streams are sent as they are. Needs ffmpeg with an Opus encoder (libopus, or its own). |
| `--no-analysis` | | Turn off track analysis (the apps' waveform seek bar and R128 loudness levelling; see [`PROTOCOL.md`](PROTOCOL.md#track-analysis-get-v1analysistrackid)). The apps then show a plain seek bar and level from ReplayGain tags. |
| `--keep-flac-pictures` | | Send FLAC streams with their embedded artwork and padding, as LMS sends them. By default the gateway drops them so playback starts sooner (see [`PROTOCOL.md`](PROTOCOL.md#streams)). |
| `--analysis-cache-mb` | 64 | Disk space (MiB, 1–65536) for track analyses, kept in `<data-dir>/analysis-cache` (about 2 KiB a track). The least recently used are removed first. |
| `--max-resume-grace` | 600 | The longest, in seconds (60–3600), a player session and its LMS connection are held for a phone that lost its connection, when the app asks for a longer grace (to ride out tunnels and lifts). Players that don't ask get 60 s. Each held session is still one LMS connection per device. |
| `--max-connections` | 1024 | Open client connections at once (16–65536); beyond this, new ones wait. Request heads and bodies each have 15 s, and idle keep-alive connections close after 15 s. |
| `--static-dir` | | The web app to serve at `/` (`/web` in the Docker image; the plugin passes its bundled copy). |
| `--log-file` | | Append logs to this file instead of standard output (the plugin uses `lyrion-anywhere.log` in LMS's log folder). |
| `--cloudflared` | | For the built-in Cloudflare Tunnel (Option C): run this system-installed `cloudflared` (an absolute path) instead of downloading the pinned one. *Install* and *Update* then do nothing, and *Remove* leaves that program in place. |
| `--tunnel-listen` | `127.0.0.1:9444` | The built-in Cloudflare Tunnel's own listener (Option C), which `cloudflared` sends the tunnel's requests to. Loopback only. Only requests on it have their client address read from `CF-Connecting-IP`. Not opened with `--no-tunnel`. If it can't be opened (the port is taken), the gateway still starts and the tunnel says why it is unavailable. |
| `--no-tunnel` | | Turn the built-in Cloudflare Tunnel off: its status says it is unavailable, its actions are refused, and its listener is not opened. |

The Docker image has no ffmpeg, so downloads from it are original-format only and streams are never re-encoded.

Account commands: `docker exec lyrion-anywhere anywhere-gateway admin --data-dir /data <command>`, where `<command>` is `list-users`, `list-devices`, `create-user NAME --role admin|listener`, `set-password NAME`, `pair NAME` or `reset-totp NAME`.

The image is static, has no shell and runs as an unprivileged user. Host networking keeps clients' real addresses visible to the gateway (needed for sign-in lockouts). With a bridge network instead:
- pass `--listen 0.0.0.0:9443` inside the container;
- publish with `-p 127.0.0.1:9443:9443`;
- add the bridge's gateway address as `--trusted-proxy`.

For a Cloudflare Tunnel with Docker, run `cloudflared` as a second container beside the gateway: see [`DEPLOY.md`](DEPLOY.md#cloudflare-tunnel-with-docker-a-sidecar).

### Option C: built-in Cloudflare Tunnel

The plugin (Option A) can set up a Cloudflare Tunnel for you, in place of the reverse proxy, certificate and port forwarding of section 4. The gateway runs Cloudflare's `cloudflared` program on the LMS machine. It dials out to Cloudflare, and Cloudflare serves `https://music.example.com` from its own network and passes each request back down that connection. Nothing at home listens on the internet, and your router needs no forwarded port.

Install the plugin as in Option A first. Everything below happens in the **Cloudflare Tunnel** section of its settings page (*Settings › Plugins › Lyrion Anywhere*), and replaces section 4.

**What you need:**

- **A domain on Cloudflare**, i.e. one whose DNS Cloudflare hosts. The free plan is fine. You choose a name under it for Lyrion Anywhere, e.g. `music.example.com`.
- **The plugin on Linux** (x86_64, aarch64 or armhf), as for Option A. On other systems the section says *Cloudflare Tunnel is not available on this server. It needs Linux on x86_64, aarch64 or armhf.* With Docker, use a sidecar instead ([`DEPLOY.md`](DEPLOY.md#cloudflare-tunnel-with-docker-a-sidecar)).
- **Outbound access from the LMS machine** (nothing inbound):
  - `github.com` on port 443, to download `cloudflared` (GitHub sends the file from a `githubusercontent.com` host);
  - Cloudflare's network on port **7844**, over UDP and TCP, while the tunnel runs (Cloudflare's [firewall notes](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/configure-tunnels/tunnel-with-firewall/) list the hosts). A firewall that only lets port 443 out will stop the tunnel connecting;
  - `api.cloudflare.com` on port 443, for *Create it for me* only.

Your music then flows through Cloudflare's network, under [Cloudflare's terms](https://www.cloudflare.com/terms/), which are theirs to set and change. Cloudflare Tunnel is Cloudflare's service; Lyrion Anywhere only sets it up and runs it for you.

#### Step 1: install `cloudflared`

The section starts with *Not installed. Nothing is downloaded or run until you press Install, which fetches Cloudflare's cloudflared program at the version this release of the plugin pins, and checks it.* Press **Install**.

The gateway downloads the official `cloudflared` release for your machine from GitHub, at the version pinned in this release of Lyrion Anywhere, and checks it against the SHA-256 checksum built into the gateway. Anything that doesn't match is refused. The page shows the download's progress, then *Installed. No tunnel is registered yet: register one below, or try a temporary tunnel.* `cloudflared` never updates itself; it moves to a new version only when a Lyrion Anywhere release does, and the page then offers **Update**.

Then register a tunnel in one of two ways.

#### Step 2, way 1: *I have a tunnel token*

You create the tunnel in Cloudflare's dashboard, and paste its token here.

1. In Cloudflare's dashboard, open *Networking › Tunnels* (in the older Zero Trust dashboard, *Networks › Tunnels*), choose **Create a tunnel** and, if asked, the *Cloudflared* type. Give it a name, e.g. `lyrion-anywhere`.
2. Cloudflare then shows commands to install a connector. Don't run them: the gateway is the connector. Copy the token from one of them (the long string after `--token`).
3. Give the tunnel a public hostname (Cloudflare now calls it a *published application route*): the subdomain and domain you chose, e.g. `music` and `example.com`, with the service URL `http://127.0.0.1:9444`. That is the gateway's tunnel listener, not its *Listen address*, and it is the same whatever *Listen address* you chose; the form on the settings page shows it too. Cloudflare adds the DNS record for the name itself.
4. On the settings page, under **I have a tunnel token**, paste the token into *Tunnel token*, enter the same name (`music.example.com`) as *Public hostname*, and press **Register and start**.

The hostname you enter here is the one the gateway accepts requests for and puts in pairing QR codes. It must be the one you set in Cloudflare's dashboard; the gateway can't check that for you.

#### Step 2, way 2: *Create it for me*

The gateway does the work in your Cloudflare account through Cloudflare's API.

1. In Cloudflare's dashboard, under *My Profile › API Tokens*, create a custom token with exactly these three permissions:
   - *Account › Cloudflare Tunnel › Edit*
   - *Zone › DNS › Edit*
   - *Zone › Zone › Read*

   You can limit it to the one account and the one zone (domain) you will use. Giving it a short expiry is a good idea too.
2. On the settings page, under **Create it for me**, paste it into *API token*, enter the *Public hostname* you want (e.g. `music.example.com`), and press **Create and start**.

The gateway then finds the zone that holds the name, creates a tunnel named `lyrion-anywhere-music-example-com`, points it at the gateway's tunnel listener (`http://127.0.0.1:9444`), adds the DNS record (a proxied `CNAME` to the tunnel), and fetches the tunnel's token. The page names each step as it goes. If a step fails, the page says which one and gives Cloudflare's own message, and the gateway deletes the tunnel it had just created so that nothing is left half-made.

**The API token is used for that one exchange and is never stored or logged.** The gateway keeps only the resulting tunnel token, as in way 1. Once it is running you can delete the API token in Cloudflare.

If a DNS record for the name already exists, the gateway stops and says *a DNS record for music.example.com already exists; tick Replace to overwrite it*. Tick **Replace an existing DNS record** only if that record is one you no longer need, then try again.

#### Step 3: check it is connected

The section shows *Connected to Cloudflare (4 connections).*, or however many connections `cloudflared` holds, and its log underneath (*Copy log* copies it). Open `https://music.example.com/healthz` from a phone on mobile data: it shows `ok`. Then carry on with [section 5](#5-create-users).

The tunnel starts again by itself whenever the gateway starts (with LMS), and `cloudflared` is restarted if it stops, after a pause that grows from 2 seconds to a minute.

#### Public URL and Client address header while a tunnel runs

You don't need to change either setting. `cloudflared` sends the tunnel's requests to the gateway's tunnel listener (`127.0.0.1:9444`), not to its *Listen address*. On that listener only, the gateway reads each visitor's real address from Cloudflare's `CF-Connecting-IP` header, and while the tunnel runs it accepts requests from pages at the tunnel's address. While the tunnel runs, the page shows this under both fields:

- *Overridden by the Cloudflare Tunnel while it runs: the gateway uses https://music.example.com.*
- *Overridden by the Cloudflare Tunnel while it runs: the gateway reads CF-Connecting-IP, but only on requests that arrive through the tunnel's own listener.*

Your own values are kept, and the *Listen address* goes on behaving exactly as they say, tunnel or not. So a reverse proxy on the same machine (section 4) is unaffected: a `CF-Connecting-IP` header it passes through is not believed. *Add a device* QR codes use the tunnel's address while a tunnel is registered.

#### Try a temporary tunnel first

**Try a temporary tunnel** needs no Cloudflare account and no domain. The page warns, as it should: *Test only. The address is random, Cloudflare gives no guarantee for it, and this plugin stops it after one hour. For everyday use, register a tunnel below.*

- It installs `cloudflared` if needed, and starts one of Cloudflare's free *quick tunnels*. Cloudflare gives it a random address under `trycloudflare.com`, shown on the page as a link and a QR code for your phone, with a countdown (*Stops in 59:05.*).
- It stops after an hour, when you press **Stop the temporary tunnel**, when the gateway stops, or when you start a registered tunnel. It can't run while a registered tunnel runs. It is never restarted with the gateway, and each start gets a new address.
- Nothing about it is stored: no token, no address.
- **Anyone who has the address can reach this server's sign-in page until the temporary tunnel stops.** Sign-in, two-step verification and the lockouts apply as on any public address, because it is one.

#### Everyday use: Stop, Start, Update, Remove

- **Stop** stops the tunnel. It then stays stopped, across gateway and LMS restarts too, until you press **Start**.
- **Update** appears when a new Lyrion Anywhere release pins a newer `cloudflared`. It stops the tunnel, downloads and checks the new version, and starts the tunnel again if it was running.
- **Remove** (press it twice to confirm) stops the tunnel and deletes `cloudflared` and the stored tunnel token from this server. The tunnel and its DNS record stay in your Cloudflare account until you delete them there.
- **Changing the hostname or the token:** the registration forms are shown only while no tunnel is registered. Press **Remove**, then **Install** again, and register afresh.

#### If something goes wrong

The section's status line says what failed, and its log has `cloudflared`'s own output, with tokens and ids masked. The gateway log (section 9) has the gateway's side.

| Symptom | Likely cause and fix |
|---|---|
| **Could not download cloudflared from GitHub (…). The LMS server must be able to reach github.com.** | The LMS machine has no route to GitHub on port 443, or no working DNS. Allow it out, then press **Install** again. *GitHub answered 404…* means the pinned release is missing; please report it. |
| **The downloaded cloudflared did not match the checksum pinned in this release, so it was not installed.** | What arrived was not the official file: a damaged download, or something on your network rewriting it. Nothing was kept. Try again; if it keeps happening, check for a proxy or filter that intercepts HTTPS. |
| **The downloaded cloudflared does not run on this system, so it was removed.** | The file was the official one, but it would not start here (`cloudflared --version` failed). Please report it with your machine's details. |
| **Running, but not connected to Cloudflare: trying again.** (or it stays at *Starting: connecting to Cloudflare…*) | `cloudflared` can't reach Cloudflare's network. Allow outbound port 7844, UDP and TCP. If the log mentions an invalid or unknown tunnel, the token is wrong or the tunnel was deleted in Cloudflare: **Remove** and register again. |
| **Connected, but the address shows a Cloudflare error page or a plain 404** | The tunnel's public hostname in Cloudflare doesn't point at the gateway (way 1). Its service URL must be the gateway's tunnel listener, `http://127.0.0.1:9444` (not the *Listen address*), and its name the one you registered. |
| **Cloudflare Tunnel is not available on this server. The tunnel's own listener could not be opened on 127.0.0.1:9444 (…)** | Another program already uses port 9444 on the LMS machine. Stop it, or move it to another port, then restart LMS. (Started by hand or in Docker, the gateway takes `--tunnel-listen` with another loopback address.) |
| **a DNS record for music.example.com already exists; tick Replace to overwrite it** | *Create it for me* found a record for that name. Tick **Replace an existing DNS record**, or choose another name. The tunnel it had created was deleted again. |
| **no zone on this account contains music.example.com (the API token needs Zone › Zone › Read)** | The name isn't under any domain the API token can see. Check the spelling, that the domain is on that Cloudflare account, and that the token has *Zone › Zone › Read* for that zone. |
| **… the API token is missing a permission; it needs Account › Cloudflare Tunnel › Edit, Zone › DNS › Edit and Zone › Zone › Read.** | The message starts with the step that failed. Edit the API token in Cloudflare to add the missing permission (for the right account and zone), then press **Create and start** again. |
| **The stored tunnel token could not be read: register the tunnel again.** | The token file was removed or damaged. **Remove**, **Install**, and register again. |

### Option D: your own VPN, no HTTPS

If your devices already reach home through a VPN (WireGuard, Tailscale, your router's VPN), you can skip the domain, the certificate and the forwarded port, and connect to the gateway over the VPN.

**First, the ways that need no change at all.** Both of these keep HTTPS, so every browser feature keeps working (installing the web app, offline downloads, the background-capable player):

- **Tailscale Serve:** `tailscale serve` gives the LMS machine an `https://` address on your tailnet with a certificate Tailscale manages (turn on HTTPS certificates for your tailnet first). Point it at the gateway (`http://127.0.0.1:9443`) and use that address as the *Public URL*.
- **Any VPN plus a reverse proxy with an internal certificate:** run the proxy of section 4 on a VPN address, with a certificate your devices trust.

If you'd rather not run HTTPS at all, the gateway can accept unencrypted connections from your VPN instead. **The VPN encrypts the traffic between your devices and home; inside it, passwords, sign-ins and music cross in clear.** Only do this for a network you control, and keep the gateway off every other network. Set it up on the plugin's settings page (section 3):

| Setting | What to enter |
|---|---|
| **Listen address** | The LMS machine's address **on the VPN interface**, with the gateway's port, e.g. `10.8.0.1:9443`. Not `127.0.0.1`, which the VPN can't reach, and not `0.0.0.0`, which would offer the unencrypted listener on every network the machine is on. |
| **Trusted networks** | The VPN's subnet, e.g. `10.8.0.0/24` (several, comma-separated, if you have more than one). Only private ranges are accepted: `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `169.254.0.0/16`, `100.64.0.0/10` (Tailscale's), `fc00::/7` and `fe80::/10`, and nothing that includes loopback. |
| **Public URL** | `http://10.8.0.1:9443`, the same address and port, with *Allow http:// anyway* ticked. With a literal private address like this, *Add a device* shows a QR code and pairing link that point there. |

Then:

1. **Firewall the port to the VPN interface**, so nothing else reaches it even by mistake. With `ufw` and a WireGuard interface called `wg0`, for example: `sudo ufw allow in on wg0 to any port 9443 proto tcp`, and no other rule for 9443.
2. **Connect a device to the VPN** and open `http://10.8.0.1:9443`, or in the Android app enter that address (or scan the QR code from *Add a device*).

What to expect:

- **The Android app needs the IP address over `http://`, never a name.** `http://10.8.0.1:9443` works; `http://lms.local:9443` is refused with a message saying so, even though a browser on the same phone takes the name happily (a name could lead somewhere public and carry your password in clear; over `https://` either is fine). Set the Public URL to the address, as above, so the QR code and pairing links carry it too. Before signing in the app warns that the connection isn't encrypted and asks you to confirm, and while you are signed in *Settings* shows an **Unencrypted** badge beside the server.
- **Browsers** show a banner saying the connection is unencrypted. Over plain HTTP they withhold features from any page that isn't on `localhost`: the web app can't be installed, can't keep music for offline use, and plays through the browser's media element (as on the iPad), not its background-capable player. Everything else works. For the full set, use one of the HTTPS ways above.
- **What crosses the VPN in clear:** passwords when signing in, sign-in tokens and pairing codes, two-step codes, your library, playlists and artwork, and the music itself. LMS's own ports still never need to be reachable.
- **Off the VPN**, nothing changes: a plain-HTTP request from any address outside the trusted networks (other than the LMS machine itself) is refused with `403 TLS required`, as before.

With Docker, pass the same as flags: `--listen 10.8.0.1:9443 --trusted-network 10.8.0.0/24` ([`DEPLOY.md`](DEPLOY.md#trusted-networks-a-vpn-without-https)).

## 3. Configure the plugin

Open *Settings › Plugins › Lyrion Anywhere* in LMS. (Docker users: the same settings are the `serve` options above.)

| Setting | What to enter |
|---|---|
| **Gateway: Enabled** | Ticked. |
| **Listen address** | `127.0.0.1:9443` if the reverse proxy runs on the LMS machine. Otherwise the LMS machine's LAN address, e.g. `10.0.0.20:9443`; then firewall that port so only the proxy can reach it. Over your own VPN without HTTPS, its VPN address ([Option D](#option-d-your-own-vpn-no-https)). |
| **Public URL** | `https://music.example.com`, exactly as people will type it. An `http://` address is saved only if you also tick *Allow http:// anyway* (it sends passwords unencrypted): use one only for a private address reached over your VPN ([Option D](#option-d-your-own-vpn-no-https)), or for testing. |
| **Trusted proxies** | The proxy's LAN address (e.g. `10.0.0.10`) if it runs on another machine; otherwise leave empty. |
| **Trusted networks** | Leave empty, unless you connect over your own VPN without HTTPS: then the VPN's subnet, e.g. `10.8.0.0/24` ([Option D](#option-d-your-own-vpn-no-https)). Devices on these networks connect unencrypted. Only private networks are accepted. |
| **Client address header** | Leave empty, unless you're behind Cloudflare or another CDN: see §4.3. The built-in Cloudflare Tunnel (Option C) needs neither this nor *Public URL* changed: it overrides both while it runs. |
| **Gateway path** (under *Advanced (for developers)*) | Leave empty. It's for development and ignored unless LMS is started with `ANYWHERE_ALLOW_GATEWAY_PATH=1`. |
| **Transcoded downloads** | *Offer MP3 and Opus* ticked (the default) to offer MP3 and Opus downloads as well as the original. Needs ffmpeg (§1): libmp3lame for MP3, libopus or ffmpeg's own Opus encoder for Opus. Unticking it also turns off the lower-data streams for mobile data, which use the same ffmpeg. The *Status* panel's *Transcoding* line says what the gateway found. |
| **ffmpeg path** | Leave empty to use `ffmpeg` from the system path. Otherwise the absolute path to a program named `ffmpeg`, e.g. `/usr/local/bin/ffmpeg` (on piCorePlayer, a static ffmpeg kept on persistent storage; see §1). |
| **Download cache (MiB)** | Disk space for transcoded downloads (default 2048), so repeat downloads cost nothing. |
| **Track analysis** | *Analyse tracks* ticked (the default): the gateway works out each track's waveform and loudness the first time it is played, for the apps' waveform seek bar and loudness levelling. Untick it on a very slow server. |

Click *Apply*. The **Status** panel should show the gateway as running. If it shows an error, see [Troubleshooting](#9-troubleshooting).

The same page has these sections:
- **Users:** add users; for each one, *Disable*/*Enable*, *Delete*, set a *New password*, *Add a player…* (grant a home player), *Reset two-step*, *Add a device* (a one-time code and QR code for the Android app, see section 5), and *Turn off downloads*/*Allow downloads* (offline downloads are allowed for every user by default; the *Downloads* column shows the formats each may use).
- **Sign-in › Stay signed in:** how many days an unused device stays signed in (1–365, default 90). Every use renews it.
- **Plugins › Admins only:** the plugins LMS offers remote devices. Tick one to hide it from listeners and refuse its use, e.g. a plugin with server maintenance actions.
- **Devices:** every signed-in device: its user, what kind of client it is (*Installed web app*, *Browser tab* or *Android app*, with the browser or phone, and the browser's full identification underneath), the internet address it was last seen from (as your reverse proxy passed it on, so set *Trusted proxies* and, behind a CDN, *Client address header* correctly), when, its *Diagnostics*, *Rename* (its player in LMS is renamed too) and *Sign out* (e.g. for a lost phone). The address and browser details are kept only while the device stays signed in, and are shown only here. Users can rename their own device too: in the web app under *Settings › This device*, and in the Android app under *Settings › This phone*.
- **Recent activity:** sign-ins, failures and administrative changes.
- **Cloudflare Tunnel:** the built-in tunnel, its status and log: see [Option C](#option-c-built-in-cloudflare-tunnel).

> **Your LAN and LMS's own security.** By default, LMS's web interface and control ports (9000, 9090) don't ask for a password on your home network. Anyone on your network can therefore open this settings page. Changes to remote accounts are only accepted from this page (other web sites can't make them through LMS), but if other people use your network, turn on LMS's password protection under *Settings › Advanced › Security*. Note that the gateway has no setting for an LMS user name and password: it connects to LMS's CLI (9090) without logging in, for the apps' live updates. If LMS's CLI refuses it, the gateway log says `LMS closed its CLI connection without answering`, and the apps get no live updates until it lets the gateway in.

## 4. Set up HTTPS (reverse proxy)

If you use the built-in Cloudflare Tunnel ([Option C](#option-c-built-in-cloudflare-tunnel)), skip this section: the tunnel takes the proxy's place.

The proxy terminates HTTPS and passes requests, including WebSockets, to the gateway. Whatever proxy you use, it must:

- **Set `X-Forwarded-For` to the client's address** (replacing or appending both work). The gateway uses it for sign-in lockouts, reading from the right, so a client can't choose its own by sending the header itself.
- **Pass WebSocket upgrades** and allow long-lived connections (players and audio streams stay open for hours).
- **Add no Content-Security-Policy of its own.** The gateway sets its own strict headers, HSTS included (on HTTPS that arrives through the proxy), so the proxy must not add a second one: browsers use only the first of two. To keep a policy of your own, have the proxy hide the gateway's (nginx: `proxy_hide_header Strict-Transport-Security;`).

### 4.1 nginx

A complete, tested configuration is in [`deploy/nginx/lyrion-anywhere.conf`](../deploy/nginx/lyrion-anywhere.conf); CI runs it in front of the gateway on every change. Copy it, then replace `music.example.com`, the certificate paths and the `upstream` address:

```nginx
upstream lyrion_anywhere {
    server 127.0.0.1:9443;          # the gateway's listen address (or 10.0.0.20:9443)
    keepalive 16;
}
```

```sh
sudo cp deploy/nginx/lyrion-anywhere.conf /etc/nginx/sites-available/
sudo ln -s ../sites-available/lyrion-anywhere.conf /etc/nginx/sites-enabled/
sudo certbot certonly --nginx -d music.example.com     # or your usual certificate tool
sudo nginx -t && sudo systemctl reload nginx
```

### 4.2 Caddy

Caddy gets a certificate automatically and replaces `X-Forwarded-For` by default. A complete `Caddyfile`:

```caddy
music.example.com {
    reverse_proxy 127.0.0.1:9443
}
```

### 4.3 Behind Cloudflare or another CDN

If your domain is on Cloudflare, the simplest way is the plugin's built-in Cloudflare Tunnel ([Option C](#option-c-built-in-cloudflare-tunnel)), which needs no proxy and sets the gateway's client address header itself. With your own proxy behind Cloudflare's CDN, this works, with two points to watch:

- **Pass the real client address.** Otherwise every request seems to come from the CDN, and one bad password locks everyone out. In nginx, use the realip module, trusting only the CDN's published ranges:

  ```nginx
  real_ip_header CF-Connecting-IP;
  set_real_ip_from 173.245.48.0/20;   # …and the rest of Cloudflare's published IPv4/IPv6 ranges
  ```

  Or, simpler, tell the gateway which header holds the visitor's address: *Client address header* `CF-Connecting-IP` in the plugin settings (Docker: `--client-ip-header CF-Connecting-IP`). The gateway believes it only on requests from your proxy (loopback, or a *Trusted proxy*), so use it only if that proxy accepts connections from Cloudflare alone, such as a Cloudflare Tunnel (`cloudflared`) you run yourself, or a firewall limited to Cloudflare's ranges. Otherwise anyone reaching the proxy directly could pick their own address.

- **Idle timeouts:** Cloudflare closes idle WebSockets after 100 seconds. The gateway pings every 5 seconds, so no change is needed.

## 5. Create users

On the plugin's settings page, under **Users › Add a user**:

| Role | Can do |
|---|---|
| **Admin** | Control every player; edit saved playlists and favourites; use every plugin. |
| **Listener** | Control their own devices, plus the home players you grant them (*Add a player…*). Play saved playlists and favourites, but not change them. Plugins you mark *Admins only* are hidden from them. |

Passwords need at least 10 characters. Give each person their own account, so you can see and revoke their devices separately.

**Two-step verification.** Each user can turn it on in the app under *Settings › Account*: scan the QR code with an authenticator app and confirm with a code. Strongly recommended for admins. If someone loses their phone, use **Reset two-step** on the settings page.

Docker users run these from the command line instead, e.g. `docker exec -i lyrion-anywhere anywhere-gateway admin --data-dir /data create-user bob --role listener`.

### Adding a device by QR code

The Android app can sign in without anyone typing a password on the phone: it scans a QR code holding a one-time pairing code and your server's address. Each code works once, for one user, and expires after 10 minutes.

- **As the admin:** click **Add a device** next to a user on the plugin's settings page. It shows the code in large letters, the QR code and how long the code has left. The QR code needs the **Public URL** setting (section 3) to be your `https://` address, or, over your own VPN ([Option D](#option-d-your-own-vpn-no-https)), `http://` and the gateway's private address; without one of these you get the code alone and a note saying so (enter the server address in the app, then type the code).
- **As a user:** in the web app, open *Settings › Account › Add another device*, enter your password and choose **Show a code**. Anyone can do this for their own account (a few times an hour); it never signs in as anyone else.
- **On the phone:** in the Android app, choose **Scan QR code** on the welcome screen (or **Pair with a QR code instead** on the sign-in screen) and point the camera at the code (the app asks for camera access then, not before), or type the code. The app shows which server it will sign in to and asks you to confirm.
- **Pairing links:** the same link the QR code holds, `lyrion-anywhere://pair?server=…&code=…`, opens the app's pairing screen when tapped on the phone (for example in a message to yourself). It only fills the screen in: the app still asks you to confirm, and if the phone is already signed in it first asks whether to sign out (downloads are kept).

Treat a code like a password while it lasts: whoever uses it first gets a device on that account. If one goes astray, sign the extra device out under *Devices*.

Docker users can make a code with `docker exec lyrion-anywhere anywhere-gateway admin --data-dir /data pair NAME`.

## 6. First sign-in, and installing the app

Open `https://music.example.com` on your phone and sign in.

<p align="center">
  <img src="images/web/sign-in-phone.png" alt="The sign-in page on a phone: the logo, username and password fields and a Sign in button" width="250">
  &nbsp;
  <img src="images/web/now-playing-phone.png" alt="Now playing on a phone, with the Playing on chip at the top, the cover, a waveform seek bar and transport controls" width="250">
  &nbsp;
  <img src="images/web/settings-phone.png" alt="Settings on a phone: themes, light or dark mode and accent colours" width="250">
</p>

- **It plays on the phone straight away:** once you are signed in, the phone is a player in its own right, so pressing Play starts the music right there. It appears in LMS as a player named after the device (e.g. "Chrome on Android"), which you can also control from your other LMS apps; rename it under *Settings › This device*. Browsers only let sound start after a tap, so the first tap turns it on.
- **Control another player:** the *Playing on …* chip at the top of *Now playing*, the output button, or a long press on the mini player opens **Play on…**, which lists your other players, with *Move here* to carry playback across. *Settings › This device* can make the app start on another player instead.
- **Install it:** *Settings › Install the app* offers an **Install** button on Android and desktop Chrome and Edge. On iPhone and iPad, tap **Share › Add to Home Screen**. The app then opens full screen, with its own icon.
- **Make it yours:** *Settings › Appearance* has three themes (Material, Classic, High contrast), light/dark/automatic mode and an accent colour.
- **The Android app:** install it from the project's [releases page](https://github.com/JameZUK/lyrion-anywhere/releases) (tags `android-v*`), then enter `https://music.example.com` and sign in, or choose **Scan QR code** and scan the code from *Add a device* (section 5). Over your own VPN without HTTPS ([Option D](#option-d-your-own-vpn-no-https)), enter `http://` and the gateway's private address instead; the app warns that the connection isn't encrypted and asks you to confirm. **Android Auto:** a build installed from the releases page rather than Google Play is hidden by Android Auto until you allow unknown sources: in the Android Auto app on your phone open *Settings*, scroll to *Version* and tap it ten times, then choose ⋮ › *Developer settings* and turn on *Unknown sources*; open Lyrion Anywhere once, then restart Android Auto.

**Background playback.** When you play on the phone itself, the app picks the playback mode that keeps going with the screen locked, after a quick check of what that browser supports. *Settings › This device* shows the choice and why it was made.

## 7. Check your set-up

From a phone **off your Wi-Fi** (on mobile data):

- [ ] `https://music.example.com/healthz` shows `ok`.
- [ ] `http://music.example.com` redirects to `https://`.
- [ ] LMS's ports are **not** reachable from outside: `http://<your public IP>:9000` must fail. Check 3483 and 9090 the same way.
- [ ] You can sign in, see your library and control a player.
- [ ] *Play on this device* plays, and keeps playing when you lock the screen.
- [ ] Five wrong passwords within 15 minutes lock that username (and that address) for a while.

## 8. Everyday administration

- **A lost or stolen phone:** under *Devices*, **Sign out** that device. Its sign-in and any live playback end at once.
- **Someone leaves:** **Disable** or **Delete** their account. All their devices are signed out.
- **Password reset:** **New password** signs the user out everywhere, so they sign in again with the new one.
- **Why won't it play on Dad's iPad?** Under *Devices*, **Diagnostics** shows what that device reported: its browser, the playback mode it chose and why, and its recent connection log. You don't need the device in front of you.
- **Keep a plugin for admins:** *Plugins › Admins only*. It's hidden from listeners at once.

## 9. Troubleshooting

| Symptom | Likely cause and fix |
|---|---|
| **The Android app refuses the server address, but a browser on the same phone connects** | Over `http://` the app takes only the server's IP address, such as `http://10.8.0.1:9443`, never a name: a name could lead somewhere public and carry your password in clear, and a browser does not check. Enter the address instead, and set the plugin's Public URL to it so the QR code and pairing links carry it too. Over `https://` a name is fine. |
| The settings page shows **gateway exited: …** | The message after the colon is the gateway's own reason: usually a port already in use, or a bad *Listen address*. Fix it, then click **Restart gateway** (and again to confirm). |
| **403 TLS required** (in the browser or the app, over your VPN) | The gateway only serves plain HTTP to devices inside a *Trusted network*. Either the device's address isn't inside one (check the VPN's subnet against the setting, and that the device really is on the VPN), or the request carried proxy headers (`X-Forwarded-For`, `X-Forwarded-Proto`): a proxy in between must use HTTPS and be listed under *Trusted proxies*. |
| **Trusted networks not saved: … is not a private network** (or *includes loopback*, *is not a network*) | Only private networks can be trusted: within `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `169.254.0.0/16`, `100.64.0.0/10`, `fc00::/7` or `fe80::/10`, written like `10.8.0.0/24`. Loopback is always allowed, so leave it out. Nothing is saved until every entry is valid. |
| **Trusted networks are saved, but the gateway listens on 127.0.0.1:9443** | Devices on the VPN can't reach a loopback address. Set the *Listen address* to the LMS machine's VPN address, e.g. `10.8.0.1:9443`. |
| **Lyrion Anywhere doesn't appear in Android Auto** | Android Auto hides apps not installed from Google Play. In the Android Auto app on the phone: *Settings*, tap *Version* ten times, then ⋮ › *Developer settings* › *Unknown sources* on; open Lyrion Anywhere once and restart Android Auto. If it appears but shows nothing, *Settings › About › Car connections* in the app says whether Android Auto connected and why it was refused. |
| **Android Auto lists Lyrion Anywhere but only shows a spinner** | Update the app to 1.18.1 or later. Up to 1.18.0 the app turned every car away as it connected; *Car connections* then read `android.media.session.MediaController · refused`. |
| **Android Auto shows only "Downloads" with "No items"** | Update the app to 1.19.1 or later. If the car connected while the phone was between Wi-Fi and mobile data, older versions never told it that the server was back; switching to another media app and back brought the menu. |
| **Android: no controls on the lock screen or in the shade, or playback stops when the screen goes off** | Update the app to 1.19.1 or later. Up to 1.19.0 the app did not always hand its media session to Android. If playback still stops, allow the app to run in the background: *Settings › Playback* in the app opens Android's battery optimisation list. |
| **Android: a Bluetooth headset's button pauses the music but does not start it again** | Update the app to 1.19.2 or later. Before that, the app kept its audio output open while paused, so some headsets took the pause for playing and sent "pause" again. If it still happens, please say so on [#81](https://github.com/JameZUK/lyrion-anywhere/issues/81), with the headset's model. |
| **Settings not saved: the form was out of date** | The settings form carries a token that changes when LMS restarts. Reload the page and save again. |
| **Downloads offer only the original, or the quality levels change nothing (streams are never re-encoded)** | The *Status* panel's *Transcoding* line says what the gateway found: no ffmpeg on the system path, one it could not run, or one with neither encoder. On piCorePlayer, `pcp-ffmpeg.tcz` has ffmpeg's own Opus encoder and no MP3 encoder, so Opus works and MP3 is not offered (§1 for MP3). Install ffmpeg with `libmp3lame` and `libopus`, or enter a static build's path in *ffmpeg path*, then **Restart gateway**. |
| **502 Bad Gateway** from the proxy | The gateway isn't running, or the proxy points to the wrong address. Check the *Status* panel and the proxy's `upstream`/`reverse_proxy` address. |
| **Sign-in fails with "too many attempts"** | The lockout is working (5 failures in 15 minutes). It applies to the address that failed: wait 15 minutes, or sign in from another network (mobile data); repeated lockouts last longer, up to a day. Someone guessing your password from elsewhere can slow sign-ins for your username to a couple a minute, but can't lock you out. Signing in on more than 10 new devices in an hour is also refused for an hour. If it happens to everyone, the proxy isn't passing the real client address (see §4 and §4.3). |
| **Two-step codes are always wrong** | The device's clock, or the server's, is wrong. Both need the correct time (NTP). |
| **"Can't reach the music server. Trying again…"** | The phone is offline, or the gateway is down. The app keeps your sign-in and reconnects by itself. |
| **No sound after reloading the page or reopening the home-screen app** | Browsers only start sound after a tap. Tap anywhere on the page (a banner says so; it stays until the sound really is on). |
| **Playback stops when the screen locks (iPhone/iPad)** | Check *Settings › This device*. If it says Web Audio, the browser refused the background-capable mode. The device's **Diagnostics** show why; please include them in a bug report. |
| **A plugin shows "Needs setting up in LMS"** | It needs an account or settings in LMS itself (e.g. a streaming service). Set it up in LMS's own settings. |
| **The settings page says "refused: use the Lyrion Anywhere settings page"** | LMS was restarted since the page was opened. Reload the page. |
| **The settings page has no logo, or shows odd characters such as "Settings âº Advanced"** | A plugin version from before 2026-10-11. Update the plugin. |
| **Every device's address is the proxy's (e.g. 127.0.0.1)** | The gateway doesn't trust the proxy, or the proxy doesn't send `X-Forwarded-For`. Set *Trusted proxies* (a proxy on another machine) and, behind Cloudflare or another CDN, *Client address header*; see §4. |
| **The Cloudflare Tunnel section shows *Failed: …* or won't connect** | See the table at the end of [Option C](#if-something-goes-wrong). |

**Logs:**
- **Gateway:** `lyrion-anywhere.log` in LMS's log folder, e.g. `/var/log/squeezeboxserver/` (Docker: `docker logs lyrion-anywhere`).
- **Plugin:** LMS's `server.log`. For more detail, raise *Settings › Advanced › Logging › Lyrion Anywhere* to *Debug*.

## 10. Updating and uninstalling

- **Internet radio is silent, and `server.log` says "Decoder does not support file format":** LMS told the player to fetch the station straight from the broadcaster (*direct streaming*), which these players never do: they only ever talk to the gateway. From 0.5.5 the gateway sets LMS's *MP3 streaming method* to *proxied* for each Lyrion Anywhere player by itself (and replays the station if a direct stream still arrives). On an older plugin, set it by hand: *Settings › Player › (the player) › Audio › MP3 streaming method: Proxied*. The setting covers every internet stream, not only MP3.
- **Updating:**
  - *Plugin from a release:* LMS offers the update under *Settings › Plugins*.
  - *Manual install:* replace the `LyrionAnywhere` folder with the new zip's contents, then restart LMS.
  - *Docker:* rebuild the image and re-create the container.
  - Accounts and devices live in the data folder (`…/prefs/lyrion-anywhere/` or the Docker volume) and carry over, as does the built-in Cloudflare Tunnel (`tunnel/` in the same folder). When an update pins a newer `cloudflared`, the plugin's settings page offers **Update**.
- **Uninstalling:** untick and remove the plugin in *Settings › Plugins*, then remove the proxy's site configuration. With the built-in Cloudflare Tunnel, press **Remove** in its section first, then delete the tunnel and its DNS record in Cloudflare's dashboard. To delete all accounts too, delete the data folder.

---

For more depth:
- [`docs/DEPLOY.md`](DEPLOY.md): the deployment reference (proxy requirements in detail, Docker networking);
- [`docs/PROTOCOL.md`](PROTOCOL.md): the API, the command policy and the security rules;
- [`SPEC.md`](../SPEC.md): the design and its decisions.
