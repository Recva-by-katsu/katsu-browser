//! Internal `katsu://` pages: the chrome (tab strip + omnibox), new tab,
//! settings, history, bookmarks, blocked, and tools.
//!
//! These are generated as HTML strings by the engine, so they work both in
//! the WebView GUI (via a custom protocol) and in tests. All user data is
//! HTML-escaped before interpolation.

use crate::bookmarks::Bookmarks;
use crate::history::History;
use crate::settings::Settings;
use crate::tabs::BrowserState;
use crate::tools::speed_dial_tiles;

#[derive(Debug, Clone, Copy)]
pub struct PageContext<'a> {
    pub settings: &'a Settings,
    pub history: &'a History,
    pub bookmarks: &'a Bookmarks,
    pub browser: &'a BrowserState,
    pub adblock_enabled: bool,
    pub blocked_count: u64,
    pub blocked_url: Option<&'a str>,
}

pub fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

const BASE_CSS: &str = r#"
  :root { color-scheme: dark; }
  * { box-sizing: border-box; }
  body { margin: 0; font-family: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
         background: #16161a; color: #ececf1; }
  a { color: #8ab4f8; text-decoration: none; }
  a:hover { text-decoration: underline; }
  input[type="text"], input[type="search"] { background: #26262b; color: inherit;
         border: 1px solid #3a3a42; border-radius: 8px; padding: 10px 14px; font-size: 15px; }
  button { background: #2c2c33; color: inherit; border: 1px solid #45454f;
         border-radius: 8px; padding: 8px 14px; font-size: 14px; cursor: pointer; }
  button:hover { background: #3a3a44; }
  button.primary { background: #8ab4f8; color: #0b1526; border-color: transparent; font-weight: 600; }
  .wrap { max-width: 980px; margin: 0 auto; padding: 32px 20px 64px; }
  h1 { font-size: 28px; margin: 0 0 8px; }
  .muted { color: #9a9aa5; }
  table { width: 100%; border-collapse: collapse; margin-top: 16px; }
  th, td { text-align: left; padding: 10px 12px; border-bottom: 1px solid #2c2c33; font-size: 14px; }
  th { color: #9a9aa5; font-weight: 600; }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(180px, 1fr)); gap: 14px; margin-top: 24px; }
  .tile { background: #202027; border: 1px solid #33333c; border-radius: 12px; padding: 18px; display: block; }
  .tile:hover { border-color: #8ab4f8; text-decoration: none; }
  .tile .domain { color: #9a9aa5; font-size: 12px; margin-top: 6px; word-break: break-all; }
  .card { background: #202027; border: 1px solid #33333c; border-radius: 12px; padding: 18px; margin-top: 16px; }
  .row { display: flex; gap: 12px; align-items: center; flex-wrap: wrap; }
  .stat { font-size: 32px; font-weight: 700; }
"#;

/// Render a full HTML document around `body`.
fn shell(title: &str, body: &str, extra_js: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html lang=\"id\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{title}</title>\n\
         <style>{css}</style>\n</head>\n<body>\n{body}\n{js}\n</body>\n</html>",
        title = escape_html(title),
        css = BASE_CSS,
        body = body,
        js = if extra_js.is_empty() {
            String::new()
        } else {
            format!("<script>{extra_js}</script>")
        },
    )
}

/// Convert Unix seconds to `YYYY-MM-DD` (UTC).
pub fn format_date(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}")
}

/// Route a `katsu://` path (without query) to `(content-type, html)`.
/// Unknown paths fall back to the new-tab page.
pub fn route(path: &str, ctx: &PageContext) -> (String, String) {
    let (content_type, html) = match path {
        "/chrome" => ("text/html; charset=utf-8".to_string(), chrome_html(ctx)),
        "/settings" => ("text/html; charset=utf-8".to_string(), settings_html(ctx)),
        "/history" => ("text/html; charset=utf-8".to_string(), history_html(ctx)),
        "/bookmarks" => ("text/html; charset=utf-8".to_string(), bookmarks_html(ctx)),
        "/blocked" => (
            "text/html; charset=utf-8".to_string(),
            blocked_html(ctx.blocked_url.unwrap_or(""), ctx),
        ),
        "/tools" => ("text/html; charset=utf-8".to_string(), tools_html()),
        "/welcome" => ("text/html; charset=utf-8".to_string(), welcome_html(ctx)),
        _ => ("text/html; charset=utf-8".to_string(), newtab_html(ctx)),
    };
    (content_type, html)
}

// ---------------------------------------------------------------------------
// Chrome: tab strip + omnibox (the browser's own UI, rendered in a WebView)
// ---------------------------------------------------------------------------

pub fn chrome_html(_ctx: &PageContext) -> String {
    let body = r##"<div class="chrome">
  <div class="tabs" id="tabs"></div>
  <div class="toolbar">
    <button id="back" title="Kembali (Alt+←)">←</button>
    <button id="forward" title="Maju (Alt+→)">→</button>
    <button id="reload" title="Muat ulang (Ctrl+R)">↻</button>
    <button id="home" title="Beranda">⌂</button>
    <input type="text" id="omnibox" placeholder="Cari atau ketik alamat…" autocomplete="off" spellcheck="false">
    <button id="bookmark" title="Tambah ke bookmark">★</button>
    <button id="shield" title="Ad-block">🛡</button>
    <button id="newtab" title="Tab baru (Ctrl+T)">+</button>
    <button id="menu-history" title="Riwayat">🕘</button>
    <button id="menu-bookmarks" title="Bookmark">🔖</button>
    <button id="menu-settings" title="Pengaturan">⚙</button>
  </div>
</div>
<style>
  html, body { height: 100%; }
  body { margin: 0; background: #101014; overflow: hidden; }
  .chrome { display: flex; flex-direction: column; height: 100vh; }
  .tabs { display: flex; gap: 4px; padding: 6px 8px 0; overflow-x: auto; }
  .tab { display: flex; align-items: center; gap: 8px; background: #232329;
         border-radius: 10px 10px 0 0; padding: 7px 10px; cursor: pointer;
         max-width: 220px; min-width: 120px; font-size: 13px; white-space: nowrap; }
  .tab.active { background: #1c1c22; outline: 1px solid #3a3a44; }
  .tab .title { overflow: hidden; text-overflow: ellipsis; flex: 1; }
  .tab .close { opacity: .6; border: none; background: none; padding: 0 2px; font-size: 14px; }
  .toolbar { display: flex; gap: 6px; align-items: center; padding: 8px; }
  .toolbar input { flex: 1; }
  .toolbar button { padding: 7px 10px; font-size: 15px; }
  #shield.off { opacity: .45; }
</style>"##;
    let js = r##"
      function send(cmd, extra) {
        window.ipc.postMessage(JSON.stringify(Object.assign({ cmd: cmd }, extra || {})));
      }
      const omnibox = document.getElementById('omnibox');
      omnibox.addEventListener('keydown', function (e) {
        if (e.key === 'Enter' && omnibox.value.trim()) send('navigate', { url: omnibox.value.trim() });
      });
      document.getElementById('back').onclick = function () { send('back'); };
      document.getElementById('forward').onclick = function () { send('forward'); };
      document.getElementById('reload').onclick = function () { send('reload'); };
      document.getElementById('home').onclick = function () { send('home'); };
      document.getElementById('bookmark').onclick = function () { send('bookmark_toggle'); };
      document.getElementById('shield').onclick = function () { send('toggle_adblock'); };
      document.getElementById('newtab').onclick = function () { send('new_tab'); };
      document.getElementById('menu-history').onclick = function () { send('navigate', { url: 'katsu://history' }); };
      document.getElementById('menu-bookmarks').onclick = function () { send('navigate', { url: 'katsu://bookmarks' }); };
      document.getElementById('menu-settings').onclick = function () { send('navigate', { url: 'katsu://settings' }); };
      document.addEventListener('keydown', function (e) {
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 't') { e.preventDefault(); send('new_tab'); }
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'w') { e.preventDefault(); send('close_tab'); }
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'r') { e.preventDefault(); send('reload'); }
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'l') { e.preventDefault(); omnibox.focus(); omnibox.select(); }
        if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === 'n') { e.preventDefault(); send('new_tab', { incognito: true }); }
      });
      window.katsuChrome = {
        setState: function (state) {
          const tabsEl = document.getElementById('tabs');
          tabsEl.innerHTML = '';
          (state.tabs || []).forEach(function (tab) {
            const el = document.createElement('div');
            el.className = 'tab' + (tab.active ? ' active' : '');
            el.title = tab.url;
            const title = document.createElement('span');
            title.className = 'title';
            title.textContent = (tab.incognito ? '🕵 ' : '') + (tab.title || tab.url || 'Tab baru');
            const close = document.createElement('button');
            close.className = 'close';
            close.textContent = '×';
            close.onclick = function (ev) { ev.stopPropagation(); send('close_tab', { id: tab.id }); };
            el.appendChild(title);
            el.appendChild(close);
            el.onclick = function () { send('activate_tab', { id: tab.id }); };
            tabsEl.appendChild(el);
          });
          if (document.activeElement !== omnibox) omnibox.value = state.active_url || '';
          document.getElementById('shield').classList.toggle('off', !state.adblock_enabled);
          document.getElementById('shield').title = state.adblock_enabled
            ? 'Ad-block aktif (' + (state.blocked_count || 0) + ' diblokir)'
            : 'Ad-block nonaktif';
        }
      };
"##;
    format!(
        "<!DOCTYPE html>\n<html lang=\"id\">\n<head>\n<meta charset=\"utf-8\">\n<title>Katsu Chrome</title>\n</head>\n<body>\n{body}\n<script>{js}</script>\n</body>\n</html>"
    )
}

// ---------------------------------------------------------------------------
// New tab / speed dial
// ---------------------------------------------------------------------------

pub fn newtab_html(ctx: &PageContext) -> String {
    let tiles = speed_dial_tiles(ctx.history, ctx.bookmarks, 12);
    let mut tiles_html = String::new();
    for tile in &tiles {
        tiles_html.push_str(&format!(
            "<a class=\"tile\" href=\"{}\"><div>{}</div><div class=\"domain\">{}</div></a>",
            escape_html(&tile.url),
            escape_html(&tile.title),
            escape_html(&tile.domain)
        ));
    }
    if tiles.is_empty() {
        tiles_html = "<p class=\"muted\">Belum ada riwayat. Mulai browsing dan situs favoritmu akan muncul di sini.</p>"
            .to_string();
    }
    let body = format!(
        "<div class=\"wrap\">\n<h1>Selamat datang di Katsu</h1>\n\
         <p class=\"muted\">Ringan, cepat, dan memblokir iklan secara stabil.</p>\n\
         <form id=\"search\" class=\"row\">\n<input type=\"search\" id=\"q\" placeholder=\"Cari dengan {engine}…\" autocomplete=\"off\">\n\
         <button class=\"primary\" type=\"submit\">Cari</button></form>\n\
         <div class=\"row\" style=\"margin-top:16px\">\n\
         <button data-nav=\"katsu://tools\">🧰 Tools</button>\n\
         <button data-nav=\"katsu://history\">🕘 Riwayat</button>\n\
         <button data-nav=\"katsu://bookmarks\">🔖 Bookmark</button>\n\
         <button data-nav=\"katsu://settings\">⚙ Pengaturan</button></div>\n\
         <div class=\"card\"><div class=\"row\"><div><div class=\"stat\">{blocked}</div><div class=\"muted\">request iklan diblokir</div></div>\n\
         <div><div class=\"stat\">{entries}</div><div class=\"muted\">entri riwayat</div></div></div></div>\n\
         <div class=\"grid\">{tiles}</div>\n</div>",
        engine = ctx.settings.search_engine.name(),
        blocked = ctx.blocked_count,
        entries = ctx.history.len(),
        tiles = tiles_html,
    );
    let js = r#"
      function send(cmd, extra) {
        window.ipc.postMessage(JSON.stringify(Object.assign({ cmd: cmd }, extra || {})));
      }
      document.getElementById('search').addEventListener('submit', function (e) {
        e.preventDefault();
        const q = document.getElementById('q').value.trim();
        if (q) send('navigate', { url: q });
      });
      document.querySelectorAll('[data-nav]').forEach(function (b) {
        b.onclick = function () { send('navigate', { url: b.getAttribute('data-nav') }); };
      });
      setTimeout(function () { const q = document.getElementById('q'); if (q) q.focus(); }, 50);
    "#;
    shell("Katsu — Tab Baru", &body, js)
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

pub fn settings_html(ctx: &PageContext) -> String {
    let s = ctx.settings;
    let toggle = |key: &str, label: &str, value: bool| {
        format!(
            "<div class=\"row\" style=\"justify-content:space-between\"><span>{label}</span>\
             <button data-toggle=\"{key}\" data-value=\"{value}\">{state}</button></div>",
            value = if value { "true" } else { "false" },
            state = if value { "Aktif" } else { "Nonaktif" },
        )
    };
    let engine_options: Vec<String> = crate::settings::SearchEngine::ALL
        .iter()
        .map(|e| {
            format!(
                "<button data-engine=\"{}\">{}{}</button>",
                e.name(),
                e.name(),
                if *e == s.search_engine { " ✓" } else { "" }
            )
        })
        .collect();
    let body = format!(
        "<div class=\"wrap\"><h1>Pengaturan</h1>\n<div class=\"card\"><h3>Mesin pencari</h3><div class=\"row\">{engines}</div></div>\n\
         <div class=\"card\"><h3>Privasi &amp; iklan</h3>\n{toggles}</div>\n\
         <div class=\"card\"><h3>Beranda</h3><p class=\"muted\">{homepage}</p></div>\n\
         <div class=\"card\"><h3>Profil data</h3><p class=\"muted\">Riwayat: {hist} entri · Bookmark: {bm} · {blocked} request diblokir</p></div>\n</div>",
        engines = engine_options.join(" "),
        toggles = [
            toggle("adblock_enabled", "Ad-blocker", s.adblock_enabled),
            toggle("strict_mode", "Mode ketat (heuristik path iklan)", s.strict_mode),
            toggle("dark_mode", "Mode gelap", s.dark_mode),
            toggle("block_third_party_cookies", "Blokir cookie pihak ketiga", s.block_third_party_cookies),
            toggle("data_saver", "Hemat data", s.data_saver),
            toggle("clear_on_exit", "Bersihkan riwayat saat keluar", s.clear_on_exit),
        ]
        .join("<br><br>"),
        homepage = escape_html(&s.homepage),
        hist = ctx.history.len(),
        bm = ctx.bookmarks.len(),
        blocked = ctx.blocked_count,
    );
    let js = r#"
      function send(cmd, extra) {
        window.ipc.postMessage(JSON.stringify(Object.assign({ cmd: cmd }, extra || {})));
      }
      document.querySelectorAll('[data-toggle]').forEach(function (b) {
        b.onclick = function () {
          send('set_setting', { key: b.getAttribute('data-toggle'), value: b.getAttribute('data-value') === 'true' ? 'false' : 'true' });
        };
      });
      document.querySelectorAll('[data-engine]').forEach(function (b) {
        b.onclick = function () { send('set_setting', { key: 'search_engine', value: b.getAttribute('data-engine') }); };
      });
    "#;
    shell("Pengaturan — Katsu", &body, js)
}

// ---------------------------------------------------------------------------
// History / bookmarks
// ---------------------------------------------------------------------------

pub fn history_html(ctx: &PageContext) -> String {
    let mut rows = String::new();
    for entry in ctx.history.recent(100) {
        rows.push_str(&format!(
            "<tr><td><a href=\"{}\">{}</a></td><td>{}</td><td>{}</td><td>{}</td></tr>",
            escape_html(&entry.url),
            if entry.title.is_empty() {
                escape_html(&entry.url)
            } else {
                escape_html(&entry.title)
            },
            escape_html(&entry.url),
            entry.visits,
            format_date(entry.last_visited),
        ));
    }
    if rows.is_empty() {
        rows = "<tr><td colspan=\"4\" class=\"muted\">Belum ada riwayat.</td></tr>".to_string();
    }
    let body = format!(
        "<div class=\"wrap\"><h1>Riwayat</h1>\n<div class=\"row\">\n\
         <input type=\"search\" id=\"filter\" placeholder=\"Filter riwayat…\">\n\
         <button id=\"clear\">Hapus semua riwayat</button></div>\n\
         <table><thead><tr><th>Situs</th><th>Judul</th><th>Kunjungan</th><th>Terakhir</th></tr></thead>\n\
         <tbody id=\"rows\">{rows}</tbody></table></div>",
    );
    let js = r#"
      function send(cmd, extra) {
        window.ipc.postMessage(JSON.stringify(Object.assign({ cmd: cmd }, extra || {})));
      }
      document.getElementById('clear').onclick = function () {
        if (confirm('Hapus semua riwayat?')) send('clear_history');
      };
      document.getElementById('filter').addEventListener('input', function (e) {
        const needle = e.target.value.toLowerCase();
        document.querySelectorAll('#rows tr').forEach(function (row) {
          row.style.display = row.textContent.toLowerCase().includes(needle) ? '' : 'none';
        });
      });
    "#;
    shell("Riwayat — Katsu", &body, js)
}

pub fn bookmarks_html(ctx: &PageContext) -> String {
    let mut rows = String::new();
    for node in ctx.bookmarks.all_items() {
        if let crate::bookmarks::BookmarkNode::Item { title, url, .. } = node {
            rows.push_str(&format!(
                "<tr><td><a href=\"{}\">{}</a></td><td>{}</td><td><button data-remove=\"{}\">Hapus</button></td></tr>",
                escape_html(url),
                escape_html(title),
                escape_html(url),
                escape_html(url),
            ));
        }
    }
    if rows.is_empty() {
        rows = "<tr><td colspan=\"3\" class=\"muted\">Belum ada bookmark. Tekan ★ di bilah alamat untuk menyimpan halaman.</td></tr>"
            .to_string();
    }
    let body = format!(
        "<div class=\"wrap\"><h1>Bookmark</h1>\n<div class=\"row\">\n\
         <button id=\"add-active\">★ Simpan tab aktif</button>\n\
         <span class=\"muted\">Ekspor/impor HTML Netscape lewat CLI: <code>katsu bookmarks export|import</code></span></div>\n\
         <table><thead><tr><th>Judul</th><th>URL</th><th></th></tr></thead>\n\
         <tbody>{rows}</tbody></table></div>",
    );
    let js = r#"
      function send(cmd, extra) {
        window.ipc.postMessage(JSON.stringify(Object.assign({ cmd: cmd }, extra || {})));
      }
      document.getElementById('add-active').onclick = function () { send('bookmark_toggle'); };
      document.querySelectorAll('[data-remove]').forEach(function (b) {
        b.onclick = function () { send('remove_bookmark', { url: b.getAttribute('data-remove') }); };
      });
    "#;
    shell("Bookmark — Katsu", &body, js)
}

// ---------------------------------------------------------------------------
// Blocked / tools / welcome
// ---------------------------------------------------------------------------

pub fn blocked_html(url: &str, _ctx: &PageContext) -> String {
    let body = format!(
        "<div class=\"wrap\"><h1>🛡 Halaman diblokir</h1>\n\
         <p><code>{url}</code></p>\n\
         <p class=\"muted\">Ad-blocker Katsu memblokir halaman ini karena domainnya cocok dengan daftar filter. \
         Ini terjadi sebelum halaman dimuat, jadi tidak ada iklan atau pelacak yang sempat berjalan.</p>\n\
         <div class=\"row\"><button class=\"primary\" id=\"force\">Buka tetap saja</button>\n\
         <button id=\"newtab\">Kembali ke tab baru</button></div>\n\
         <p class=\"muted\">Periksa alasannya lewat CLI: <code>katsu check {url}</code></p></div>",
        url = escape_html(url),
    );
    let js = r#"
      function send(cmd, extra) {
        window.ipc.postMessage(JSON.stringify(Object.assign({ cmd: cmd }, extra || {})));
      }
      document.getElementById('force').onclick = function () { send('navigate_force', { url: document.querySelector('code').textContent }); };
      document.getElementById('newtab').onclick = function () { send('navigate', { url: 'katsu://newtab' }); };
    "#;
    shell("Diblokir — Katsu", &body, js)
}

pub fn tools_html() -> String {
    let body = r##"<div class="wrap"><h1>🧰 Tools</h1>
<div class="card"><h3>Generator kata sandi</h3>
  <div class="row"><input type="text" id="pw-len" value="16" style="width:80px">
  <button id="pw-gen">Buat</button><input type="text" id="pw-out" readonly style="flex:1"></div></div>
<div class="card"><h3>Base64</h3>
  <div class="row"><input type="text" id="b64-in" placeholder="Teks…" style="flex:1">
  <button id="b64-enc">Encode</button><button id="b64-dec">Decode</button></div>
  <p class="muted" id="b64-out"></p></div>
<div class="card"><h3>SHA-256</h3>
  <div class="row"><input type="text" id="hash-in" placeholder="Teks…" style="flex:1">
  <button id="hash-go">Hitung</button></div>
  <p class="muted" id="hash-out" style="word-break:break-all"></p></div>
<div class="card"><h3>Statistik teks</h3>
  <textarea id="text-in" rows="4" placeholder="Tempel teks di sini…" style="width:100%;background:#26262b;color:inherit;border:1px solid #3a3a42;border-radius:8px;padding:10px"></textarea>
  <p class="muted" id="text-out"></p></div>
<div class="card"><h3>Reader mode</h3>
  <p class="muted">Ekstrak artikel bersih dari halaman HTML lewat CLI: <code>katsu tools reader artikel.html</code></p></div>
</div>"##;
    let js = r#"
      function b64encode(s) { return btoa(unescape(encodeURIComponent(s))); }
      function b64decode(s) { return decodeURIComponent(escape(atob(s))); }
      document.getElementById('pw-gen').onclick = function () {
        const len = parseInt(document.getElementById('pw-len').value, 10) || 16;
        const chars = 'abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789!@#$%';
        let out = '';
        const buf = new Uint8Array(len);
        crypto.getRandomValues(buf);
        for (let i = 0; i < len; i++) out += chars[buf[i] % chars.length];
        document.getElementById('pw-out').value = out;
      };
      document.getElementById('b64-enc').onclick = function () {
        document.getElementById('b64-out').textContent = b64encode(document.getElementById('b64-in').value);
      };
      document.getElementById('b64-dec').onclick = function () {
        try { document.getElementById('b64-out').textContent = b64decode(document.getElementById('b64-in').value); }
        catch (e) { document.getElementById('b64-out').textContent = 'Input base64 tidak valid.'; }
      };
      document.getElementById('hash-go').onclick = async function () {
        const data = new TextEncoder().encode(document.getElementById('hash-in').value);
        const digest = await crypto.subtle.digest('SHA-256', data);
        document.getElementById('hash-out').textContent =
          Array.from(new Uint8Array(digest)).map(function (b) { return b.toString(16).padStart(2, '0'); }).join('');
      };
      document.getElementById('text-in').addEventListener('input', function (e) {
        const words = e.target.value.trim() ? e.target.value.trim().split(/\s+/).length : 0;
        document.getElementById('text-out').textContent =
          words + ' kata · ' + e.target.value.length + ' karakter · ±' + Math.max(1, Math.ceil(words / 200)) + ' menit baca';
      });
    "#;
    shell("Tools — Katsu", body, js)
}

pub fn welcome_html(ctx: &PageContext) -> String {
    let body = format!(
        "<div class=\"wrap\"><h1>👋 Halo, selamat datang di Katsu Browser!</h1>\n\
         <p>Browser native Rust yang terinspirasi Via: ringan, cepat, dan dengan pemblokiran iklan yang stabil.</p>\n\
         <div class=\"card\"><h3>Yang ada di dalamnya</h3><ul>\n\
         <li>Multi-tab, bookmark, dan riwayat persisten</li>\n\
         <li>Ad-blocker tiga lapis: domain, aturan jaringan, dan kosmetik</li>\n\
         <li>Proxy filtering bawaan (<code>katsu proxy</code>) untuk pemblokiran di level jaringan</li>\n\
         <li>Tools: reader mode, generator kata sandi, Base64, SHA-256, speed dial</li></ul></div>\n\
         <p class=\"muted\">Ad-blocker: {}{}</p>\n\
         <button class=\"primary\" id=\"start\">Mulai browsing</button></div>",
        if ctx.adblock_enabled { "aktif" } else { "nonaktif" },
        if ctx.blocked_count > 0 {
            format!(" · {} request sudah diblokir", ctx.blocked_count)
        } else {
            String::new()
        }
    );
    let js = r#"
      function send(cmd, extra) {
        window.ipc.postMessage(JSON.stringify(Object.assign({ cmd: cmd }, extra || {})));
      }
      document.getElementById('start').onclick = function () { send('navigate', { url: 'katsu://newtab' }); };
    "#;
    shell("Selamat datang — Katsu", &body, js)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bookmarks::Bookmarks;
    use crate::history::History;
    use crate::settings::Settings;
    use crate::tabs::BrowserState;

    fn ctx() -> PageContext<'static> {
        // Leak small static stores so the context can be borrowed simply in tests.
        let history: &'static History = Box::leak(Box::new(History::new()));
        let bookmarks: &'static Bookmarks = Box::leak(Box::new(Bookmarks::new()));
        let settings: &'static Settings = Box::leak(Box::new(Settings::default()));
        let browser: &'static BrowserState = Box::leak(Box::new(BrowserState::new()));
        PageContext {
            settings,
            history,
            bookmarks,
            browser,
            adblock_enabled: true,
            blocked_count: 0,
            blocked_url: None,
        }
    }

    #[test]
    fn routes_all_known_pages() {
        let context = ctx();
        for path in [
            "/newtab",
            "/chrome",
            "/settings",
            "/history",
            "/bookmarks",
            "/blocked",
            "/tools",
            "/welcome",
            "/unknown",
        ] {
            let (content_type, html) = route(path, &context);
            assert!(content_type.starts_with("text/html"), "{path}");
            assert!(html.contains("<!DOCTYPE html>"), "{path}");
        }
    }

    #[test]
    fn escaping_prevents_injection() {
        let context = ctx();
        let html = newtab_html(&context);
        assert!(!html.contains("<script>alert"));
        assert_eq!(
            escape_html("<a href=\"x\">&</a>"),
            "&lt;a href=&quot;x&quot;&gt;&amp;&lt;/a&gt;"
        );
    }

    #[test]
    fn date_conversion() {
        assert_eq!(format_date(0), "1970-01-01");
        assert_eq!(format_date(1_700_000_000), "2023-11-14");
    }
}
