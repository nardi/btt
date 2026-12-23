//! Reads the rail tracks from the extracts of OpenStreetMap that `data/builder.toml` lists.
//!
//! The extracts contain everything on the map and are several gigabytes together, but the tracks
//! change little. The builder therefore keeps the tracks in the cache and deletes each extract
//! after it has read the tracks from it.

use std::path::{Path, PathBuf};

use btt_model::GeoCoordinates;
use btt_timetable::FeedAttributionInput;
use chrono::{Days, NaiveDate};
use osmpbf::{Element, ElementReader, Way};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::download::{DownloadError, Downloader};

/// Age of the cached tracks at which the builder downloads the extracts again.
const MAXIMUM_CACHE_AGE: Days = Days::new(60);

/// Compression level of the cache file.
const CACHE_COMPRESSION_LEVEL: i32 = 9;

/// Errors from reading the rail tracks.
#[derive(Debug, Error)]
pub enum RailNetworkError {
    /// An extract could not be downloaded.
    #[error(transparent)]
    Download(#[from] DownloadError),
    /// An extract is not a valid PBF file.
    #[error("could not read an OpenStreetMap extract: {0}")]
    Extract(#[from] osmpbf::Error),
    /// The cache file could not be read or written.
    #[error("could not access the cached rail tracks: {0}")]
    Cache(#[from] std::io::Error),
    /// The cache file does not have the expected layout.
    #[error("the cached rail tracks are invalid: {0}")]
    CacheLayout(#[from] serde_json::Error),
}

/// Which trains use a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackUse {
    /// A conventional line. Tariffs measure their distances along these lines.
    Conventional,
    /// A high-speed line.
    HighSpeed,
    /// A line for freight trains only.
    Freight,
}

/// A point of a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackPoint {
    /// The number of the node in OpenStreetMap. Tracks meet at points with the same number.
    pub node: i64,
    /// Where the point is.
    pub coordinates: GeoCoordinates,
}

/// A track, which is one way in OpenStreetMap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    /// The number of the way in OpenStreetMap.
    pub way: i64,
    /// Which trains use the track.
    pub track_use: TrackUse,
    /// The points of the track, in order.
    pub points: Vec<TrackPoint>,
}

/// The rail tracks of all configured extracts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailNetwork {
    /// The addresses of the extracts that the tracks are from.
    extract_urls: Vec<String>,
    /// The day the builder read the extracts.
    pub read_on: NaiveDate,
    /// The tracks, in order of their way.
    pub tracks: Vec<Track>,
}

/// Returns the source and the license of the rail tracks.
pub fn rail_network_attribution() -> FeedAttributionInput {
    FeedAttributionInput {
        feed_name: "OpenStreetMap".to_owned(),
        license: "ODbL-1.0".to_owned(),
        url: "https://www.openstreetmap.org/copyright".to_owned(),
    }
}

impl RailNetwork {
    /// Creates a network from tracks, without extracts.
    #[cfg(test)]
    pub(crate) fn from_tracks(tracks: Vec<Track>, read_on: NaiveDate) -> Self {
        Self {
            extract_urls: Vec::new(),
            read_on,
            tracks,
        }
    }

    /// Returns the rail tracks of extracts, from the cache when it is recent and from the same
    /// addresses. Older tracks from the cache are used when the extracts cannot be read again.
    ///
    /// # Errors
    ///
    /// Returns an error when an extract cannot be read and the cache has no tracks from the
    /// same addresses.
    pub fn fetch(
        downloader: &Downloader,
        extract_urls: &[String],
        cache_directory: &Path,
        today: NaiveDate,
    ) -> Result<Self, RailNetworkError> {
        let cache_path = cache_directory.join("rail-network.json.zst");
        let cached = Self::read_cache(&cache_path)
            .inspect_err(|error| tracing::info!(%error, "no cached rail tracks"))
            .ok()
            .filter(|network| network.extract_urls == extract_urls);
        if let Some(network) = &cached
            && network.read_on + MAXIMUM_CACHE_AGE > today
        {
            return Ok(network.clone());
        }
        let read = Self::read_extracts(downloader, extract_urls, today).and_then(|network| {
            network.write_cache(&cache_path)?;
            Ok(network)
        });
        match (read, cached) {
            (Err(error), Some(network)) => {
                tracing::warn!(%error, read_on = %network.read_on, "could not read the rail tracks again, using the cache");
                Ok(network)
            }
            (read, _) => read,
        }
    }

    /// Downloads each extract and reads its tracks. Each file is deleted before the next
    /// download, because the extracts together can fill the disk of a build machine.
    fn read_extracts(
        downloader: &Downloader,
        extract_urls: &[String],
        today: NaiveDate,
    ) -> Result<Self, RailNetworkError> {
        let mut tracks_by_way: FxHashMap<i64, Track> = FxHashMap::default();
        for url in extract_urls {
            let file_name = url.rsplit('/').next().unwrap_or("extract.osm.pbf");
            let path: PathBuf = downloader.fetch(url, file_name)?;
            let tracks = tracks_of_extract(&path)?;
            tracing::info!(url, tracks = tracks.len(), "read rail tracks");
            std::fs::remove_file(&path)?;
            for track in tracks {
                // A track across the border of two extracts is in both, and an extract can
                // miss the points outside its area.
                let longest = tracks_by_way
                    .get(&track.way)
                    .map_or(0, |known| known.points.len());
                if track.points.len() > longest {
                    tracks_by_way.insert(track.way, track);
                }
            }
        }
        let mut tracks: Vec<Track> = tracks_by_way.into_values().collect();
        tracks.sort_unstable_by_key(|track| track.way);
        Ok(Self {
            extract_urls: extract_urls.to_vec(),
            read_on: today,
            tracks,
        })
    }

