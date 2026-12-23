# 🦄 Katsu Browser

Browser native **Rust** yang terinspirasi **Via Browser**: ringan, cepat,
dan dengan **pemblokiran iklan yang stabil** — tanpa bergantung pada
Chrome/Chromium. Rendering memakai WebView sistem (WebKitGTK di Linux,
WebKit di macOS, WebView2 di Windows) lewat [wry](https://github.com/tauri-apps/wry)
dan [tao](https://github.com/tauri-apps/tao).

> Status: **v0.1.0 — engine inti lengkap dan teruji, GUI berjalan.**
> Inti browser (ad-blocker, tab, riwayat, bookmark, proxy, tools) ditulis
> **tanpa dependensi eksternal sama sekali** (std-only), jadi `cargo test`
> bisa jalan di mana saja tanpa internet.

## Kenapa Katsu?

| | Via Browser | Katsu Browser |
|---|---|---|
| Platform | Android | Desktop (Linux / Windows / macOS) |
| Bahasa | — | Rust (std-only core) |
| Bobot | ~4 MB | Inti tanpa crate eksternal |
| Ad-block | Bawaan | 3 lapis: domain, aturan jaringan, kosmetik + proxy filtering |
| Tools | Gesture, speed dial | Reader mode, generator kata sandi, SHA-256, Base64, cookie policy, download manager |
| Ekstensi | — | Roadmap |

## Fitur

### Browser
- **Multi-tab** dengan pin, duplikat, incognito, zoom, dan riwayat back/forward per tab
- **Omnibox pintar**: URL, domain polos, atau pencarian (DuckDuckGo, Google, Bing, Brave, Startpage, Ecosia, Qwant)
- **Riwayat & bookmark persisten** (JSON), impor/ekspor bookmark format HTML Netscape (Chrome/Firefox)
- **Speed dial** dari riwayat + bookmark
- **Cookie jar** dengan pemblokiran cookie pihak ketiga
- **Download manager** (status, progres, kecepatan, pause/resume)
- **Gesture shortcuts** bergaya Via (drag kiri/kanan, atas/bawah, roda)
- **Halaman internal `katsu://`**: new tab, pengaturan, riwayat, bookmark, tools, halaman terblokir

### Ad-blocker (yang bikin stabil)
1. **Host rules** (`0.0.0.0 domain`) — cocok dengan host *dan semua subdomainnya*, tanpa peduli markup halaman.
2. **Aturan jaringan** subset EasyList (`||domain^`, `||domain/path`, `|...`, `$script`, `$image`, `$third-party`, pengecualian `@@`) — dievaluasi dengan urutan tetap: pengecualian → jaringan → domain.
3. **Aturan kosmetik** (`##selector`) — CSS disuntikkan ke halaman agar wadah iklan hilang.
4. **Proxy filtering** (`katsu proxy`) — memblokir di level jaringan: HTTP diblokir sebelum origin dikontak; HTTPS diblokir di `CONNECT` **sebelum** handshake TLS, tanpa spoofing sertifikat.

Verifikasi kapan saja: `katsu check https://ads.doubleclick.net/x --type script`

### Tools bawaan
Reader mode, generator kata sandi, SHA-256 (implementasi sendiri), Base64,
percent-encoding, pretty-print JSON, statistik teks, dan pengelolaan aturan
filter dari CLI.

## Mulai Cepat

```bash
# GUI (butuh Rust >= 1.92 + WebKit dev libraries)
cargo run --features gui

# Inti saja (tanpa dependensi sama sekali)
cargo test
cargo run -- check https://ads.doubleclick.net/pagead/js --type script
cargo run -- proxy --bind 127.0.0.1:8080   # lalu atur proxy browser ke sana

# Linux: dependensi sistem untuk GUI
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libx11-dev
```

Profil data disimpan di `$XDG_CONFIG_HOME/katsu` (atau `~/.config/katsu`),
atau override dengan `$KATSU_PROFILE`.

## CLI

```
katsu proxy [--bind 127.0.0.1:8080] [--no-adblock]
katsu check <url> [--type image|script|...] [--page <url>]
katsu rules <list|stats|add|remove|enable|disable>
katsu history <list|search|clear> [query]
katsu bookmarks <list|add|remove|export|import> ...
katsu settings <show|set> [key value]
katsu tools <base64|sha256|json|password|wordcount|reader|url-encode|url-decode> ...
```

## Arsitektur

```
src/
├── lib.rs        # ekspor modul
├── adblock.rs    # engine filter 3 lapis (murni, tanpa I/O)
├── url_util.rs   # parsing/normalisasi URL, omnibox, domain
├── json.rs       # parser/serializer JSON std-only
├── history.rs / bookmarks.rs / tabs.rs / settings.rs / cookie.rs / download.rs
├── tools.rs      # reader mode, speed dial, SHA-256, Base64, gesture
├── http_util.rs / proxy.rs   # proxy filtering HTTP
├── pages.rs      # halaman katsu:// (chrome, new tab, settings, ...)
└── gui.rs        # shell GUI (feature "gui"): tao + wry
rules/builtin.txt   # daftar filter bawaan (~150 aturan)
```

Inti adalah library murni: GUI hanya lapisan tipis di atasnya. Lihat
[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) dan
[`docs/ADBLOCK.md`](docs/ADBLOCK.md).

## Batasan (jujur)

- Rendering memakai WebView sistem, bukan engine browser sendiri (Servo belum
  siap produksi). Navigasi ke domain terblokir dicegah di handler navigasi;
  pemblokiran resource penuh didapat lewat `katsu proxy`.
- HTTPS diblokir **di level domain** sebelum TLS — tidak ada MITM, jadi
  request ke subdomain yang lolos tidak bisa difilter per-URL.
- Belum ada ekstensi browser dan sinkronisasi antar perangkat.

## Roadmap

- [ ] Pengaturan proxy GUI (`settings.proxy_port`) + WebView proxy config
- [ ] Ekstensi berbasis aturan + tema
- [ ] Paket Android lewat wry/tao
- [ ] Profil terpisah dan mode aplikasi (app mode)
- [ ] Impor daftar EasyList/Filter-nya secara otomatis

## Lisensi

MIT — lihat [`LICENSE`](LICENSE).
