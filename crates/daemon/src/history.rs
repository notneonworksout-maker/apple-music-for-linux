use am_core::ipc::LiveTrackState;
use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct PlayHistoryDb {
    conn: Connection,
}

impl PlayHistoryDb {
    pub fn db_path() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("apple-music-for-linux")
            .join("history.db")
    }

    pub fn open() -> Result<Self> {
        let path = Self::db_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS plays (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id TEXT NOT NULL,
                title TEXT NOT NULL,
                artist TEXT NOT NULL,
                album TEXT NOT NULL,
                duration_secs REAL NOT NULL,
                played_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_plays_played_at ON plays(played_at DESC);
            CREATE INDEX IF NOT EXISTS idx_plays_artist ON plays(artist);
            "#,
        )?;
        Ok(Self { conn })
    }

    pub fn record_play(&self, track: &LiveTrackState) -> Result<()> {
        if track.title.trim().is_empty() {
            return Ok(());
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.conn.execute(
            "INSERT INTO plays (track_id, title, artist, album, duration_secs, played_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                track.id,
                track.title,
                track.artist,
                track.album,
                track.duration_secs,
                now
            ],
        )?;
        Ok(())
    }

    pub fn recent(&self, limit: usize) -> Result<Value> {
        let mut stmt = self.conn.prepare(
            "SELECT track_id, title, artist, album, duration_secs, played_at FROM plays ORDER BY played_at DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(json!({
                    "track_id": r.get::<_, String>(0)?,
                    "title": r.get::<_, String>(1)?,
                    "artist": r.get::<_, String>(2)?,
                    "album": r.get::<_, String>(3)?,
                    "duration_secs": r.get::<_, f64>(4)?,
                    "played_at": r.get::<_, i64>(5)?,
                }))
            })?
            .filter_map(Result::ok)
            .collect::<Vec<_>>();
        Ok(json!({ "plays": rows }))
    }

    pub fn stats(&self) -> Result<Value> {
        let (total_plays, total_secs): (i64, f64) = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(duration_secs), 0.0) FROM plays",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;

        let mut top_artists_stmt = self.conn.prepare(
            "SELECT artist, COUNT(*) AS c FROM plays GROUP BY artist ORDER BY c DESC LIMIT 10",
        )?;
        let top_artists: Vec<Value> = top_artists_stmt
            .query_map([], |r| {
                Ok(json!({
                    "artist": r.get::<_, String>(0)?,
                    "plays": r.get::<_, i64>(1)?,
                }))
            })?
            .filter_map(Result::ok)
            .collect();

        let mut top_tracks_stmt = self.conn.prepare(
            "SELECT title, artist, COUNT(*) AS c FROM plays GROUP BY title, artist ORDER BY c DESC LIMIT 10",
        )?;
        let top_tracks: Vec<Value> = top_tracks_stmt
            .query_map([], |r| {
                Ok(json!({
                    "title": r.get::<_, String>(0)?,
                    "artist": r.get::<_, String>(1)?,
                    "plays": r.get::<_, i64>(2)?,
                }))
            })?
            .filter_map(Result::ok)
            .collect();

        Ok(json!({
            "db_path": Self::db_path().display().to_string(),
            "total_plays": total_plays,
            "total_minutes": (total_secs / 60.0 * 10.0).round() / 10.0,
            "top_artists": top_artists,
            "top_tracks": top_tracks,
        }))
    }
}
