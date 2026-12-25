//! Downloads feeds, their Transitous configuration and the Trainline station list into a cache.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io::{self, Seek};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use thiserror::Error;

/// Mirror of the GTFS feeds Transitous uses, already cleaned by its import scripts.
pub const TRANSITOUS_MIRROR_URL: &str = "https://api.transitous.org/gtfs";

/// Feed configuration of Transitous, one JSON file per country.
pub const TRANSITOUS_FEED_CONFIG_URL: &str =
    "https://raw.githubusercontent.com/public-transport/transitous/main/feeds";

/// Station list of the Trainline stations dataset.
pub const TRAINLINE_STATIONS_URL: &str =
    "https://raw.githubusercontent.com/trainline-eu/stations/master/stations.csv";

/// `User-Agent` for every request, which public servers ask clients to set.
const USER_AGENT: &str = concat!(
    "btt-builder/",
    env!("CARGO_PKG_VERSION"),
    " (BigTrainTrip timetable builder)"
);

/// Errors from downloading.
#[derive(Debug, Error)]
pub enum DownloadError {
    /// The request failed or the server answered with an error status.
    #[error("download of {url} failed: {source}")]
    Request {
        /// The requested URL.
        url: String,
        /// Why it failed.
        source: reqwest::Error,
    },
    /// The file could not be written.
    #[error("could not write {path}: {source}")]
    Write {
        /// The file.
        path: String,
        /// Why writing failed.
        source: io::Error,
    },
}

/// A file the builder used from the cache without getting the newest version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedReuse {
    /// The URL of the file.
    pub url: String,
    /// Why the newest version was not used.
    pub reason: String,
}

/// Downloads files into a cache directory and skips files that have not changed.
pub struct Downloader {
    /// HTTP client with the builder's user agent.
    http_client: reqwest::blocking::Client,
    /// Directory that holds the cached files.
    cache_directory: PathBuf,
    /// The files used from the cache after a failed check or download, in the order of use.
    cached_reuses: RefCell<Vec<CachedReuse>>,
    /// Shortest time between the start of two requests, which a site sets with a crawl delay.
    request_gap: Duration,
    /// When the last request started.
    last_request: Cell<Option<Instant>>,
}

impl Downloader {
    /// Creates a downloader that caches into a directory.
    ///
    /// # Errors
    ///
    /// Returns an error when the directory cannot be created or the HTTP client fails to build.
    pub fn new(cache_directory: PathBuf) -> Result<Self, DownloadError> {
        Self::with_request_gap(cache_directory, Duration::ZERO)
    }

    /// Creates a downloader that waits at least `request_gap` between the start of two
    /// requests, for a site that asks for a crawl delay in its `robots.txt`.
    ///
    /// # Errors
    ///
    /// Returns an error when the directory cannot be created or the HTTP client fails to build.
    pub fn with_request_gap(
        cache_directory: PathBuf,
        request_gap: Duration,
    ) -> Result<Self, DownloadError> {
        fs::create_dir_all(&cache_directory).map_err(|source| DownloadError::Write {
            path: cache_directory.display().to_string(),
            source,
        })?;
        let http_client = reqwest::blocking::Client::builder()
            .user_agent(USER_AGENT)
            // Feeds can be several hundred megabytes, so only the connection gets a timeout.
            .connect_timeout(std::time::Duration::from_secs(30))
            .timeout(None)
            .build()
            .map_err(|source| DownloadError::Request {
                url: String::new(),
                source,
            })?;
        Ok(Self {
            http_client,
            cache_directory,
            cached_reuses: RefCell::new(Vec::new()),
            request_gap,
            last_request: Cell::new(None),
        })
    }

    /// Waits until `request_gap` has passed since the last request started, then records the
    /// start of a new one.
    fn wait_for_turn(&self) {
        let remaining = self
            .last_request
            .get()
            .and_then(|last| self.request_gap.checked_sub(last.elapsed()));
        if let Some(remaining) = remaining {
            std::thread::sleep(remaining);
        }
        self.last_request.set(Some(Instant::now()));
    }

