# Current Reborn state

**1.0 Beta 10.4.10**, 1 January 2027 (`baseline-379`, Y2Reborn `fd27f81a`). Reborn ships with Y2Linux under one version
number. This page is rewritten at every release. Older versions: [changelog](https://github.com/SchulzCode/Y2Linux/blob/main/docs/CHANGELOG.md). The system underneath:
[current platform state](https://github.com/SchulzCode/Y2Linux/blob/main/docs/CURRENT_PLATFORM_STATE.md).

## What is there

| Area | State |
| --- | --- |
| Library | Music from Internal Storage and the SD card, quick scan at every start, up to 120,000 songs. Artists, albums, songs, genres, folders, search, playlists, Favorites, Recently Added, Recently Played, Most Played |
| Covers | One rule for music, audiobooks, podcasts and videos in every place: the folder's picture, one named like the file, the one inside, the folder above a part, another song of the album |
| Playback | FLAC, ALAC, MP3, AAC, Opus, Vorbis, WAV, AIFF, APE, WavPack through FFmpeg 9.0.3. Gapless, crossfade, Up Next, sleep timer. Lyrics from files, tags and, when turned on, LRCLIB; play from a line ([how](lyrics.md)) |
| Sound | Equalizer and headphone profile for each output, ReplayGain, balance, three headphone levels, safe-volume warning. Output is 16-bit at 44.1 kHz |
| Shelves | Videos, audiobooks and podcasts from storage, each with a start page, folders and places ([how](ui/REBORN-UNIFIED-BROWSING-PLAN.md)) |
| For You | Mixes from the listener's own plays, Start Mix, Keep Playing; suggestions for music that is not there are built and wait for a source ([how](ui/REBORN-FOR-YOU-PLAN.md)) |
| Radio | Internet radio, FM on units that receive it |
| Services | Last.fm with an offline queue, Wi-Fi Share, error reports, update notices |
| Home | Thirteen places the owner can hide and order; Now Playing last |
| Apps | A drawer on holding Back on Home, Get Apps with search, categories and pictures, Manage ([store](APP-STORE.md)) |
| Looks | Reborn, Reborn Light and 14 shipped skins; more through Get Skins ([store](SKIN-STORE.md), [format](skins.md)) |
| Settings | Nine places, each with a panel beside it ([map](ui/REBORN-SETTINGS-MAP.md)) |
| Controls | Button layouts for menus, Now Playing and the dark screen ([design](ui/REBORN-BUTTON-MAPPER.md)); wheel speed ([measurements](ui/REBORN-WHEEL-CADENCE.md)) |

What 1.0 contains and what waits: [feature baseline](https://github.com/SchulzCode/Y2Linux/blob/main/docs/FEATURE-BASELINE.md).

## Known problems

- Full release dates are not used for sorting ([#255](https://github.com/SchulzCode/Y2Reborn/issues/255)).
- HLS-only stations don't play ([Y2Linux #137](https://github.com/SchulzCode/Y2Linux/issues/137)).
- A film's sound track and subtitles can't be chosen ([#313](https://github.com/SchulzCode/Y2Reborn/issues/313)).
- Hebrew and other right-to-left text is not supported ([#293](https://github.com/SchulzCode/Y2Reborn/issues/293)).
- AirPods Pro can drop the connection for a moment after a pause of about 20 seconds.

## Not tried on a player

- The new Lyrics page with the wheel turned by hand, with lyrics without times, from a button and in other skins.
- For You with weeks of real listening, and with a large library that has poor tags.
- Suggestions for music that is not on the player: Last.fm refuses the key ([plan](ui/REBORN-FOR-YOU-PLAN.md)).
- Update and Update All in the app drawer with a real update; more than one page of apps.
- Holding the real Back button on Home for the drawer was not part of the release check.
- The skin engine's newer parts (turning, sprite sheets, bar fills) were checked in previews when they were built.

## Photos: the decoder (y2r-qnwh.16, PR 145; no page yet)

- `reborn_library::photo_helper::PhotoReader::read(path, PhotoSize, stop)` runs on a worker and starts the player
  again as `--photo-helper` (`reborn_media::confine`: `RLIMIT_DATA` 128 MB, writes nothing, first to go when memory is
  short). 20 s a photo; a helper that dies, hangs or talks nonsense is ended and the next photo starts another.
- `reborn_media::read_photo` (`photo.rs`) reads the headers: size, turn, the camera's preview for `Square`; sizes and
  FFmpeg's `lowres` are chosen there, `native/photo.c` only decodes and scales. Limits: 52 MP, progressive 25 MP (its
  coefficients stay in memory), PNG and WebP 12.6 MP, file 40 MB. `PhotoError` has no path or name in it.
- `REBORN_PHOTO_ROUNDS=60000` runs `spoiled_photos_give_a_picture_or_an_error` long; done once with FFmpeg 9.0.2 and
  `photo.c` under AddressSanitizer: nothing found but short arrays for `sws_scale` (`dest[4]`), also in `media.c`.

## Skins at rest while paused (this fork, y2r-ro3o)

`skin::rest`: what a skin keeps moving (`scroll` `always`, `frames`, `pan`) ends `MOVES_FOR` (60 s) after the pause or
the last key and goes on where it stood with play, a key or a lit screen. An element that moves by itself takes its
time from `clock` in `skin/draw.rs`. `titles::tests::paused_and_at_rest_no_skin_asks_for_a_frame` draws every skin of
the repository paused.

## Star ratings (this fork, y2r-qnwh.10)

`marks::Marks` keeps 0 to 5 stars by the song's path in `state/song-marks.json`, never in the song's file; it is
written with the session's checkpoint, 15 s after the press at most: one rating is a line in `song-marks.later`, and
all of them are written when songs moved or many lines gathered. A failed save waits 1 minute, then twice as long each
time up to an hour, but not before sleep or power off. `Marks::follow` runs with every new library: a
mark without its song is set aside, not dropped, and comes back at the same path, under the same name and size, or
beside its old place with another ending. A file at the same path with another size, title and length is another song.
`reborn-ui::ratings` has the Rating row, the picker (`Modal::Rating`) and the stars in lists; skins have `{stars}` and
`rated`.

A song the listener never rated shows the rating in its tags (`Track::tag_rating`, 0 to 100) in whole stars, a half one
up (`Marks::stars`), everywhere: lists, skins, My Top Rated and smart playlists. Any choice in the picker is a mark of
the player's own from then on, also No Rating and also the number the tags have.

## Smart playlists (this fork, y2r-qnwh.11)

Playlists > Smart Playlists (`playlists_ui::SMART`, a filter of the Playlists screen) has the ready lists of
`play_options::SMART`; each is Songs with a filter, built when opened and again when plays or stars change
(`play_options::follows`). `play-stats.json` also keeps skips (Next between 2 and 20 s, as ponticello counts them) and
the times of the last play and skip. `app/reborn/src/heard.rs` gives those only from a clock that is set (by hand too), afterwards when it
is set later in the same start; else they stay unknown (0). Songs that made room in the 5 000 records are remembered as
played.

Own lists: `reborn-core::smart` has the rules (ponticello's names, so its lists can be read; one this player cannot judge
is kept as it was and says why) and finds the songs; `state/smart-lists.json` is written with the ratings
(`app/reborn/src/marks.rs`). `reborn-ui::smart_ui` has their rows and the editor: pages of the Playlists screen whose
filter (`smart:PAGE:RULE:FIELD:OP:ID`) says what is chosen so far. Songs opens one with the filter `own:ID`. Rules on
days count only with a clock that is set (`SmartLists::clock_is_set`); songs played at an unknown time are left out and
counted. "At least three stars" is saved as more than two.
