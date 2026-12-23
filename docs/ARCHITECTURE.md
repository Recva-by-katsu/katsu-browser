# Arsitektur Katsu Browser

Katsu dibagi dua: **engine** (`src/lib.rs` dan modul-modul di bawahnya) dan
**shell GUI** (`src/gui.rs`, hanya dikompilasi dengan `--features gui`).
Engine tidak tahu apa-apa soal window/WebView; GUI hanya memanggil engine.
Akibatnya seluruh perilaku browser yang penting bisa diuji tanpa display.

## Peta modul

| Modul | Tanggung jawab | Ketergantungan |
|---|---|---|
| `json` | Parser/serializer JSON (value, escape `\u`, surrogate pair) | — |
| `url_util` | Parse/normalisasi URL, domain, base domain, omnibox | — |
| `adblock` | Engine filter 3 lapis + statistik | `url_util` |
| `history` | Satu entri per URL, counter kunjungan, pencarian | `json` |
| `bookmarks` | Pohon folder, impor/ekspor HTML Netscape + JSON | `json`, `history` |
| `tabs` | Tab, stack back/forward, pin, zoom, incognito | `history` (waktu) |
| `settings` | Mesin pencari, toggle, persistensi | `json`, `url_util` |
| `cookie` | Cookie jar, `Set-Cookie`, kebijakan pihak ketiga | `url_util`, `json` |
| `download` | State machine unduhan + downloader HTTP | `url_util` |
| `tools` | Reader mode, speed dial, SHA-256, Base64, gesture | `url_util`, `history`, `bookmarks` |
| `http_util` | Request line, header dengan batas ukuran | — |
| `proxy` | Proxy filtering: HTTP + CONNECT tunnel | `adblock`, `http_util`, `url_util` |
| `pages` | Halaman `katsu://` (chrome, new tab, settings, …) | `history`, `bookmarks`, `settings`, `tabs`, `tools` |
| `profile` | Lokasi direktori profil | — |
| `gui` | Window tao + WebView wry, IPC, handler navigasi | semua di atas |

## Alur navigasi (GUI)

1. Chrome (`katsu://chrome`) mengirim perintah lewat IPC
   (`window.ipc.postMessage`) — mis. `{"cmd":"navigate","url":…}`.
2. `handle_ipc` meng-*resolve* input lewat omnibox, mem-*update* model tab,
   lalu memanggil `WebView::load_url`.
3. `with_navigation_handler` menanyakan `FilterEngine::should_block` untuk
   setiap navigasi web; yang diblokir tidak pernah dimuat.
4. `with_on_page_load_handler` (saat `Finished`) mencatat riwayat dan
   menyuntikkan CSS kosmetik untuk domain tersebut.
5. `sync_chrome` mengirim snapshot tab ke chrome lewat `evaluate_script`.

Tab baru dibuat lewat `Event::UserEvent` karena hanya event loop yang
memegang `Window`.

## Alur proxy

```
klien ──HTTP absolute-form──► proxy ──cek engine──► diblokir? 403
                                     └─► tidak? teruskan ke origin
klien ──CONNECT host:port──► proxy ──cek domain──► diblokir? 403
                                     └─► tidak? tunnel byte mentah (TLS tak terlihat)
```

## Persistensi

Semua data profil adalah JSON di direktori profil (`$KATSU_PROFILE` →
`$XDG_CONFIG_HOME/katsu` → `~/.config/katsu`): `history.json`,
`bookmarks.json`, `settings.json`, `cookies.json`, plus `rules.txt` untuk
aturan filter pengguna. Tidak ada database; file dibaca saat startup dan
ditulis saat perubahan.

## Keputusan desain

- **Std-only untuk engine**: tidak ada dependensi crate sama sekali, sehingga
  `cargo test` bekerja offline dan rantai pasok tidak bisa dirusak.
  Pengecualian: GUI memakai `wry` + `tao` (terpin `=0.58.2` / `=0.38.0`).
- **JSON sendiri**: cukup untuk data profil; menghindari `serde` agar engine
  tetap nol-dependensi.
- **Satu request per koneksi di proxy**: kesederhanaan dan keamanan di atas
  throughput; ini filter, bukan proxy performa.
- **Tidak ada MITM**: HTTPS diblokir di level domain, sebelum TLS dimulai.
  Ini jauh lebih stabil dan aman daripada memalsukan sertifikat.