    /// Returns the cached copy of a URL, downloading it when it is missing or the server has a
    /// newer version.
    ///
    /// The `Last-Modified` or `ETag` header of the cached copy is kept next to the file. A
    /// server that sends neither causes a download on every run.
    ///
    /// # Errors
    ///
    /// Returns an error when the request fails and no cached copy exists, or when writing fails.
    pub fn fetch(&self, url: &str, file_name: &str) -> Result<PathBuf, DownloadError> {
        let path = self.cache_directory.join(file_name);
        let stamp_path = self
            .cache_directory
            .join(format!("{file_name}.version-stamp"));
        let cached_stamp = fs::read_to_string(&stamp_path).ok();
        let remote_stamp = self.remote_version_stamp(url);
        if path.exists() {
            match &remote_stamp {
                Ok(Some(remote)) if cached_stamp.as_deref() == Some(remote.as_str()) => {
                    return Ok(path);
                }
                // Without a way to compare, a copy that exists is used as is.
                Err(error) => {
                    tracing::warn!(url, %error, "could not check for a newer version, using the cache");
                    self.note_cached_reuse(url, "the check for a newer version failed", error);
                    return Ok(path);
                }
                Ok(_) => {}
            }
        }
        tracing::info!(url, "downloading");
        let remote_stamp = remote_stamp.ok().flatten();
        match self.download(url, &path, remote_stamp.as_deref()) {
            Ok(()) => {}
            // An older copy still builds a bundle, which beats no bundle at all.
            Err(error) if path.exists() => {
                tracing::warn!(url, %error, "could not download the newer version, using the cache");
                self.note_cached_reuse(url, "the download of the newer version failed", &error);
                return Ok(path);
            }
            Err(error) => return Err(error),
        }
        if let Some(remote) = remote_stamp {
            write_file(&stamp_path, remote.as_bytes())?;
        }
        Ok(path)
    }

    /// Returns the files that were used from the cache without a confirmed newest version.
    pub fn cached_reuses(&self) -> Vec<CachedReuse> {
        self.cached_reuses.borrow().clone()
    }

    /// Remembers that a file came from the cache although the newest version was wanted.
    fn note_cached_reuse(&self, url: &str, reason: &str, error: &dyn std::fmt::Display) {
        self.cached_reuses.borrow_mut().push(CachedReuse {
            url: url.to_owned(),
            reason: format!("{reason}: {error}"),
        });
    }

    /// Returns the `Last-Modified` header of a URL, or its `ETag` when the server sends no date.
    fn remote_version_stamp(&self, url: &str) -> Result<Option<String>, reqwest::Error> {
        self.wait_for_turn();
        let response = self.http_client.head(url).send()?.error_for_status()?;
        Ok(response
            .headers()
            .get(reqwest::header::LAST_MODIFIED)
            .or_else(|| response.headers().get(reqwest::header::ETAG))
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned))
    }

    /// Streams a URL into a file, through a temporary file so an interrupted download never
    /// replaces a good copy.
    ///
    /// A connection that breaks off is resumed where it stopped, with a `Range` request. The
    /// `If-Range` header carries `version_stamp`, so a server whose file changed in between
    /// sends the whole new file instead of the rest of the old one.
    fn download(
        &self,
        url: &str,
        path: &Path,
        version_stamp: Option<&str>,
    ) -> Result<(), DownloadError> {
        let request_error = |source| DownloadError::Request {
            url: url.to_owned(),
            source,
        };
        let partial_path = path.with_extension("partial");
        let write_error = |source| DownloadError::Write {
            path: path.display().to_string(),
            source,
        };
        let mut file = fs::File::create(&partial_path).map_err(write_error)?;
        let mut received_bytes: u64 = 0;
        let mut attempt = 1;
        loop {
            self.wait_for_turn();
            let mut request = self.http_client.get(url);
            if received_bytes > 0 {
                request =
                    request.header(reqwest::header::RANGE, format!("bytes={received_bytes}-"));
                if let Some(stamp) = version_stamp {
                    request = request.header(reqwest::header::IF_RANGE, stamp);
                }
            }
            let copied = request
                .send()
                .and_then(reqwest::blocking::Response::error_for_status)
                .map_err(request_error)
                .and_then(|mut response| {
                    // A full answer to a range request means the server ignored the range or
                    // the file changed, so the download starts over.
                    if received_bytes > 0
                        && response.status() != reqwest::StatusCode::PARTIAL_CONTENT
                    {
                        file.set_len(0).map_err(write_error)?;
                        file.seek(io::SeekFrom::Start(0)).map_err(write_error)?;
                        received_bytes = 0;
                    }
                    let mut counting = CountingWriter {
                        inner: &mut file,
                        written_bytes: &mut received_bytes,
                    };
                    response.copy_to(&mut counting).map_err(request_error)
                });
            match copied {
                Ok(_) => break,
                Err(error) if attempt < MAXIMUM_DOWNLOAD_ATTEMPTS => {
                    tracing::warn!(url, %error, received_bytes, attempt, "download broke off, resuming");
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        }
        drop(file);
        fs::rename(&partial_path, path).map_err(write_error)?;
        Ok(())
    }
}

/// How often a download that breaks off is tried again before the builder gives up on it.
const MAXIMUM_DOWNLOAD_ATTEMPTS: u32 = 5;

/// Passes writes on to a file and counts the bytes, so a broken download knows where to resume.
struct CountingWriter<'a> {
    /// The file that receives the bytes.
    inner: &'a mut fs::File,
    /// Bytes written so far, including those of earlier attempts.
    written_bytes: &'a mut u64,
}

