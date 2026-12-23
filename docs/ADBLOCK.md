# Ad-blocker Katsu

Engine-nya ada di `src/adblock.rs` dan dipakai bersama oleh handler navigasi
GUI dan proxy filtering — jadi keputusan blokirnya **identik di semua jalur**.

## Urutan evaluasi

Untuk setiap request, engine memeriksa (pertama yang cocok memutuskan):

1. **Pengecualian** `@@...` — selalu menang atas blokir.
2. **Aturan jaringan** `||...` / `|...`.
3. **Host rules** (hosts-file / domain polos) — host *dan* semua parent-nya.
4. **Mode ketat** (opsional): subresource pihak ketiga dengan path yang
   terlihat seperti iklan (`/ads/`, `/adserver/`, `/banner/`, …).

`check()` murni (tanpa side-effect). `should_block()` sama, tapi menghitung
statistik `checked`/`blocked` yang ditampilkan di halaman new tab.

## Sintaks aturan yang didukung

### Host rules
```
0.0.0.0 doubleclick.net
127.0.0.1 tracker.example.com
doubleclick.net            # domain polos juga diterima
*.ads.example.org          # hanya subdomain
```

### Aturan jaringan (subset EasyList)
```
||doubleclick.net^                       # semua path di domain ini
||example.com/ads/*                       # path tertentu (wildcard *)
|http://ads.*^                            # ter-anchor di awal URL
||ads.example.com^$script,image           # hanya resource jenis ini
||tracker.example.com^$third-party         # hanya pihak ketiga
||ads.example.com^$~image                 # semua kecuali gambar
@@||allowed.example.com^                  # pengecualian
```
- `^` artinya pemisah URL (`/ ? # & :`) atau akhir string.
- Opsi lain (`$domain=`, `$allowed`, …) diabaikan dengan aman.

### Aturan kosmetik
```
##.ad-banner                    # semua situs
example.com##.hero-ad           # hanya domain itu
```

## Daftar bawaan

`rules/builtin.txt` berisi ~110 host iklan/pelacak terkenal, ~25 aturan
jaringan, dan ~12 aturan kosmetik. Ini **daftar starter kurasi**, bukan
pengganti EasyList. Untuk daftar besar:

```bash
# simpan daftar EasyList ke file, lalu muat manual via CLI (tambah per baris),
# atau letakkan di $KATSU_PROFILE/rules.txt — engine memuatnya otomatis.
katsu rules add 0.0.0.0 domain-baru.com
katsu check https://domain-baru.com/x --type script
```

## Proxy filtering

```bash
katsu proxy --bind 127.0.0.1:8080
```

Atur browser/proxy sistem ke `127.0.0.1:8080`:

- **HTTP**: request absolute-form diperiksa dulu; yang diblokir mendapat
  `403` dan origin **tidak pernah dikontak**.
- **HTTPS**: `CONNECT host:port` diperiksa berdasarkan domain sebelum
  tunnel dibuka. Tunnel yang lolos adalah byte mentah — proxy tidak melihat
  isi TLS, dan tidak ada sertifikat yang dipalsukan.

Batas proxy: satu request per koneksi (`Connection: close`), body dibatasi
10 MB, header dibatasi 64 KB. Cukup untuk filtering; bukan proxy performa.

## Batasan yang disengaja

- **HTTPS per-domain, bukan per-URL.** Setelah tunnel dibuka, request ke
  path lain di domain yang sama tidak bisa dibedakan tanpa MITM. Ini
  trade-off yang disengaja demi stabilitas dan privasi.
- **Base domain diperkirakan** dari dua label terakhir (dengan daftar
  suffix second-level seperti `co.id`); cukup untuk heuristik pihak
  ketiga, bukan registri publik resmi.
