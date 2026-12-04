//! The app side of the Craft apps' plugin system, kept once and copied into each app: plugin files
//! and their checks, the manifest, the interface a module is built against, trust (the app's own
//! plugins known by what their file holds, Restricted mode, safe mode), and the engines modules run
//! on (an interpreter everywhere, a compiler where one can run). It knows nothing of any app: each
//! reaches in through the traits in [`app`], and says which it is with a [`format::App`].
//!
//! Plugins keep full trust, as the app has: no permissions to ask. Their limits only catch
//! mistakes (memory, fuel, time), and a plugin that trips one is switched off and says why.

pub mod abi;
pub mod app;
pub mod brushes;
pub mod digest;
pub mod dispatch;
pub mod documents;
pub mod doors;
pub mod events;
pub mod folders;
pub mod format;
pub mod manifest;
pub mod package;
pub mod records;
pub mod runtime;
pub mod stop;
pub mod text;
pub mod trust;
pub mod utilities;
pub mod zip;