impl io::Write for CountingWriter<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buffer)?;
        *self.written_bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Writes a small file, naming it in the error.
fn write_file(path: &Path, contents: &[u8]) -> Result<(), DownloadError> {
    fs::write(path, contents).map_err(|source| DownloadError::Write {
        path: path.display().to_string(),
        source,
    })
}

#[cfg(test)]
mod tests {
    //! Demonstrations for downloading into the cache, against a server on the local machine.

    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::download::{
        CachedReuse, DownloadError, Downloader, TRAINLINE_STATIONS_URL, TRANSITOUS_FEED_CONFIG_URL,
        TRANSITOUS_MIRROR_URL,
    };
    use crate::feed_testing::create_temporary_directory;

    /// Starts a server that answers each request for one file with the same `ETag`. Returns the
    /// URL of the file and the number of downloads so far.
    fn serve_file(contents: &'static str) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/feed.zip", listener.local_addr().unwrap());
        let downloads = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&downloads);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                request.read_line(&mut request_line).unwrap();
                // The headers end at the first empty line.
                let mut header = String::new();
                while header != "\r\n" {
                    header.clear();
                    if request.read_line(&mut header).unwrap() == 0 {
                        break;
                    }
                }
                // A `HEAD` request gets the headers without the file.
                let body = if request_line.starts_with("GET") {
                    counted.fetch_add(1, Ordering::SeqCst);
                    contents
                } else {
                    ""
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nETag: \"1\"\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n{body}",
                    contents.len()
                )
                .unwrap();
            }
        });
        (url, downloads)
    }

    /// Returns the URL of a file on a local port that no server listens on.
    fn unreachable_url() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}/feed.zip", listener.local_addr().unwrap())
    }

    /// A file is downloaded once, and the cached copy is used while the server reports the same
    /// version.
    #[test]
    fn a_file_is_downloaded_once_while_its_version_stays() {
        let (url, downloads) = serve_file("feed contents");
        let downloader = Downloader::new(create_temporary_directory("download")).unwrap();
        let first = downloader.fetch(&url, "feed.zip").unwrap();
        let second = downloader.fetch(&url, "feed.zip").unwrap();
        assert_eq!(first, second);
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "feed contents");
        assert_eq!(downloads.load(Ordering::SeqCst), 1);
        assert!(downloader.cached_reuses().is_empty());
    }

    /// A cached copy is used when the server does not answer, and the report can list it.
    #[test]
    fn an_unreachable_server_leaves_the_cached_copy_in_use() {
        let url = unreachable_url();
        let directory = create_temporary_directory("cached-download");
        std::fs::write(directory.join("feed.zip"), "old contents").unwrap();
        let downloader = Downloader::new(directory).unwrap();
        let path = downloader.fetch(&url, "feed.zip").unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "old contents");
        let reuses: Vec<CachedReuse> = downloader.cached_reuses();
        assert_eq!(reuses.len(), 1);
        assert_eq!(reuses[0].url, url);
        assert!(
            reuses[0]
                .reason
                .starts_with("the check for a newer version failed: ")
        );
    }

    /// The feed sources are HTTPS addresses that a file name can follow.
    #[test]
    fn the_feed_sources_are_https_addresses() {
        for base in [TRANSITOUS_MIRROR_URL, TRANSITOUS_FEED_CONFIG_URL] {
            assert!(base.starts_with("https://") && !base.ends_with('/'));
        }
        assert!(TRAINLINE_STATIONS_URL.starts_with("https://"));
        assert!(TRAINLINE_STATIONS_URL.ends_with("/stations.csv"));
    }

    /// A file without a cached copy needs the server.
    #[test]
    fn a_first_download_fails_without_a_server() {
        let url = unreachable_url();
        let downloader = Downloader::new(create_temporary_directory("failed-download")).unwrap();
        let result = downloader.fetch(&url, "feed.zip");
        assert!(matches!(
            result,
            Err(DownloadError::Request { url: failed, .. }) if failed == url
        ));
    }
}
