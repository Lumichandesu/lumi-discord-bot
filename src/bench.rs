//! Timing loops for the code paths that run without Discord. Not run by `cargo test`; run them with
//! `cargo test --release bench_ -- --ignored --nocapture --test-threads=1`.
//! Each prints the median (p50) time of one call.

use std::hint::black_box;
use std::time::{Duration, Instant};

/// Median time of one call of `f`, measured over `rounds` rounds of `per_round` calls.
pub fn p50(rounds: usize, per_round: usize, mut f: impl FnMut()) -> Duration {
    for _ in 0..per_round {
        f();
    }
    let mut times: Vec<Duration> = (0..rounds)
        .map(|_| {
            let t = Instant::now();
            for _ in 0..per_round {
                f();
            }
            t.elapsed() / per_round as u32
        })
        .collect();
    times.sort();
    times[times.len() / 2]
}

pub fn report(name: &str, d: Duration) {
    println!("BENCH {name:<40} p50 {:>12.3} us", d.as_secs_f64() * 1e6);
}

/// Peak resident memory of this process so far, from `/proc/self/status` (Linux only).
pub fn peak_rss_kb() -> Option<u64> {
    proc_status_kb("VmHWM:")
}

/// Resident memory of this process now (Linux only).
pub fn rss_kb() -> Option<u64> {
    proc_status_kb("VmRSS:")
}

fn proc_status_kb(key: &str) -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find(|l| l.starts_with(key))?.split_whitespace().nth(1)?.parse().ok()
}

