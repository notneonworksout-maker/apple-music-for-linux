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
        Self::from_connection(Connection::open(path)?)
    }
    pub(crate) fn from_connection(conn:Connection)->Result<Self>{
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
            CREATE TABLE IF NOT EXISTS browser_observations (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id TEXT NOT NULL, title TEXT NOT NULL, artist TEXT NOT NULL, album TEXT NOT NULL,
                observed_secs REAL NOT NULL, observed_at INTEGER NOT NULL
            );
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

/// Only counts progress actually observed between nearby Playing snapshots.
/// No inference from song length, seek, pause, a long polling gap or an
/// unverified browser page. This deliberately undercounts sparse observations.
#[derive(Default)]
pub struct BrowserListening {
    key:Option<(String,String,String)>,
    last:Option<(std::time::Instant,f64,bool)>,
    seconds:f64,
    recorded:bool,
}
impl BrowserListening{
    pub fn reset(&mut self){*self=Self::default();}
    pub fn observe(&mut self,track:&LiveTrackState,now:std::time::Instant,confirmed:bool)->Option<f64>{
        if !confirmed||track.title.trim().is_empty()||track.id.is_empty()||
            !track.position_secs.is_finite()||track.position_secs<0.0||!track.duration_secs.is_finite(){
            self.reset();return None
        }
        let key=(track.id.clone(),track.title.clone(),track.artist.clone());
        if self.key.as_ref()!=Some(&key){self.reset();self.key=Some(key);}
        let playing=track.status=="Playing";
        if let Some((last,position,was_playing))=self.last{
            let elapsed=now.saturating_duration_since(last).as_secs_f64();let delta=track.position_secs-position;
            // A natural wrap from near the end to the beginning is a new pass.
            // A mid-track backward seek does not duplicate the current receipt.
            if self.recorded&&playing&&position>=track.duration_secs-5.0&&track.duration_secs>8.0&&track.position_secs<3.0&&delta< -4.0{
                self.seconds=0.0;self.recorded=false;
            }else if was_playing&&playing&&elapsed>0.0&&elapsed<=6.0&&delta>0.0&&delta<=elapsed+0.75{
                self.seconds+=delta.min(elapsed);
            }
        }
        self.last=Some((now,track.position_secs,playing));
        let threshold=if track.duration_secs>0.0{(track.duration_secs*0.5).clamp(5.0,30.0)}else{30.0};
        if !self.recorded&&self.seconds>=threshold{self.recorded=true;Some(self.seconds)}else{None}
    }
}
impl PlayHistoryDb{
    /// Separate from legacy provider/scrobble history: only verified browser
    /// observations, kept on the local machine, no remote submissions.
    pub fn record_browser_observation(&self,track:&LiveTrackState,seconds:f64)->Result<()>{
        anyhow::ensure!(!track.id.is_empty()&&!track.title.trim().is_empty()&&seconds.is_finite()&&seconds>=5.0,"Invalid browser observation");
        let now=SystemTime::now().duration_since(UNIX_EPOCH).map(|d|d.as_secs()as i64).unwrap_or(0);
        self.conn.execute("INSERT INTO browser_observations (track_id,title,artist,album,observed_secs,observed_at) VALUES (?1,?2,?3,?4,?5,?6)",
            params![track.id,track.title,track.artist,track.album,seconds,now])?;
        Ok(())
    }
    pub fn browser_recent(&self,limit:usize)->Result<Value>{
        let mut stmt=self.conn.prepare("SELECT title,artist,album,observed_secs,observed_at FROM browser_observations ORDER BY id DESC LIMIT ?1")?;
        let rows=stmt.query_map(params![limit.min(100)as i64],|r|Ok(json!({
            "title":r.get::<_,String>(0)?,"artist":r.get::<_,String>(1)?,"album":r.get::<_,String>(2)?,
            "observed_secs":r.get::<_,f64>(3)?,"observed_at":r.get::<_,i64>(4)?
        })))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(json!({"observations":rows}))
    }
}
#[cfg(test)]
mod browser_history_tests{
    use super::*;
    use std::time::{Duration,Instant};
    #[test]fn local_receipts_are_separate_bounded_and_persistent_in_sqlite(){
        let path=std::env::temp_dir().join(format!("lumen-observed-history-{}-{}.db",std::process::id(),SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        let db=PlayHistoryDb::from_connection(Connection::open(&path).unwrap()).unwrap();
        let track=LiveTrackState{id:"/fixture".into(),title:"Synthetic title".into(),artist:"Fixture artist".into(),..Default::default()};
        db.record_browser_observation(&track,30.0).unwrap();db.record_browser_observation(&track,31.0).unwrap();
        assert!(db.record_browser_observation(&track,1.0).is_err());
        assert_eq!(db.browser_recent(1).unwrap()["observations"][0]["observed_secs"],31.0);
        assert_eq!(db.browser_recent(1000).unwrap()["observations"].as_array().unwrap().len(),2);
        assert_eq!(db.recent(20).unwrap()["plays"].as_array().unwrap().len(),0);
        drop(db);
        let db=PlayHistoryDb::from_connection(Connection::open(&path).unwrap()).unwrap();
        assert_eq!(db.browser_recent(10).unwrap()["observations"].as_array().unwrap().len(),2);
        drop(db);std::fs::remove_file(path).unwrap();
    }
    #[test]fn observations_ignore_seeks_pauses_gaps_and_duplicate_receipts(){
        let t=Instant::now();let mut l=BrowserListening::default();
        let mut track=LiveTrackState{id:"/fixture/id".into(),title:"Synthetic fixture".into(),duration_secs:240.0,status:"Playing".into(),..Default::default()};
        assert!(l.observe(&track,t,true).is_none());
        track.position_secs=200.0;assert!(l.observe(&track,t+Duration::from_secs(2),true).is_none()); // seek
        track.status="Paused".into();assert!(l.observe(&track,t+Duration::from_secs(4),true).is_none());
        track.status="Playing".into();track.position_secs=202.0;assert!(l.observe(&track,t+Duration::from_secs(20),true).is_none());
        for n in 1..=14{track.position_secs+=2.0;assert!(l.observe(&track,t+Duration::from_secs(20+2*n),true).is_none());}
        track.position_secs+=2.0;assert_eq!(l.observe(&track,t+Duration::from_secs(50),true),Some(30.0));
        track.position_secs+=2.0;assert!(l.observe(&track,t+Duration::from_secs(52),true).is_none());
        assert!(l.observe(&track,t+Duration::from_secs(54),false).is_none());
        assert_eq!(l.seconds,0.0);
    }
}
