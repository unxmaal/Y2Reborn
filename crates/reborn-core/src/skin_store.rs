//! The skin store as the screen knows it (docs/SKIN-STORE.md). The player's worker fills it from the
//! signed catalogue and the Skins folders; the pages only read it.
use serde::{Deserialize, Serialize};

/// A skin the store offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoreSkin {
    pub id: String,
    pub name: String,
    pub author: String,
    pub description: String,
    pub license: String,
    pub revision: u32,
    /// The package's bytes.
    pub size: u64,
    /// The Reborn it needs, when this one is older.
    pub needs: Option<String>,
    /// Its background and accent (RGBA).
    pub swatch: Option<(u32, u32)>,
    /// What each picture shows ("Now Playing").
    pub pictures: Vec<String>,
}

/// A skin folder on the player.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OwnSkin {
    pub id: String,
    /// The store's revision; 0 for one copied by hand.
    pub revision: u32,
    /// Its files are not the store's any more: an update would lose the changes.
    pub edited: bool,
    /// In a Skins folder, not in the system.
    pub removable: bool,
    /// Why the store took this revision back.
    pub withdrawn: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub enum StoreList {
    /// Not asked for yet.
    #[default]
    None,
    Loading,
    Ready,
    /// Why there is no list.
    Failed(String),
}

/// A skin on its way to the player.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoreWork {
    pub id: String,
    pub bytes: u64,
    pub size: u64,
}

#[derive(Clone, Debug, Default)]
pub struct SkinStore {
    pub list: StoreList,
    pub skins: Vec<StoreSkin>,
    pub own: Vec<OwnSkin>,
    pub work: Option<StoreWork>,
    /// The chosen skin ended the last starts of Reborn and waits to be chosen again.
    pub held_back: Option<String>,
    /// The picture ready to draw: a skin and which of its pictures.
    pub picture: Option<(String, usize)>,
}

/// What can be done about a skin of the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    Get,
    Update,
    Have,
}

impl SkinStore {
    pub fn skin(&self, id: &str) -> Option<&StoreSkin> {
        self.skins.iter().find(|s| s.id == id)
    }
    pub fn own(&self, id: &str) -> Option<&OwnSkin> {
        self.own.iter().find(|s| s.id == id)
    }
    /// A folder copied by hand has no revision: it is the owner's, and no update is offered.
    pub fn offer(&self, skin: &StoreSkin) -> Offer {
        match self.own(&skin.id) {
            None => Offer::Get,
            Some(own) if own.revision > 0 && own.revision < skin.revision => Offer::Update,
            Some(_) => Offer::Have,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoreRequest {
    /// Read the installed skins, and the store's list when it is due.
    Open,
    /// Install or update.
    Install(String),
    Cancel,
    Remove(String),
}
