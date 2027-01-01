//! `Runtime`'s methods, by area (the struct and its small helpers are in main.rs).
mod apps;
pub(crate) use apps::{list_apps, AppReply};
mod art_owner;
#[cfg(test)]
pub(crate) use art_owner::keeps_art;
pub(crate) use art_owner::{art_owner_of, ArtOwner};
mod audio;
#[cfg(test)]
pub(crate) use audio::keep_live_parts;
mod app_store;
mod effects;
mod guest;
mod idle;
mod listening;
mod moment;
pub(crate) use listening::Listening;
mod near;
pub(crate) use near::Near;
#[cfg_attr(not(test), allow(unused_imports))] // The apps' protocol names it.
pub(crate) use near::NearHeard;
#[cfg(test)]
pub(crate) use near::{NearDark, NearNo};
mod network;
mod notices;
mod platform;
pub(crate) mod progress;
pub(crate) mod queue;
mod radio;
mod remote;
mod saver;
pub(crate) use app_store::AppStore;
mod skin_store;
mod store_pictures;
pub(crate) use skin_store::{replace as replace_file, SkinStore};
pub(crate) use store_pictures::LargePicture;
mod sleep;
mod themes;
mod ticks;
mod transport;
mod whats_new;
mod wifi_alone;
pub(crate) use wifi_alone::WifiAlone;
#[cfg(test)]
pub(crate) use wifi_alone::ALONE_LIMIT;
