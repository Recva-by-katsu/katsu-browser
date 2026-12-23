//! Katsu Browser engine — a native, Via-inspired browser core in Rust.
//!
//! The crate is split into layers that do not depend on each other except
//! downward, so every layer can be tested without a display:
//!
//! * [`json`], [`url_util`] — primitives (no dependencies at all).
//! * [`adblock`] — the stable three-layer filter engine.
//! * [`history`], [`bookmarks`], [`tabs`], [`settings`], [`cookie`],
//!   [`download`] — browser state, persisted as JSON.
//! * [`tools`] — reader mode, speed dial, password generator, SHA-256, ...
//! * [`http_util`], [`proxy`] — the filtering HTTP proxy.
//! * [`pages`] — internal `katsu://` pages (new tab, settings, history).
//!
//! The GUI (`--features gui`) is a thin shell over this engine using the
//! system WebView via [`wry`] and [`tao`].

pub mod adblock;
pub mod bookmarks;
pub mod cookie;
pub mod download;
pub mod history;
pub mod http_util;
pub mod json;
pub mod pages;
pub mod profile;
pub mod proxy;
pub mod settings;
pub mod tabs;
pub mod tools;
pub mod url_util;

#[cfg(feature = "gui")]
pub mod gui;
