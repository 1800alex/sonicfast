//! Home mixes: a few hundred random songs from the whole library, or from
//! every genre a [`GenreMix`](crate::settings::GenreMix) matches.
//!
//! A mix plays as a `sonicfast:mix:` context URI, so the worker reads its
//! songs in a handful of `getRandomSongs` calls rather than one `getSong` per
//! queued row.
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use libresonic as l;
use rand::seq::SliceRandom;

const PREFIX: &str = "sonicfast:mix:";
/// The most songs one `getRandomSongs` call returns.
const CALL_LIMIT: usize = 500;
/// The most genres one mix reads from, largest first.
const MAX_GENRES: usize = 24;

/// What a mix plays: every song when `matches` is empty, otherwise songs
/// from the genres it matches.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Spec {
    pub name: String,
    pub matches: Vec<String>,
    pub size: u16,
}

impl Spec {
    pub fn random(size: u16) -> Self {
        Self {
            name: "Random mix".into(),
            matches: Vec::new(),
            size,
        }
    }

    pub fn genre(mix: &crate::settings::GenreMix, size: u16) -> Self {
        Self {
            name: mix.name.clone(),
            matches: mix.matches.clone(),
            size,
        }
    }

    pub fn uri(&self) -> String {
        let json = serde_json::to_vec(self).expect("mix spec serializes");
        format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(json))
    }

    pub fn parse(uri: &str) -> Option<Self> {
        let bytes = URL_SAFE_NO_PAD.decode(uri.strip_prefix(PREFIX)?).ok()?;
        serde_json::from_slice(&bytes).ok()
    }
}

pub fn is_mix(uri: &str) -> bool {
    uri.starts_with(PREFIX)
}

/// The lowercase words of a genre or genre word, split at anything but
/// letters, digits and `&`: "Hip-Hop" is `hip`, `hop`; "R&B" is `r&b`.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '&'))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether some run of whole genre words spells `term` once spaces and
/// punctuation are dropped: "hip hop" and "hiphop" both match "Hip-Hop", but
/// "metal" does not match "Metalcore" and "ska" does not match "Skate Punk".
fn spells(genre: &[String], term: &str) -> bool {
    (0..genre.len()).any(|start| {
        let mut run = String::new();
        genre[start..].iter().any(|word| {
            run.push_str(word);
            run == term
        })
    })
}

/// The library genres matching any of `matches`, largest first. A word that
/// starts with `-` leaves out every genre it matches instead.
pub fn matching<'a>(genres: &'a [l::Genre], matches: &[String]) -> Vec<&'a l::Genre> {
    let (mut wanted, mut unwanted) = (Vec::new(), Vec::new());
    for term in matches {
        let term = term.trim();
        let (list, term) = match term.strip_prefix('-') {
            Some(rest) => (&mut unwanted, rest),
            None => (&mut wanted, term),
        };
        let joined = words(term).concat();
        if !joined.is_empty() {
            list.push(joined);
        }
    }
    let mut found: Vec<&l::Genre> = genres
        .iter()
        .filter(|g| {
            let name = words(&g.name);
            wanted.iter().any(|t| spells(&name, t)) && !unwanted.iter().any(|t| spells(&name, t))
        })
        .collect();
    found.sort_by(|a, b| b.song_count.cmp(&a.song_count).then(a.name.cmp(&b.name)));
    found
}

/// How many songs to ask each genre for: shares of `size` in proportion to
/// its song count, at least one each, never more than it holds or one call
/// returns. Only the `MAX_GENRES` largest genres are read.
pub fn quotas(genres: &[&l::Genre], size: usize) -> Vec<(String, u16)> {
    let genres = &genres[..genres.len().min(MAX_GENRES)];
    let count = |g: &l::Genre| g.song_count.map_or(size, |n| n as usize);
    let total: usize = genres.iter().map(|g| count(g)).sum::<usize>().max(1);
    genres
        .iter()
        .filter(|g| count(g) > 0)
        .map(|g| {
            let share = (size * count(g)).div_ceil(total);
            let want = share.max(1).min(count(g)).min(CALL_LIMIT);
            (g.name.clone(), want as u16)
        })
        .collect()
}

