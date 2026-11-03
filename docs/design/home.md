# OpenSubsonic Home implementation and evidence

Date: 2026-11-03. The owner asked for a real Home landing page in the style of
Spotify's, in place of the Albums grid Home used to show for OpenSubsonic.

## What Home shows

1. **Mixes.** A *Random mix* button and one button per genre mix. Each queues
   `settings.mixes.size` songs (default 300, clamped to 25–1000).
2. **Recently played.** Songs played on this computer from the connected server,
   newest first, each once. They come from the existing local play history
   (`src/history.rs`, counted after 30 s or half a short track) and are filtered by
   the active server profile.
3. **New songs.** Up to three songs from each of the newest albums, 20 cards.
   The title opens the New releases page, which now lists those songs too.
4. **New albums.** `getAlbumList2?type=newest`, the existing New releases shelf
   relabelled for OpenSubsonic.
5. **Playlists.** The Library's server playlists.

Home no longer requests Spotify-only shelves (top artists/tracks, made for you,
podcasts) in OpenSubsonic mode, so none of them waits forever.

## Genre mixes

`settings.mixes.genres` holds the presets, each a name and genre words, editable
in Settings › Home mixes (add, remove, rename, restore defaults). Genre names and
words are split into lowercase words at anything but letters, digits and `&`.
A word matches a genre when some run of whole genre words spells it with spaces
and punctuation dropped: `metal` matches Death Metal but not Metalcore, `hip hop`
and `hiphop` match Hip-Hop, and `ska` does not match Skate Punk. A word starting
with `-` excludes the genres it matches (Rock has `-metal`). Mixes without words
or a name are left off Home, because empty words would play the whole library.

The first defaults (2026-11-03 morning) used substring matching on squashed names,
which on the owner's musicd library (300 genres) put Alternative Metal in Rock,
Modern Blues Rock in R&B (`rnb`), Skate Punk in Reggae (`ska`) and Baroque Pop in
Classical. A settings file still holding those untouched defaults is upgraded
to the current ones on load (`MixSettings::upgrade_defaults`).

musicd's `getRandomSongs` also ignored `genre=` (and was not random) until the
same day's musicd fix. As a guard, a genre mix drops returned songs whose genre
tags (`Track.genres`, from `genre` or OpenSubsonic `genres`) are not among the
matched genres, unless the server reports no tags at all.

Playing a card on Recently played or New songs queues the whole row, starting
with that song and wrapping round to the ones before it.

## Playback path

A mix plays as `Action::PlayContext` with a `sonicfast:mix:<base64 JSON>` URI
(`src/subsonic/mixes.rs`). The worker's `resolve()` recognises it and reads the
songs in a few requests instead of one `getSong` per queued row:

- Random: `getRandomSongs?size=…` (at most 500 per call), repeated until the mix
  is full or a call brings nothing new.
- Genre: `getGenres`, then one `getRandomSongs?genre=…` per matching genre (the
  24 largest), with each genre's share in proportion to its song count. Songs are
  deduplicated, shuffled together and cut to the mix size.

The queue has no server context (`source = None`), so a mix is not resumed as a
context after a restart; the saved queue itself is restored as before.

## Libresonic 0.2.0

`MusicService::genres` and `MusicService::random_songs` were added, along with
`Genre`, `Operation::Genres` and `Operation::RandomSongs`. The new enum variants
make this a breaking release, hence 0.2.0. The Navidrome fixture now tags each
artist with a genre: Heavy Metal, Metalcore, Hip-Hop, Alternative Rock,
Synthwave, Jazz, Folk and Pop Punk. Its generator marker is now version 2, so
move an older `.library` aside before `make up`.

Libresonic 0.3.0 adds `Track.genres` (the OpenSubsonic `genres` list, else the
single `genre`), which the genre-mix guard reads. A new public field on `Track`
breaks struct literals, hence 0.3.0 after the published 0.2.0.

Until 0.3.0 is published, `Cargo.toml` patches `libresonic` to `../libresonic`.
`make policy` rejects that path by design. Publish 0.3.0, or push it and use a
`1800alex/libresonic` git revision, then drop the patch.

## Evidence (2026-11-03, Linux, Rust 1.99.1 stable)

| Check | Result |
| --- | --- |
| libresonic `cargo test --workspace`, clippy `-D warnings`, docs | PASS, incl. `tests/discovery.rs` (4) |
| libresonic `make -C integration/navidrome rust-smoke` (Navidrome 0.64.0) | PASS: 8 genres, 30 random songs, 33 Heavy Metal songs all by its artist |
| sonicfast `make test` | PASS; lib 1449. `mpris_server_art…` failed once under full-suite load, passed alone and on rerun |
| sonicfast `make lint`, `make lint-all`, `make fmt-check` | PASS |
| `examples/subsonic_home.rs` against the fixture under Xvfb + PulseAudio null sink | Captured Home, Random mix (300 songs, many artists), Metal mix (only the two metal-tagged artists), Recently played, 420 px window, Settings › Home mixes |

Not exercised: a real personal library with many genres, a server other than
Navidrome, and macOS/Windows.
