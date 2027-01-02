# Y2Reborn

Reborn is the music player of [Y2Linux](https://github.com/unxmaal/Y2Linux), a replacement operating system for the
Innioasis Y2. It is built for the Y2's click wheel and small screen, and draws up to 60 frames per second.

It is for owners of a Y2 who keep their own music files and want a player that needs no account, no phone and no network.
Reborn has no installer of its own: it is part of the Y2Linux image.

<p align="center">
  <img src="docs/images/reborn-hero.png" alt="Reborn's Home screen, Now Playing with its progress wave, and Cover Flow" width="100%">
</p>

## Features

| Area | What Reborn does |
| --- | --- |
| Browsing | Artists, albums, songs, genres, composers, compilations and folders. Albums as Cover Flow or a grid. Search shows results while text is entered. |
| Playback | Gapless playback, crossfade up to 12 s, shuffle by song or album, repeat, an editable queue, playlists, favorites, lyrics, mixes from what was played. |
| Sound | Five-band equalizer with presets, profiles for 48 headphones (AutoEq), volume normalization (ReplayGain), balance. The headphone jack, the speaker and each Bluetooth device keep an equalizer of their own. |
| Bluetooth | Headphones and cars with SBC, AAC and LDAC. |
| Radio | Internet radio from radio-browser.info with favorites and imported station lists. FM radio on Y2 revisions whose hardware receives it. |
| Spoken word | Audiobooks and podcasts, subscribed to or copied, with chapters, a saved position and a speed per book from 0.75 to 2×. |
| Photos | JPEG, PNG and WebP in albums, a grid and full screen, with a slideshow that runs beside the music. |
| Appearance | 15 skins, others copied onto the player as folders, and a skin store on the player. |
| Controls | Every button except Power, and every turn of the wheel, can be given another command. |

## What this fork adds

This repository is a fork of [SchulzCode/Y2Reborn](https://github.com/SchulzCode/Y2Reborn), based on its 1.0 Beta 10.6.
The picture compares the two, together with the system each belongs to, as of 2 January 2027.

<p align="center">
  <img src="docs/images/fork-features.png" alt="Two boxes of features side by side, upstream and this fork. Both: Cover Flow, audiobooks, podcasts, videos, For You mixes, lyrics, internet and FM radio, Bluetooth, equalizer, sleep timer, Last.fm, skins, skin store. Only upstream: app store, app sandbox, app toolkit. Only this fork: star ratings, smart playlists, podcast feeds, visualizers, photos, voice memos, alarm clock, stopwatch and timer, Hold lock, composers, Tailscale access, updates over SSH, a player without root." width="100%">
</p>

- [Star ratings](#star-ratings) and [smart playlists](#smart-playlists)
- [Podcasts, subscribed to or from a folder](#podcasts)
- [Visualizers](#visualizer)
- [Photos](#photos)
- [Voice memos](#voice-memos)
- [A stopwatch and a timer](#stopwatch-and-timer), and [alarms](#alarms)
- [A lock for the buttons](#lock)
- Lists by composer and by compilation, and covers that turn over in [Cover Flow](#cover-flow)
- Reborn runs without root rights

The [changelog](CHANGELOG.md) lists every change, the pull request it came from, and which changes have run on a Y2.
Those under "Not in an image yet" have been tested on a computer only.

## Install

Install Y2Linux; Reborn comes with it. The [Y2Linux readme](https://github.com/unxmaal/Y2Linux#install) has the steps.
This fork publishes no releases, so its additions need an image
[built from source](https://github.com/unxmaal/Y2Linux#build-an-image). Upstream's
[release](https://github.com/SchulzCode/Y2Linux/releases/latest) contains upstream's Reborn.

## Use

Copy music onto internal storage or the SD card over USB, in any folder layout. Reborn finds it by itself. Covers come from
the file or from `cover.jpg` or `folder.jpg` in the album's folder.

| Control | Action |
| --- | --- |
| Turn the wheel | Moves through a list; changes the volume on Now Playing. A fast turn jumps by letter in long lists |
| Select (centre) | Opens or plays the row. On Now Playing: turn to pick a time, press again to go there |
| Hold Select | Opens the options of a song, album or playlist, and the menu of Now Playing. On a setting: explains it and offers Restore Default |
| Back | Returns to the page before |
| Power | Turns the screen off or on |
| Power three times quickly | Locks or unlocks the buttons and the wheel |
| Hold Power | Opens the Quick Menu: Wi-Fi, Bluetooth, brightness, sleep timer, Lock, Restart, Power Off |

A list left alone while music plays returns to Now Playing after one minute. The time is set under Settings ›
Display & Battery › Back to Now Playing.

<p align="center">
  <img src="docs/images/reborn-browse.png" alt="Music, an album page and live search results" width="100%">
  <br><em>Music, an album and search</em>
</p>

<p align="center">
  <img src="docs/images/reborn-listen.png" alt="Internet radio, an audiobook playing and the Up Next queue" width="100%">
  <br><em>Internet radio, an audiobook and Up Next</em>
</p>

*The pictures come from Reborn's own drawing code with sample music.*

## Using each feature

### Cover Flow

Settings › Home & Lists › Cover Flow sets what Select does on a cover: turn it over to show its songs, or open the
album's page. Off shows albums as a list. On a turned cover the wheel picks a song, Select plays it and Back turns the
cover again.

### Up Next

Hold Select on a song, album, artist, genre or folder and choose Play Next or Add to Queue. Now Playing's menu opens
Up Next, where songs can be moved and removed.

### Playlists

New Playlist stands at the top of Playlists. Playlists copied from a computer (`.m3u`, `.m3u8`) appear beside those made
on the player, and changes are written back into the file.

### Star ratings

Choose Rating in Now Playing's menu or in a song's menu and give one to five stars. Reborn keeps ratings itself and never
writes into a music file. A song without a rating on the player shows the stars its tags contain.

**Sync Star Ratings**, in Settings › Music & Storage › Sync Music, exchanges them with the computer the songs are synced from.
It is off at first and needs a sync program that can do it. When a song's rating changed in both places, the
computer's stays.

### Smart playlists

Playlists › Smart Playlists holds lists that fill themselves: My Top Rated, Recently Added, Recently Played, Top 25 Most
Played and Never Played.

To make one, choose New Smart Playlist, add rules (stars, genre, artist, composer, year, plays, skips and others), then set
the order and limit. Hold Select on the list to change its rules, rename or delete it. Rules that count days need a set
clock.

### Podcasts

Shows are added under Music › Podcasts in one of two ways:

- **Add Podcast**: type the address of the show's feed.
- **Add All in ...**: appears when a list of feeds (OPML, or a text file with one address per line) lies in the folder
  `Podcasts` on internal storage or the SD card. Afterwards the player offers to delete the list, because its addresses
  can be read by anyone who has the card.

A show lists the episodes on the player and those in its feed. Selecting one downloads it over Wi-Fi; selecting it again
stops the download. Opening Podcasts checks the feeds when Wi-Fi is connected and the last check was an hour ago, and
**Look for New Episodes** checks at once. Wi-Fi is never switched on for podcasts.

**Automatic Downloads**, at the end of a show's page, is off at first. When it is on, the show's newest three episodes
are downloaded without asking, at most three of a show and 1 GB of all shows at a time. It works only while the screen is
on, Wi-Fi is connected and the battery is not low, and the feeds are checked every three hours at most. An episode that
was deleted, heard and removed, or stopped does not come back by itself.

Downloads that were finished are deleted after a day; **Heard Downloads** switches that off. Starred episodes and copied
files stay. A download stops before less than 500 MB are free.

Copied files work too, with one folder for each show:

```text
Podcasts/Name of the Show/Episode 12.mp3
```

Each show lists its episodes with the newest first. An episode keeps its position, speed
and chapters, and is left out of the music lists and of shuffle.

### Audiobooks

Copy books into a folder named `Audiobooks`, one folder per book, or copy any `.m4b` file. Books keep their position when
the player is off ([guide](https://github.com/unxmaal/Y2Linux/blob/main/docs/AUDIOBOOKS.md)).

### Lyrics

Choose Lyrics in Now Playing's menu. They are read from an `.lrc` file with the song's name beside it, or from the song's
tags. Timed lyrics follow the music: the wheel picks a line and Select plays from it.

Settings › Music & Storage › Find Lyrics Online, off at first, looks up songs without lyrics on LRCLIB when the page is
opened. It sends the song's artist, title, album and length ([guide](docs/lyrics.md)).

### For You

Music › For You has mixes made from what was played on this player: Daily Mixes, On Repeat, Rediscover and others. They are
there once enough was played. Start Mix in a song's menu begins one with songs that go with it. Settings › Sound › Playback ›
Keep Playing, off at first, goes on with songs that fit after the last song of the queue.

The list of what was played stays on the player. Settings › Music & Storage › Listening History switches it off or clears it.

### Delete and select

Hold Select on a song, album, book or video and choose Delete… to remove its file, after a question. Select… marks several
first, for a playlist, the queue or to delete them together.

### Visualizer

Choose Visualizer in Now Playing's menu. There are seven: a spectrum of blocks, orbits round the cover, an oscilloscope,
hexagons, a fire, a tunnel and a flight through stars. Each song brings the next one; Select changes it at once and keeps it
until the page is left. The blocks take the colours of a skin that shows a spectrum on Now Playing.

### Photos

Copy pictures into a folder named `Photos` on internal storage or the SD card. Folders in it are albums, and so are those a
camera made under `DCIM` on the card. Photos then appears on Home.

Settings › Music & Storage › Sync Music also brings the photo albums chosen on the computer, when its sync program can do
that. They go to `Photos/Mac` on the SD card. A later sync removes only pictures it brought itself; all others stay.

In an album the wheel chooses a photo and Select opens it. There the wheel goes to the next one, and Select starts or stops
the slideshow. Time per Photo in the album's menu sets 5, 10 or 20 seconds. The slideshow keeps the screen on, ends 30 minutes
after the last button, and does not run while the battery is low or Battery Saver is on.

JPEG files up to 50 megapixels are shown (24 if progressive), PNG and WebP up to 12. HEIC photos, the iPhone's usual format,
cannot be shown; export them as JPEG. The player only reads the pictures.

### Voice Memos

Voice Memos records with the player's own microphone. It is on Home when the image has the microphone's driver, as this
fork's images do. New Recording starts at once; below it the page shows how much still fits and where.

- Recordings are WAV files in the folder `Voice Memos` on the SD card or internal storage, and can be copied to a computer.
- The screen may go dark while it records. Any button then shows the recording first. Back stops and saves.
- A recording is also saved before the battery runs low, the storage fills up or the player switches off, and after 4 hours
  in the dark.
- While a memo plays, Previous and Next move 10 seconds. Delete asks first.

### Stopwatch and timer

Both are under Settings › System › Date & Time, and can be put on Home. The timer runs from 1 minute to 24 hours. At its end
the music pauses and a tone sounds; any button ends the alert. The player stays awake while a timer runs, unless the battery
is nearly empty. A restart ends the timer.

### Two Bluetooth devices

Headphones and a car can be connected at the same time. One of them has the sound; Settings › Bluetooth says which.

- A device that connects while nothing plays gets the sound. While music plays on another device or in plugged headphones,
  it stays there, and a notice offers the new device: Select moves the sound. Music on the speaker moves at once.
- A voice memo that is recorded or played is left alone. The new device gets the sound afterwards.
- Play, Next or Previous on a connected device brings the sound to it. This needs the BlueZ of this fork's images.
- An output chosen by hand, plugged headphones too, stays until it goes or a button is pressed on the other device.
- When the device with the sound goes or the plug is pulled, the music pauses. The other one gets the sound with the next Play.

### Alarms

Settings › System › Date & Time › Alarms keeps up to five, each with a time, its weekdays or once, and a sound: a tone,
the song that plays while it is chosen, or a playlist. The page says when the next one rings.

- An alarm rings while the player is on or asleep, not when it is powered off. It needs a clock that is set.
- With headphones plugged in it rings in the headphones, never on the speaker; the page says so. Otherwise it rings on the
  speaker, also with the speaker switched off for music. On Bluetooth it changes to the speaker after 30 seconds.
- It begins softly and rises for 20 seconds, whatever the volume was. The vibration motor joins in; a switch turns that off.
- Any button lets it ring again 9 minutes later, three times at most. Holding Select ends it. Both work while the player is
  locked, and it stays locked.
- Music that plays is paused and stays paused. A playlist as the sound replaces the queue.
- Nobody answers for 10 minutes, or the battery is nearly empty: the player shows later that the alarm was missed.
- A song that is gone or cannot be played is replaced by the tone.

### Lock

Press Power three times quickly, within about a second. The buttons and the wheel then do nothing, a small lock stands
in the status bar, and the screen stays as it was: on until its usual time is over, or off. A single press of Power
shows the lock screen for four seconds, on a lit screen any other button and the wheel too, also over an app. Three
presses unlock again. Hold Power and choose Lock does the same. The music
and the buttons of headphones or a car are not affected. Holding Power on turns the player off as before, and starting
it unlocks it.

While it is not locked, any button or the wheel lights a dark screen. Play/Pause, Previous, Next and the volume also do
their work. Settings › Display & Battery › Buttons Light Screen turns this off: only Power then lights the screen. A screen
that is lit by accident costs battery, so in a pocket the lock, this setting or the Pocket layout is the better choice.

### Sleep timer

Choose Sleep Timer in the Quick Menu or in Now Playing's menu.

### Radio

Internet radio needs Wi-Fi. Stations are listed by popularity, country and genre, and found by search. Station lists can be
imported as `.m3u` or `.pls` files. FM radio uses wired headphones as its antenna
([guide](https://github.com/unxmaal/Y2Linux/blob/main/docs/FM-RADIO.md)).

### Equalizer and headphone profiles

Settings › Sound › Equalizer has presets, a custom curve and Headphone Profile. AutoEq `ParametricEQ.txt` files in a folder
named `EQ` on internal storage or the SD card are offered there too ([guide](https://github.com/unxmaal/Y2Linux/blob/main/docs/HEADPHONE-OUTPUT.md)).

### Skins

Settings › Skins shows each skin as a picture; Select uses it. Get Skins opens the skin store. To add one by hand, copy its folder into `Skins` on internal storage
([how to make a skin](docs/skins.md)).

<p align="center">
  <img src="docs/images/reborn-skins.png" alt="Now Playing in eight of the skins" width="100%">
  <br><em>Now Playing in eight of the skins</em>
</p>

### Buttons

Settings › Buttons & Wheel › Buttons gives each button, hold and turn of the wheel another command, separately for menus,
Now Playing and the dark screen ([guide](https://github.com/unxmaal/Y2Linux/blob/main/docs/BUTTONS.md)). The same page has
the wheel's click and the haptic ticks.

### Home

Settings › Home & Lists › Home Menu sets which entries Home shows and in which order. On a player paired with a computer, Sync
Music is one of them, off at first.

### Last.fm

Settings › Music & Storage › Last.fm › Connect with Your Phone shows a QR code for signing in. Plays wait on the player while it is
offline ([guide](https://github.com/unxmaal/Y2Linux/blob/main/docs/LASTFM.md)).

- With the QR code, the password is typed only into Last.fm's own page. The sign-in by password sends it once over HTTPS and
  does not store it.
- The player keeps Last.fm's session key in one file in `/data/reborn/state`, which is not reachable over USB. Access can be
  revoked on last.fm under Settings › Applications.
- The app key is not in this repository. An image built without one has no Last.fm.

## Known issues

They are listed in the [Y2Linux readme](https://github.com/unxmaal/Y2Linux#known-issues) and in
[Reborn's current state](docs/CURRENT_REBORN_STATE.md). Report a problem with this fork in
[its issues](https://github.com/unxmaal/Y2Reborn/issues), and to
[upstream](https://github.com/SchulzCode/Y2Reborn/issues) only if it also occurs with upstream's release.

## Development

### Build

Reborn is written in Rust **1.99.0**, which `rust-toolchain.toml` pins together with the `armv7-unknown-linux-gnueabihf`
target. All crates are in `vendor/`, so builds work offline. A build on the host needs `pkg-config` and the development
libraries of FFmpeg (`libavformat`, `libavcodec`, `libavutil`, `libavfilter`, `libswresample`, `libswscale`), ALSA, D-Bus,
SQLite, libdrm, GBM, EGL and GLES v2.

The program for the player is built only by Y2Linux, which provides the cross compiler and the libraries. Check out this
repository next to Y2Linux as `../Y2Reborn` and follow
[its build instructions](https://github.com/unxmaal/Y2Linux#build-an-image).

### Test

```sh
cargo fmt --all -- --check
cargo test --workspace --locked --offline
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
```

Tests on a computer do not cover the display, sound or power of a Y2. Those need the device.

### Draw the screens

`reborn-preview` draws every page with sample data, using the code that runs on the player:

```sh
cargo run --release --bin reborn-preview -- OUT [--skin skins/classic]
python3 tools/preview/render_previews.py OUT --output PNG_DIR
```

### Contribute

Pull requests of any kind and size are welcome, without an issue or approval first. See [CONTRIBUTING](CONTRIBUTING.md) and
Y2Linux's [coding standard](https://github.com/unxmaal/Y2Linux/blob/main/docs/CODING-STANDARD.md).

### Source tree

| Path | Contents |
| --- | --- |
| `app/reborn` | The player, `rebornctl`, `reborn-bench` and `reborn-preview` |
| `crates/` | `reborn-core` (state), `reborn-ui`, `reborn-graphics`, `reborn-audio`, `reborn-media` (FFmpeg), `reborn-library` (SQLite), `reborn-platform` (Y2Linux API), `reborn-control`, `reborn-observability` |
| `skins/` | The skins that come with Reborn |
| `assets/` | Fonts, UI art and media test fixtures |
| `tools/` | Cross build, previews, asset generation, qualification helpers |
| `vendor/` | Vendored, checksummed crate sources |
| `docs/` | Documentation; start at [docs/README.md](docs/README.md) |

On the player, Reborn keeps its state in `/data/reborn` and plays music from `/media/internal/music` and `/media/sd`.

## Licence

MIT (see [LICENSE](LICENSE)). The Open Sans glyph data is under the SIL Open Font Licence
(`assets/fonts/OpenSans-OFL.txt`). Firmware, keys (including the Last.fm API key), Bluetooth bonds and private device data do
not belong in this repository.
