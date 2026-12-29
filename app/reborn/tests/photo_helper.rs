//! The built player as a photo helper.
use reborn_library::photo_helper::PhotoReader;
use reborn_media::{PhotoError, PhotoSize};
use std::{path::Path, sync::atomic::AtomicBool};

#[test]
fn the_player_binary_decodes_photos_as_a_helper() {
    let photos = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures/photos");
    let mut reader = PhotoReader::of(env!("CARGO_BIN_EXE_reborn"));
    let mut read = |name: &str| {
        let size = PhotoSize::Within(480, 360);
        let photo = reader.read(&photos.join(name), size, &AtomicBool::new(false));
        photo.map(|p| (p.width, p.height))
    };
    assert_eq!(read("camera.jpg"), Ok((480, 320)));
    assert_eq!(read("square.png"), Ok((320, 240)));
    assert_eq!(read("none.jpg"), Err(PhotoError::Unreadable));
}
