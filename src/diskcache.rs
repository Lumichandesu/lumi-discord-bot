//! Lookup results kept on disk in SQLite (`data/search-cache.sqlite` by default), so a song that
//! was found once is found again without asking YouTube, also after a restart.
//!
//! The file is capped (1 GB by default, `SEARCH_CACHE_MB`); when it is over, the entries used
//! longest ago are dropped and their space handed back to the disk. A slow, sleeping or full disk
//! never holds a lookup up: reads give up after a short wait and the bot searches online as
//! before, and a failed write is logged once and skipped.
//!
//! Every call runs on tokio's blocking pool, never on the async workers.

use std::path::{Path, PathBuf};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

use crate::resolver::Track;

pub const DEFAULT_PATH: &str = "data/search-cache.sqlite";
pub const DEFAULT_MB: u64 = 1024;
/// A search maps to the same video for this long; after that it is looked up online again, so
/// new uploads and removed videos are noticed.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How long a lookup waits for the disk before searching online instead. A disk that is awake
/// answers in a few milliseconds; a sleeping HDD can take seconds to spin up.
pub const READ_WAIT: Duration = Duration::from_millis(250);
/// The size is checked after this many writes, and when the file opens.
const CHECK_EVERY: u32 = 64;
/// When the file is over the cap, entries are dropped until it is under this share of it.
const TRIM_TO: f64 = 0.9;
/// Hits are noted in memory and written with the next save, or every minute: a hit is then a
/// pure read, which a busy or slow disk answers sooner than a read and a write.
pub const TOUCH_FLUSH_EVERY: Duration = Duration::from_secs(60);
/// Notes kept before they are written anyway.
const TOUCH_MAX: usize = 4096;
/// Most entries dropped in one statement, so one trim never holds the file for long.
const TRIM_BATCH: i64 = 5000;

const SCHEMA: &str = "
  CREATE TABLE IF NOT EXISTS lookups (
    key TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    page_url TEXT NOT NULL,
    author TEXT NOT NULL,
    duration INTEGER NOT NULL,
    thumbnail TEXT,
    stream_url TEXT NOT NULL,
    protocol TEXT,
    http_headers TEXT NOT NULL,
    filesize INTEGER,
    platform TEXT NOT NULL,
    saved_at INTEGER NOT NULL,
    used_at INTEGER NOT NULL
  ) WITHOUT ROWID;
  CREATE INDEX IF NOT EXISTS idx_lookups_used ON lookups(used_at);
";

/// Where the cache lives and how big it may grow, from `SEARCH_CACHE_PATH` and `SEARCH_CACHE_MB`.
/// `SEARCH_CACHE_MB=0` turns it off.
pub fn config_from_env() -> Option<(PathBuf, u64)> {
    let var = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let mb = match var("SEARCH_CACHE_MB") {
        None => DEFAULT_MB,
        Some(v) => match v.parse::<u64>() {
            Ok(mb) => mb,
            Err(_) => {
                tracing::warn!("SEARCH_CACHE_MB={v:?} is not a whole number; using {DEFAULT_MB}");
                DEFAULT_MB
            }
        },
    };
    (mb > 0).then(|| (PathBuf::from(var("SEARCH_CACHE_PATH").unwrap_or_else(|| DEFAULT_PATH.into())), mb * 1024 * 1024))
}

/// A track as stored, with how long ago its stream URL was made.
pub struct Hit {
    pub track: Track,
    pub age: Duration,
}

pub struct DiskCache {
    conn: Arc<Mutex<Connection>>,
    max_bytes: u64,
    writes: AtomicU32,
    warned: AtomicBool,
    /// Entries read since the last write, with when; written later by `flush_touches`.
    touched: Mutex<HashMap<String, i64>>,
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn platform_label(s: &str) -> &'static str {
    match s {
        "SOUNDCLOUD" => "SOUNDCLOUD",
        _ => "YOUTUBE",
    }
}

