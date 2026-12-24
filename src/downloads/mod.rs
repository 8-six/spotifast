//! Songs and episodes kept on disk, still encrypted, to play without
//! streaming. Spotify authorises every play, so a connection is needed.

pub mod engine;
pub mod files;
pub mod index;
pub mod source;
pub mod spotify;

pub use engine::{Downloads, Pace};
