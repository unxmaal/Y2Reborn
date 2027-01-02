# Changelog

What this fork changed in Y2Reborn, on top of [SchulzCode/Y2Reborn](https://github.com/SchulzCode/Y2Reborn) 1.0.0-beta.10.4.10 (1 January 2027; until #189 on 1.0.0-beta.9.3.71 of 19 December 2026). Upstream's own changes are not repeated here. The system below the player has [its own changelog](https://github.com/unxmaal/Y2Linux/blob/main/CHANGELOG.md).

- Each part is one test image, newest first, with the day it was built. The letters are this fork's own; no public release has been made from it yet.
- Numbers lead to the pull request with the details and the tests.
- Every change is tested by programs, most images also in an emulator. **On a Y2** says what was seen on a real player.

## Not in an image yet

- Upstream's 1.0.0-beta.10.5 to 10.6 are in. A video pauses when Back or Home leaves it; its menu and Up Next let it run. Long films that a server converted now open. Those already on the player were refused before and appear after the next scan, which for that reads every folder once. Songs, videos, albums and playlists that an app keeps in App Music or App Videos have a small cloud, in lists before the length and the stars, and Song Info says so. Get Skins gains new skins as they are published. Upstream's app store stays off, so its new apps and the screen time it tells them do nothing here. (#197)
- A Bluetooth device that connects without a code is no longer shown as if it had one, and a paired device that asks for something else says for what. Addresses of stations and logos are checked as podcast addresses are; stations without https and those at home that you added still play, and old Shoutcast servers play again. Lyrics in a song's tags are read within limits, and a repair of a card that the memory is too small for is not begun. (#196)
- A podcast episode that downloads by itself stops when music starts on Bluetooth headphones, and is fetched again later. Before, only its start waited for the music: one under way went on over the radio that the headphones share with Wi-Fi. An episode you asked for with Get goes on. (#195)
- Four faults around the card and long lists. Playlists beyond the 1,000 that are listed come back when there is room; before, only a changed folder brought them back, so the next scan reads every folder once. Two things that write to the card at the same time no longer close it under each other. Deleting a song no longer stops the buttons and the screen while the card is slow, and the song stays in the list until its file is gone. When a sync brings more star ratings than can be read, or the list ends in the middle, the page says so and the list is kept until the next sync. (#194)
- With the screen off, the covers of the songs that go by are no longer read. Every new song in the dark had its cover decoded for nobody, and each time the system kept all four processor cores on for about a minute and a half. The cover of the song that plays is read as the screen lights; if that takes too long, the picture for no cover shows first, never the last song's. Not measured on a Y2 yet. (#193)
- With two Bluetooth devices connected, Settings and the Bluetooth page name the one with the sound. With a cable that does not charge, the battery says "Not charging" instead of "On battery", and a low battery no longer asks for a charger that is there. Lyrics files of older Windows programs (Windows-1252, UTF-16) are read, and a lyrics file that cannot be used no longer stops the search in the song's tags and online. (#192)
- A clock set by hand now gives plays their time, in For You, in smart playlists on days, in the scrobbler log and for Last.fm; before, such plays never got one. So does a clock the network set more than a day ago. A play heard before the clock is known is kept and gets its time later, also after a restart. A play with an impossible time is not sent to Last.fm. A Wi-Fi network without internet counts as connected, so Wi-Fi Share and Sync Music work in it. The automatic time zone is looked up again in another place whose network has the same name. Now Playing on Last.fm names the song that was playing at the start, and Less Like This counts while the clock is behind. (#191)
- What is the owner's is no longer forgotten, deleted or called gone without knowing. Another SD card in the player no longer makes it forget the podcast downloads on the first one. An episode that would not fit in any case no longer costs the downloads already heard. Forget Wi-Fi Networks and Remove Bluetooth Pairings say so only once none is left; with Wi-Fi off the player says to turn it on first. Before, it said "forgotten" and kept every password. Found by tests, not on a player. (#190)
- Upstream's 1.0.0-beta.10.4.10 is in. New from it: a lyrics page that can look for lyrics online (off at first), For You with mixes from what was played, Start Mix and Keep Playing (off at first), Settings with each page in two halves, skins chosen from pictures, songs deleted or selected several at once, and one rule for covers. Settings has new places: Library is now Home & Lists and Music & Storage, Display & Skin is Skins and Display & Battery, and Battery is Charge and Sleep under Display & Battery. Eight skins are gone from new images; a player that uses one of them keeps that one. What this fork added stays, and the app store and upstream's updates stay off. (#189)
- The player can name its playlists, albums, artists and songs by number, as a car's browser asks for them, in the order of its own pages. A long list is put together in short pieces, so a big library does not hold up the screen. Voice memos, audiobooks, podcasts and videos are not in it. Nothing asks for it yet. (#187)
- Bluetooth devices of other people that a search finds are no longer in the log, the status answers or the diagnostic bundle: the log leaves them out, the status only counts them, and the bundle hides a name as it hid the address. Before, the log held the address of every headphone or speaker found, the status also the name. Paired and connected devices stay in log and status as they were. (#176)
- The player can search for what is on the air for the app in front: each Wi-Fi access point or Bluetooth device with its strength. It never switches a radio on that the listener switched off. Sound over Bluetooth, a connection, the Wi-Fi page and the dark screen end it, and so do ten seconds in which nobody asks. The light may stay on for at most five minutes after the last key, never at a low battery. Nothing uses it yet. (#175)
- When the player switches Wi-Fi off by itself for want of a network, it remembers that this was not the listener, also across a restart. Nothing shows it yet: it is there so that an app that looks for a network may wake Wi-Fi for that time, and never when the listener switched it off. (#173)
- Two tests, of headphones pulled at a song's end and of a car that loses the stream, no longer fail on a slow computer. Nothing changes on the player. (#183)
- Play after a pause sounds in the output the player names. Before, music paused in the headphone jack went on in the speaker when the plug was pulled and Play came within three seconds, although connected Bluetooth headphones had the output; music paused in Bluetooth headphones could go on there after another output was chosen. Crossfade and Gapless changed in a pause count from the next Play. (#186)
- A menu keeps to what it was opened on when the playlists, the library or the FM stations are read again meanwhile. Before, Delete in a playlist's menu could take the playlist next to it, and Add to Playlist or the heart another song. The questions before a playlist is deleted or cleared name it. (#185)
- Voice Memos: Delete removes the memo the question named. Before, when the list was read again while the question was open, it could remove the one next to it. (#184)
- The page of an update that did not start properly says that the player restarts by itself once nothing plays. Before, it asked for Power. (#174)
- With two Bluetooth devices connected, the sound goes where it is wanted. Headphones in a pocket no longer keep it when a car connects: a device that connects while nothing plays gets the sound, and while music plays there or in plugged headphones a notice offers it with Select. Play, Next or Previous on a car or headphones brings the sound there. The Bluetooth page says which device plays. (#180)
- A power off, also one by an empty battery, waits up to two seconds for a running Sync Music to leave the card and then ends it. Before, a sync program that hung at that moment left the card and the player's own storage in use, and the card counted as not properly removed. The next sync brings the song that was half copied (#182).
- Sync Music counts the songs while it compares those on the card with the computer's, which can take many minutes with a full card and no record of it. Before, the page said only "Checking". It needs a newer sync program; with the present one the page stays as it was. (#178)
- The line under Software Update on the System page says to connect a computer where updates need one. Before, it promised an update over Wi-Fi that the page behind it did not have. (#179)
- Voice memos on Internal Storage are readable by the player alone, set for each file and its folder. (#181)
- Voice Memos: record, pause, list, play and delete with the player's own microphone, on an image with its driver. Recordings are WAV files in the folder "Voice Memos" on the card or in Internal Storage. A recording goes on with the screen off; any button then shows it first. It is saved before the battery runs low, the storage fills up or the player switches off, and after 4 hours in the dark. (#177)
- Software Update names an update that did not work and went back, and asks before it is tried again. It also asks before a version that lacks something yours has. Updates over Wi-Fi remain switched off, there is no release of this fork yet. (#171)
- The player starts and plays also when Internal Storage is full or read-only. Before, it ended with "Couldn't Start". It says once on Home what is wrong and that nothing new is saved; what was saved stays as it was. When there is room again, the place, stars and play history are saved within ten minutes, without a restart. (#172)
- A short look at the lit screen no longer keeps an unused Wi-Fi on for five minutes: if it was off because nothing used it, it goes off again one minute after the screen does. A page that uses the network, Tailscale until it is switched off, or a session through it keeps the five minutes. (#165)
- With the screen off, a playing song no longer keeps the two-second checks going: battery and card are looked at every 10 seconds and the diagnosis is written every 30, as they already were with nothing playing. A card pulled during a song is still noticed at once. (#164)
- With a long queue, Next no longer writes the whole queue now and then, for example the first time after a restart: a song that was still loading when the place was saved counted as a change of the session. Now only the kilobyte with the place is written. (#170)
- Playlists of up to 20,000 songs play whole, also shuffled. Before, playing ended after 5,000 songs and Shuffle took only 5,000 of them. A song change now saves one kilobyte with the place in the queue instead of the whole queue, which is written when anything else changes; an older Reborn reads the same session, keeps 5,000 songs around the current one after switching off during a song, and starts at the song of the last whole save after a power cut. (#168)
- Sync Music also brings photo albums chosen on the computer, into Photos/Mac on the SD card, after the music. The page shows how far it is, and Photos shows them without a restart. A problem with the photos leaves the music synced; pictures already there and all others are left alone. It needs a sync program that knows photos. (#169)
- Sync Music is easier to find: it is the first row of Settings > Library, and a paired player offers it under Home Menu, off at first. (#167)
- An alarm with a song over an open app that makes sound rings with the tone, as before, and no longer shows a message about paused music under the alarm. (#166)
- There are alarms, up to five, under Settings > System > Date & Time: a time, weekdays or once, and a tone, a song or a playlist. The clock chip wakes a sleeping player for them; a player that is powered off stays off. With a plug in the jack an alarm rings in the headphones, never on the speaker, otherwise on the speaker; it rises for 20 seconds, the vibration motor joins in, any button puts it off for 9 minutes and Select held ends it, also while the player is locked. An alarm nobody answered, or that an empty battery prevented, is named afterwards. On a system without the request for the clock chip the player stays awake for an alarm within 8 hours and says that a later one may not ring. (#163)
- Restarting and switching off: when the power service is busy for a moment just as everything is saved, the player waits for it instead of ending at once. Before, that answer could be lost, and the dark screen stayed up to ten seconds longer. (#161)
- The contribution page is this fork's own: any pull request is welcome, without an issue, approval or size limit first. Issues are open, and their forms point to this fork. (#162)
- Upstream's 1.0.0-beta.9.3.74 to 9.3.81 are in: Get Skins with its skins, smooth edges in Cover Flow, a slider's step that no longer waits, Play after the queue ran out, a song's own cover before its folder's. Upstream's app drawer and app store are in the code and switched off: this fork starts its apps beside the player, which goes on running. (#158)
- Sync Music can exchange star ratings with the computer, with a switch that is off at first. The computer's rating stays when both sides changed one, and ratings that do not fall on whole stars are kept exactly. It needs a sync program that can do it; with an older one the music syncs as before. (#160)
- Lock: a button or the wheel pressed while the player is locked and the screen is lit shows the lock screen for 4 seconds, over an app too, instead of doing nothing without a word. The press still does nothing and keeps neither the screen nor the player awake; in the dark only Power lights the screen. (#159)
- Podcasts: each show has a switch for automatic downloads, off at first. The newest three episodes come while the screen is on and Wi-Fi is connected anyway, up to 1 GB for all shows and never below 500 MB free; not on a low battery, and what was heard or deleted does not come back. (#157)
- Five more full-screen visualizers: a spectrum of square blocks with falling peaks, in the skin's colours where it has a spectrum of its own, an oscilloscope, a fire, a tunnel and a flight through stars. Select goes through all seven, and each song brings the next one (#153).
- Star ratings: the player keeps when each one was given, once its clock is set, for a later sync with a music library. Nothing shows it and nothing is sent; an older Reborn reads the same file. (#156)
- Skins: a long title (a photo album's folder, Last.fm Username, Headphone Level) no longer runs into the icons or the clock beside it; it ends with an ellipsis where the free place does. Mono shows 12:58 PM whole. Measured in all 23 skins with every icon on. (#155)
- Three quick presses of Power lock the buttons and the wheel, with the screen on or off, and three more unlock them. While locked, one press of Power shows a lock screen in the look's own style, and a small lock stands in the status bar, whose icons now stay clear of its frame, clock and title in every look. Holding Power no longer unlocks. In the dark any button or the wheel lights the screen, and Play/Pause, Previous, Next and the volume still act; Settings › Display & Skin › Buttons Light Screen turns that off (#154).
- Photos: the pictures under `Photos`, and under `DCIM` on the card, as albums, a grid and full screen, with a slideshow beside the music. Home shows the place once there are photos; HEIC is named and not shown. An app, another page or a dark screen ends the process that decodes, and frees its memory (#152)
- Podcasts can be subscribed to on the player: type a feed's address under Music › Podcasts, or put a list of feeds (OPML or text) into a folder named Podcasts. A show lists its episodes and each is downloaded by choosing it. Opening Podcasts looks for new episodes when Wi-Fi is connected and an hour has passed; nothing switches Wi-Fi on or downloads by itself. Heard downloads are deleted after a day, which can be switched off, and 500 MB always stay free. (#151)
- Groundwork for photos, not used by any page yet: JPEG up to 50 megapixels, PNG and WebP up to 12 are decoded small in a process of their own with 128 MB at most, turned as the camera was held; a photo that is broken or too large costs only itself. HEIC is recognized and refused (#149)
- Bluetooth: when a car or headphones stop the sound stream while a song plays, the player starts it again within about a second at the same place, once; before, playback ended after three seconds with an error. If that does not work the song pauses and says so, and Play goes on. The log now names a stalled stream and who stopped it (#148).
- Covers, station logos and skin pictures: the code that scales them read a few bytes beyond its own data. No fault of a player is known to come from it (#146).
- Bluetooth remote: a car or headphones no longer hear "paused" while the next song loads, after a skip or at the end of a song, and a pause and the play after it no longer look like a new song at 0:00. A pause, a stop or a song that cannot be played is told at once, not up to a quarter of a second later (#145).
- With a skin, the page of an audiobook or a podcast episode names its title, its author or show, and how long it is or what is left of it; before, most skins showed only its buttons. In Cover Flow a long title no longer cuts off which album you are at: the name is shortened instead (#144)
- A skin whose title, picture strip or drifting cover never stops moving comes to rest one minute after a pause or the last button press, so that the screen is no longer redrawn; it goes on with play, a button or when the screen is lit. While music plays nothing changes. (#143)
- Groundwork for podcast feeds, not used by any page yet: a reader for RSS, Atom and OPML with limits on everything it reads, and a download that shows a feed's address in no log, error or process list, checks every redirect and never lets a feed lead into the home network. (#142)
- The list of places in audiobooks and podcast episodes no longer grows without end: with more than 2,000 of them the player forgets the finished episodes heard longest ago whose files are deleted. Places in books, in episodes heard half and in files that still exist are never removed, and neither is any on a card that is out. (#141)
- There is a stopwatch with laps and a timer of 1 minute to 24 hours, under Settings > System > Date & Time and, if wanted, on Home. When the timer ends, an alert comes over whatever the screen shows, an app too, what plays is paused and a tone sounds in the headphones or on the speaker, at the volume of the music; any button or a turn of the wheel ends it, also while the buttons are locked, and the music goes on. The player stays awake while a timer runs, except when the battery is nearly empty, and a restart ends the timer; the stopwatch goes on while it sleeps. The five fields of the date and the time are on a page of their own now, Set by Hand. (#140)
- Music has Podcasts once there are files in a folder named Podcasts, inside or on the card, with one folder for each show. Each show lists its episodes, the newest first, and says how many are new. An episode keeps its place, its speed and its chapters as an audiobook does, and is in none of the music lists, so shuffle never plays one. The search and Storage name podcasts too. (#138)
- A song that was never rated on the player shows the stars its file has from a computer, in lists, skins, My Top Rated and smart playlists; half stars count as whole. A rating given or taken away on the player always goes first, and the files are never changed. (#139)
- With the buttons locked, a button pressed under the lock does nothing even when it is let go after unlocking (Next skipped a song then), and one already held as the lock goes on still ends as usual. (#137)
- A saved session with a value this version does not know, as after going back to an older system, costs only that value. Before, the queue, the place in the song and the audiobook were lost as well. (#134)
- A card taken out while its songs are being read is read in full when it comes back. Before, the songs that failed in that moment stayed missing until a restart or Scan for Music. (#133)
- Smart Playlists can be made on the player: choose what songs must have (stars, genre, artist, year, how often or when last played, and more), how many of them and in which order, all with the wheel. The list fills itself and follows every play and rating. Hold Select on it to change its rules, rename or delete it. Without a set clock, lists that ask for days say so. Stars given while the sound is just starting are no longer refused. (#132)
- With Wheel Click on Always, the sound is back at its full reserve one second after the wheel stops, no longer after ten. The reserve is what keeps the music going when the player is held up. (#131)
- When the player cannot save where it is, because its storage is full or faulty, it says so once and tries again after one minute, then ever more rarely, up to every ten minutes. Before, it wrote everything again every 15 seconds. Switching off no longer waits seven seconds longer in that case. (#127)
- The Quick Menu (hold Power) has Lock: every button and the wheel do nothing until Power is held again, with the screen on or off. A press shows how to unlock. Holding Power on still turns the player off, and a start unlocks. (#135)
- Playlists has Smart Playlists, lists that fill themselves: My Top Rated, Recently Added, Recently Played, Top 25 Most Played and Never Played. For later ones the player also keeps how often a song was skipped and when it was last played, as far as its clock was set. (#122)
- Songs can be rated with one to five stars, from Now Playing's menu and from a song's menu. Now Playing, song lists and the skins show them. The player keeps them itself and never writes into a song's file; they stay with a song that was moved or encoded anew, and with a card that is out. (#119)
- Settings has a page for Tailscale where the system comes with it: on for one hour or until switched off, sign in by scanning a code, and the name and address other devices reach the player at. It is off until switched on, and Sign Out asks first. (#115)
- The visualizer changes by itself: each song brings the next pattern. Select changes it at once, and the one chosen then stays until the page is left. (#114)
- A list of networks that cannot be read stays as it was, and a library that could not be read at the start is read after the scan. A late refusal by Last.fm for an old sign-in no longer signs out the new one. (#112)
- The licence text beside the Noto fonts in the skins is theirs: the SIL Open Font License, not the Apache License. (#111)
- An audiobook keeps its place when the file it was in is replaced by one of another format or removed. Before, the book started over and the place was lost. (#110)
- The tests of a song change and of a held pause no longer fail because the computer that runs them is busy. Nothing in the player changed. (#116)
- The test that many songs are queued and cleared in good time counts what each step passes over, no longer the time, so a busy computer does not fail it. Nothing in the player changed. (#117)
- A title too long for its place moves in Reborn's own look: in the row in focus and on Now Playing it slides through twice and then stays cut as before. It stands still with the screen off and in Battery Saver, and nothing is drawn while it rests. (#120)
- On Now Playing a press of Select moves through the song: turn the wheel to pick a time, Select goes there, Back leaves it, and after ten seconds without a button it closes by itself. Holding Select opens the options, which a press did before. Stations and videos keep the press for their options, and a button layout of your own stays as it was saved. (#118)
- A drawing that leaves early, as an app's does, no longer keeps what moved on the screen before it: with a skin whose title or picture moves, the player went on drawing for as long as the app was open. (#121)
- A skin's moving title rests as Reborn's own does: it slides through twice and is then cut, and begins again with another song or a lit screen. Before, it moved for as long as the screen was on. Long titles now also move on Now Playing in Winamp and Classic. A skin that wants one without end asks for it by name (`"scroll": "always"`). (#125)
- The wheel's click and the light buzz of the buttons are offered once on Home: at the first start, and once after this update to a player that has neither. Wheel Click has a third choice, Always: it also ticks over the music, in lists and not while the wheel turns the volume. Bluetooth headphones never tick. (#124)
- A list left alone while music plays gives way to Now Playing after one minute without a button, also while the screen is off, so it wakes there. Back returns to the list at the same row. Settings > Display & Skin > Back to Now Playing has 30 seconds, 1 minute, 5 minutes and Off. A question, the keyboard, a list being changed and any page that is read or set stay. (#126)
- Home's title is only Reborn. The version is in System > About, as before, and in every error report. (#123)
- A genre leads to its artists, then to their albums in that genre. All Albums, All Songs and Shuffle All stand above the artists. A genre of one artist opens its albums at once, and an artist with one album in the genre opens that album. (#128)
- In Cover Flow, Select turns the cover over in its place: its songs are on the back, the wheel picks one, Select plays it and Back turns the cover again. Settings > Library > Browsing > Cover Flow has the choice between this, the album's page and Off. It turns at once, without moving, with Smooth Scrolling off or in Battery Saver. (#129)
- Music has Composers and Compilations where songs are tagged so. A composer opens their albums and songs, the search finds composers, and a Smart Playlist can ask for one. Compilations lists the albums marked as one or by Various Artists, and Artists List > Without Compilations leaves out artists who are on nothing else. The tags of all songs are read once more for this in the background; the library stays usable meanwhile. (#130)
- The tests of moving titles, covers and pictures, and of a short stall of Bluetooth sound, no longer depend on how busy the computer is. Nothing in the player changed. (#150)
- The readme is rewritten: what the player is, what this fork adds and in one picture how it compares with upstream, then installing, using, each feature, and development last. (#147)

## Image T, 28 December 2026

**On a Y2:** not installed yet.

- Wi-Fi and Bluetooth, switched off while the player is dark and does not need them, come back when Reborn had to start again meanwhile. A slow list of stations no longer lands in Favorites. Messages say what is wrong: radio without Wi-Fi, full favorites, a saved network that is gone, an update that needs the charger. An open network whose name is marked as UTF-8 can be joined. The Wi-Fi page no longer keeps an old error while it is connected. (#109)
- Pause while a song still starts keeps that song. When the start switched the equalizer to its output, as on a fresh install, or the screen's timeout was changed meanwhile, it went back to the song before. Joining or forgetting a saved network that is gone no longer shows the raw words of the Wi-Fi program. Moving titles in skins stay smooth after days without a restart. (#108)
- Mosaic, a new skin: tiles of bone and orange on black, with the time and the volume in large figures and the spectrum as stacked squares. Diagonal stripes mark a pause. (#107)
- Visualizer, in Now Playing's menu: shapes on orbits round the cover, and hexagons through which the beat spreads. Select changes between them, Back leaves. While music plays the screen stays on for 5 minutes there, unless Battery Saver is on. After the patterns of HYPE by Joshua Davis. (#106)
- The Winamp skin shows the spectrum under the clock, as the original did. Skins get a new element for it, `visual`: a spectrum or a waveform of the music as heard. It is measured only while it is on screen. (#105)

## Image S, 27 December 2026

**On a Y2:** not installed yet.

- Sync Music leaves the next song alone too, not only the one that plays. Removed while open, it kept the card writable until the next song change. (#103)
- Songs played and songs skipped are noted for the computer they were synced from, and handed over at the next sync. (#101)

## Image R, 27 December 2026

**On a Y2:** not installed yet.

- Sync Music: Settings, Library copies the songs and playlists chosen on a computer over Wi-Fi, when an image brings the program for it and the player is paired. It asks before it fills a new card or removes many songs. (#98)
- Two tests of Play after the last song wait for the sound, so that a busy build does not fail them. (#99)
- MP3 files with a WAVE header between the tag and the sound are read. Before, they were left out as unreadable. Scan for Music finds them. (#100)
- A test of songs that cannot be opened no longer passes or fails by the free space of the computer. (#102)
- Upstream's 1.0.0-beta.9.3.72 and 9.3.73 are in: a FLAC can resume and seek near its end, a speed page for books, Up Next keeps its place, a card that is read-only counts as a source, and codes on the "Couldn't Start" screen. (#92)
- A Wi-Fi scan asked for while Wi-Fi is already searching or joining shows its list. Before, it showed "wpa_supplicant rejected operation". (#96)
- A song or folder whose name is not UTF-8 is left out, and Settings, Library says how many. Before, it was listed and could never play. (#95)
- Less work every 2 seconds while music plays: the status record leaves out FFmpeg's list of decoders. (#94)
- CI tests the two halves of a change in both repositories together. (#93)
- This list has a part for image R. (#104)

## Image O, 27 December 2026

**On a Y2:** installed; no results yet.

- Mark This Moment: a row in Now Playing's menu, or a button, that notes a fault in the log as it happens. (#91)

## Image N, 27 December 2026

Emulator only.

- Next on the last song lets the music play on. Before, it stopped. (#88)
- Wi-Fi that finds no network switches itself off after 3 minutes and says so. (#89)
- The log notes button presses that come over Bluetooth, without song names. (#90)

## Image L, 27 December 2026

Emulator only.

- A broken song with a name that is not UTF-8 no longer ends the player. (#85)
- Every broken song of a scan is named in the log. (#86)
- The last lines of the log are written before the player ends. (#83)
- Six figures were missing in reports, gaps in Bluetooth sound among them. (#82)
- Software Update can offer a choice of whose releases to use. It shows only when an image names more than one source; none does yet. (#81)
- Tests and builds: steadier tests on a busy machine (#84, #87), GitHub actions pinned by commit (#79), no committed exceptions from the code-quality limits (#78), the website job is skipped where Pages is off (#80).

## Images J and K, 27 December 2026

Both hold the same player; K has a newer system. **On a Y2 (K):** a night asleep took the battery from 99 % to 92 %. Music over Bluetooth stuttered badly in a car; the cause is not known yet.

- Play after the last song starts it over. Before, it could play only the last moment. (#77)
- Wi-Fi Share keeps file names as they are and stops when its page is closed. (#71)
- A card repair gets the time it can need. (#76)
- Tests: a changed card that comes back (#72), a missing font, reader or card fails the run (#73), Y2Linux's script tests run in BusyBox (#74), the lyrics test no longer races (#75).

## Image I, 26 December 2026

The player no longer runs as root. **On a Y2:** buttons, sleep and charging near full worked.

- Everything that needs root goes through the platform's fixed list, Wi-Fi too. (#66, #68)
- Music is scanned once the player may read it. (#67)
- A card keeps its songs when only root may read its device. (#69)
- The FM page says in plain words what went wrong. (#70)

## Image H, 26 December 2026

**On a Y2:** start, playback, Wi-Fi, Bluetooth, sleep and waking, SD card, USB copy and FM radio worked.

- Power: the player waits for changes of the platform's state, the USB cable and a shutdown instead of looking again and again. (#41, #42, #43, #44)
- A failed audio output leaves the listener on their page. (#51)
- Headphone buttons act whatever page is open. (#52)
- A saved file that cannot be opened stays as it is. (#58)
- Installing an update gets the time the platform gives it. (#59)
- The player ends, so that the failure screen can come, when it cannot show a first picture. (#57)
- The player takes the display from the boot screen without a gap. (#61)
- Towards a player without root: requests to the platform (#65), copies of what it may not read (#63), the sleep lock (#62).
- Sound and screen are separate parts of the code now, and the order of a pass is tested. (#45, #46, #47, #48, #49, #50, #53, #54, #55, #56)
- Boot and charging screens drawn again for today's fonts (#60); the measuring script waits for the player (#64).

## Image G, 25 December 2026

Emulator only.

- Battery, Sleep: what keeps the player awake and how it slept. (#39)
- Music tags are read in helper processes, so a bad file cannot stop the player. (#26, #28)
- One owner of the sound output at a time: the player or an app. (#32)
- One list of reasons to stay awake; only sound or work refuses a sleep. (#24, #25)
- The last Bluetooth headphones are waited for at a start too. (#29)
- The wait for lost headphones ends cleanly. (#38)
- Lists glide from the first wheel step after a pause. (#33)
- A book's chapters are asked for again after a failed read. (#34)
- Previous, Next and favorites work on a radio station after a restart. (#35)
- The player says when a joined Wi-Fi network could not be saved. (#36)
- Playback that is on but does not move is logged. (#40)
- Inside: the FM tuner and jack hardware are named in one place (#31); steadier tests (#27, #30, #37).

## Image F, 24 December 2026

The first image with this fork's changes. **On a Y2:** it started and played; apps without root could not look up host names.

Power

- Idle parts of the player wait instead of waking on a timer, refused sleeps are tried less and less often, and playing writes less. (#1)
- The player sleeps even when its session cannot be saved. (#4)
- A player that can no longer sleep turns itself off. (#20)
- A skin's animated picture is drawn again only when it changes. (#8)

Playback, books and radio

- A pause at a song change is kept, and so are late edits of the queue, the ends of books and sleep timers. (#11)
- Unplayable songs are passed over, damaged saved files are kept aside, deleted songs leave the list. (#14)
- Audiobook places and playlists stay apart. (#13)
- FM stations stay among the favorites. (#23)
- Station logos are tried again after a lost connection, and Clear Cache removes them. (#7)

Library

- Songs and playlists that went missing without a word are found. (#12)
- Big libraries stay fast; Recently Added no longer depends on the clock. (#17)
- Covers and skins work with damaged, large and replaced files. (#16)
- A scan ends properly however it stops, and kept lists follow a rescan. (#3, #6)

Saved data and the rest

- Copies of the listener's saved files are kept, and a damaged one is restored. (#21)
- Known playlists, FM stations and the Last.fm queue survive a power cut or an unreadable file. (#2, #5)
- Wi-Fi Share works with slow, repeated, refused and stopped uploads. (#15)
- A pairing request gets the buttons, also over the keyboard. (#9)
- A radio state that comes in parts is read, and a slow update is waited for. (#18)
- Tests: a monkey that presses buttons on every screen (#10), a fork's change is tested with the fork's other repository (#19). Inside: a part of the player that has ended is no longer reported as stuck (#22).