/// The songs tagged with one of `names`. A server that ignores `genre=`
/// answers with anything, so songs with other tags are dropped; when it
/// reports no tags at all, the songs are kept as the server sent them.
fn in_genres(batch: Vec<l::Track>, names: &std::collections::HashSet<String>) -> Vec<l::Track> {
    if batch.iter().all(|t| t.genres.is_empty()) {
        return batch;
    }
    batch
        .into_iter()
        .filter(|t| t.genres.iter().any(|g| names.contains(&g.to_lowercase())))
        .collect()
}

/// Reads the mix's songs, without repeats, in random order.
pub async fn tracks(
    client: &dyn l::MusicService,
    spec: &Spec,
    rng: &mut impl rand::Rng,
) -> Result<Vec<l::Track>, String> {
    let size = usize::from(spec.size).max(1);
    let mut seen = std::collections::HashSet::new();
    let mut songs = Vec::new();
    let mut keep = |batch: Vec<l::Track>, songs: &mut Vec<l::Track>| {
        let before = songs.len();
        songs.extend(batch.into_iter().filter(|t| seen.insert(t.id.clone())));
        songs.len() - before
    };
    let failed = |_| format!("Couldn't read songs for {}", spec.name);
    if spec.matches.is_empty() {
        // Random picks overlap, so a mix larger than one call keeps asking
        // until it is full or a call brings nothing new.
        for _ in 0..size.div_ceil(CALL_LIMIT) + 2 {
            let want = (size - songs.len()).min(CALL_LIMIT) as u16;
            let batch = client.random_songs(want, None).await.map_err(failed)?;
            if keep(batch, &mut songs) == 0 || songs.len() >= size {
                break;
            }
        }
    } else {
        let genres = client.genres().await.map_err(failed)?;
        let found = matching(&genres, &spec.matches);
        if found.is_empty() {
            return Err(format!("No genres in your library match {}", spec.name));
        }
        let names: std::collections::HashSet<String> =
            found.iter().map(|g| g.name.to_lowercase()).collect();
        for (genre, want) in quotas(&found, size) {
            let batch = client
                .random_songs(want, Some(&genre))
                .await
                .map_err(failed)?;
            keep(in_genres(batch, &names), &mut songs);
        }
    }
    if songs.is_empty() {
        return Err(format!("No songs in your library for {}", spec.name));
    }
    songs.shuffle(rng);
    songs.truncate(size);
    Ok(songs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use std::sync::Mutex;

    fn server() -> l::ServerId {
        l::ServerId::new("one").unwrap()
    }

    fn track(item: &str) -> l::Track {
        tagged(item, &[])
    }

    fn tagged(item: &str, genres: &[&str]) -> l::Track {
        l::Track {
            id: l::MediaId::new(server(), l::MediaKind::Track, item).unwrap(),
            title: item.into(),
            artists: vec![],
            album: None,
            duration_ms: None,
            track_number: None,
            disc_number: None,
            content_type: None,
            suffix: Some("mp3".into()),
            artwork: None,
            favorite: false,
            rating: None,
            file_path: None,
            file_size: None,
            play_count: None,
            genres: genres.iter().map(|g| g.to_string()).collect(),
        }
    }

    fn genre(name: &str, songs: u64) -> l::Genre {
        l::Genre {
            name: name.into(),
            song_count: Some(songs),
            album_count: None,
        }
    }

    /// A library of `(genre, songs)`. Random picks walk each pool from where
    /// the last pick stopped, wrapping round, so overlap is deterministic.
    struct Library {
        genres: Vec<(l::Genre, Vec<l::Track>)>,
        calls: Mutex<Vec<(u16, Option<String>)>>,
        cursor: Mutex<usize>,
        /// Answers every genre request with the whole library, as musicd
        /// did before 2026-11-03.
        ignores_genre: bool,
    }

    impl Library {
        fn new(genres: &[(&str, usize)]) -> Self {
            Self {
                genres: genres
                    .iter()
                    .map(|(name, n)| {
                        let songs = (0..*n)
                            .map(|i| tagged(&format!("{name}-{i}"), &[name]))
                            .collect();
                        (genre(name, *n as u64), songs)
                    })
                    .collect(),
                calls: Mutex::new(vec![]),
                cursor: Mutex::new(0),
                ignores_genre: false,
            }
        }
        fn calls(&self) -> Vec<(u16, Option<String>)> {
            self.calls.lock().unwrap().clone()
        }
    }

    fn unsupported<'a, T: Send + 'a>() -> l::ServiceFuture<'a, T> {
        Box::pin(async { Err(l::Error::Unsupported) })
    }

    impl l::MusicService for Library {
        fn connect(&self) -> l::ServiceFuture<'_, l::CapabilitySet> {
            unsupported()
        }
        fn capabilities(&self) -> l::CapabilitySet {
            l::CapabilitySet::new(server(), l::AuthenticationMethod::Token)
        }
        fn artists(&self) -> l::ServiceFuture<'_, Vec<l::Artist>> {
            unsupported()
        }
        fn artist<'a>(&'a self, _: &'a l::MediaId) -> l::ServiceFuture<'a, l::ArtistDetails> {
            unsupported()
        }
        fn albums(
            &self,
            _: l::AlbumOrder,
            _: l::PageRequest,
        ) -> l::ServiceFuture<'_, l::Page<l::Album>> {
            unsupported()
        }
        fn album<'a>(&'a self, _: &'a l::MediaId) -> l::ServiceFuture<'a, l::AlbumDetails> {
            unsupported()
        }
        fn song<'a>(&'a self, _: &'a l::MediaId) -> l::ServiceFuture<'a, l::Track> {
            unsupported()
        }
        fn search<'a>(
            &'a self,
            _: &'a str,
            _: l::PageRequest,
        ) -> l::ServiceFuture<'a, l::SearchResults> {
            unsupported()
        }
        fn artwork<'a>(
            &'a self,
            _: &'a l::MediaId,
            _: Option<u16>,
        ) -> l::ServiceFuture<'a, Vec<u8>> {
            unsupported()
        }
        fn genres(&self) -> l::ServiceFuture<'_, Vec<l::Genre>> {
            let genres = self.genres.iter().map(|(g, _)| g.clone()).collect();
            Box::pin(async move { Ok(genres) })
        }
        fn random_songs<'a>(
            &'a self,
            size: u16,
            genre: Option<&'a str>,
        ) -> l::ServiceFuture<'a, Vec<l::Track>> {
            self.calls
                .lock()
                .unwrap()
                .push((size, genre.map(str::to_owned)));
            let pool: Vec<l::Track> = self
                .genres
                .iter()
                .filter(|(g, _)| self.ignores_genre || genre.is_none_or(|name| g.name == name))
                .flat_map(|(_, songs)| songs.iter().cloned())
                .collect();
            let mut cursor = self.cursor.lock().unwrap();
            let take = usize::from(size).min(pool.len());
            let songs = pool
                .iter()
                .cycle()
                .skip(*cursor)
                .take(take)
                .cloned()
                .collect();
            *cursor += take;
            Box::pin(async move { Ok(songs) })
        }
    }

    fn rng() -> rand::rngs::StdRng {
        rand::rngs::StdRng::seed_from_u64(7)
    }

    fn block<T>(future: impl std::future::Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn mix_uris_round_trip_and_other_uris_are_not_mixes() {
        let spec = Spec::genre(
            &crate::settings::GenreMix::new("R&B", &["r&b", "soul"]),
            250,
        );
        let uri = spec.uri();
        assert!(is_mix(&uri));
        assert_eq!(Spec::parse(&uri), Some(spec));
        assert_eq!(Spec::parse("sonicfast:album:abc"), None);
        assert_eq!(Spec::parse("sonicfast:mix:not-base64!"), None);
        assert!(!is_mix("sonicfast:playlist:abc"));
    }

    #[test]
    fn words_match_whole_genre_words_ignoring_case_and_punctuation() {
        let genres = [
            genre("Heavy Metal", 10),
            genre("Metalcore", 40),
            genre("Hip-Hop", 5),
            genre("HipHop", 2),
            genre("Rock", 7),
            genre("R&B", 3),
            genre("Death Metal", 20),
            genre("Modern Blues Rock", 3),
            genre("Skate Punk", 6),
            genre("Dubstep", 4),
            genre("Punk\u{feff}Alternative", 1),
            genre("rock_pop", 1),
        ];
        let names = |terms: &[&str]| -> Vec<String> {
            let terms: Vec<String> = terms.iter().map(|t| t.to_string()).collect();
            matching(&genres, &terms)
                .into_iter()
                .map(|g| g.name.clone())
                .collect()
        };
        // Whole words only: "metal" is not "Metalcore".
        assert_eq!(names(&["metal"]), ["Death Metal", "Heavy Metal"]);
        assert_eq!(
            names(&["metal", "metalcore"]),
            ["Metalcore", "Death Metal", "Heavy Metal"]
        );
        // Spacing and punctuation inside a word do not matter.
        assert_eq!(names(&["hip hop"]), ["Hip-Hop", "HipHop"]);
        assert_eq!(names(&["HIPHOP"]), ["Hip-Hop", "HipHop"]);
        assert_eq!(names(&["r&b"]), ["R&B"]);
        // No match across word boundaries or inside longer words.
        assert!(names(&["rnb"]).is_empty(), "not modeRN Blues");
        assert!(names(&["ska", "dub"]).is_empty(), "not SKAte or DUBstep");
        assert_eq!(names(&["alternative"]), ["Punk\u{feff}Alternative"]);
        assert_eq!(names(&["pop"]), ["rock_pop"]);
        assert!(
            names(&["", "  ", "-"]).is_empty(),
            "blank words match nothing"
        );
        assert!(names(&["polka"]).is_empty());
    }

    /// The defaults against genre tags as a real library spells them.
    #[test]
    fn default_mixes_pick_their_genres_and_not_their_neighbours() {
        let names = [
            "Rock",
            "Metal",
            "Alternative Metal",
            "Alternative",
            "Hardcore",
            "Punk Rock",
            "Metalcore",
            "Indie",
            "Post-Hardcore",
            "Pop",
            "Pop Punk",
            "Death Metal",
            "Deathcore",
            "Funk Metal",
            "Modern Blues Rock",
            "R&B",
            "Skate Punk",
            "Ska",
            "Dubstep",
            "Baroque Pop",
            "Classical",
            "Hip-Hop",
            "Rap Rock",
            "Blues",
            "Contemporary Country",
            "Electronic",
        ];
        let genres: Vec<l::Genre> = names.iter().map(|n| genre(n, 10)).collect();
        let mix = |name: &str| -> Vec<String> {
            let mix = crate::settings::MixSettings::default_genres()
                .into_iter()
                .find(|m| m.name == name)
                .unwrap();
            let mut found: Vec<String> = matching(&genres, &mix.matches)
                .into_iter()
                .map(|g| g.name.clone())
                .collect();
            found.sort();
            found
        };
        assert_eq!(
            mix("Metal"),
            [
                "Alternative Metal",
                "Death Metal",
                "Deathcore",
                "Funk Metal",
                "Metal",
                "Metalcore"
            ]
        );
        let rock = mix("Rock");
        assert!(
            rock.contains(&"Post-Hardcore".to_string()) && rock.contains(&"Pop Punk".to_string())
        );
        assert!(!rock.iter().any(|g| g.contains("Metal")), "{rock:?}");
        assert_eq!(mix("Pop"), ["Baroque Pop", "Pop"]);
        assert_eq!(mix("R&B"), ["R&B"]);
        assert_eq!(mix("Reggae"), ["Ska"]);
        assert_eq!(mix("Classical"), ["Classical"]);
        assert_eq!(mix("Rap"), ["Hip-Hop", "Rap Rock"]);
        assert_eq!(mix("Electronic"), ["Dubstep", "Electronic"]);
    }

    #[test]
    fn a_minus_word_leaves_its_genres_out() {
        let genres = [
            genre("Rock", 10),
            genre("Alternative Metal", 8),
            genre("Alternative", 5),
            genre("Hard Rock", 4),
        ];
        let terms: Vec<String> = ["rock", "alternative", "-metal"]
            .iter()
            .map(|t| t.to_string())
            .collect();
        let found: Vec<&str> = matching(&genres, &terms)
            .into_iter()
            .map(|g| g.name.as_str())
            .collect();
        assert_eq!(found, ["Rock", "Alternative", "Hard Rock"]);
        let only_minus = vec!["-metal".to_string()];
        assert!(
            matching(&genres, &only_minus).is_empty(),
            "exclusions alone pick nothing"
        );
    }

    #[test]
    fn quotas_follow_song_counts_and_stay_within_each_genre_and_call() {
        let big = genre("Metal", 9000);
        let small = genre("Doom", 1000);
        let tiny = genre("Sludge", 2);
        let empty = genre("Drone", 0);
        assert_eq!(
            quotas(&[&big, &small, &tiny, &empty], 300),
            [
                ("Metal".into(), 270),
                ("Doom".into(), 30),
                ("Sludge".into(), 1),
            ]
        );
        assert_eq!(quotas(&[&big], 900), [("Metal".into(), 500)]);
        let many: Vec<l::Genre> = (0..40).map(|i| genre(&format!("g{i}"), 10)).collect();
        let refs: Vec<&l::Genre> = many.iter().collect();
        assert_eq!(quotas(&refs, 300).len(), MAX_GENRES);
    }

    #[test]
    fn a_random_mix_fills_its_size_across_calls_without_repeats() {
        let library = Library::new(&[("Rock", 800), ("Jazz", 400)]);
        let songs = block(tracks(&library, &Spec::random(700), &mut rng())).unwrap();
        assert_eq!(songs.len(), 700);
        let unique: std::collections::HashSet<_> = songs.iter().map(|t| &t.id).collect();
        assert_eq!(unique.len(), 700);
        assert_eq!(library.calls(), [(500, None), (200, None)]);
    }

    #[test]
    fn a_random_mix_stops_when_the_library_runs_out() {
        let library = Library::new(&[("Rock", 30)]);
        let songs = block(tracks(&library, &Spec::random(300), &mut rng())).unwrap();
        assert_eq!(songs.len(), 30);
        // The second call brought nothing new, so there was no third.
        assert_eq!(library.calls(), [(300, None), (270, None)]);
    }

    #[test]
    fn a_genre_mix_reads_each_matching_genre_and_shuffles_them_together() {
        let library = Library::new(&[("Heavy Metal", 300), ("Metalcore", 100), ("Jazz", 500)]);
        let metal = crate::settings::GenreMix::new("Metal", &["metal", "metalcore"]);
        let songs = block(tracks(&library, &Spec::genre(&metal, 200), &mut rng())).unwrap();
        assert_eq!(songs.len(), 200);
        assert!(songs.iter().all(|t| !t.title.starts_with("Jazz")));
        assert_eq!(
            library.calls(),
            [
                (150, Some("Heavy Metal".into())),
                (50, Some("Metalcore".into()))
            ]
        );
        let first_genre: Vec<bool> = songs
            .iter()
            .take(20)
            .map(|t| t.title.starts_with("Heavy"))
            .collect();
        assert!(
            first_genre.contains(&true) && first_genre.contains(&false),
            "the genres are mixed, not played one after the other"
        );
    }

    #[test]
    fn songs_outside_the_mix_are_dropped_when_the_server_ignores_the_genre() {
        // The first ten songs the server returns: five Rock, then five metal.
        let mut library = Library::new(&[("Rock", 5), ("Heavy Metal", 10), ("Jazz", 40)]);
        library.ignores_genre = true;
        let metal = crate::settings::GenreMix::new("Metal", &["metal"]);
        let songs = block(tracks(&library, &Spec::genre(&metal, 50), &mut rng())).unwrap();
        assert_eq!(songs.len(), 5);
        assert!(
            songs.iter().all(|t| t.genres == ["Heavy Metal"]),
            "{:?}",
            songs.iter().map(|t| &t.title).collect::<Vec<_>>()
        );
    }

    #[test]
    fn untagged_songs_stay_when_the_server_reports_no_genres() {
        let library = Library {
            genres: vec![(
                genre("Heavy Metal", 3),
                vec![track("a"), track("b"), track("c")],
            )],
            calls: Mutex::new(vec![]),
            cursor: Mutex::new(0),
            ignores_genre: false,
        };
        let metal = crate::settings::GenreMix::new("Metal", &["metal"]);
        let songs = block(tracks(&library, &Spec::genre(&metal, 50), &mut rng())).unwrap();
        assert_eq!(songs.len(), 3);
    }

    #[test]
    fn a_genre_mix_with_no_matching_genre_or_songs_says_so() {
        let library = Library::new(&[("Jazz", 5), ("Polka", 0)]);
        let metal = crate::settings::GenreMix::new("Metal", &["metal"]);
        assert_eq!(
            block(tracks(&library, &Spec::genre(&metal, 50), &mut rng())),
            Err("No genres in your library match Metal".into())
        );
        let polka = crate::settings::GenreMix::new("Polka", &["polka"]);
        assert_eq!(
            block(tracks(&library, &Spec::genre(&polka, 50), &mut rng())),
            Err("No songs in your library for Polka".into())
        );
        assert!(library.calls().is_empty(), "an empty genre is not asked");
    }
}