    /// Reads the tracks from the cache file.
    fn read_cache(path: &Path) -> Result<Self, RailNetworkError> {
        let decoder = zstd::Decoder::new(std::fs::File::open(path)?)?;
        Ok(serde_json::from_reader(std::io::BufReader::new(decoder))?)
    }

    /// Writes the tracks to the cache file.
    fn write_cache(&self, path: &Path) -> Result<(), RailNetworkError> {
        let compressed = zstd::encode_all(&serde_json::to_vec(self)?[..], CACHE_COMPRESSION_LEVEL)?;
        std::fs::write(path, compressed)?;
        Ok(())
    }
}

/// Returns which trains use a way, or `None` for a way that is not a track of a railway line.
/// Yards and sidings of companies are left out, because no passenger train uses them.
fn track_use_of_tags<'way>(tags: impl Iterator<Item = (&'way str, &'way str)>) -> Option<TrackUse> {
    let mut is_railway = false;
    let mut track_use = TrackUse::Conventional;
    for (key, value) in tags {
        match (key, value) {
            ("railway", "rail") => is_railway = true,
            ("service", "yard" | "spur") | ("usage", "industrial" | "military") => return None,
            ("highspeed", "yes") => track_use = TrackUse::HighSpeed,
            ("usage" | "railway:traffic_mode", "freight") => track_use = TrackUse::Freight,
            _ => {}
        }
    }
    is_railway.then_some(track_use)
}

/// A track with the numbers of its nodes, before their coordinates are known.
type TrackNodes = (i64, TrackUse, Vec<i64>);

/// Returns the track of a way, or `None` for a way that is not a track.
fn track_nodes(way: &Way<'_>) -> Option<TrackNodes> {
    let track_use = track_use_of_tags(way.tags())?;
    Some((way.id(), track_use, way.refs().collect()))
}

/// Reads the tracks of one extract. The nodes come before the ways in the file, so the first
/// pass reads the ways and the second pass reads the coordinates of their nodes.
fn tracks_of_extract(path: &Path) -> Result<Vec<Track>, RailNetworkError> {
    let concatenate = |mut one: Vec<TrackNodes>, mut other: Vec<TrackNodes>| {
        one.append(&mut other);
        one
    };
    let ways = ElementReader::from_path(path)?.par_map_reduce(
        |element| match element {
            Element::Way(way) => track_nodes(&way).into_iter().collect(),
            _ => Vec::new(),
        },
        Vec::new,
        concatenate,
    )?;
    let nodes: FxHashSet<i64> = ways
        .iter()
        .flat_map(|(_, _, nodes)| nodes.iter().copied())
        .collect();
    let coordinates_of = |node: i64, latitude: f64, longitude: f64| {
        nodes
            .contains(&node)
            .then(|| GeoCoordinates::from_degrees(latitude, longitude).ok())
            .flatten()
            .map(|coordinates| (node, coordinates))
            .into_iter()
            .collect::<Vec<_>>()
    };
    let coordinates: FxHashMap<i64, GeoCoordinates> = ElementReader::from_path(path)?
        .par_map_reduce(
            |element| match element {
                Element::Node(node) => coordinates_of(node.id(), node.lat(), node.lon()),
                Element::DenseNode(node) => coordinates_of(node.id(), node.lat(), node.lon()),
                _ => Vec::new(),
            },
            Vec::new,
            |mut one, mut other| {
                one.append(&mut other);
                one
            },
        )?
        .into_iter()
        .collect();
    Ok(ways
        .into_iter()
        .map(|(way, track_use, nodes)| Track {
            way,
            track_use,
            points: nodes
                .into_iter()
                .filter_map(|node| {
                    let coordinates = *coordinates.get(&node)?;
                    Some(TrackPoint { node, coordinates })
                })
                .collect(),
        })
        .filter(|track| track.points.len() > 1)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_tell_which_trains_use_a_track() {
        let track_use =
            |tags: &[(&'static str, &'static str)]| track_use_of_tags(tags.iter().copied());
        assert_eq!(
            track_use(&[("railway", "rail"), ("usage", "main")]),
            Some(TrackUse::Conventional)
        );
        assert_eq!(
            track_use(&[("highspeed", "yes"), ("railway", "rail")]),
            Some(TrackUse::HighSpeed)
        );
        assert_eq!(
            track_use(&[("railway", "rail"), ("railway:traffic_mode", "freight")]),
            Some(TrackUse::Freight)
        );
        assert_eq!(track_use(&[("railway", "rail"), ("service", "yard")]), None);
        assert_eq!(track_use(&[("railway", "tram")]), None);
        assert_eq!(track_use(&[("highway", "primary")]), None);
    }

    #[test]
    fn the_cache_is_used_until_it_is_too_old_or_from_other_extracts() {
        let directory = std::env::temp_dir().join(format!("btt-rail-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        // Nothing listens on this port, so each download fails.
        let urls = vec!["http://127.0.0.1:9/a.osm.pbf".to_owned()];
        let read_on = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let network = RailNetwork {
            extract_urls: urls.clone(),
            read_on,
            tracks: Vec::new(),
        };
        let downloader = Downloader::new(directory.clone()).unwrap();
        let fetch = |urls: &[String], days| {
            RailNetwork::fetch(&downloader, urls, &directory, read_on + Days::new(days))
        };
        assert!(fetch(&urls, 1).is_err());
        network
            .write_cache(&directory.join("rail-network.json.zst"))
            .unwrap();
        assert_eq!(fetch(&urls, 1).unwrap(), network);
        assert_eq!(fetch(&urls, 100).unwrap(), network);
        assert!(fetch(&["http://127.0.0.1:9/b.osm.pbf".to_owned()], 1).is_err());
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