impl DiskCache {
    pub fn open(path: &Path, max_bytes: u64) -> Result<Self, String> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        }
        let conn = Connection::open(path).map_err(|e| format!("could not open {}: {e}", path.display()))?;
        // auto_vacuum only takes effect before the first table exists; it lets dropped entries
        // give their space back to the disk.
        conn.execute_batch(
            "PRAGMA auto_vacuum = INCREMENTAL;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 2000;",
        )
        .and_then(|()| conn.execute_batch(SCHEMA))
        .map_err(|e| format!("could not prepare {}: {e}", path.display()))?;
        let cache = Self { conn: Arc::new(Mutex::new(conn)), max_bytes, writes: AtomicU32::new(0), warned: AtomicBool::new(false), touched: Mutex::new(HashMap::new()) };
        {
            let conn = cache.lock();
            let _ = conn.execute("DELETE FROM lookups WHERE saved_at < ?1", params![now_secs() - MAX_AGE.as_secs() as i64]);
            cache.trim(&conn);
            let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |_| Ok(()));
        }
        Ok(cache)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn failed(&self, what: &str, e: &dyn std::fmt::Display) {
        if !self.warned.swap(true, Ordering::Relaxed) {
            tracing::warn!("search cache: could not {what}: {e} (later errors are not logged)");
        }
    }

    /// The bytes the entries take up, leaving out pages that were freed and not yet handed back.
    fn used_bytes(conn: &Connection) -> rusqlite::Result<u64> {
        let pragma = |p: &str| conn.query_row(&format!("PRAGMA {p}"), [], |r| r.get::<_, i64>(0));
        let pages = pragma("page_count")? - pragma("freelist_count")?;
        Ok(pages.max(0) as u64 * pragma("page_size")?.max(0) as u64)
    }

    /// Drops the entries used longest ago until the file is under the cap, then hands the space back.
    fn trim(&self, conn: &Connection) {
        // Recent hits count before choosing what to drop.
        self.flush_touches(conn);
        let target = (self.max_bytes as f64 * TRIM_TO) as u64;
        let mut dropped = 0;
        loop {
            let used = match Self::used_bytes(conn) {
                Ok(used) if used > self.max_bytes || (dropped > 0 && used > target) => used,
                Ok(_) => break,
                Err(e) => return self.failed("measure the file", &e),
            };
            // Drop about the share of entries that is over the target, so a small cap is not emptied.
            let rows: i64 = conn.query_row("SELECT count(*) FROM lookups", [], |r| r.get(0)).unwrap_or(TRIM_BATCH);
            let share = (used - target) as f64 / used as f64;
            let batch = ((rows as f64 * share).ceil() as i64).clamp(1, TRIM_BATCH);
            match conn.execute(
                "DELETE FROM lookups WHERE key IN (SELECT key FROM lookups ORDER BY used_at LIMIT ?1)",
                params![batch],
            ) {
                Ok(0) => break,
                Ok(n) => dropped += n,
                Err(e) => return self.failed("drop old entries", &e),
            }
        }
        if dropped > 0 {
            tracing::info!("search cache: dropped {dropped} entries used longest ago to stay under the size cap");
        }
        // A no-op when nothing is free.
        if let Err(e) = conn.execute_batch("PRAGMA incremental_vacuum;") {
            self.failed("hand space back to the disk", &e);
        }
    }

    pub fn get_blocking(&self, key: &str) -> Option<Hit> {
        let conn = self.lock();
        let now = now_secs();
        let row = conn
            .prepare_cached(
                "SELECT title, page_url, author, duration, thumbnail, stream_url, protocol, http_headers,
                        filesize, platform, saved_at
                 FROM lookups WHERE key = ?1",
            )
            .and_then(|mut stmt| {
                stmt.query_row(params![key], |r| {
                    let headers: String = r.get(7)?;
                    let platform: String = r.get(9)?;
                    let saved_at: i64 = r.get(10)?;
                    Ok((
                        Track {
                            title: r.get(0)?,
                            url: r.get(1)?,
                            author: r.get(2)?,
                            duration: r.get::<_, i64>(3)?.max(0) as u64,
                            thumbnail: r.get(4)?,
                            stream_url: r.get(5)?,
                            protocol: r.get(6)?,
                            http_headers: serde_json::from_str(&headers).unwrap_or_default(),
                            filesize: r.get::<_, Option<i64>>(8)?.map(|f| f.max(0) as u64),
                            resolved_at: std::time::Instant::now(),
                            platform: platform_label(&platform),
                            requester: None,
                        },
                        saved_at,
                    ))
                })
                .optional()
            });
        let (track, saved_at) = match row {
            Ok(Some(found)) => found,
            Ok(None) => return None,
            Err(e) => {
                self.failed("read", &e);
                return None;
            }
        };
        let age = now.saturating_sub(saved_at);
        if age < 0 || age as u64 > MAX_AGE.as_secs() {
            let _ = conn.execute("DELETE FROM lookups WHERE key = ?1", params![key]);
            return None;
        }
        drop(conn);
        let full = {
            let mut touched = self.touched.lock().unwrap_or_else(|e| e.into_inner());
            touched.insert(key.to_string(), now);
            touched.len() >= TOUCH_MAX
        };
        if full {
            self.flush_touches_blocking();
        }
        Some(Hit { track, age: Duration::from_secs(age as u64) })
    }

    /// Writes the hits noted since the last write, in one transaction.
    fn flush_touches(&self, conn: &Connection) {
        let touched = std::mem::take(&mut *self.touched.lock().unwrap_or_else(|e| e.into_inner()));
        if touched.is_empty() {
            return;
        }
        let result = (|| {
            let tx = conn.unchecked_transaction()?;
            {
                let mut stmt = tx.prepare_cached("UPDATE lookups SET used_at = max(used_at, ?2) WHERE key = ?1")?;
                for (key, at) in &touched {
                    stmt.execute(params![key, at])?;
                }
            }
            tx.commit()
        })();
        if let Err(e) = result {
            self.failed("mark entries used", &e);
        }
    }

    pub fn flush_touches_blocking(&self) {
        self.flush_touches(&self.lock());
    }

    pub fn put_blocking(&self, key: &str, track: &Track) {
        let conn = self.lock();
        self.flush_touches(&conn);
        let now = now_secs();
        let headers = serde_json::to_string(&track.http_headers).unwrap_or_else(|_| "[]".into());
        let result = conn
            .prepare_cached(
                "INSERT OR REPLACE INTO lookups
                   (key, title, page_url, author, duration, thumbnail, stream_url, protocol, http_headers,
                    filesize, platform, saved_at, used_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)",
            )
            .and_then(|mut stmt| {
                stmt.execute(params![
                    key,
                    track.title,
                    track.url,
                    track.author,
                    track.duration as i64,
                    track.thumbnail,
                    track.stream_url,
                    track.protocol,
                    headers,
                    track.filesize.map(|f| f as i64),
                    track.platform,
                    now,
                ])
            });
        if let Err(e) = result {
            self.failed("save a lookup", &e);
            // A full disk: make room so later writes can land.
            if matches!(&e, rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::DiskFull) {
                self.trim(&conn);
            }
            return;
        }
        if self.writes.fetch_add(1, Ordering::Relaxed) % CHECK_EVERY == CHECK_EVERY - 1 {
            self.trim(&conn);
        }
    }

    pub fn len_blocking(&self) -> u64 {
        self.lock().query_row("SELECT count(*) FROM lookups", [], |r| r.get::<_, i64>(0)).map_or(0, |n| n.max(0) as u64)
    }

    pub fn used_bytes_blocking(&self) -> u64 {
        Self::used_bytes(&self.lock()).unwrap_or(0)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn track(i: usize) -> Track {
        Track {
            title: format!("Song {i}"),
            url: format!("https://www.youtube.com/watch?v=video{i:06}"),
            author: "Artist".into(),
            duration: 213,
            thumbnail: Some(format!("https://i.ytimg.com/vi/video{i:06}/hqdefault.jpg")),
            stream_url: format!(
                "https://rr3---sn-abc.googlevideo.com/videoplayback?expire=1765000000&id={i}&itag=251&source=youtube&requiressl=yes&mime=audio%2Fwebm&gir=yes&clen=3437753&dur=212.061&sig=AJfQdSswRQIhAKabcdefghijklmnopqrstuvwxyz0123456789ABCDEFGH&lsig=AGluJ3MwRgIhAJabcdefghijklmnopqrstuvwxyz"
            ),
            protocol: Some("https".into()),
            http_headers: vec![("User-Agent".into(), "Mozilla/5.0".into()), ("Accept".into(), "text/html".into())],
            filesize: Some(3_437_753),
            resolved_at: std::time::Instant::now(),
            platform: "SOUNDCLOUD",
            requester: None,
        }
    }

    pub fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lumi-diskcache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("data").join("search-cache.sqlite")
    }

    #[test]
    fn round_trips_a_track_across_reopen() {
        let path = temp_path("roundtrip");
        {
            let cache = DiskCache::open(&path, 1 << 30).unwrap();
            cache.put_blocking("rick astley", &track(7));
        }
        let cache = DiskCache::open(&path, 1 << 30).unwrap();
        let hit = cache.get_blocking("rick astley").expect("saved entry survives a restart");
        let want = track(7);
        assert_eq!(hit.track.title, want.title);
        assert_eq!(hit.track.url, want.url);
        assert_eq!(hit.track.stream_url, want.stream_url);
        assert_eq!(hit.track.http_headers, want.http_headers);
        assert_eq!(hit.track.filesize, want.filesize);
        assert_eq!(hit.track.platform, "SOUNDCLOUD");
        assert!(hit.age < Duration::from_secs(5));
        assert!(cache.get_blocking("something else").is_none());
    }

    #[test]
    fn a_hit_writes_nothing_until_the_next_save_and_still_protects_the_entry() {
        let path = temp_path("touch");
        let cache = DiskCache::open(&path, 1 << 30).unwrap();
        cache.put_blocking("a", &track(1));
        cache.put_blocking("b", &track(2));
        let used = |k: &str| cache.lock().query_row("SELECT used_at FROM lookups WHERE key = ?1", params![k], |r| r.get::<_, i64>(0)).unwrap();
        cache.lock().execute("UPDATE lookups SET used_at = 100", []).unwrap();
        assert!(cache.get_blocking("a").is_some());
        assert_eq!(used("a"), 100, "a hit is a pure read");
        cache.put_blocking("c", &track(3));
        assert!(used("a") > 100, "the next save writes the hit");
        assert_eq!(used("b"), 100);
    }

    #[test]
    fn old_entries_are_misses() {
        let path = temp_path("old");
        let cache = DiskCache::open(&path, 1 << 30).unwrap();
        cache.put_blocking("old song", &track(1));
        cache.lock().execute("UPDATE lookups SET saved_at = saved_at - ?1", params![MAX_AGE.as_secs() as i64 + 10]).unwrap();
        assert!(cache.get_blocking("old song").is_none());
        assert_eq!(cache.len_blocking(), 0);
    }

    #[test]
    fn stays_under_the_cap_and_keeps_recent_entries() {
        let path = temp_path("cap");
        let cap = 512 * 1024;
        let cache = DiskCache::open(&path, cap).unwrap();
        for i in 0..3000 {
            cache.put_blocking(&format!("song {i}"), &track(i));
            if i == 10 {
                // Used often: kept while newer ones come in.
                cache.lock().execute("UPDATE lookups SET used_at = used_at + 1000000 WHERE key = 'song 5'", []).unwrap();
            }
        }
        cache.trim(&cache.lock());
        assert!(cache.used_bytes_blocking() <= cap, "{} > {cap}", cache.used_bytes_blocking());
        assert!(cache.len_blocking() < 3000);
        assert!(cache.len_blocking() > 500, "a trim keeps most of what fits: {}", cache.len_blocking());
        assert!(cache.get_blocking("song 2999").is_some(), "the newest entry is kept");
        assert!(cache.get_blocking("song 5").is_some(), "a recently used entry is kept");
        assert!(cache.get_blocking("song 0").is_none(), "the entry used longest ago is dropped");
        // The file itself shrinks too, not only the entries.
        let file = std::fs::metadata(&path).unwrap().len();
        assert!(file <= cap + 64 * 1024, "file is {file} bytes");
    }

    /// `cargo test --release bench_disk_cache -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_disk_cache() {
        use crate::bench::{p50, report};
        let path = temp_path("bench");
        let cache = DiskCache::open(&path, 1 << 30).unwrap();
        let n = 200_000;
        let t = std::time::Instant::now();
        {
            let conn = cache.lock();
            conn.execute_batch("BEGIN").unwrap();
            drop(conn);
        }
        for i in 0..n {
            cache.put_blocking(&format!("song number {i}"), &track(i));
        }
        cache.lock().execute_batch("COMMIT").unwrap();
        println!("filled {n} entries in {:.1} s", t.elapsed().as_secs_f64());
        let bytes = cache.used_bytes_blocking();
        println!("BENCH disk cache size: {:.1} MB for {n} entries ({} bytes each)", bytes as f64 / 1048576.0, bytes / n as u64);
        drop(cache);
        let t = std::time::Instant::now();
        let cache = DiskCache::open(&path, 1 << 30).unwrap();
        println!("BENCH disk cache open with {n} entries: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
        let mut i = 0;
        report("disk cache hit (200k entries)", p50(15, 2000, || {
            i = (i * 7919 + 13) % n;
            assert!(cache.get_blocking(&format!("song number {i}")).is_some());
        }));
        report("disk cache miss (200k entries)", p50(15, 2000, || {
            assert!(cache.get_blocking("not saved").is_none());
        }));
        let mut j = n;
        report("disk cache save (200k entries)", p50(15, 200, || {
            j += 1;
            cache.put_blocking(&format!("song number {j}"), &track(j));
        }));
    }

    #[test]
    fn a_broken_file_is_an_error_not_a_panic() {
        let path = temp_path("broken");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"this is not a database, just some bytes that fill the header page........").unwrap();
        assert!(DiskCache::open(&path, 1 << 20).is_err());
    }
}