/// A `yt-dlp --dump-single-json` answer for one YouTube video, at its real size: most of it is
/// the `formats` list, which the bot skips.
pub fn ytdlp_full_json() -> String {
    let format = |i: usize| {
        format!(
            r#"{{"format_id":"{i}","format_note":"medium","ext":"webm","protocol":"https","acodec":"opus","vcodec":"none","url":"https://rr3---sn-abc.googlevideo.com/videoplayback?expire=1765000000&ei=abcdef&ip=1.2.3.4&id=o-ABCDEFGHIJKLMNOP&itag={i}&source=youtube&requiressl=yes&xpc=EgVo2aDSNQ%3D%3D&mh=7c&mm=31%2C26&mn=sn-abc%2Csn-def&ms=au%2Conr&mv=m&mvi=3&pl=24&rms=au%2Cau&initcwndbps=1000000&vprv=1&svpuc=1&mime=audio%2Fwebm&rqh=1&gir=yes&clen=3437753&dur=212.061&lmt=1714829870710646&mt=1764978000&fvip=4&keepalive=yes&c=IOS&txp=4532434&sparams=expire%2Cei%2Cip%2Cid%2Citag%2Csource%2Crequiressl&sig=AJfQdSswRQIhAKabcdefghijklmnopqrstuvwxyz0123456789ABCDEFGH&lsparams=meh%2Cmm%2Cmn%2Cms%2Cmv%2Cmvi%2Cpl%2Crms%2Cinitcwndbps&lsig=AGluJ3MwRgIhAJabcdefghijklmnopqrstuvwxyz","width":null,"height":null,"tbr":129.7,"asr":48000,"fps":null,"filesize":3437753,"quality":3.0,"has_drm":false,"source_preference":-1,"language":"en","language_preference":-1,"preference":null,"dynamic_range":null,"container":"webm_dash","downloader_options":{{"http_chunk_size":10485760}},"http_headers":{{"User-Agent":"Mozilla/5.0","Accept":"text/html","Accept-Language":"en-us,en;q=0.5","Sec-Fetch-Mode":"navigate"}},"fragments":[{{"url":"https://x/{i}","duration":5.0}}]}}"#
        )
    };
    let formats: Vec<String> = (0..120).map(format).collect();
    let thumbnails: Vec<String> =
        (0..40).map(|i| format!(r#"{{"url":"https://i.ytimg.com/vi/dQw4w9WgXcQ/{i}.jpg","preference":-{i},"id":"{i}"}}"#)).collect();
    let chapters: Vec<String> = (0..30).map(|i| format!(r#"{{"start_time":{i}.0,"title":"Part {i}","end_time":{}.0}}"#, i + 1)).collect();
    format!(
        r#"{{"id":"dQw4w9WgXcQ","title":"Rick Astley - Never Gonna Give You Up (Official Video) (4K Remaster)","formats":[{}],"thumbnails":[{}],"thumbnail":"https://i.ytimg.com/vi_webp/dQw4w9WgXcQ/maxresdefault.webp","description":"{}","channel_id":"UCuAXFkgsw1L7xaCfnd5JJOw","channel_url":"https://www.youtube.com/channel/UCuAXFkgsw1L7xaCfnd5JJOw","duration":213,"view_count":1700000000,"age_limit":0,"webpage_url":"https://www.youtube.com/watch?v=dQw4w9WgXcQ","categories":["Music"],"tags":["rick astley","never gonna give you up"],"chapters":[{}],"channel":"Rick Astley","uploader":"Rick Astley","uploader_id":"@RickAstleyYT","upload_date":"20091025","availability":"public","url":"https://rr3---sn-abc.googlevideo.com/videoplayback?expire=1765000000&itag=251&sig=AJfQdSs","protocol":"https","http_headers":{{"User-Agent":"Mozilla/5.0","Accept":"text/html","Accept-Language":"en-us,en;q=0.5","Sec-Fetch-Mode":"navigate"}},"filesize":3437753,"format_id":"251","ext":"webm","acodec":"opus","is_live":false,"live_status":"not_live","_type":"video","_version":{{"version":"2026.12.12"}}}}"#,
        formats.join(","),
        thumbnails.join(","),
        "The official video for Never Gonna Give You Up by Rick Astley. ".repeat(40),
        chapters.join(",")
    )
}

/// The same video as the warm worker sends it: only the fields the bot reads (`KEEP` in the script).
pub fn worker_reply_line() -> String {
    r#"{"id": 7, "ok": true, "data": {"id": "dQw4w9WgXcQ", "title": "Rick Astley - Never Gonna Give You Up (Official Video) (4K Remaster)", "uploader": "Rick Astley", "channel": "Rick Astley", "duration": 213, "thumbnail": "https://i.ytimg.com/vi_webp/dQw4w9WgXcQ/maxresdefault.webp", "webpage_url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ", "url": "https://rr3---sn-abc.googlevideo.com/videoplayback?expire=1765000000&ei=abcdef&ip=1.2.3.4&id=o-ABCDEFGHIJKLMNOP&itag=251&source=youtube&requiressl=yes&xpc=EgVo2aDSNQ%3D%3D&mh=7c&mm=31%2C26&mn=sn-abc%2Csn-def&ms=au%2Conr&mv=m&mvi=3&pl=24&rms=au%2Cau&initcwndbps=1000000&vprv=1&svpuc=1&mime=audio%2Fwebm&rqh=1&gir=yes&clen=3437753&dur=212.061&lmt=1714829870710646&mt=1764978000&fvip=4&keepalive=yes&c=IOS&txp=4532434&sparams=expire%2Cei%2Cip%2Cid%2Citag%2Csource%2Crequiressl&sig=AJfQdSswRQIhAKabcdefghijklmnop", "protocol": "https", "http_headers": {"User-Agent": "Mozilla/5.0", "Accept": "text/html", "Accept-Language": "en-us,en;q=0.5", "Sec-Fetch-Mode": "navigate"}, "filesize": 3437753, "is_live": false, "live_status": "not_live"}}"#.to_string()
}

/// A music page of about 600 KB, with the Open Graph tags near the end, as Apple Music and TIDAL
/// pages put them after large inline scripts.
pub fn big_html() -> String {
    let mut html = String::from("<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Song Name - TIDAL</title>");
    for i in 0..400 {
        html.push_str(&format!("<meta name=\"x-{i}\" content=\"value {i}\"><link rel=\"preload\" href=\"/assets/{i}.js\">"));
    }
    html.push_str("<script>");
    html.push_str(&"window.__DATA__ = {\"a\":[1,2,3],\"b\":\"<span>text</span>\"};".repeat(10_000));
    html.push_str("</script>");
    html.push_str("<meta property=\"og:title\" content=\"Song Name &amp; More\"><meta property=\"og:description\" content=\"Listen to Song Name by The Artist on TIDAL\">");
    html.push_str("</head><body></body></html>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::Queue;
    use crate::resolver;

    #[test]
    #[ignore]
    fn bench_resolver_text() {
        let inputs = [
            "rick astley never gonna give you up",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDdQw4w9WgXcQ",
            "https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT?si=abc",
            "https://music.apple.com/us/album/never-gonna-give-you-up/1559523357?i=1559523359",
        ];
        report("classify (4 inputs)", p50(51, 2000, || {
            for i in inputs {
                black_box(resolver::classify(black_box(i)));
            }
        }));
        let full = ytdlp_full_json();
        println!("full yt-dlp JSON: {} KB", full.len() / 1024);
        report("parse_ytdlp_json (full, spawned path)", p50(51, 50, || {
            black_box(resolver::parse_ytdlp_json(black_box(&full), "x").unwrap());
        }));
        let line = worker_reply_line();
        report("worker reply line -> Track", p50(51, 2000, || {
            black_box(crate::worker::bench_reply_to_track(black_box(&line)));
        }));
        let html = big_html();
        println!("page: {} KB", html.len() / 1024);
        report("meta_content og:title + og:description", p50(51, 20, || {
            black_box(resolver::meta_content(black_box(&html), "og:title"));
            black_box(resolver::meta_content(black_box(&html), "og:description"));
        }));
    }

    /// Memory after a burst of lookups' work spread over the bot's threads: two async workers like
    /// `main`, plus tokio's blocking pool for the database. Run it alone, as its own process.
    #[test]
    #[ignore]
    fn bench_runtime_memory() {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let before = rss_kb().unwrap_or(0);
        let full = std::sync::Arc::new(ytdlp_full_json());
        let line = std::sync::Arc::new(worker_reply_line());
        let started = Instant::now();
        rt.block_on(async {
            let conn = std::sync::Arc::new(std::sync::Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
            crate::stats::init(&conn.lock().unwrap()).unwrap();
            let mut tasks = Vec::new();
            for task in 0..64 {
                let (full, line, conn) = (full.clone(), line.clone(), conn.clone());
                tasks.push(tokio::spawn(async move {
                    let mut kept = Vec::new();
                    for i in 0..200u32 {
                        let track = if i.is_multiple_of(4) {
                            resolver::parse_ytdlp_json(&full, "x").unwrap()
                        } else {
                            crate::worker::bench_reply_to_track(&line)
                        };
                        let play = crate::stats::Play {
                            guild_id: task.to_string(),
                            user_id: i.to_string(),
                            title: track.title.clone(),
                            artist: track.author.clone(),
                            duration: track.duration,
                        };
                        let conn = conn.clone();
                        tokio::task::spawn_blocking(move || crate::stats::insert(&conn.lock().unwrap(), &play, "Pop").unwrap())
                            .await
                            .unwrap();
                        let _ = crate::embed::now_playing(&track, false, crate::queue::RepeatMode::Off, None);
                        // A queue's worth of tracks stays alive, the rest is dropped.
                        kept.push(track);
                        if kept.len() > 20 {
                            kept.remove(0);
                        }
                        tokio::task::yield_now().await;
                    }
                }));
            }
            for t in tasks {
                t.await.unwrap();
            }
        });
        let after = rss_kb().unwrap_or(0);
        println!(
            "BENCH runtime burst: {:.2}s, RSS before {before} KB, after {after} KB, peak {} KB",
            started.elapsed().as_secs_f32(),
            peak_rss_kb().unwrap_or(0)
        );
    }

    #[test]
    #[ignore]
    fn bench_queue_and_texts() {
        let track = resolver::parse_ytdlp_json(&ytdlp_full_json(), "x").unwrap();
        report("enqueue 500 + shuffle + drain", p50(51, 20, || {
            let mut q: Queue<resolver::Track> = Queue::default();
            for _ in 0..500 {
                q.enqueue(track.clone());
            }
            q.shuffle(&mut fastrand::Rng::with_seed(1));
            while q.advance().is_some() {}
        }));
        println!("peak RSS {} KB", peak_rss_kb().unwrap_or(0));
        report("now_playing embed", p50(51, 2000, || {
            let _ = black_box(crate::embed::now_playing(black_box(&track), false, crate::queue::RepeatMode::Off, None));
        }));
    }
}

